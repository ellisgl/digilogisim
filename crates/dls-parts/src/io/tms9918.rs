//! The TMS9918A video display processor, with its 16K of video memory. See
//! [`Tms9918`].

use dls_core::{BitCode, Component, Delay, Device, EvalContext, NS, Picture, PinBits, PinSpec, SEC, Time};

use super::bus::{Access, Bits, Pins, Strobes, drive_changed, high};
use super::monitor::Frame;

const D: usize = 0;
const MODE: usize = 1;
const CSR: usize = 2;
const CSW: usize = 3;
const RESET: usize = 4;
const INT: usize = 5;

/// The part of the picture that the tables fill.
pub const WIDTH: usize = 256;
pub const HEIGHT: usize = 192;
/// The border around it: left, right, above and below.
pub const LEFT: usize = 13;
const RIGHT: usize = 15;
pub const TOP: usize = 27;
const BOTTOM: usize = 24;
/// Text begins this far into it: 240 dots, with a border of 19 before them
/// and of 25 after them.
const TEXT_LEFT: usize = 6;
const FULL_WIDTH: usize = LEFT + WIDTH + RIGHT;
const FULL_HEIGHT: usize = TOP + HEIGHT + BOTTOM;

/// A line is 342 dots, of two periods of the crystal's 10.738635 MHz.
pub const LINE: Time = 342 * 2 * SEC / 10_738_635;

/// The status register: the end of the picture, a fifth sprite on a line
/// (its number in the lower five bits), and two sprites that touch.
const FRAME: u8 = 0x80;
const FIFTH: u8 = 0x40;
const TOUCH: u8 = 0x20;

/// Sprites on a line.
const ON_A_LINE: usize = 4;
/// How far a sprite can reach out on either side.
const MARGIN: usize = 32;

/// The colors as a television shows them, worked out from the brightness and
/// the color differences in TI's manual: the first is transparent.
pub const PALETTE: [u32; 16] = [
    0x000000, 0x000000, 0x21c842, 0x5edc78, 0x5455ed, 0x7d76fc, 0xd4524d, 0x42ebf5, 0xfc5554, 0xff7978,
    0xd4c154, 0xe6ce80, 0x21b03b, 0xc95bba, 0xcccccc, 0xffffff,
];

/// What the tables mean.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    /// 32 by 24 characters, a pair of colors for each eight of them.
    Graphics1,
    /// The same with characters of their own for each third of the picture,
    /// and a pair of colors for each line of each.
    Graphics2,
    /// Blocks of four by four dots.
    Multicolor,
    /// 40 by 24 characters, six dots wide, in one pair of colors.
    Text,
}

/// The video processor, apart from its bus and its time.
#[derive(Clone)]
struct Video {
    memory: Vec<u8>,
    registers: [u8; 8],
    status: u8,
    address: u16,
    /// The byte that the next read gives.
    ahead: u8,
    /// The first of two control bytes.
    first: Option<u8>,
    /// The picture being drawn: the number of each dot's color.
    drawn: Vec<u8>,
}

impl Video {
    fn mode(&self) -> Mode {
        if self.registers[1] & 0x10 != 0 {
            Mode::Text
        } else if self.registers[1] & 0x08 != 0 {
            Mode::Multicolor
        } else if self.registers[0] & 0x02 != 0 {
            Mode::Graphics2
        } else {
            Mode::Graphics1
        }
    }

    fn backdrop(&self) -> u8 {
        self.registers[7] & 15
    }

    #[inline]
    fn at(&self, address: usize) -> u8 {
        self.memory[address & 0x3fff]
    }

    fn next_address(&mut self) -> usize {
        let address = self.address;
        self.address = (address + 1) & 0x3fff;
        address as usize
    }

    fn write(&mut self, control: bool, byte: u8) {
        if !control {
            self.first = None;
            let address = self.next_address();
            self.memory[address] = byte;
            self.ahead = byte;
            return;
        }
        let Some(first) = self.first.take() else {
            self.first = Some(byte);
            return;
        };
        // The bytes for a register end up in the address too.
        self.address = ((byte & 0x3f) as u16) << 8 | first as u16;
        if byte & 0x80 != 0 {
            self.registers[(byte & 7) as usize] = first;
            return;
        }
        if byte & 0x40 == 0 {
            let address = self.next_address();
            self.ahead = self.memory[address];
        }
    }

    fn read(&mut self, control: bool) -> u8 {
        self.first = None;
        if control {
            let status = self.status;
            self.status &= !(FRAME | FIFTH | TOUCH);
            return status;
        }
        let address = self.next_address();
        std::mem::replace(&mut self.ahead, self.memory[address])
    }

    /// Draws line `y` of the picture, and its border.
    fn draw_line(&mut self, y: usize) {
        let backdrop = self.backdrop();
        let mut line = [0; WIDTH];
        if self.registers[1] & 0x40 != 0 {
            self.draw_tables(y, &mut line);
            if self.mode() != Mode::Text {
                self.draw_sprites(y, &mut line);
            }
        }
        let start = (TOP + y) * FULL_WIDTH;
        let row = &mut self.drawn[start..start + FULL_WIDTH];
        row.fill(backdrop);
        for (dot, color) in row[LEFT..].iter_mut().zip(line) {
            if color != 0 {
                *dot = color;
            }
        }
    }

    fn draw_tables(&self, y: usize, line: &mut [u8; WIDTH]) {
        let r = self.registers.map(usize::from);
        let names = (r[2] & 15) << 10;
        let patterns = (r[4] & 7) << 11;
        let mode = self.mode();
        if mode == Mode::Text {
            let (ink, paper) = (self.registers[7] >> 4, self.backdrop());
            for column in 0..40 {
                let name = self.at(names + y / 8 * 40 + column) as usize;
                let pattern = self.at(patterns + name * 8 + y % 8);
                for x in 0..6 {
                    line[TEXT_LEFT + column * 6 + x] = if pattern >> (7 - x) & 1 == 1 { ink } else { paper };
                }
            }
            return;
        }
        for (column, dots) in line.as_chunks_mut::<8>().0.iter_mut().enumerate() {
            let name = self.at(names + y / 8 * 32 + column) as usize;
            let (pattern, colors) = match mode {
                Mode::Graphics2 => {
                    // The lower bits of the two registers are a mask.
                    let at = (y / 64 * 256 + name) * 8 + y % 8;
                    let pattern = self.at((r[4] & 4) << 11 | at & ((r[4] & 3) << 11 | 0x7ff));
                    (pattern, self.at((r[3] & 0x80) << 6 | at & ((r[3] & 0x7f) << 6 | 0x3f)))
                }
                // Two blocks of a color each.
                Mode::Multicolor => (0xf0, self.at(patterns + name * 8 + y / 4 % 8)),
                _ => (self.at(patterns + name * 8 + y % 8), self.at((r[3] << 6) + name / 8)),
            };
            for (x, dot) in dots.iter_mut().enumerate() {
                *dot = if pattern >> (7 - x) & 1 == 1 { colors >> 4 } else { colors & 15 };
            }
        }
    }

    fn draw_sprites(&mut self, y: usize, line: &mut [u8; WIDTH]) {
        let attributes = (self.registers[5] as usize & 0x7f) << 7;
        let patterns = (self.registers[6] as usize & 7) << 11;
        let size = if self.registers[1] & 2 != 0 { 16 } else { 8 };
        let zoom = 1 + (self.registers[1] as usize & 1);
        // Which dots have one: also a transparent one, and also outside.
        let mut taken = [false; MARGIN + WIDTH + MARGIN];
        let mut drawn = [false; WIDTH];
        let mut count = 0;
        let mut last = 31;
        for n in 0..32 {
            let [top, left, name, color] = std::array::from_fn(|i| self.at(attributes + 4 * n + i));
            if top == 208 {
                last = n;
                break;
            }
            // It starts a line after its number; those from 225 on are above
            // the picture.
            let top = if top > 224 { top as isize - 255 } else { top as isize + 1 };
            let row = y as isize - top;
            if !(0..(size * zoom) as isize).contains(&row) {
                continue;
            }
            if count == ON_A_LINE {
                if self.status & (FRAME | FIFTH) == 0 {
                    self.status = self.status & TOUCH | FIFTH | n as u8;
                }
                break;
            }
            count += 1;
            let row = row as usize / zoom;
            let name = if size == 16 { name & 0xfc } else { name } as usize;
            let pattern = |half: usize| self.at(patterns + name * 8 + row + 16 * half) as u16;
            let bits = pattern(0) << 8 | if size == 16 { pattern(1) } else { 0 };
            // The early clock moves it to the left.
            let left = MARGIN + left as usize - if color & 0x80 != 0 { 32 } else { 0 };
            for x in (0..size * zoom).filter(|x| bits >> (15 - x / zoom) & 1 == 1) {
                let at = left + x;
                if std::mem::replace(&mut taken[at], true) {
                    self.status |= TOUCH;
                }
                if !(MARGIN..MARGIN + WIDTH).contains(&at) || color & 15 == 0 {
                    continue;
                }
                // The first one is in front.
                if !std::mem::replace(&mut drawn[at - MARGIN], true) {
                    line[at - MARGIN] = color & 15;
                }
            }
        }
        if self.status & FIFTH == 0 {
            self.status = self.status & !31 | last as u8;
        }
    }

    /// Fills whole lines of the border.
    fn draw_border(&mut self, from: usize, lines: usize) {
        let backdrop = self.backdrop();
        self.drawn[from * FULL_WIDTH..(from + lines) * FULL_WIDTH].fill(backdrop);
    }
}

/// Texas Instruments TMS9918A, or its 50 Hz version, the TMS9929A, with
/// 16K of video memory on it.
///
/// Pins: `d`, `mode` (high for the control port), `csr_n` and `csw_n` (low
/// for a read and for a write), `reset_n`, and `int_n` (open drain). The
/// chip's own pins for its memory, its crystal and the television are not
/// there: [`Component::device`] shows the picture.
///
/// It makes the picture line by line, from what its registers and memory
/// hold as a line begins. It is made after TI's data manual of November
/// 1982, but for these:
///
/// * It takes bytes as fast as they come, where the real chip needs 2 us for
///   each, and up to 8 us while it shows a picture.
/// * There are always 16K of memory, whatever the bit for that in register 1.
/// * Sprites that touch count also where the borders hide them at the sides,
///   but not below the picture; the manual says both that they do and that
///   only those on the display do.
/// * There is no picture from another chip behind its own, for which
///   register 0 has a bit.
#[derive(Clone)]
pub struct Tms9918 {
    /// Lines in a picture, with those that are not seen.
    lines: usize,
    strobes: Strobes,
    control: bool,
    reset: bool,
    video: Video,
    /// The line that is next, and when.
    line: usize,
    due: Time,
    finished: Frame,
    frames: u64,
    shown: Option<(u64, u64)>,
    int: Option<bool>,
}

impl Tms9918 {
    /// `pal`: 313 lines, for 50 pictures a second, and not 262 for 60.
    pub fn new(pal: bool) -> Tms9918 {
        Tms9918 {
            lines: if pal { 313 } else { 262 },
            strobes: Strobes::default(),
            control: false,
            reset: false,
            video: Video {
                memory: vec![0; 0x4000],
                registers: [0; 8],
                status: 0,
                address: 0,
                ahead: 0,
                first: None,
                drawn: vec![0; FULL_WIDTH * FULL_HEIGHT],
            },
            line: 0,
            due: 0,
            finished: Frame::new(FULL_WIDTH, FULL_HEIGHT),
            frames: 0,
            shown: None,
            int: None,
        }
    }

    /// The last finished picture, borders and all; black until there is
    /// one.
    pub fn frame(&self) -> &Frame {
        &self.finished
    }

    /// How many pictures have been finished.
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// The video memory.
    pub fn memory(&self) -> &[u8] {
        &self.video.memory
    }

    /// The next line begins.
    fn step(&mut self) {
        if self.line == 0 {
            self.video.draw_border(0, TOP);
        }
        if self.line < HEIGHT {
            self.video.draw_line(self.line);
            self.line += 1;
            self.due += LINE;
            return;
        }
        self.video.draw_border(TOP + HEIGHT, BOTTOM);
        self.video.status |= FRAME;
        for (pixel, &color) in self.finished.pixels.iter_mut().zip(&self.video.drawn) {
            *pixel = PALETTE[color as usize];
        }
        self.frames += 1;
        self.line = 0;
        self.due += (self.lines - HEIGHT) as Time * LINE;
    }

    #[inline(always)]
    fn run(&mut self, ctx: &mut impl Pins, start: bool) {
        let now = ctx.now();
        let reset = !high(ctx, RESET, true);
        // As it goes low, the picture begins again.
        if reset && !std::mem::replace(&mut self.reset, reset) {
            self.line = 0;
            self.due = now;
        }
        self.reset = reset;
        if start || self.due <= now {
            while self.due <= now {
                self.step();
            }
            ctx.wake_after(self.due - now);
        }
        if reset {
            // The other registers keep what they have.
            self.video.registers[..2].fill(0);
            self.video.status = 0;
            self.video.first = None;
        }
        let (read, write) = (!high(ctx, CSR, true), !high(ctx, CSW, true));
        if (read || write) && !self.strobes.active() {
            self.control = high(ctx, MODE, true);
        }
        match self.strobes.step(read, write) {
            Access::ReadStart => {
                let byte = self.video.read(self.control);
                drive_changed(ctx, D, 8, &mut self.shown, byte.into(), 0xff);
            }
            Access::Write => self.video.write(self.control, ctx.pulled_up(D) as u8),
            _ => {}
        }
        if !read {
            drive_changed(ctx, D, 8, &mut self.shown, 0, 0);
        }
        let asks = self.video.status & FRAME != 0 && self.video.registers[1] & 0x20 != 0;
        if self.int != Some(asks) {
            self.int = Some(asks);
            ctx.put_now(INT, 1, 0, asks as u64);
        }
    }
}

impl Component for Tms9918 {
    dls_core::snapshot_by_clone!();
    bit_code!("io::Tms9918");

    fn type_name(&self) -> &'static str {
        "tms9918a"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![
            PinSpec { sampled: true, ..PinSpec::inout("d", 8) },
            PinSpec::sampled("mode", 1),
            PinSpec::input("csr_n", 1),
            PinSpec::input("csw_n", 1),
            PinSpec::input("reset_n", 1),
            PinSpec::output("int_n", 1),
        ]
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(150 * NS)
    }

    /// It asks for an interrupt when a picture is done, by its own clock.
    fn undelayed(&self) -> u64 {
        1 << INT
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        self.run(ctx, true);
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        self.run(ctx, false);
    }

    fn device(&mut self) -> Option<&mut dyn Device> {
        Some(self)
    }
}

impl BitCode for Tms9918 {
    #[inline]
    fn init_code(&mut self, io: &mut impl PinBits) {
        self.run(&mut Bits(io), true);
    }

    #[inline(always)]
    fn eval_code(&mut self, io: &mut impl PinBits) {
        self.run(&mut Bits(io), false);
    }
}

impl Device for Tms9918 {
    fn picture(&mut self) -> Option<Picture<'_>> {
        Some(self.finished.picture(self.frames, 4.0 / 3.0))
    }
}

#[cfg(test)]
mod tests {
    use super::super::rig::Rig;
    use super::*;

    /// A processor with its picture on, and the given registers.
    fn video(registers: &[(usize, u8)]) -> Video {
        let mut video = Tms9918::new(false).video;
        video.registers[1] = 0x40;
        for &(n, byte) in registers {
            video.registers[n] = byte;
        }
        video
    }

    fn put(video: &mut Video, address: usize, bytes: &[u8]) {
        video.memory[address..address + bytes.len()].copy_from_slice(bytes);
    }

    /// Line `y`'s dots from `x` on, as hexadecimal digits.
    fn dots(video: &mut Video, y: usize, x: usize, n: usize) -> String {
        video.draw_line(y);
        let start = (TOP + y) * FULL_WIDTH + LEFT + x;
        video.drawn[start..start + n].iter().map(|c| format!("{c:x}")).collect()
    }

    #[test]
    fn graphics_1_has_colors_for_eight_characters() {
        // Names at 1800h, colors at 2000h, patterns at 0; a blue border.
        let mut v = video(&[(2, 6), (3, 0x80), (4, 0), (5, 0x36), (6, 7), (7, 4)]);
        put(&mut v, 0x1b00, &[208]);
        put(&mut v, 0x1800 + 32 + 1, &[0x41]);
        put(&mut v, 0x41 * 8 + 2, &[0b1100_0101]);
        put(&mut v, 0x2000 + 0x41 / 8, &[0xf0]);
        assert_eq!(dots(&mut v, 10, 6, 12), "44ff444f4f44", "color 0 shows the border's");
        assert_eq!(v.drawn[(TOP + 10) * FULL_WIDTH], 4);
        v.registers[1] = 0;
        assert_eq!(dots(&mut v, 10, 6, 12), "444444444444", "off");
    }

    #[test]
    fn graphics_2_has_colors_for_each_line() {
        // Patterns at 0, colors at 2000h, and all of both.
        let mut v = video(&[(0, 2), (2, 14), (3, 0xff), (4, 3), (5, 0x76)]);
        put(&mut v, 0x3b00, &[208]);
        // The first character of the last third is 5.
        put(&mut v, 0x3800 + 16 * 32, &[5]);
        let at = 0x1000 + 5 * 8 + 3;
        put(&mut v, at, &[0x0f]);
        put(&mut v, 0x2000 + at, &[0x2d]);
        assert_eq!(dots(&mut v, 128 + 3, 0, 8), "dddd2222");
        // With the mask, all thirds have the first one's.
        v.registers[4] = 0;
        v.registers[3] = 0x9f;
        put(&mut v, 5 * 8 + 3, &[0xf0]);
        put(&mut v, 0x2000 + 5 * 8 + 3, &[0x61]);
        assert_eq!(dots(&mut v, 128 + 3, 0, 8), "66661111");
    }

    #[test]
    fn multicolor_and_text() {
        let mut v = video(&[(1, 0x48), (2, 2), (4, 1), (5, 0x36)]);
        put(&mut v, 0x1b00, &[208]);
        put(&mut v, 0x800 + 5 * 32 + 1, &[9]);
        put(&mut v, 0x800 + 9 * 8, &[0x12, 0x34, 0x56, 0x78]);
        // Row 5 of names has the bytes 2 and 3.
        assert_eq!(dots(&mut v, 43, 8, 8), "55556666");
        assert_eq!(dots(&mut v, 44, 8, 8), "77778888");

        let mut v = video(&[(1, 0x50), (2, 2), (4, 0), (7, 0xf4)]);
        put(&mut v, 0x800 + 40 + 39, &[0x42]);
        put(&mut v, 0x42 * 8 + 7, &[0b1010_0111]);
        assert_eq!(dots(&mut v, 15, 6 + 39 * 6 - 2, 10), "44f4f44f44");
    }

    /// Sprites 8 dots wide, whose patterns are all ones, with nothing
    /// behind them.
    fn sprites(list: &[[u8; 4]]) -> Video {
        let mut v = video(&[(2, 0), (3, 0x10), (4, 1), (5, 0x20), (6, 3)]);
        put(&mut v, 0x1800, &[0xff; 64]);
        put(&mut v, 0x1000, &list.concat());
        put(&mut v, 0x1000 + 4 * list.len(), &[208]);
        v
    }

    #[test]
    fn sprites_are_in_front_and_touch() {
        let mut v = sprites(&[[9, 10, 0, 6], [9, 14, 0, 7], [255, 40, 0, 8], [250, 60, 0, 9]]);
        assert_eq!(dots(&mut v, 9, 8, 16), "0".repeat(16), "a line later");
        assert_eq!(v.status, 4, "the last one looked at");
        assert_eq!(dots(&mut v, 10, 8, 16), "0066666666777700");
        assert_eq!(v.status & TOUCH, TOUCH);
        assert_eq!(v.read(true) & TOUCH, TOUCH);
        assert_eq!(v.status & TOUCH, 0, "read, it is gone");
        assert_eq!(dots(&mut v, 17, 8, 4), "0066");
        assert_eq!(dots(&mut v, 18, 8, 4), "0000");
        assert_eq!((dots(&mut v, 0, 39, 2), dots(&mut v, 2, 59, 2)), ("08".into(), "09".into()));
        assert_eq!(dots(&mut v, 3, 59, 2), "00", "it reaches in from above");
    }

    #[test]
    fn transparent_ones_touch_too_and_let_those_behind_through() {
        let mut v = sprites(&[[9, 10, 0, 0], [9, 10, 0, 5]]);
        assert_eq!(dots(&mut v, 10, 9, 10), "0555555550");
        assert_eq!(v.status & TOUCH, TOUCH);
        // The early clock: 32 to the left, and partly outside.
        let mut v = sprites(&[[9, 28, 0, 0x83], [9, 251, 0, 3], [9, 0, 0, 0x81], [9, 4, 0, 0x82]]);
        assert_eq!(dots(&mut v, 10, 0, 6), "333300");
        assert_eq!(dots(&mut v, 10, 249, 7), "0033333");
        assert_eq!(v.status & TOUCH, TOUCH, "those that are not seen");
    }

    #[test]
    fn only_four_are_on_a_line() {
        let mut v = sprites(&[
            [0, 0, 0, 1],
            [0, 10, 0, 2],
            [50, 0, 0, 9],
            [0, 20, 0, 3],
            [0, 30, 0, 4],
            [0, 40, 0, 5],
        ]);
        assert_eq!(
            dots(&mut v, 1, 8, 34),
            format!("00{0}00{1}00{2}00", "2".repeat(8), "3".repeat(8), "4".repeat(8)) + "00"
        );
        assert_eq!(v.status, FIFTH | 5);
        v.draw_line(51);
        assert_eq!(v.read(true), FIFTH | 5, "it is kept until it is read");
        v.draw_line(51);
        assert_eq!(v.status, 6);
        v.status |= FRAME;
        v.draw_line(1);
        assert_eq!(v.status & FIFTH, 0, "not after the picture");
    }

    #[test]
    fn large_and_magnified() {
        let mut v = sprites(&[[9, 100, 6, 2]]);
        // Number 6 is the same as 4 with 16 by 16 dots: its lower right.
        put(&mut v, 0x1800 + 4 * 8, &[0; 32]);
        put(&mut v, 0x1800 + 4 * 8 + 16 + 15, &[0b0000_0101]);
        v.registers[1] |= 2;
        assert_eq!(dots(&mut v, 25, 108, 8), "00000202");
        v.registers[1] |= 1;
        assert_eq!(dots(&mut v, 10 + 31, 116, 16), "0000000000220022");
        assert_eq!(dots(&mut v, 10 + 32, 116, 16), "0".repeat(16));
    }

    fn rig(pal: bool) -> Rig {
        Rig::new(move || Box::new(Tms9918::new(pal)))
    }

    fn write(rig: &mut Rig, control: bool, byte: u8) {
        rig.set("mode", control.into()).set("d", byte.into()).set("csw_n", 0).set("csw_n", 1).float("d");
    }

    fn read(rig: &mut Rig, control: bool) -> u8 {
        rig.set("mode", control.into()).set("csr_n", 0);
        let byte = rig.get("d").expect("the bus is driven");
        rig.set("csr_n", 1);
        assert_eq!(rig.get("d"), None);
        byte as u8
    }

    #[test]
    fn memory_goes_by_the_bus() {
        let mut rig = rig(false);
        for byte in [0xfe, 0x7f] {
            write(&mut rig, true, byte);
        }
        for byte in [1, 2, 3] {
            write(&mut rig, false, byte);
        }
        // To read, without bit 6; it goes round.
        for byte in [0xfe, 0x3f] {
            write(&mut rig, true, byte);
        }
        assert_eq!([0; 3].map(|_| read(&mut rig, false)), [1, 2, 3]);
        // Reading the status makes the next control byte a first one.
        write(&mut rig, true, 0x55);
        read(&mut rig, true);
        for byte in [0xff, 0x3f] {
            write(&mut rig, true, byte);
        }
        assert_eq!(read(&mut rig, false), 2);
    }

    #[test]
    fn writing_a_register_changes_the_address() {
        let mut v = video(&[]);
        put(&mut v, 0x0134, &[0x99]);
        for byte in [0x00, 0x60] {
            v.write(true, byte);
        }
        for byte in [0x34, 0x81] {
            v.write(true, byte);
        }
        assert_eq!((v.registers[1], v.address), (0x34, 0x0134));
        v.write(false, 0x55);
        assert_eq!((v.memory[0x0134], v.memory[0x2000]), (0x55, 0));
    }

    #[test]
    fn a_reset_clears_two_registers_and_begins_the_picture() {
        let mut chip = Tms9918::new(false);
        chip.video.registers = [2, 0x60, 3, 4, 5, 6, 7, 8];
        chip.video.status = FRAME | FIFTH | TOUCH | 3;
        let mut rig = Rig::new(move || Box::new(chip.clone()));
        rig.wait(100 * LINE);
        rig.set("reset_n", 0).wait(LINE / 2);
        rig.set("reset_n", 1);
        assert_eq!(read(&mut rig, true) & (FRAME | FIFTH | TOUCH), 0);
        // Its picture and its interrupt on again: 192 lines after the reset.
        for byte in [0x60, 0x81] {
            write(&mut rig, true, byte);
        }
        rig.wait(191 * LINE);
        assert_eq!(rig.get("int_n"), None);
        rig.wait(LINE);
        assert_eq!(rig.get("int_n"), Some(0));

        let mut rig = Rig::new(|| Box::new(Tms9918::new(false)));
        for byte in [0x02, 0x80, 0x60, 0x81, 0x07, 0x82, 0xf4, 0x87] {
            write(&mut rig, true, byte);
        }
        rig.set("reset_n", 0).set("reset_n", 1);
        assert_eq!(rig.part::<Tms9918>().video.registers, [0, 0, 7, 0, 0, 0, 0, 0xf4]);
    }

    #[test]
    fn it_interrupts_at_the_end_of_each_picture() {
        for (pal, lines) in [(false, 262), (true, 313)] {
            let mut rig = rig(pal);
            for byte in [0x60, 0x81] {
                write(&mut rig, true, byte);
            }
            rig.wait(191 * LINE);
            assert_eq!(rig.get("int_n"), None);
            rig.wait(LINE);
            assert_eq!(rig.get("int_n"), Some(0));
            assert_eq!(read(&mut rig, true) & FRAME, FRAME);
            assert_eq!((rig.get("int_n"), read(&mut rig, true) & FRAME), (None, 0));
            rig.wait((lines - 1) * LINE);
            assert_eq!(rig.get("int_n"), None);
            rig.wait(LINE);
            assert_eq!(rig.get("int_n"), Some(0));
            // Not allowed to, it does not, but the flag is still there.
            for byte in [0x40, 0x81] {
                write(&mut rig, true, byte);
            }
            assert_eq!(rig.get("int_n"), None);
            assert_eq!(read(&mut rig, true) & FRAME, FRAME);
        }
    }

    #[test]
    fn two_state_code_does_the_same() {
        rig(false).random(0x9918, 200_000, &[("reset_n", 0), ("csw_n", 1)]);
        rig(false).random(0x9929, 50_000, &[("csw_n", 1)]);
    }
}
