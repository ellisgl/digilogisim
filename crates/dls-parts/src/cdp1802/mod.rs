//! The RCA CDP1802 (COSMAC) processor.
//!
//! [`core`] is the instruction set on its own, a machine cycle at a time;
//! the part here wraps it in the chip's eight-pulse machine cycle, its
//! multiplexed address bus and its timing pulses.

pub mod core;

#[cfg(test)]
mod tests;

pub use self::core::{Access, Bus, Core, State};

use dls_core::{BitCode, Component, Delay, EvalContext, Logic, NS, PinBits, PinSpec, Value};

/// Hands the core a byte and notes the access it made. One machine cycle
/// makes exactly one access, so this both probes a cycle (on a clone of
/// the core, to learn the address before the data exists) and performs it.
struct OneAccess {
    byte: u8,
    taken: Option<Access>,
}

impl Bus for OneAccess {
    fn access(&mut self, access: Access) -> u8 {
        self.taken = Some(access);
        self.byte
    }
}

/// Which kind of machine cycle is running.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Cycle {
    /// One of the processor's own: a fetch or an execute.
    Run,
    /// S2, a DMA cycle writing a device's byte into memory.
    DmaIn,
    /// S2, a DMA cycle reading memory out to a device.
    DmaOut,
    /// S3, the interrupt cycle.
    Interrupt,
    /// Reset or load mode, where the processor runs nothing.
    Held,
}

const CLK: usize = 0;
const MA: usize = 1;
const BUS: usize = 2;
const MRD: usize = 3;
const MWR: usize = 4;
const TPA: usize = 5;
const TPB: usize = 6;
const NLINES: usize = 7;
const SC: usize = 8;
const QOUT: usize = 9;
const EF: usize = 10;
const INT: usize = 11;
const DMA_IN: usize = 12;
const DMA_OUT: usize = 13;
const CLEAR: usize = 14;
const WAIT: usize = 15;

/// The input pins as one machine cycle sees them.
struct Inputs {
    bus: u8,
    /// `EF1` to `EF4` in bits 0 to 3, already turned the right way up.
    ef: u8,
    int: bool,
    dma_in: bool,
    dma_out: bool,
    clear: bool,
    wait: bool,
}

/// What the output pins show during one clock period.
struct Pins {
    ma: u8,
    mrd: bool,
    mwr: bool,
    tpa: bool,
    tpb: bool,
    n: u8,
    sc: u8,
    q: bool,
    /// The byte the processor puts on the bus, if it is driving it.
    bus: Option<u8>,
}

/// An RCA CDP1802 (COSMAC) processor.
///
/// Pins: `clk`, `ma` (the 8-bit multiplexed address), `bus` (8 bits,
/// bidirectional), `mrd_n` and `mwr_n` (the memory strobes), `tpa` and
/// `tpb` (the timing pulses), `n` (3 bits, the I/O port), `sc` (2 bits,
/// the state code), `q` (the output flip-flop), `ef_n` (4 bits), `int_n`,
/// `dma_in_n`, `dma_out_n`, `clear_n` and `wait_n`. Every input but the
/// clock is active low, and unconnected means inactive.
///
/// A machine cycle is eight clock pulses.
/// The high half of the address goes out on `ma` during the first two
/// pulses, with `tpa` high for the first, so a latch clocked by `tpa`'s
/// fall captures it; the low half holds for the rest. `mrd_n` is low from
/// the third pulse of a read, `tpb` pulses in the seventh, and `mwr_n` is
/// low across the sixth and seventh of a write, rising while the byte is
/// still on the bus.
///
/// `clear_n` and `wait_n` set the mode, as on the real chip: both high is
/// Run, `clear_n` alone low is Reset, `wait_n` alone low is Pause, and
/// both low is Load, where DMA-in cycles still run so that a front panel
/// can put bytes into memory. Reset holds the registers cleared for as
/// long as it lasts, so going from Load back through Reset to Run starts
/// what was keyed in from address zero, as a front panel does.
#[derive(Clone)]
pub struct Cdp1802 {
    core: Core,
    /// The cycle now running, and the one access it makes.
    cycle: Cycle,
    current: Access,
    /// Which of the eight clock pulses of the cycle we are in.
    count: u8,
    prev_clk: Logic,
    in_reset: bool,
}

impl Default for Cdp1802 {
    fn default() -> Cdp1802 {
        Cdp1802::new()
    }
}

impl Cdp1802 {
    pub fn new() -> Cdp1802 {
        Cdp1802 {
            core: Core::new(),
            cycle: Cycle::Run,
            current: Access::Address(0),
            count: 0,
            prev_clk: Logic::X,
            in_reset: false,
        }
    }

    /// The processor's registers.
    pub fn core(&self) -> &Core {
        &self.core
    }

    /// Picks the next machine cycle and works out the access it will make.
    ///
    /// DMA comes before an interrupt, and an interrupt is only taken
    /// between instructions, as on the chip.
    fn begin_cycle(&mut self, i: &Inputs) {
        self.cycle = if i.clear {
            // Load mode: nothing runs but the DMA the front panel asks for.
            if i.dma_in && i.wait { Cycle::DmaIn } else { Cycle::Held }
        } else if i.dma_in {
            Cycle::DmaIn
        } else if i.dma_out {
            Cycle::DmaOut
        } else if i.int && self.core.ie && self.core.between_instructions() {
            Cycle::Interrupt
        } else {
            Cycle::Run
        };
        // Run the cycle on a copy, which gives the address to drive now;
        // the byte it reads cannot matter to that address, because a
        // machine cycle touches the bus only once.
        let mut core = self.core.clone();
        self.current = match self.cycle {
            Cycle::Held => Access::Address(core.r[0]),
            cycle => {
                let mut bus = OneAccess { byte: 0, taken: None };
                perform(&mut core, cycle, &mut bus);
                bus.taken.unwrap_or(Access::Address(core.r[0]))
            }
        };
    }

    /// Runs the cycle for real, with the byte the bus gave, and lines up
    /// the next one.
    fn finish_cycle(&mut self, i: &Inputs) {
        self.core.ef_lines = i.ef;
        let mut bus = OneAccess { byte: i.bus, taken: None };
        perform(&mut self.core, self.cycle, &mut bus);
        self.begin_cycle(i);
    }

    /// Moves on one clock pulse, which may end the machine cycle.
    fn advance(&mut self, i: &Inputs) {
        if self.count == 7 {
            self.count = 0;
            self.finish_cycle(i);
        } else {
            self.count += 1;
        }
    }

    /// One rising clock edge.
    fn tick(&mut self, i: &Inputs) {
        if i.clear {
            if !self.in_reset {
                self.in_reset = true;
                self.count = 0;
            } else if i.wait {
                // Load mode: the DMA cycles run, stepping R(0) along.
                self.advance(i);
                return;
            }
            // Reset holds the registers cleared the whole time it is held,
            // so coming out of Load mode through Reset puts R(0) back to
            // zero, which is how a front panel starts what it has keyed in.
            self.core.reset();
            self.begin_cycle(i);
            return;
        }
        if self.in_reset {
            // CLEAR released: the processor starts from its init cycle.
            self.in_reset = false;
            self.count = 0;
            self.begin_cycle(i);
            return;
        }
        // Pause stops the clock inside the chip, freezing the cycle.
        if !i.wait {
            self.advance(i);
        }
    }

    /// What the output pins show in the clock pulse the processor is in.
    fn levels(&self) -> Pins {
        let addr = self.current.addr();
        let count = self.count;
        let writing = self.current.writes_memory();
        Pins {
            // The high half goes out under TPA and holds one pulse past
            // its fall, so a latch clocked by that fall still sees it;
            // then the low half holds for the rest of the cycle.
            ma: if count <= 1 { (addr >> 8) as u8 } else { addr as u8 },
            mrd: !(self.current.reads_memory() && count >= 2),
            mwr: !(writing && (5..=6).contains(&count)),
            tpa: count == 0,
            tpb: count == 6,
            n: self.current.n_lines(),
            sc: match self.cycle {
                Cycle::DmaIn | Cycle::DmaOut => 2,
                Cycle::Interrupt => 3,
                Cycle::Held => 1,
                Cycle::Run => self.core.state() as u8,
            },
            q: self.core.q,
            // The processor drives the bus only for its own writes; on an
            // INP or a DMA-in the device drives it and memory takes it.
            bus: match self.current {
                Access::Write(_, b) if count >= 4 => Some(b),
                _ => None,
            },
        }
    }
}

/// Runs one machine cycle of `cycle` on `core`.
fn perform<B: Bus>(core: &mut Core, cycle: Cycle, bus: &mut B) {
    match cycle {
        Cycle::Run => core.step(bus),
        Cycle::DmaIn => {
            core.dma_in(bus);
        }
        Cycle::DmaOut => {
            core.dma_out(bus);
        }
        Cycle::Interrupt => core.interrupt(bus),
        Cycle::Held => {}
    }
}

impl Component for Cdp1802 {
    dls_core::snapshot_by_clone!();
    bit_code!("Cdp1802");

    fn is_timeless(&self) -> bool {
        true
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn type_name(&self) -> &'static str {
        "1802"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![
            PinSpec::input("clk", 1),
            PinSpec::output("ma", 8),
            // Read only at the end of a machine cycle, so bus traffic does
            // not wake the processor.
            PinSpec { sampled: true, ..PinSpec::inout("bus", 8) },
            PinSpec::output("mrd_n", 1),
            PinSpec::output("mwr_n", 1),
            PinSpec::output("tpa", 1),
            PinSpec::output("tpb", 1),
            PinSpec::output("n", 3),
            PinSpec::output("sc", 2),
            PinSpec::output("q", 1),
            PinSpec::sampled("ef_n", 4),
            PinSpec::sampled("int_n", 1),
            PinSpec::sampled("dma_in_n", 1),
            PinSpec::sampled("dma_out_n", 1),
            PinSpec::sampled("clear_n", 1),
            PinSpec::sampled("wait_n", 1),
        ]
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(30 * NS)
    }

    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        self.prev_clk = ctx.input(CLK).get(0);
        let inputs = read_inputs(ctx);
        self.begin_cycle(&inputs);
        let levels = self.levels();
        for (pin, value) in pin_values(&levels) {
            ctx.drive_after(pin, value, 0);
        }
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let clk = ctx.input(CLK).get(0);
        let prev = std::mem::replace(&mut self.prev_clk, clk);
        if !(prev == Logic::Zero && clk == Logic::One) {
            return;
        }
        let inputs = read_inputs(ctx);
        self.tick(&inputs);
        let levels = self.levels();
        for (pin, value) in pin_values(&levels) {
            ctx.drive(pin, value);
        }
    }
}

impl BitCode for Cdp1802 {
    #[inline]
    fn init_code(&mut self, io: &mut impl PinBits) {
        self.prev_clk = Logic::from(io.input(CLK) & 1 == 1);
        let inputs = read_inputs_bits(io);
        self.begin_cycle(&inputs);
        self.drive_bits(io);
    }

    /// As [`Component::evaluate`]; bits of `bus` that nothing drives read
    /// as 1.
    #[inline(always)]
    fn eval_code(&mut self, io: &mut impl PinBits) {
        let clk = Logic::from(io.input(CLK) & 1 == 1);
        let prev = std::mem::replace(&mut self.prev_clk, clk);
        if !(prev == Logic::Zero && clk == Logic::One) {
            return;
        }
        let inputs = read_inputs_bits(io);
        self.tick(&inputs);
        self.drive_bits(io);
    }
}

impl Cdp1802 {
    #[inline(always)]
    fn drive_bits(&self, io: &mut impl PinBits) {
        let p = self.levels();
        io.drive(MA, p.ma as u64);
        io.drive(MRD, p.mrd as u64);
        io.drive(MWR, p.mwr as u64);
        io.drive(TPA, p.tpa as u64);
        io.drive(TPB, p.tpb as u64);
        io.drive(NLINES, p.n as u64);
        io.drive(SC, p.sc as u64);
        io.drive(QOUT, p.q as u64);
        match p.bus {
            Some(b) => io.drive(BUS, b as u64),
            None => io.drive_enabled(BUS, 0, 0),
        }
    }
}

/// The pins and the values to put on them, for the four-state engine.
fn pin_values(p: &Pins) -> [(usize, Value); 9] {
    [
        (MA, Value::from_u64(8, p.ma as u64)),
        (MRD, Value::from_u64(1, p.mrd as u64)),
        (MWR, Value::from_u64(1, p.mwr as u64)),
        (TPA, Value::from_u64(1, p.tpa as u64)),
        (TPB, Value::from_u64(1, p.tpb as u64)),
        (NLINES, Value::from_u64(3, p.n as u64)),
        (SC, Value::from_u64(2, p.sc as u64)),
        (QOUT, Value::from_u64(1, p.q as u64)),
        (
            BUS,
            match p.bus {
                Some(b) => Value::from_u64(8, b as u64),
                None => Value::z(8),
            },
        ),
    ]
}

fn read_inputs(ctx: &mut EvalContext<'_>) -> Inputs {
    let d = ctx.input(BUS);
    // Unknown and floating bits read as 1.
    let known = d.val_words()[0] & !d.mask_words()[0];
    let ef = ctx.input(EF);
    Inputs {
        bus: (known | d.mask_words()[0]) as u8,
        ef: (0..4).fold(0, |a, b| a | ((ef.get(b) == Logic::Zero) as u8) << b),
        int: low(ctx.input(INT).get(0)),
        dma_in: low(ctx.input(DMA_IN).get(0)),
        dma_out: low(ctx.input(DMA_OUT).get(0)),
        clear: low(ctx.input(CLEAR).get(0)),
        wait: low(ctx.input(WAIT).get(0)),
    }
}

#[inline(always)]
fn read_inputs_bits(io: &impl PinBits) -> Inputs {
    Inputs {
        bus: (io.input(BUS) | io.floating(BUS)) as u8,
        ef: (!(io.input(EF) | io.floating(EF)) & 0xf) as u8,
        int: driven_low(io, INT),
        dma_in: driven_low(io, DMA_IN),
        dma_out: driven_low(io, DMA_OUT),
        clear: driven_low(io, CLEAR),
        wait: driven_low(io, WAIT),
    }
}

/// An active-low input is asserted only when something drives it low.
fn low(l: Logic) -> bool {
    l == Logic::Zero
}

/// True if 1-bit input `pin` is driven low: unconnected is high.
#[inline(always)]
fn driven_low(io: &impl PinBits, pin: usize) -> bool {
    (io.input(pin) | io.floating(pin)) & 1 == 0
}
