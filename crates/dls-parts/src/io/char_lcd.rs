//! A character LCD with an HD44780 controller, like the 16x2 and 20x4
//! modules: wired to its parallel bus, or through a PCF8574 I2C backpack.
//!
//! The controller runs the HD44780 instruction set: clear, home, entry
//! mode, display control, shift, function set (8- or 4-bit bus, one or two
//! lines), and reads and writes of the display RAM and of the eight user
//! characters. Instructions take their datasheet time, during which the
//! busy flag is set and further writes are lost, as on the chip.
//! Characters 0x20 to 0x7F come from the A00 character ROM.

use dls_core::{BitIo, Codegen, Component, EvalContext, Logic, MS, PinSpec, Time, US, Value};

use super::font5x8::FONT5X8;
use super::i2c::{I2cDevice, I2cSlave};

/// How long most instructions keep the controller busy.
pub const INSTRUCTION_TIME: Time = 37 * US;
/// How long clear and home take.
pub const CLEAR_TIME: Time = 1_520 * US;
/// Half the cursor's blink period (at the usual 270 kHz clock).
pub const BLINK_HALF: Time = 409 * MS;

/// The HD44780 itself: its memories, registers and bus interface.
#[derive(Clone, Debug)]
pub struct Hd44780 {
    ddram: [u8; 80],
    cgram: [u8; 64],
    /// The address counter.
    ac: u8,
    /// The counter points into character-generator RAM.
    in_cgram: bool,
    /// Entry mode: the counter counts up, and the display shifts on writes.
    increment: bool,
    shift_on_write: bool,
    display_on: bool,
    cursor_on: bool,
    blink_on: bool,
    /// Function set: 8-bit bus, two display lines.
    eight_bit: bool,
    two_lines: bool,
    /// How far the display has shifted left, in characters.
    shift: u8,
    busy_until: Time,
    /// On a 4-bit bus, the high half of a byte, waiting for the low half.
    half: Option<u8>,
    /// On a 4-bit bus, a read in progress: its low half is next.
    read_low: Option<u8>,
    /// The levels of `e`, for its edges.
    e: bool,
    /// `rs`, `rw` and the data bus as they were at the last change of any
    /// pin: what the controller latches when `e` falls.
    held: (bool, bool, u8),
    /// Instructions and data written while busy, and so lost.
    lost: u64,
}

impl Default for Hd44780 {
    fn default() -> Hd44780 {
        Hd44780::new()
    }
}

impl Hd44780 {
    /// The controller after its power-on reset: 8-bit bus, one line,
    /// display off, counting up.
    pub fn new() -> Hd44780 {
        Hd44780 {
            ddram: [b' '; 80],
            cgram: [0; 64],
            ac: 0,
            in_cgram: false,
            increment: true,
            shift_on_write: false,
            display_on: false,
            cursor_on: false,
            blink_on: false,
            eight_bit: true,
            two_lines: false,
            shift: 0,
            busy_until: 0,
            half: None,
            read_low: None,
            e: false,
            held: (false, false, 0),
            lost: 0,
        }
    }

    pub fn is_busy(&self, now: Time) -> bool {
        now < self.busy_until
    }

    /// Writes lost because the controller was busy.
    pub fn lost(&self) -> u64 {
        self.lost
    }

    /// The bus pins as they are now: `rs`, `rw`, `e` and the data bus
    /// (`d7` in bit 7; on a 4-bit bus only bits 4 to 7 are used). Returns
    /// the byte to drive onto the data bus during a read, or `None`.
    ///
    /// When `e` falls, the controller takes `rs`, `rw` and the data as
    /// they were just before: the datasheet asks them to stay 10 ns longer,
    /// and on real boards they do even when a program changes them with
    /// `e` in the same write, as many do.
    pub fn bus(&mut self, rs: bool, rw: bool, e: bool, d: u8, now: Time) -> Option<u8> {
        let fell = self.e && !e;
        let held = std::mem::replace(&mut self.held, (rs, rw, d));
        self.e = e;
        if fell {
            let (rs, rw, d) = held;
            if rw {
                self.end_read(rs, now);
            } else if self.eight_bit {
                self.write(rs, d, now);
            } else {
                match self.half.take() {
                    None => self.half = Some(d >> 4),
                    Some(high) => self.write(rs, high << 4 | d >> 4, now),
                }
            }
            return None;
        }
        if rw {
            if !e {
                return None;
            }
            let byte = match (self.eight_bit, self.read_low) {
                (true, _) => self.peek(rs, now),
                (false, None) => self.peek(rs, now) & 0xf0,
                (false, Some(low)) => low << 4,
            };
            return Some(byte);
        }
        None
    }

    /// Ends a read cycle at the falling edge of `e`: a data read moves the
    /// address counter; on a 4-bit bus the second half is next.
    fn end_read(&mut self, rs: bool, now: Time) {
        if self.eight_bit {
            if rs {
                self.advance();
            }
        } else if self.read_low.is_none() {
            self.read_low = Some(self.peek(rs, now) & 0x0f);
        } else {
            self.read_low = None;
            if rs {
                self.advance();
            }
        }
    }

    /// What a read shows: busy flag and address, or the RAM at the counter.
    fn peek(&self, rs: bool, now: Time) -> u8 {
        if rs {
            if self.in_cgram { self.cgram[self.ac as usize & 63] } else { self.ddram[self.ddram_index()] }
        } else {
            (self.is_busy(now) as u8) << 7 | self.ac & 0x7f
        }
    }

    fn write(&mut self, rs: bool, byte: u8, now: Time) {
        // Function set gets through even when busy, so that the reset
        // sequence (three 0x30s at any pace) always works.
        let function_set = !rs && byte & 0xe0 == 0x20;
        if self.is_busy(now) && !function_set {
            self.lost += 1;
            return;
        }
        self.busy_until = now + INSTRUCTION_TIME + if rs { 4 * US } else { 0 };
        if rs {
            if self.in_cgram {
                self.cgram[self.ac as usize & 63] = byte;
            } else {
                let i = self.ddram_index();
                self.ddram[i] = byte;
                if self.shift_on_write {
                    self.shift_display(self.increment);
                }
            }
            self.advance();
            return;
        }
        match byte {
            0x01 => {
                self.ddram = [b' '; 80];
                self.ac = 0;
                self.in_cgram = false;
                self.increment = true;
                self.shift = 0;
                self.busy_until = now + CLEAR_TIME;
            }
            0x02..=0x03 => {
                self.ac = 0;
                self.in_cgram = false;
                self.shift = 0;
                self.busy_until = now + CLEAR_TIME;
            }
            0x04..=0x07 => {
                self.increment = byte & 2 != 0;
                self.shift_on_write = byte & 1 != 0;
            }
            0x08..=0x0f => {
                self.display_on = byte & 4 != 0;
                self.cursor_on = byte & 2 != 0;
                self.blink_on = byte & 1 != 0;
            }
            0x10..=0x1f => {
                let right = byte & 4 != 0;
                if byte & 8 != 0 {
                    // The display moves right when its contents shift right.
                    self.shift_display(!right);
                } else {
                    self.move_cursor(right);
                }
            }
            0x20..=0x3f => {
                let eight = byte & 0x10 != 0;
                if eight != self.eight_bit {
                    self.half = None;
                }
                self.eight_bit = eight;
                self.two_lines = byte & 8 != 0;
            }
            0x40..=0x7f => {
                self.in_cgram = true;
                self.ac = byte & 0x3f;
            }
            _ => {
                self.in_cgram = false;
                self.ac = byte & 0x7f;
                if !self.two_lines && self.ac >= 80 {
                    self.ac = 0;
                }
            }
        }
    }

    /// Where the address counter points in display RAM.
    fn ddram_index(&self) -> usize {
        if self.two_lines {
            let line = (self.ac >= 0x40) as usize;
            line * 40 + (self.ac as usize & 0x3f).min(39)
        } else {
            (self.ac as usize).min(79)
        }
    }

    fn advance(&mut self) {
        if self.in_cgram {
            self.ac = if self.increment { self.ac + 1 } else { self.ac.wrapping_sub(1) } & 0x3f;
        } else {
            self.move_cursor(self.increment);
        }
    }

    fn move_cursor(&mut self, up: bool) {
        self.ac = if self.two_lines {
            match (up, self.ac) {
                (true, 0x27) => 0x40,
                (true, 0x67) => 0x00,
                (true, a) => a + 1,
                (false, 0x00) => 0x67,
                (false, 0x40) => 0x27,
                (false, a) => a - 1,
            }
        } else {
            match (up, self.ac) {
                (true, a) => (a + 1) % 80,
                (false, 0) => 79,
                (false, a) => a - 1,
            }
        };
    }

    /// Shifts the display one character; left moves the text left.
    fn shift_display(&mut self, left: bool) {
        let len = if self.two_lines { 40 } else { 80 };
        self.shift = if left { (self.shift + 1) % len } else { (self.shift + len - 1) % len };
    }

    /// The display RAM index shown at a place on a panel of `cols`
    /// columns: panels with more than two rows continue each line on the
    /// row two below.
    fn cell(&self, row: usize, col: usize, cols: usize) -> Option<usize> {
        let (line, pos) = (row % 2, row / 2 * cols + col);
        if self.two_lines {
            Some(line * 40 + (pos + self.shift as usize) % 40)
        } else if line == 0 {
            Some((pos + self.shift as usize) % 80)
        } else {
            None
        }
    }

    /// The characters on a panel of `cols` by `rows`, one string per row
    /// (user characters and codes without a glyph as `?`).
    pub fn text(&self, cols: usize, rows: usize) -> Vec<String> {
        (0..rows)
            .map(|r| {
                (0..cols)
                    .map(|c| match self.cell(r, c, cols).map(|i| self.ddram[i]) {
                        Some(code @ 0x20..=0x7d) => code as char,
                        Some(_) => '?',
                        None => ' ',
                    })
                    .collect()
            })
            .collect()
    }

    /// The dots of a panel of `cols` by `rows` characters at `now`: five
    /// by eight per character, row by row, true for a dark dot.
    pub fn dots(&self, cols: usize, rows: usize, now: Time) -> Vec<bool> {
        let (w, h) = (cols * 5, rows * 8);
        let mut dots = vec![false; w * h];
        if !self.display_on {
            return dots;
        }
        let cursor = (!self.in_cgram).then(|| self.ddram_index());
        let blink_dark = (now / BLINK_HALF).is_multiple_of(2);
        for r in 0..rows {
            for c in 0..cols {
                let Some(i) = self.cell(r, c, cols) else { continue };
                let glyph = self.glyph(self.ddram[i]);
                let here = cursor == Some(i);
                for y in 0..8 {
                    let mut bits = glyph[y];
                    if here && self.cursor_on && y == 7 {
                        bits = 0x1f;
                    }
                    if here && self.blink_on && blink_dark {
                        bits = 0x1f;
                    }
                    for x in 0..5 {
                        dots[(r * 8 + y) * w + c * 5 + x] = bits >> (4 - x) & 1 != 0;
                    }
                }
            }
        }
        dots
    }

    /// The eight rows of a character, five bits each, leftmost dot in
    /// bit 4.
    fn glyph(&self, code: u8) -> [u8; 8] {
        let mut rows = [0u8; 8];
        match code {
            0x00..=0x0f => {
                let base = (code as usize & 7) * 8;
                for (y, row) in rows.iter_mut().enumerate() {
                    *row = self.cgram[base + y] & 0x1f;
                }
            }
            0x20..=0x7f => {
                let columns = &FONT5X8[code as usize - 0x20];
                for (y, row) in rows.iter_mut().enumerate().take(7) {
                    *row = columns.iter().fold(0, |acc, col| acc << 1 | (col >> y & 1));
                }
            }
            _ => {}
        }
        rows
    }
}

/// How the LCD is wired.
#[derive(Clone)]
enum Bus {
    /// Pins `rs`, `rw`, `e` and `d` (8 bits; a 4-bit bus uses `d[7:4]`).
    Parallel,
    /// Pins `scl` and `sda`, through a PCF8574 port expander.
    I2c(Box<Backpack>),
}

/// A PCF8574 wired as the common LCD backpack: P0 RS, P1 RW, P2 E,
/// P3 backlight, P4 to P7 to D4 to D7.
#[derive(Clone)]
struct Backpack {
    slave: I2cSlave,
    port: u8,
    /// What the LCD drives onto D4 to D7 during a read.
    lcd_out: Option<u8>,
}

/// The LCD and the expander's port, for the I2C state machine.
struct Expander<'a> {
    lcd: &'a mut Hd44780,
    port: &'a mut u8,
    lcd_out: &'a mut Option<u8>,
    now: Time,
}

impl Expander<'_> {
    fn apply(&mut self) {
        let p = *self.port;
        let (rs, rw, e) = (p & 1 != 0, p & 2 != 0, p & 4 != 0);
        *self.lcd_out = self.lcd.bus(rs, rw, e, p & 0xf0, self.now);
    }
}

impl I2cDevice for Expander<'_> {
    fn write(&mut self, byte: u8) {
        *self.port = byte;
        self.apply();
    }

    fn read(&mut self) -> u8 {
        // Quasi-bidirectional pins: a pin written high reads what drives
        // it, here the LCD's data outputs during a read.
        let lcd = self.lcd_out.map_or(0xff, |d| d | 0x0f);
        *self.port & lcd
    }
}

/// A character LCD module.
#[derive(Clone)]
pub struct CharLcd {
    cols: usize,
    rows: usize,
    lcd: Hd44780,
    bus: Bus,
    /// Dots and background colors, as `0xRRGGBB`.
    ink: u32,
    paper: u32,
}

const RS: usize = 0;
const RW: usize = 1;
const E: usize = 2;
const D: usize = 3;
const SCL: usize = 0;
const SDA: usize = 1;

/// The look of an LCD's colors: dots and background.
pub fn lcd_colors(name: &str) -> Option<(u32, u32)> {
    Some(match name {
        "green" => (0x1c2810, 0x9ec23a),
        "blue" => (0xe8f0ff, 0x2a40d0),
        "amber" => (0x301800, 0xffa020),
        "white" => (0x101010, 0xe8e8e0),
        _ => return None,
    })
}

impl CharLcd {
    /// A panel of `cols` by `rows` characters; with an I2C `address`, on a
    /// backpack.
    pub fn new(cols: usize, rows: usize, address: Option<u8>, colors: (u32, u32)) -> Result<CharLcd, String> {
        if !(1..=40).contains(&cols) || !(1..=4).contains(&rows) || cols * rows > 80 {
            return Err("an HD44780 shows 1 to 4 rows of up to 40 characters, 80 in all".into());
        }
        let bus = match address {
            None => Bus::Parallel,
            Some(a) if a < 0x80 => {
                Bus::I2c(Box::new(Backpack { slave: I2cSlave::new(a), port: 0xff, lcd_out: None }))
            }
            Some(a) => return Err(format!("address {a:#x} is more than 7 bits")),
        };
        Ok(CharLcd { cols, rows, lcd: Hd44780::new(), bus, ink: colors.0, paper: colors.1 })
    }

    pub fn size(&self) -> (usize, usize) {
        (self.cols, self.rows)
    }

    pub fn controller(&self) -> &Hd44780 {
        &self.lcd
    }

    /// See [`Hd44780::text`].
    pub fn text(&self) -> Vec<String> {
        self.lcd.text(self.cols, self.rows)
    }

    /// See [`Hd44780::dots`].
    pub fn dots(&self, now: Time) -> Vec<bool> {
        self.lcd.dots(self.cols, self.rows, now)
    }

    /// The backlight: always on for a parallel module, P3 on a backpack.
    pub fn backlight(&self) -> bool {
        match &self.bus {
            Bus::Parallel => true,
            Bus::I2c(b) => b.port & 8 != 0,
        }
    }

    /// Dot and background colors.
    /// The pin the module drives: its data bus, or `sda`.
    fn data_pin(&self) -> usize {
        match self.bus {
            Bus::Parallel => D,
            Bus::I2c(_) => SDA,
        }
    }

    pub fn colors(&self) -> (u32, u32) {
        (self.ink, self.paper)
    }
}

fn high(v: &Value, bit: u32) -> bool {
    v.get(bit) == Logic::One
}

impl Component for CharLcd {
    dls_core::snapshot_by_clone!();

    fn type_name(&self) -> &'static str {
        "char_lcd"
    }

    fn pins(&self) -> Vec<PinSpec> {
        match self.bus {
            Bus::Parallel => vec![
                PinSpec::input("rs", 1),
                PinSpec::input("rw", 1),
                PinSpec::input("e", 1),
                PinSpec::inout("d", 8),
            ],
            Bus::I2c(_) => vec![PinSpec::input("scl", 1), PinSpec::inout("sda", 1)],
        }
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        match self.bus {
            Bus::Parallel => ctx.drive(D, Value::z(8)),
            Bus::I2c(_) => ctx.drive(SDA, Value::z(1)),
        }
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let now = ctx.now();
        match &mut self.bus {
            Bus::Parallel => {
                let (rs, rw, e) = (high(ctx.input(RS), 0), high(ctx.input(RW), 0), high(ctx.input(E), 0));
                let d = ctx.input(D);
                // Unconnected or unknown data bits read as low.
                let byte = (0..8).fold(0u8, |acc, i| acc | (high(d, i) as u8) << i);
                let out = self.lcd.bus(rs, rw, e, byte, now);
                let drive = match out {
                    Some(b) if self.lcd.eight_bit => Value::from_u64(8, b as u64),
                    Some(b) => {
                        let mut v = Value::z(8);
                        v.splice(4, &Value::from_u64(4, (b >> 4) as u64));
                        v
                    }
                    None => Value::z(8),
                };
                ctx.drive(D, drive);
            }
            Bus::I2c(b) => {
                let (scl, sda) = (ctx.input(SCL).get(0), ctx.input(SDA).get(0));
                let Backpack { slave, port, lcd_out } = &mut **b;
                let mut expander = Expander { lcd: &mut self.lcd, port, lcd_out, now };
                let pull = slave.step(scl, sda, &mut expander);
                ctx.drive(SDA, if pull { Value::zero(1) } else { Value::z(1) });
            }
        }
    }

    fn has_bits(&self) -> bool {
        true
    }

    fn init_bits(&mut self, io: &mut BitIo<'_>) {
        io.drive_enabled(self.data_pin(), 0, 0);
    }

    fn eval_bits(&mut self, io: &mut BitIo<'_>) {
        let now = io.now();
        match &mut self.bus {
            Bus::Parallel => {
                let bit = |pin| io.input(pin) & 1 != 0;
                let (rs, rw, e) = (bit(RS), bit(RW), bit(E));
                // Unconnected or unknown data bits read as low.
                let byte = io.input(D) as u8;
                let (value, enabled) = match self.lcd.bus(rs, rw, e, byte, now) {
                    Some(b) if self.lcd.eight_bit => (b as u64, 0xff),
                    // On a 4-bit bus only d4 to d7 are driven.
                    Some(b) => ((b & 0xf0) as u64, 0xf0),
                    None => (0, 0),
                };
                io.drive_enabled(D, value, enabled);
            }
            Bus::I2c(b) => {
                // A line nothing pulls low counts high, as the bus's
                // pull-ups make it.
                let level = |pin| {
                    if (io.input(pin) | io.floating(pin)) & 1 != 0 { Logic::One } else { Logic::Zero }
                };
                let (scl, sda) = (level(SCL), level(SDA));
                let Backpack { slave, port, lcd_out } = &mut **b;
                let mut expander = Expander { lcd: &mut self.lcd, port, lcd_out, now };
                let pull = slave.step(scl, sda, &mut expander);
                io.drive_enabled(SDA, 0, pull as u64);
            }
        }
    }

    /// A compiled circuit calls `eval_bits` as the type's own.
    fn codegen(&self) -> Option<Codegen> {
        Some(Codegen::new("dls_parts::io::CharLcd"))
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }
}

#[cfg(test)]
mod two_state {
    use super::*;

    fn lcd(address: Option<u8>) -> CharLcd {
        CharLcd::new(16, 2, address, (0, 0xffffff)).unwrap()
    }

    /// The two-state code of the parallel module drives what the
    /// simulation code does, over random bus cycles: writes of any
    /// register, reads, and the function set that switches to a 4-bit bus.
    #[test]
    fn the_parallel_two_state_code_matches_the_simulation() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut random = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let (mut four, mut two) = (lcd(None), lcd(None));
        let (mut reads, mut cycles) = (0, 0);
        // A microsecond a step: an instruction keeps the controller busy
        // for 37 us, clearing it for 1.52 ms.
        let compared = crate::bench::check_two_state(&mut four, &mut two, 40_000, US, |step, v, f, out| {
            reads += (out[D].1 != 0) as u32;
            match step % 4 {
                // Address and data, then E high and low: the controller
                // latches them as E falls.
                0 => {
                    cycles += 1;
                    v[RS] = random() & 1;
                    v[RW] = random() & 1;
                    v[E] = 0;
                    (v[D], f[D]) = if v[RW] == 1 { (0, 0xff) } else { (random() & 0xff, 0) };
                }
                1 | 2 => v[E] = 1,
                _ => v[E] = 0,
            }
        });
        assert!(compared > 300_000, "{compared} known bits compared");
        assert!(reads > 2000 && cycles > 9000, "{reads} reads in {cycles} cycles");
        assert_eq!(four.text(), two.text(), "the same characters on the screen");
        assert!(four.text().concat().trim() != "", "something was written");
    }

    /// The same of the I2C module, over transfers a controller makes to
    /// its port expander, which works the LCD's pins.
    #[test]
    fn the_i2c_two_state_code_matches_the_simulation() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut random = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let (mut four, mut two) = (lcd(Some(0x27)), lcd(Some(0x27)));
        // What a controller does to the lines, as (scl, sda): four steps
        // a bit, the clock high for the middle two. The controller is
        // open-drain, as I2C asks: it pulls a 0 low and lets a 1 go.
        let mut events: std::collections::VecDeque<(u64, u64)> = Default::default();
        let (mut acks, mut transfers) = (0, 0);
        let compared = crate::bench::check_two_state(&mut four, &mut two, 60_000, US, |_, v, f, out| {
            if events.is_empty() {
                transfers += 1;
                // Start: sda falls while scl is high.
                events.extend([(1, 1), (1, 0), (0, 0), (0, 0)]);
                // The expander's address, written to, then a byte or
                // three: the low nibble works rs, rw, e and the
                // backlight, the high one is the data.
                let address = 0x27 << 1;
                for i in 0..=random() % 3 {
                    let byte = if i == 0 { address } else { random() & 0xff };
                    for bit in (0..8).rev() {
                        let b = byte >> bit & 1;
                        events.extend([(0, b), (1, b), (1, b), (0, b)]);
                    }
                    // The acknowledge: the controller lets the line go.
                    events.extend([(0, 1), (1, 1), (1, 1), (0, 1)]);
                }
                // Stop: sda rises while scl is high.
                events.extend([(0, 0), (1, 0), (1, 1), (1, 1)]);
            }
            let (scl, sda) = events.pop_front().unwrap();
            let pulled = out[SDA] == (0, 1);
            acks += pulled as u32;
            v[SCL] = scl;
            // A wired AND: the device pulling low wins, and a line
            // nothing drives is pulled up.
            (v[SDA], f[SDA]) = match (sda, pulled) {
                (_, true) | (0, false) => (0, 0),
                // Let go: on a real bus the pull-ups take it high.
                (_, false) => (0, 1),
            };
        });
        assert!(compared > 55_000, "{compared} known bits compared");
        assert!(acks > 2000 && transfers > 100, "{acks} acknowledged steps in {transfers} transfers");
        assert_eq!(four.text(), two.text(), "the same characters on the screen");
        assert!(four.controller().lost() > 0 || four.dots(0).iter().any(|&d| d), "the LCD was worked");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::io::i2c::tests::Controller;

    /// Drives the controller's pins directly, a microsecond per step, and
    /// waits out each instruction.
    struct Host {
        lcd: Hd44780,
        now: Time,
        four_bit: bool,
    }

    impl Host {
        fn new() -> Host {
            Host { lcd: Hd44780::new(), now: 0, four_bit: false }
        }

        fn pulse(&mut self, rs: bool, d: u8) {
            self.now += US;
            self.lcd.bus(rs, false, true, d, self.now);
            self.now += US;
            self.lcd.bus(rs, false, false, d, self.now);
        }

        fn send(&mut self, rs: bool, byte: u8) {
            if self.four_bit {
                self.pulse(rs, byte & 0xf0);
                self.pulse(rs, byte << 4);
            } else {
                self.pulse(rs, byte);
            }
            self.now += CLEAR_TIME;
        }

        fn print(&mut self, s: &str) {
            for b in s.bytes() {
                self.send(true, b);
            }
        }

        fn read(&mut self, rs: bool) -> u8 {
            let half = |lcd: &mut Hd44780, now: &mut Time| {
                *now += US;
                let v = lcd.bus(rs, true, true, 0, *now).unwrap();
                *now += US;
                lcd.bus(rs, true, false, 0, *now);
                v
            };
            if self.four_bit {
                let high = half(&mut self.lcd, &mut self.now);
                let low = half(&mut self.lcd, &mut self.now);
                high | low >> 4
            } else {
                half(&mut self.lcd, &mut self.now)
            }
        }
    }

    #[test]
    fn prints_on_two_lines() {
        let mut h = Host::new();
        h.send(false, 0x38); // 8-bit, two lines
        h.send(false, 0x0c); // display on
        h.send(false, 0x01);
        h.print("Hello");
        h.send(false, 0xc0); // line 2
        h.print("world!");
        assert_eq!(h.lcd.text(16, 2), ["Hello           ", "world!          "]);
        assert_eq!(h.read(false), 0x46, "address after line 2's six characters");
    }

    /// A program may clear RS, or set R/W, in the same write that ends E:
    /// the controller takes what they were before E fell.
    #[test]
    fn takes_rs_and_data_from_before_e_falls() {
        let mut h = Host::new();
        h.send(false, 0x38);
        h.send(false, 0x0c);
        for b in "Hi".bytes() {
            h.now += US;
            h.lcd.bus(true, false, true, b, h.now);
            h.now += US;
            h.lcd.bus(false, true, false, 0xff, h.now);
            h.now += CLEAR_TIME;
        }
        assert_eq!(h.lcd.text(16, 2)[0], "Hi              ");
        assert_eq!(h.read(false), 0x02, "two characters, as data");
    }

    #[test]
    fn starts_a_4_bit_bus_the_datasheet_way() {
        let mut h = Host::new();
        // Power on in 8-bit mode; only D4..D7 are wired.
        for _ in 0..3 {
            h.pulse(false, 0x30);
            h.now += 5 * MS;
        }
        h.pulse(false, 0x20);
        h.now += MS;
        h.four_bit = true;
        h.send(false, 0x28);
        h.send(false, 0x0e);
        h.send(false, 0x01);
        h.send(false, 0x06);
        h.print("4-bit");
        assert_eq!(h.lcd.text(16, 2)[0], "4-bit           ");
        assert_eq!(h.read(false), 0x05);
        h.send(false, 0x80);
        assert_eq!(h.read(true), b'4', "reads RAM, in two halves");
        assert_eq!(h.read(true), b'-', "and moves on");
        assert_eq!(h.lcd.lost(), 0);
    }

    #[test]
    fn is_busy_after_an_instruction() {
        let mut h = Host::new();
        h.pulse(false, 0x01);
        assert!(h.read(false) & 0x80 != 0, "busy clearing");
        h.pulse(false, 0x0c);
        assert_eq!(h.lcd.lost(), 1, "written while busy: lost");
        h.now += CLEAR_TIME;
        assert_eq!(h.read(false) & 0x80, 0);
    }

    #[test]
    fn shows_user_characters_and_the_cursor() {
        let mut h = Host::new();
        h.send(false, 0x38);
        h.send(false, 0x0e); // display and cursor on
        h.send(false, 0x40); // character 0
        for row in [0x1f, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1f, 0x00] {
            h.send(true, row);
        }
        h.send(false, 0x80);
        h.send(true, 0);
        let dots = h.lcd.dots(2, 1, h.now);
        let row = |y: usize| (0..10).map(|x| if dots[y * 10 + x] { '#' } else { '.' }).collect::<String>();
        assert_eq!(row(0), "#####.....");
        assert_eq!(row(1), "#...#.....");
        assert_eq!(row(7), ".....#####", "the cursor under the next cell");
    }

    #[test]
    fn shifts_the_display() {
        let mut h = Host::new();
        h.send(false, 0x38);
        h.send(false, 0x0c);
        h.print("ABCDEFGHIJKLMNOPQR");
        h.send(false, 0x18); // shift left
        h.send(false, 0x18);
        assert_eq!(h.lcd.text(16, 2)[0], "CDEFGHIJKLMNOPQR");
        h.send(false, 0x1c); // and back right
        assert_eq!(h.lcd.text(16, 2)[0], "BCDEFGHIJKLMNOPQ");
    }

    #[test]
    fn four_rows_continue_lines_two_rows_down() {
        let mut h = Host::new();
        h.send(false, 0x38);
        h.send(false, 0x0c);
        h.send(false, 0x80 | 20);
        h.print("row 3");
        h.send(false, 0xc0 | 20);
        h.print("row 4");
        let text = h.lcd.text(20, 4);
        assert!(text[2].starts_with("row 3") && text[3].starts_with("row 4"), "{text:?}");
    }

    #[test]
    fn a_backpack_drives_it_over_i2c() {
        let mut lcd = Hd44780::new();
        let (mut port, mut lcd_out) = (0xffu8, None);
        let mut slave = I2cSlave::new(0x27);
        let mut now = 0;
        let mut expander = Expander { lcd: &mut lcd, port: &mut port, lcd_out: &mut lcd_out, now };
        // The usual library: each half byte is written with E high, then
        // low; backlight on.
        let mut bytes = Vec::new();
        let mut nibble = |rs: u8, n: u8| {
            let p = n << 4 | 8 | rs;
            bytes.extend([p | 4, p]);
        };
        for n in [3, 3, 3, 2] {
            nibble(0, n);
        }
        for b in [0x28u8, 0x0c, 0x01, 0x06] {
            nibble(0, b >> 4);
            nibble(0, b & 15);
        }
        for &b in b"I2C" {
            nibble(1, b >> 4);
            nibble(1, b & 15);
        }
        for byte in bytes {
            let mut c = Controller::new(&mut slave, &mut expander);
            c.start();
            assert!(c.write(0x27 << 1));
            assert!(c.write(byte));
            c.stop();
            // Plenty of time for every instruction, as a slow bus gives.
            now += 2 * MS;
            expander.now = now;
        }
        assert_eq!(lcd.text(16, 2)[0], "I2C             ");
        assert_eq!(lcd.lost(), 0);
        assert_eq!(port & 8, 8, "backlight on");
    }

    /// A circuit with the LCD; `inputs` are driven by input parts, and
    /// `bus` names a net driven through a tri-state buffer, or pulled up
    /// and pulled low by one.
    struct Rig {
        sim: dls_core::Simulator,
    }

    impl Rig {
        fn new(lcd: CharLcd, inputs: &[(&str, u32)], bus: (&str, u32)) -> Rig {
            use crate::{Input, Pull, TriState};
            use dls_core::Circuit;
            let mut c = Circuit::new("rig");
            let mut conns = Vec::new();
            for &(name, width) in inputs {
                let net = c.add_net(name, width).unwrap();
                c.add_part(format!("in_{name}"), Box::new(Input::new(Value::zero(width))), &[("out", net)])
                    .unwrap();
                conns.push((name, net));
            }
            let (name, width) = bus;
            let net = c.add_net(name, width).unwrap();
            let src = c.add_net("src", width).unwrap();
            let en = c.add_net("en", 1).unwrap();
            c.add_part("in_src", Box::new(Input::new(Value::zero(width))), &[("out", src)]).unwrap();
            c.add_part("in_en", Box::new(Input::new(Value::zero(1))), &[("out", en)]).unwrap();
            c.add_part("drive", Box::new(TriState::new(width)), &[("in", src), ("en", en), ("out", net)])
                .unwrap();
            c.add_part("pull", Box::new(Pull::up(width)), &[("out", net)]).unwrap();
            conns.push((name, net));
            c.add_part("lcd", Box::new(lcd), &conns).unwrap();
            let mut sim = dls_core::Simulator::new(c);
            sim.run_for(US, &mut dls_core::NullObserver).unwrap();
            Rig { sim }
        }

        fn set(&mut self, pins: &[(&str, u64)]) {
            for &(name, v) in pins {
                let id = self.sim.part(&format!("in_{name}")).unwrap();
                let width = self.sim.input_width(id).unwrap();
                self.sim.set_input(id, Value::from_u64(width, v)).unwrap();
            }
            self.sim.run_for(5 * US, &mut dls_core::NullObserver).unwrap();
        }

        fn get(&self, net: &str) -> Option<u64> {
            self.sim.value(self.sim.net(net).unwrap()).to_u64()
        }

        fn lcd(&self) -> &CharLcd {
            let id = self.sim.part("lcd").unwrap();
            self.sim.component(id).unwrap().downcast_ref().unwrap()
        }
    }

    #[test]
    fn works_on_a_parallel_bus() {
        let lcd = CharLcd::new(16, 2, None, lcd_colors("green").unwrap()).unwrap();
        let mut r = Rig::new(lcd, &[("rs", 1), ("rw", 1), ("e", 1)], ("d", 8));
        let send = |r: &mut Rig, rs: u64, byte: u64| {
            r.set(&[("rw", 0), ("rs", rs), ("src", byte), ("en", 1)]);
            r.set(&[("e", 1)]);
            r.set(&[("e", 0)]);
            r.set(&[("en", 0)]);
            r.sim.run_for(2 * MS, &mut dls_core::NullObserver).unwrap();
        };
        for b in [0x38, 0x0c, 0x01] {
            send(&mut r, 0, b);
        }
        for &b in b"Hi" {
            send(&mut r, 1, b as u64);
        }
        assert_eq!(r.lcd().text()[0], "Hi              ");
        r.set(&[("rs", 0), ("rw", 1), ("e", 1)]);
        assert_eq!(r.get("d"), Some(0x02), "the LCD drives the bus with its address");
        r.set(&[("e", 0)]);
        assert_eq!(r.get("d"), Some(0xff), "then lets it go");
    }

    #[test]
    fn works_on_an_i2c_bus() {
        let lcd = CharLcd::new(16, 2, Some(0x27), lcd_colors("blue").unwrap()).unwrap();
        let mut r = Rig::new(lcd, &[("scl", 1)], ("sda", 1));
        r.set(&[("scl", 1)]);
        // The controller pulls sda low by enabling the buffer.
        let mut acks = Vec::new();
        let line = |r: &mut Rig, scl: u64, sda: u64| r.set(&[("scl", scl), ("en", 1 - sda)]);
        line(&mut r, 1, 0); // start
        line(&mut r, 0, 0);
        for byte in [0x27u64 << 1, 0x08] {
            for i in (0..8).rev() {
                let bit = byte >> i & 1;
                line(&mut r, 0, bit);
                line(&mut r, 1, bit);
                line(&mut r, 0, bit);
            }
            line(&mut r, 0, 1);
            line(&mut r, 1, 1);
            acks.push(r.get("sda") == Some(0));
            line(&mut r, 0, 1);
        }
        line(&mut r, 0, 0);
        line(&mut r, 1, 0);
        line(&mut r, 1, 1); // stop
        assert_eq!(acks, [true, true]);
        assert!(r.lcd().backlight(), "port bit 3 written high");
        assert_eq!(r.get("sda"), Some(1), "released");
    }
}
