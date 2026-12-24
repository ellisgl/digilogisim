//! A behavioral NMOS 6502 or CMOS 65C02 processor.
//!
//! The instruction set lives in [`core`]: a plain Rust function that runs
//! a whole instruction against a [`Bus`]. To make one bus cycle per clock,
//! the part *replays* the current instruction from its start on every
//! cycle, feeding back the bytes already read; the first access past those
//! is this cycle's. Instructions are at most seven cycles, so the replays
//! are cheap, and the instruction code stays simple and testable on its
//! own.

pub mod core;

use dls_core::{BitCode, Component, Delay, EvalContext, Logic, NS, PinBits, PinSpec, Value};

pub use self::core::{Access, Bus, Core};

/// Feeds an instruction the bytes read so far, and notes the first access
/// past them.
struct Replay<'a> {
    log: &'a [u8],
    index: usize,
    next: Option<Access>,
}

impl Bus for Replay<'_> {
    fn access(&mut self, access: Access) -> u8 {
        let i = self.index;
        self.index += 1;
        match self.log.get(i) {
            Some(&v) => v,
            None => {
                self.next.get_or_insert(access);
                0
            }
        }
    }
}

const CLK: usize = 0;
const ADDR: usize = 1;
const DATA: usize = 2;
const RW: usize = 3;
const SYNC: usize = 4;
const RESET: usize = 5;
const IRQ: usize = 6;
const NMI: usize = 7;
const RDY: usize = 8;

/// An NMOS 6502 that makes one bus cycle per clock.
///
/// Pins: `clk` (the φ2 clock), `addr` (16 bits), `data` (8 bits,
/// bidirectional), `rw` (1 = read), `sync` (1 during opcode fetches),
/// `reset_n`, `irq_n`, `nmi_n` (active low; unconnected means inactive),
/// `rdy` (low stretches read cycles; unconnected means ready).
///
/// Each cycle starts when `clk` falls: the address, `rw` and `sync` change,
/// and the data bus is released. A write drives `data` while `clk` is high.
/// A read takes `data` as `clk` falls; unknown bits read as 1. `NMI` is
/// edge-triggered and `IRQ` level-triggered, both checked between
/// instructions. The processor runs its reset sequence at power-on and
/// after `reset_n` returns high.
#[derive(Clone)]
pub struct Mos6502 {
    /// The state at the start of the current instruction.
    core: Core,
    /// Bytes read (0 for writes) by the current instruction so far.
    log: Vec<u8>,
    /// This cycle's bus access.
    current: Access,
    prev_clk: Logic,
    prev_nmi: bool,
    /// An NMI edge waiting for the next instruction boundary.
    nmi_pending: bool,
    in_reset: bool,
}

impl Default for Mos6502 {
    fn default() -> Mos6502 {
        Mos6502::new()
    }
}

impl Mos6502 {
    pub fn new() -> Mos6502 {
        Mos6502 {
            core: Core::new(),
            log: Vec::with_capacity(8),
            current: Access::Read(0),
            prev_clk: Logic::X,
            prev_nmi: false,
            nmi_pending: false,
            in_reset: false,
        }
    }

    /// A 65C02 (see [`Core::cmos`]), with the same pins.
    pub fn cmos() -> Mos6502 {
        Mos6502 { core: Core::cmos(), ..Mos6502::new() }
    }

    /// The registers as of the start of the current instruction.
    pub fn core(&self) -> &Core {
        &self.core
    }

    /// Works out this cycle's access, finishing the instruction (and
    /// starting the next) if it made no more.
    fn next_access(&mut self, irq: bool) -> Access {
        loop {
            let mut core = self.core.clone();
            let mut replay = Replay { log: &self.log, index: 0, next: None };
            core.step(&mut replay);
            if let Some(access) = replay.next {
                return access;
            }
            // Instruction finished: commit it, and poll the interrupt
            // lines before the next.
            self.core = core;
            self.log.clear();
            self.core.irq = irq;
            self.core.nmi |= std::mem::take(&mut self.nmi_pending);
        }
    }

    fn drive_bus(&self, ctx: &mut EvalContext<'_>) {
        let (rw, sync) = match self.current {
            Access::Fetch(_) => (1, 1),
            Access::Read(_) => (1, 0),
            Access::Write(..) => (0, 0),
        };
        ctx.drive(ADDR, Value::from_u64(16, self.current.addr() as u64));
        ctx.drive(RW, Value::from_u64(1, rw));
        ctx.drive(SYNC, Value::from_u64(1, sync));
        ctx.drive(DATA, Value::z(8));
    }
}

/// Active-low input: true when asserted. Unconnected (`Z`) is inactive.
fn active_low(l: Logic) -> bool {
    l == Logic::Zero
}

impl Component for Mos6502 {
    dls_core::snapshot_by_clone!();
    bit_code!("Mos6502");

    fn is_timeless(&self) -> bool {
        true
    }

    fn type_name(&self) -> &'static str {
        if self.core.cmos { "65c02" } else { "6502" }
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![
            PinSpec::input("clk", 1),
            PinSpec::output("addr", 16),
            // Read only at clock edges, so bus traffic does not wake the CPU.
            PinSpec { sampled: true, ..PinSpec::inout("data", 8) },
            PinSpec::output("rw", 1),
            PinSpec::output("sync", 1),
            PinSpec::sampled("reset_n", 1),
            PinSpec::sampled("irq_n", 1),
            PinSpec::sampled("nmi_n", 1),
            PinSpec::sampled("rdy", 1),
        ]
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(30 * NS)
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        self.prev_clk = ctx.input(CLK).get(0);
        self.prev_nmi = active_low(ctx.input(NMI).get(0));
        self.current = self.next_access(false);
        let (rw, sync) = (1, matches!(self.current, Access::Fetch(_)) as u64);
        ctx.drive_after(ADDR, Value::from_u64(16, self.current.addr() as u64), 0);
        ctx.drive_after(RW, Value::from_u64(1, rw), 0);
        ctx.drive_after(SYNC, Value::from_u64(1, sync), 0);
        ctx.drive_after(DATA, Value::z(8), 0);
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let clk = ctx.input(CLK).get(0);
        let prev = std::mem::replace(&mut self.prev_clk, clk);
        if prev == Logic::Zero && clk == Logic::One {
            // φ2 high: a write puts its data on the bus.
            if let Access::Write(_, v) = self.current {
                ctx.drive(DATA, Value::from_u64(8, v as u64));
            }
            return;
        }
        if !(prev == Logic::One && clk == Logic::Zero) {
            return;
        }
        // φ2 falls: the cycle ends.
        let nmi = active_low(ctx.input(NMI).get(0));
        if nmi && !self.prev_nmi {
            self.nmi_pending = true;
        }
        self.prev_nmi = nmi;
        let irq = active_low(ctx.input(IRQ).get(0));
        if active_low(ctx.input(RESET).get(0)) {
            // Held in reset: restart the reset sequence when released.
            self.in_reset = true;
            self.log.clear();
            self.core.reset = true;
            self.nmi_pending = false;
            ctx.drive(RW, Value::from_u64(1, 1));
            ctx.drive(SYNC, Value::from_u64(1, 0));
            ctx.drive(DATA, Value::z(8));
            return;
        }
        let reading = !matches!(self.current, Access::Write(..));
        if std::mem::take(&mut self.in_reset) {
            // Released: start the reset sequence from this cycle.
        } else if reading && ctx.input(RDY).get(0) == Logic::Zero {
            return; // not ready: the read repeats
        } else {
            let byte = if reading {
                let d = ctx.input(DATA);
                // Unknown and floating bits read as 1.
                let known = d.val_words()[0] & !d.mask_words()[0];
                (known | d.mask_words()[0]) as u8
            } else {
                0
            };
            self.log.push(byte);
        }
        self.current = self.next_access(irq);
        self.drive_bus(ctx);
    }
}

impl BitCode for Mos6502 {
    #[inline]
    fn init_code(&mut self, io: &mut impl PinBits) {
        self.prev_clk = Logic::from(io.input(CLK) & 1 == 1);
        self.prev_nmi = driven_low(io, NMI);
        self.current = self.next_access(false);
        self.drive_bus_bits(io);
        io.drive(RW, 1);
    }

    /// As [`Component::evaluate`]; bits of `data` that nothing drives
    /// read as 1.
    #[inline(always)]
    fn eval_code(&mut self, io: &mut impl PinBits) {
        let clk = Logic::from(io.input(CLK) & 1 == 1);
        let prev = std::mem::replace(&mut self.prev_clk, clk);
        if prev == Logic::Zero && clk == Logic::One {
            if let Access::Write(_, v) = self.current {
                io.drive(DATA, v as u64);
            }
            return;
        }
        if !(prev == Logic::One && clk == Logic::Zero) {
            return;
        }
        let nmi = driven_low(io, NMI);
        if nmi && !self.prev_nmi {
            self.nmi_pending = true;
        }
        self.prev_nmi = nmi;
        let irq = driven_low(io, IRQ);
        if driven_low(io, RESET) {
            self.in_reset = true;
            self.log.clear();
            self.core.reset = true;
            self.nmi_pending = false;
            io.drive(RW, 1);
            io.drive(SYNC, 0);
            io.drive_enabled(DATA, 0, 0);
            return;
        }
        let reading = !matches!(self.current, Access::Write(..));
        if std::mem::take(&mut self.in_reset) {
            // Released: start the reset sequence from this cycle.
        } else if reading && driven_low(io, RDY) {
            return; // not ready: the read repeats
        } else {
            let byte = if reading { (io.input(DATA) | io.floating(DATA)) as u8 } else { 0 };
            self.log.push(byte);
        }
        self.current = self.next_access(irq);
        self.drive_bus_bits(io);
    }
}

/// True if 1-bit input `pin` is driven low: unconnected is high.
#[inline(always)]
fn driven_low(io: &impl PinBits, pin: usize) -> bool {
    (io.input(pin) | io.floating(pin)) & 1 == 0
}

impl Mos6502 {
    #[inline(always)]
    fn drive_bus_bits(&self, io: &mut impl PinBits) {
        let (rw, sync) = match self.current {
            Access::Fetch(_) => (1, 1),
            Access::Read(_) => (1, 0),
            Access::Write(..) => (0, 0),
        };
        io.drive(ADDR, self.current.addr() as u64);
        io.drive(RW, rw);
        io.drive(SYNC, sync);
        io.drive_enabled(DATA, 0, 0);
    }
}

#[cfg(test)]
mod tests;
