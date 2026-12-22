//! A memory-mapped text display: a video generator and its screen in one
//! behavioral part.
//!
//! The processor writes character codes into the display's memory over an
//! ordinary bus interface. Sixty times a simulated second the display
//! draws the whole screen from that memory with an 8 x 8 font, and raises
//! `vblank` for a while so software can time itself to the picture. No
//! pixel is simulated as a signal, so it costs nothing between frames.

use dls_core::{
    BitIo, Codegen, Component, Device, EvalContext, Logic, MS, Picture, PinSpec, SEC, Time, Value,
};

use super::Frame;
use super::font8x8::FONT8X8;

/// One frame at 60 Hz.
pub const FRAME_PERIOD: Time = SEC / 60;
/// How long `vblank` stays high at the start of each frame.
pub const VBLANK: Time = 1_400 * MS / 1000;

const CLK: usize = 1;
const ADDR: usize = 0;
const DATA: usize = 2;
const WE: usize = 3;
const CS: usize = 4;
const VBLANK_PIN: usize = 5;

/// A text display. Pins: `addr` (enough bits for every character cell),
/// `clk`, `d` (8 bits), `we`, `cs` (unconnected means selected), `vblank`.
/// On a rising edge of `clk` with `we` and `cs` high, the character at
/// `addr` becomes `d`. Codes 32 to 126 are ASCII; bit 7 shows the
/// character in inverse video (for a cursor).
#[derive(Clone)]
pub struct TextScreen {
    cols: usize,
    rows: usize,
    memory: Vec<u8>,
    fg: u32,
    bg: u32,
    frame: Frame,
    frames: u64,
    prev_clk: Logic,
    addr_bits: u32,
}

impl TextScreen {
    pub fn new(cols: usize, rows: usize, fg: u32, bg: u32) -> Result<TextScreen, String> {
        if !(1..=132).contains(&cols) || !(1..=60).contains(&rows) {
            return Err("a text screen has 1 to 132 columns and 1 to 60 rows".into());
        }
        let cells = cols * rows;
        let addr_bits = usize::BITS - (cells - 1).leading_zeros();
        Ok(TextScreen {
            cols,
            rows,
            memory: vec![b' '; cells],
            fg,
            bg,
            frame: Frame { width: cols * 8, height: rows * 8, pixels: vec![bg; cols * rows * 64] },
            frames: 0,
            prev_clk: Logic::X,
            addr_bits: addr_bits.max(1),
        })
    }

    /// Columns and rows of characters.
    pub fn size(&self) -> (usize, usize) {
        (self.cols, self.rows)
    }

    /// The last picture drawn.
    pub fn frame(&self) -> &Frame {
        &self.frame
    }

    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// The characters on screen, one string per row.
    pub fn text(&self) -> Vec<String> {
        self.memory.chunks(self.cols).map(|row| row.iter().map(|&c| (c & 0x7f) as char).collect()).collect()
    }

    fn draw(&mut self) {
        let w = self.frame.width;
        for (cell, &code) in self.memory.iter().enumerate() {
            let (cx, cy) = (cell % self.cols * 8, cell / self.cols * 8);
            let glyph = &FONT8X8[(code & 0x7f) as usize];
            let inverse = code & 0x80 != 0;
            for (y, &bits) in glyph.iter().enumerate() {
                let row = &mut self.frame.pixels[(cy + y) * w + cx..(cy + y) * w + cx + 8];
                for (x, px) in row.iter_mut().enumerate() {
                    let on = (bits >> x) & 1 != 0;
                    *px = if on != inverse { self.fg } else { self.bg };
                }
            }
        }
        self.frames += 1;
    }
}

impl Component for TextScreen {
    dls_core::snapshot_by_clone!();

    fn type_name(&self) -> &'static str {
        "text_screen"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![
            PinSpec::sampled("addr", self.addr_bits),
            PinSpec::input("clk", 1),
            PinSpec::sampled("d", 8),
            PinSpec::sampled("we", 1),
            PinSpec::sampled("cs", 1),
            PinSpec::output("vblank", 1),
        ]
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        self.prev_clk = ctx.input(CLK).get(0);
        ctx.drive_after(VBLANK_PIN, Value::zero(1), 0);
        ctx.wake_after(FRAME_PERIOD);
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        if ctx.is_wakeup() {
            // Either the start of a frame or the end of its blanking.
            let into = ctx.now() % FRAME_PERIOD;
            if into < VBLANK {
                self.draw();
                ctx.drive_after(VBLANK_PIN, Value::from_u64(1, 1), 0);
                ctx.wake_after(VBLANK);
            } else {
                ctx.drive_after(VBLANK_PIN, Value::zero(1), 0);
                ctx.wake_after(FRAME_PERIOD - into);
            }
        }
        let clk = ctx.input(CLK).get(0);
        let edge = self.prev_clk == Logic::Zero && clk == Logic::One;
        self.prev_clk = clk;
        let selected = ctx.input(CS).get(0) != Logic::Zero;
        if edge
            && selected
            && ctx.input(WE).get(0) == Logic::One
            && let (Some(addr), Some(d)) = (ctx.input(ADDR).to_u64(), ctx.input(DATA).to_u64())
            && let Some(cell) = self.memory.get_mut(addr as usize)
        {
            *cell = d as u8;
        }
    }

    fn rising_clocks(&self) -> u64 {
        1 << CLK
    }

    fn clocks_fell(&mut self, _pins: u64) -> bool {
        // Its one rising clock: a clean fall from 1 changes nothing.
        if self.prev_clk != Logic::One {
            return false;
        }
        self.prev_clk = Logic::Zero;
        true
    }

    fn has_bits(&self) -> bool {
        true
    }

    fn init_bits(&mut self, io: &mut BitIo<'_>) {
        self.prev_clk = Logic::from(io.input(CLK) & 1 == 1);
        io.drive(VBLANK_PIN, 0);
        io.wake_after(FRAME_PERIOD);
    }

    #[inline]
    fn eval_bits(&mut self, io: &mut BitIo<'_>) {
        if io.is_wakeup() {
            let into = io.now() % FRAME_PERIOD;
            if into < VBLANK {
                self.draw();
                io.drive(VBLANK_PIN, 1);
                io.wake_after(VBLANK);
            } else {
                io.drive(VBLANK_PIN, 0);
                io.wake_after(FRAME_PERIOD - into);
            }
        }
        // The engine tells it of a rising `clk` and notes a falling one
        // itself (`rising_clocks`).
        let edge = io.rose(CLK);
        let selected = (io.input(CS) | io.floating(CS)) & 1 == 1;
        if edge
            && selected
            && io.input(WE) & 1 == 1
            && let Some(cell) = self.memory.get_mut(io.input(ADDR) as usize)
        {
            *cell = io.input(DATA) as u8;
        }
    }

    /// A compiled circuit calls `eval_bits` as the type's own.
    fn codegen(&self) -> Option<Codegen> {
        Some(Codegen::new("dls_parts::io::TextScreen"))
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn device(&mut self) -> Option<&mut dyn Device> {
        Some(self)
    }
}

impl Device for TextScreen {
    /// The screen, with square pixels.
    fn picture(&mut self) -> Option<Picture<'_>> {
        let aspect = self.frame.width as f32 / self.frame.height as f32;
        Some(self.frame.picture(self.frames, aspect))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::Bench;

    #[test]
    fn writes_show_in_the_next_frame() {
        let mut b = Bench::new(TextScreen::new(40, 25, 0x00ff00, 0).unwrap(), &["cs"]);
        for (i, c) in b"HI".iter().enumerate() {
            b.set(&[("addr", &(41 + i).to_string()), ("d", &c.to_string()), ("we", "1")]).clock("clk");
        }
        b.set(&[("we", "0"), ("d", "88")]).clock("clk");
        let text = b.part::<TextScreen>().text();
        assert_eq!(&text[1][..3], " HI");
        assert!(!text.concat().contains('X'), "no write without we");
        b.run(FRAME_PERIOD + MS);
        let screen = b.part::<TextScreen>();
        assert_eq!(screen.frames(), 1);
        let f = screen.frame();
        // The H's left stroke: column 0 of the glyph at cell (1, 1).
        let px = |x: usize, y: usize| f.pixels[y * f.width + x];
        assert_eq!(px(8, 8 + 1), 0x00ff00, "{:x}", px(8, 9));
        assert_eq!(px(0, 0), 0, "blank cell");
        // The same picture, as any program shows any part's.
        let (frame, mut screen) = (f.clone(), screen.clone());
        assert!(!screen.takes_keys());
        let picture = screen.picture().unwrap();
        assert_eq!((picture.width, picture.height, picture.frames), (320, 200, 1));
        assert_eq!((picture.pixels, picture.aspect), (&frame.pixels[..], 1.6));
    }
}
