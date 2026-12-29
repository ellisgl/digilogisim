//! The RCA CDP1861 "Pixie" video display controller.
//!
//! The 1861 has no memory of its own. It counts the CDP1802's timing
//! pulses to keep a 262-line television raster, and three times a field it
//! tells the processor what the raster is doing: `INT` two lines before
//! the picture, `EFX` for the four lines either end of it, and, on each of
//! the 128 picture lines, eight `DMAO` requests. The processor answers
//! those with eight DMA cycles, and the 1861 shifts each byte it sees go
//! past onto the `VIDEO` pin, a pixel per clock, most significant bit
//! first. The picture is therefore drawn by the processor and the chip
//! together: 64 by 128 pixels out of 1024 bytes of ordinary memory.
//!
//! A line is 14 machine cycles, of which the picture takes eight, so a
//! program has six left to do its own work in; spend more and the picture
//! tears, exactly as on the real thing. `COMP SYNC` and `VIDEO` go to a
//! [`monitor`](crate::io::monitor) set to `ntsc`.

use dls_core::{BitCode, Component, Delay, EvalContext, Logic, NS, PinBits, PinSpec, Value};

/// Machine cycles in one television line.
const CYCLES_PER_LINE: u32 = 14;
/// Lines in one field. Non-interlaced, so a field is a whole picture.
const LINES: u32 = 262;
/// Vertical sync runs from the start of the field, serrated by the
/// horizontal sync it is exclusive-ored with.
const VSYNC_LINES: u32 = 6;
/// The first and last of the 128 lines the picture is drawn on. The chip
/// raises the interrupt 62 lines after vertical sync ends.
const DISPLAY_FIRST: u32 = 70;
const DISPLAY_LAST: u32 = DISPLAY_FIRST + 127;
/// The interrupt comes two lines before the picture.
const INT_FIRST: u32 = DISPLAY_FIRST - 2;
/// The display status flag comes four lines before the picture, and again
/// for the last four lines of it.
const EFX_LEAD: u32 = 4;
/// The eight DMA requests of a picture line, by machine cycle: asserting
/// through cycle 1 makes cycle 2 the first the processor answers, which
/// is the third of the line.
const DMA_FIRST_CYCLE: u32 = 1;
/// The processor's state code during a DMA cycle: `SC1` high, `SC0` low.
const STATE_DMA: u64 = 2;

const CLK: usize = 0;
const TPA: usize = 1;
const TPB: usize = 2;
const SC: usize = 3;
const DI: usize = 4;
const DISP_ON: usize = 5;
const DISP_OFF: usize = 6;
const RESET: usize = 7;
const DMAO: usize = 8;
const INT: usize = 9;
const EFX: usize = 10;
const COMP_SYNC: usize = 11;
const VIDEO: usize = 12;
const CLEAR: usize = 13;
/// The output pins, in the order of [`Cdp1861::outputs`].
const OUTPUTS: [usize; 6] = [DMAO, INT, EFX, COMP_SYNC, VIDEO, CLEAR];

/// The inputs whose edges count, as bits of [`Inputs::high`].
const CLK_HIGH: u8 = 1;
const TPA_HIGH: u8 = 2;
const DISP_OFF_HIGH: u8 = 4;

/// The input pins that the chip always reads.
struct Inputs {
    /// Which of the pins with edges are high: a bit for each.
    high: u8,
    /// Low, and not merely unknown.
    clk_low: bool,
    disp_on: bool,
    reset: bool,
}

/// An RCA CDP1861 video display controller.
///
/// Pins: `clk`, `tpa` and `tpb` (the processor's clock and timing
/// pulses), `sc` (2 bits, its state code), `di` (8 bits, the data bus),
/// `disp_on` and `disp_off` (active high, the display control), `reset_n`,
/// and the outputs `dmao_n`, `int_n`, `efx_n`, `comp_sync_n`, `video` and
/// `clear_n`.
///
/// `dmao_n` and `int_n` are open drain on the real chip and here: driven
/// low when asserted and released otherwise, so several of them may share
/// a line. An input left unconnected reads high, so no pull-up is needed.
///
/// `disp_on` and `disp_off` work an internal flip-flop. A high on
/// `disp_on` enables the chip; a rising edge on `disp_off`, with
/// `disp_on` low, disables it. `reset_n` also disables it. While
/// disabled the counters keep running and sync and `efx_n` still come
/// out, but nothing is asked of the processor and the picture is black.
/// In a COSMAC ELF these two come from a decode of the processor's I/O
/// lines, so that `INP 1` turns the picture on and `OUT 1` turns it off.
#[derive(Clone)]
pub struct Cdp1861 {
    /// Which of the 262 lines of the field the raster is on.
    line: u32,
    /// Which of the 14 machine cycles of the line.
    cycle: u32,
    /// The byte being shifted out, most significant bit first.
    shift: u8,
    /// The display control flip-flop.
    enabled: bool,
    /// What [`Inputs::high`] was, for the edges.
    high: u8,
    /// Which of the output pins were last driven high.
    driven: [bool; OUTPUTS.len()],
}

impl Default for Cdp1861 {
    fn default() -> Cdp1861 {
        Cdp1861::new()
    }
}

impl Cdp1861 {
    pub fn new() -> Cdp1861 {
        Cdp1861 {
            // The first TPA of a line brings the counter round to zero.
            line: 0,
            cycle: CYCLES_PER_LINE - 1,
            shift: 0,
            enabled: false,
            high: 0,
            driven: [false; OUTPUTS.len()],
        }
    }

    /// Which line of the field the raster is on, and which machine cycle
    /// of that line.
    pub fn position(&self) -> (u32, u32) {
        (self.line, self.cycle)
    }

    /// Whether the display control flip-flop is set.
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    fn reset(&mut self) {
        self.line = 0;
        self.cycle = CYCLES_PER_LINE - 1;
        self.shift = 0;
        self.enabled = false;
    }

    /// True on the one machine cycle a line that carries horizontal sync.
    fn hsync(&self) -> bool {
        self.cycle == 0
    }

    fn vsync(&self) -> bool {
        self.line < VSYNC_LINES
    }

    /// The picture lines, on which the chip asks for bytes.
    fn displaying(&self) -> bool {
        (DISPLAY_FIRST..=DISPLAY_LAST).contains(&self.line)
    }

    /// `COMP SYNC` is the exclusive-or of the two counters' sync, which
    /// serrates the vertical pulse with the horizontal one. Active low.
    fn comp_sync(&self) -> bool {
        self.hsync() != self.vsync()
    }

    /// One of the eight DMA requests of a picture line.
    fn dmao(&self) -> bool {
        let last = DMA_FIRST_CYCLE + 7;
        self.enabled && self.displaying() && (DMA_FIRST_CYCLE..=last).contains(&self.cycle)
    }

    fn int(&self) -> bool {
        self.enabled && (INT_FIRST..DISPLAY_FIRST).contains(&self.line)
    }

    /// The display status flag: four lines before the picture and the
    /// last four lines of it. Generated whether or not the chip is
    /// enabled, since a program uses it to find the picture.
    fn efx(&self) -> bool {
        let top = DISPLAY_FIRST - EFX_LEAD..DISPLAY_FIRST;
        let bottom = DISPLAY_LAST + 1 - EFX_LEAD..=DISPLAY_LAST;
        top.contains(&self.line) || bottom.contains(&self.line)
    }

    /// Advances the counters on the leading edge of `TPA`, which is once
    /// a machine cycle.
    fn count(&mut self) {
        self.cycle += 1;
        if self.cycle >= CYCLES_PER_LINE {
            self.cycle = 0;
            self.line = (self.line + 1) % LINES;
        }
    }

    /// Takes a byte or shifts one along, on the falling edge of the
    /// clock. A zero follows the last bit out, so the picture goes black
    /// of its own accord between one line and the next.
    fn shift_video(&mut self, byte: Option<u8>) {
        self.shift = match byte {
            Some(byte) if self.enabled => byte,
            _ => self.shift << 1,
        };
    }

    /// What the inputs do to the chip; `dma_byte` reads the byte that the
    /// processor has on the bus for the picture, if it has one. Whether an
    /// output may have changed.
    #[inline(always)]
    fn step(&mut self, i: &Inputs, dma_byte: impl FnOnce() -> Option<u8>) -> bool {
        // Also during a reset: what rose in it does not rise again after it.
        let was_high = std::mem::replace(&mut self.high, i.high);
        let rose = i.high & !was_high;
        if i.reset {
            self.reset();
            return true;
        }
        // The flip-flop: DISP ON sets it, and a rising edge on DISP OFF
        // clears it when DISP ON is not holding it set.
        if i.disp_on {
            self.enabled = true;
        } else if rose & DISP_OFF_HIGH != 0 {
            self.enabled = false;
        }

        let mut changed = false;
        if rose & TPA_HIGH != 0 {
            self.count();
            changed = true;
        }
        if was_high & CLK_HIGH != 0 && i.clk_low {
            self.shift_video(dma_byte());
            changed = true;
        }
        changed
    }

    /// The video pin: the top bit of the shift register.
    fn video(&self) -> bool {
        self.shift & 0x80 != 0
    }
}

impl Component for Cdp1861 {
    dls_core::snapshot_by_clone!();
    bit_code!("Cdp1861");

    fn is_timeless(&self) -> bool {
        true
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn type_name(&self) -> &'static str {
        "1861"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![
            PinSpec::input("clk", 1),
            PinSpec::input("tpa", 1),
            PinSpec::input("tpb", 1),
            PinSpec::sampled("sc", 2),
            PinSpec::sampled("di", 8),
            PinSpec::sampled("disp_on", 1),
            PinSpec::sampled("disp_off", 1),
            PinSpec::sampled("reset_n", 1),
            PinSpec::output("dmao_n", 1),
            PinSpec::output("int_n", 1),
            PinSpec::output("efx_n", 1),
            PinSpec::output("comp_sync_n", 1),
            PinSpec::output("video", 1),
            PinSpec::output("clear_n", 1),
        ]
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(30 * NS)
    }

    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        let i = read_inputs(ctx);
        self.high = i.high;
        if i.reset {
            self.reset();
        }
        self.driven = self.outputs(i.reset);
        for (pin, high) in OUTPUTS.into_iter().zip(self.driven) {
            ctx.drive_after(pin, level(pin, high), 0);
        }
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let i = read_inputs(ctx);
        if !self.step(&i, || dma_byte(ctx)) {
            return;
        }
        // At most clocks no pin changes.
        let outputs = self.outputs(i.reset);
        if outputs == self.driven {
            return;
        }
        for (pin, (high, driven)) in OUTPUTS.into_iter().zip(outputs.into_iter().zip(self.driven)) {
            if high != driven {
                ctx.drive(pin, level(pin, high));
            }
        }
        self.driven = outputs;
    }
}

impl BitCode for Cdp1861 {
    #[inline]
    fn init_code(&mut self, io: &mut impl PinBits) {
        let i = read_inputs_bits(io);
        self.high = i.high;
        if i.reset {
            self.reset();
        }
        self.drive_bits(io, i.reset);
    }

    #[inline(always)]
    fn eval_code(&mut self, io: &mut impl PinBits) {
        let i = read_inputs_bits(io);
        if !self.step(&i, || dma_byte_bits(io)) {
            return;
        }
        self.drive_bits(io, i.reset);
    }
}

impl Cdp1861 {
    /// Which of [`OUTPUTS`] are to be high.
    #[inline(always)]
    fn outputs(&self, reset: bool) -> [bool; OUTPUTS.len()] {
        [
            // Reset puts every control output high.
            reset || !self.dmao(),
            reset || !self.int(),
            reset || !self.efx(),
            reset || !self.comp_sync(),
            !reset && self.video(),
            !reset,
        ]
    }

    #[inline(always)]
    fn drive_bits(&self, io: &mut impl PinBits, reset: bool) {
        for (pin, high) in OUTPUTS.into_iter().zip(self.outputs(reset)) {
            if high && open_drain(pin) {
                io.drive_enabled(pin, 0, 0);
            } else {
                io.drive(pin, high as u64);
            }
        }
    }
}

/// The output pins that are let go of where another would be driven high.
#[inline(always)]
fn open_drain(pin: usize) -> bool {
    pin == DMAO || pin == INT
}

/// What to drive an output pin to.
fn level(pin: usize, high: bool) -> Value {
    if high && open_drain(pin) { Value::z(1) } else { Value::from_u64(1, high as u64) }
}

fn read_inputs(ctx: &EvalContext<'_>) -> Inputs {
    let level = |pin: usize| ctx.input(pin).get(0);
    let clk = level(CLK);
    Inputs {
        high: edges(clk == Logic::One, level(TPA) == Logic::One, level(DISP_OFF) == Logic::One),
        clk_low: clk == Logic::Zero,
        disp_on: level(DISP_ON) == Logic::One,
        // An unconnected reset reads high, which is not reset.
        reset: level(RESET) == Logic::Zero,
    }
}

/// The byte on the bus during `TPB` of a DMA cycle.
fn dma_byte(ctx: &EvalContext<'_>) -> Option<u8> {
    let dma = ctx.input(TPB).get(0) == Logic::One && ctx.input(SC).to_u64() == Some(STATE_DMA);
    // Unknown and floating bits read as 1, as on the processor's bus.
    let d = ctx.input(DI);
    dma.then(|| (d.val_words()[0] | d.mask_words()[0]) as u8)
}

#[inline(always)]
fn high(io: &impl PinBits, pin: usize) -> bool {
    io.input(pin) & 1 == 1 && io.floating(pin) & 1 == 0
}

#[inline(always)]
fn read_inputs_bits(io: &impl PinBits) -> Inputs {
    let clk = io.input(CLK) & 1 == 1;
    Inputs {
        high: edges(clk, high(io, TPA), high(io, DISP_OFF)),
        clk_low: !clk,
        disp_on: high(io, DISP_ON),
        reset: (io.input(RESET) | io.floating(RESET)) & 1 == 0,
    }
}

/// [`dma_byte`], from two-state pins.
#[inline(always)]
fn dma_byte_bits(io: &impl PinBits) -> Option<u8> {
    let dma = high(io, TPB) && io.floating(SC) & 3 == 0 && io.input(SC) & 3 == STATE_DMA;
    dma.then(|| (io.input(DI) | io.floating(DI)) as u8)
}

/// [`Inputs::high`] of these levels.
#[inline(always)]
fn edges(clk: bool, tpa: bool, disp_off: bool) -> u8 {
    (clk as u8 * CLK_HIGH) | (tpa as u8 * TPA_HIGH) | (disp_off as u8 * DISP_OFF_HIGH)
}

#[cfg(test)]
mod tests;
