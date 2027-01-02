//! ROM and RAM.
//!
//! Words are at most 64 bits wide, and addresses at most 24 bits.

use dls_core::{BitIo, Component, Delay, EvalContext, Logic, PinSpec, Value};

use crate::GATE_DELAY;
use crate::edge::{Clock, Edge};

/// Largest address width.
pub const MAX_ADDR_WIDTH: u32 = 24;

pub(crate) fn check(addr_width: u32, data_width: u32) -> Result<(), String> {
    if !(1..=MAX_ADDR_WIDTH).contains(&addr_width) {
        return Err(format!("address width must be 1 to {MAX_ADDR_WIDTH} bits"));
    }
    if !(1..=64).contains(&data_width) {
        return Err("data width must be 1 to 64 bits".into());
    }
    Ok(())
}

/// Memory contents: known words, or unknown (never written) ones.
#[derive(Clone)]
pub(crate) struct Cells {
    /// 0 for an unknown word, as it reads two-state.
    words: Vec<u64>,
    /// One bit per word: set when the word is unknown.
    unknown: Vec<u64>,
    pub(crate) data_width: u32,
}

impl Cells {
    pub(crate) fn new(addr_width: u32, data_width: u32, unknown: bool) -> Cells {
        let n = 1usize << addr_width;
        let fill = if unknown { !0 } else { 0 };
        Cells { words: vec![0; n], unknown: vec![fill; n.div_ceil(64)], data_width }
    }

    pub(crate) fn get(&self, addr: usize) -> Value {
        self.known(addr).map_or_else(|| Value::x(self.data_width), |v| Value::from_u64(self.data_width, v))
    }

    /// The word at `addr`, if it is known.
    #[inline]
    pub(crate) fn known(&self, addr: usize) -> Option<u64> {
        if self.unknown[addr / 64] >> (addr % 64) & 1 == 1 { None } else { Some(self.words[addr]) }
    }

    /// The word at `addr`, two-state: an unknown word reads 0.
    #[inline]
    pub(crate) fn word(&self, addr: usize) -> u64 {
        self.words[addr]
    }

    /// Writes `value`, or a word that is not known.
    #[inline]
    pub(crate) fn set(&mut self, addr: usize, value: Option<u64>) {
        match value {
            Some(v) => {
                self.words[addr] = v;
                self.unknown[addr / 64] &= !(1 << (addr % 64));
            }
            None => {
                self.words[addr] = 0;
                self.unknown[addr / 64] |= 1 << (addr % 64);
            }
        }
    }

    /// How many words there are.
    pub(crate) fn len(&self) -> usize {
        self.words.len()
    }

    pub(crate) fn load(&mut self, image: &[u64]) -> Result<(), String> {
        if image.len() > self.words.len() {
            return Err(format!("image has {} words; the memory holds {}", image.len(), self.words.len()));
        }
        let mask = if self.data_width == 64 { !0 } else { (1u64 << self.data_width) - 1 };
        for (addr, &w) in image.iter().enumerate() {
            if w & !mask != 0 {
                return Err(format!("word {addr} ({w:#x}) does not fit in {} bits", self.data_width));
            }
            self.set(addr, Some(w));
        }
        Ok(())
    }
}

/// Drives `data` with the word at `addr` while output is enabled, else `Z`.
fn read(cells: &Cells, addr: &Value, oe: Logic) -> Value {
    match oe {
        Logic::Zero => Value::z(cells.data_width),
        Logic::One | Logic::Z => match addr.to_u64() {
            Some(a) => cells.get(a as usize),
            None => Value::x(cells.data_width),
        },
        Logic::X => Value::x(cells.data_width),
    }
}

/// [`read`], two-state: output enable `oe` (a floating pin enables), the
/// word drives `out`, or lets go.
#[inline]
fn read_bits(cells: &Cells, io: &mut BitIo<'_>, addr: usize, oe: usize, out: usize) {
    if (io.input(oe) | io.floating(oe)) & 1 == 1 {
        io.drive(out, cells.word(io.input(addr) as usize));
    } else {
        io.drive_enabled(out, 0, 0);
    }
}

/// Read-only memory. Words past the end of the image read as 0.
///
/// Pins: `addr`, `oe` (output enable, 1 bit; unconnected means enabled),
/// `data` (`Z` while not enabled).
#[derive(Clone)]
pub struct Rom {
    addr_width: u32,
    /// Shared by the ROM's copies ([`Component::snapshot`]): it never
    /// changes.
    cells: std::sync::Arc<Cells>,
    /// `oe` was 0 when it was last evaluated, so it has let go of `data`.
    off: bool,
}

impl Rom {
    pub(crate) fn cells(&self) -> &Cells {
        &self.cells
    }

    pub fn new(addr_width: u32, data_width: u32, image: &[u64]) -> Result<Rom, String> {
        check(addr_width, data_width)?;
        let mut cells = Cells::new(addr_width, data_width, false);
        cells.load(image)?;
        Ok(Rom { addr_width, cells: std::sync::Arc::new(cells), off: false })
    }

    /// The words, two-state: an unknown word reads 0.
    pub fn words(&self) -> Vec<u64> {
        (0..self.cells.words.len()).map(|a| self.cells.word(a)).collect()
    }
}

impl Component for Rom {
    dls_core::snapshot_by_clone!();

    fn is_timeless(&self) -> bool {
        true
    }

    fn type_name(&self) -> &'static str {
        "rom"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![
            PinSpec::input("addr", self.addr_width),
            PinSpec::input("oe", 1),
            PinSpec::output("data", self.cells.data_width),
        ]
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(10 * GATE_DELAY)
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let oe = ctx.input(1).get(0);
        let off = oe == Logic::Zero;
        if off {
            ctx.hold(1, 1);
        }
        if std::mem::replace(&mut self.off, off) && off {
            return; // Whatever `addr` does.
        }
        let out = read(&self.cells, ctx.input(0), oe);
        ctx.drive(2, out);
    }

    fn has_bits(&self) -> bool {
        true
    }

    fn eval_bits(&mut self, io: &mut BitIo<'_>) {
        read_bits(&self.cells, io, 0, 1, 2);
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
}

/// Read-write memory with separate data in and out, written on the rising
/// edge of `clk` while `we` is 1. Reading is combinational. Contents start
/// unknown, except for words given in an image.
///
/// Pins: `addr`, `d` (data in), `we` (write enable), `clk`, `oe` (output
/// enable; unconnected means enabled), `q` (data out, `Z` while not
/// enabled).
#[derive(Clone)]
pub struct Ram {
    addr_width: u32,
    cells: Cells,
    clock: Clock,
}

impl Ram {
    pub fn new(addr_width: u32, data_width: u32, image: &[u64]) -> Result<Ram, String> {
        check(addr_width, data_width)?;
        let mut cells = Cells::new(addr_width, data_width, true);
        cells.load(image)?;
        Ok(Ram { addr_width, cells, clock: Clock::new() })
    }

    /// The words, two-state: an unknown word reads 0.
    pub fn words(&self) -> Vec<u64> {
        (0..self.cells.words.len()).map(|a| self.cells.word(a)).collect()
    }

    pub(crate) fn cells(&self) -> &Cells {
        &self.cells
    }

    pub(crate) fn cells_mut(&mut self) -> &mut Cells {
        &mut self.cells
    }
}

impl Component for Ram {
    dls_core::snapshot_by_clone!();

    fn is_timeless(&self) -> bool {
        true
    }

    fn type_name(&self) -> &'static str {
        "ram"
    }

    fn pins(&self) -> Vec<PinSpec> {
        let w = self.cells.data_width;
        vec![
            PinSpec::input("addr", self.addr_width),
            PinSpec::sampled("d", w),
            PinSpec::sampled("we", 1),
            PinSpec::input("clk", 1),
            PinSpec::input("oe", 1),
            PinSpec::output("q", w),
        ]
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(10 * GATE_DELAY)
    }

    fn is_sequential(&self) -> bool {
        // Reads are combinational, but a write only happens on a clock
        // edge, so q -> d paths through the RAM are not loops.
        true
    }

    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        self.clock = Clock::at(ctx.input(3).get(0));
        self.evaluate(ctx);
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let edge = self.clock.step(ctx.input(3).get(0));
        if edge != Edge::No {
            let we = ctx.input(2).get(0);
            match (we, ctx.input(0).to_u64()) {
                (Logic::One, Some(a)) if edge == Edge::Yes => {
                    self.cells.set(a as usize, ctx.input(1).to_u64())
                }
                (Logic::One | Logic::X, None) => {
                    // Unknown address: any word may have changed.
                    self.cells = Cells::new(self.addr_width, self.cells.data_width, true);
                }
                // It may be written, or not.
                (Logic::One | Logic::X, Some(a)) if self.cells.get(a as usize) != *ctx.input(1) => {
                    self.cells.set(a as usize, None);
                }
                _ => {}
            }
        }
        let oe = ctx.input(4).get(0);
        if !matches!(ctx.input(2).get(0), Logic::One | Logic::X) {
            // Not written, and while it is off, not read either.
            let mut pins = 1 << 2 | 1 << 4;
            if oe == Logic::Zero {
                ctx.hold(3, 4);
            } else {
                pins |= 1 << 0;
            }
            ctx.settle(pins);
        }
        let out = read(&self.cells, ctx.input(0), oe);
        ctx.drive(5, out);
    }

    fn has_bits(&self) -> bool {
        true
    }

    fn rising_clocks(&self) -> u64 {
        1 << 3
    }

    fn clocks_moved(&mut self, _fell: u64, rose: u64) {
        self.clock = Clock::at(Logic::from(rose != 0)); // its one rising clock
    }

    fn eval_bits(&mut self, io: &mut BitIo<'_>) {
        // The engine tells it of a rising `clk` and notes a falling one
        // itself (`rising_clocks`).
        if io.rose(3) && io.input(2) & 1 == 1 {
            let addr = io.input(0) as usize;
            self.cells.words[addr] = io.input(1);
            self.cells.unknown[addr / 64] &= !(1 << (addr % 64));
        }
        read_bits(&self.cells, io, 0, 4, 5);
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::Bench;

    #[test]
    fn rom_reads_its_image() {
        let mut b = Bench::new(Rom::new(4, 8, &[0x10, 0x2f, 0xff]).unwrap(), &["oe"]);
        for (addr, data) in [("0", "00010000"), ("1", "00101111"), ("2", "11111111"), ("15", "00000000")] {
            b.set(&[("addr", addr)]);
            assert_eq!(b.get("data"), data, "addr {addr}");
        }
        b.set(&[("addr", "0bx000")]);
        assert_eq!(b.get("data"), "xxxxxxxx");
        let mut b = Bench::new(Rom::new(2, 4, &[5]).unwrap(), &[]);
        b.set(&[("oe", "0")]);
        assert_eq!(b.get("data"), "zzzz", "output disabled");
        b.set(&[("oe", "1")]);
        assert_eq!(b.get("data"), "0101");
    }

    /// A ROM left alone while it is off drives the same levels at the same
    /// times as one that is not.
    #[test]
    fn rom_that_is_off_misses_nothing() {
        let image: Vec<u64> = (0..16).map(|a| a * 37 % 256).collect();
        let rom = Rom::new(4, 8, &image).unwrap();
        crate::bench::alike(rom, |rom| rom.off = false, &["oe"]);
    }

    #[test]
    fn rom_rejects_bad_images() {
        assert!(Rom::new(1, 8, &[1, 2, 3]).is_err(), "too many words");
        assert!(Rom::new(2, 4, &[0x10]).is_err(), "word too wide");
        assert!(Rom::new(25, 8, &[]).is_err());
        assert!(Rom::new(4, 65, &[]).is_err());
    }

    #[test]
    fn ram_writes_on_clock_edges() {
        let mut b = Bench::new(Ram::new(4, 8, &[7]).unwrap(), &["oe"]);
        b.set(&[("addr", "3")]);
        assert_eq!(b.get("q"), "xxxxxxxx", "never written");
        b.set(&[("addr", "0")]);
        assert_eq!(b.get("q"), "00000111", "from the image");
        b.set(&[("addr", "3"), ("d", "0x42"), ("we", "1")]);
        assert_eq!(b.get("q"), "xxxxxxxx", "not until the clock edge");
        b.clock("clk");
        assert_eq!(b.get("q"), "01000010");
        b.set(&[("we", "0"), ("d", "0x99")]).clock("clk");
        assert_eq!(b.get("q"), "01000010", "write disabled");
        b.set(&[("addr", "0")]);
        assert_eq!(b.get("q"), "00000111");
    }
}
