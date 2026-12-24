//! The Intel 8008, the first 8-bit single-chip processor.
//!
//! Address, data and I/O share its 8-bit bus, in machine cycles of up to
//! five states: T1 sends the address's low byte, T2 its high six bits
//! with the cycle's kind in D7 and D6, T3 carries the instruction or data,
//! and T4 and T5, when the instruction needs them, carry it out. The
//! state lines S0, S1 and S2 say which state it is, so the circuit can
//! latch the address and time its memories. The kinds of cycle, in D7 D6:
//!
//! - 00, PCI: an instruction's first byte is read.
//! - 10, PCR: its other bytes, or data, are read.
//! - 01, PCC: an I/O instruction. T1 sends the accumulator and T2 the
//!   instruction, whose bits 1 to 5 are the port; an INP reads at T3.
//! - 11, PCW: data is written, put out at T3.
//!
//! Each state lasts two clock periods: φ1 then φ2, twice. SYNC rises with
//! the first φ2 and falls with the second. A state begins as the first φ1
//! falls, when the state lines change and the processor starts to drive
//! the bus, and ends as the second φ2 falls, when it reads the bus and
//! lets go of it.

mod core;
#[cfg(test)]
mod tests;

pub use self::core::Core;

use crate::io::bus::{Bits, Pins, drive_changed, high};
use dls_core::{BitCode, Component, Delay, EvalContext, IdleEdges, Logic, NS, PinBits, PinSpec};

const D: usize = 0;
const PHI1: usize = 1;
const PHI2: usize = 2;
const SYNC: usize = 3;
const S: usize = 4;
const READY: usize = 5;
const INTERRUPT: usize = 6;

/// The processor's states, by their code on S0 (bit 0), S1 and S2.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    T1 = 0b010,
    /// T1 of an instruction fetch that answers an interrupt: the program
    /// counter is not stepped.
    T1I = 0b110,
    T2 = 0b100,
    Wait = 0b000,
    T3 = 0b001,
    Stopped = 0b011,
    T4 = 0b111,
    T5 = 0b101,
}

/// The kinds of machine cycle, by their code in D7 D6 at T2.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cycle {
    Pci = 0b00,
    Pcr = 0b10,
    Pcc = 0b01,
    Pcw = 0b11,
}

/// What an instruction is, for the cycles and states it takes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// Lr1r2, and the codes that do nothing in five states.
    Move,
    /// LrM: a PCR from HL.
    LoadM,
    /// LMr: a PCW to HL.
    StoreM,
    /// LrI, and the ALU's immediate forms: a PCR of the next byte.
    Immediate,
    /// LMI: a PCR of the next byte, then a PCW to HL.
    StoreImmediate,
    /// INr, DCr, the rotates, and the ALU on a register: T4 and T5.
    Register,
    /// The ALU on memory: a PCR from HL.
    AluM,
    /// JMP, CAL and their conditional forms: two PCRs of the address.
    Jump,
    /// RET and RST, and the conditional returns.
    Return,
    Restart,
    Inp,
    Out,
    Halt,
}

fn kind(ir: u8) -> Kind {
    let (top, mid, low) = (ir >> 6, (ir >> 3) & 7, ir & 7);
    match top {
        0b11 => match (mid, low) {
            (7, 7) => Kind::Halt,
            (_, 7) => Kind::LoadM,
            (7, _) => Kind::StoreM,
            _ => Kind::Move,
        },
        0b10 if low == 7 => Kind::AluM,
        0b10 => Kind::Register,
        0b01 => match low {
            l if l & 1 == 1 && mid >> 1 == 0 => Kind::Inp,
            l if l & 1 == 1 => Kind::Out,
            0 | 2 | 4 | 6 => Kind::Jump,
            _ => unreachable!(),
        },
        _ => match low {
            0 | 1 if mid == 0 => Kind::Halt,
            0 | 1 if mid == 7 => Kind::Move,
            0..=2 => Kind::Register,
            3 | 7 => Kind::Return,
            4 => Kind::Immediate,
            5 => Kind::Restart,
            _ if mid == 7 => Kind::StoreImmediate,
            _ => Kind::Immediate,
        },
    }
}

/// Where a cycle's address comes from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum From {
    /// The program counter, stepped after it is sent.
    Counter,
    /// H and L.
    Hl,
    /// A PCC: the accumulator and the instruction.
    Io,
}

/// The Intel 8008 processor.
///
/// Pins: `d` (the 8-bit bus), `phi1` and `phi2` (the two clock phases),
/// `sync` (out), `s` (out, 3 bits: S0 in bit 0, S1, S2), `ready` (0 at the
/// end of T2 holds the processor in WAIT states until it is 1;
/// unconnected is 1) and `interrupt` (1 at the end of an instruction, or
/// while stopped, makes the next fetch a T1I cycle; unconnected is 0).
///
/// It starts as the real chip does when power comes on: stopped, its
/// registers cleared, until an interrupt starts it. A T1I cycle fetches
/// an instruction without stepping the program counter, so the circuit
/// can put one of its own on the bus (an RST, say) or let the memory give
/// the one at the program counter, which then runs twice.
///
/// At T4 and T5 the processor puts what moves inside it on the bus, as
/// the real chip does for testing, and during an INP's T4 its flags:
/// S in D0, Z in D1, P in D2, C in D3 and 1s above. So the bus is the
/// processor's alone in T1, T2, T4 and T5, and the circuit's only in T3.
#[derive(Clone)]
pub struct I8008 {
    core: Core,
    phi1: Logic,
    phi2: Logic,
    sync: bool,
    state: State,
    /// The kind of the current cycle and its number in the instruction.
    cycle: Cycle,
    number: u8,
    from: From,
    /// The address the cycle sends.
    addr: u16,
    /// The instruction register, and the two temporary registers.
    ir: u8,
    a: u8,
    b: u8,
    /// The instruction's condition held, for conditional jumps and
    /// returns.
    taken: bool,
    shown_d: Option<(u64, u64)>,
    shown_sync: Option<(u64, u64)>,
    shown_s: Option<(u64, u64)>,
}

impl Default for I8008 {
    fn default() -> I8008 {
        I8008::new()
    }
}

impl I8008 {
    pub fn new() -> I8008 {
        I8008 {
            core: Core::new(),
            phi1: Logic::X,
            phi2: Logic::X,
            sync: false,
            state: State::Stopped,
            cycle: Cycle::Pci,
            number: 1,
            from: From::Counter,
            addr: 0,
            ir: 0,
            a: 0,
            b: 0,
            taken: true,
            shown_d: None,
            shown_sync: None,
            shown_s: None,
        }
    }

    /// The processor's registers.
    pub fn core(&self) -> &Core {
        &self.core
    }

    /// The state now.
    pub fn state(&self) -> State {
        self.state
    }

    /// Begins cycle `number` of the instruction, of kind `cycle`, its
    /// address from `from`: `interrupt` makes a fetch a T1I cycle.
    fn begin(&mut self, number: u8, cycle: Cycle, from: From, interrupt: bool) {
        self.number = number;
        self.cycle = cycle;
        self.from = from;
        self.state = if interrupt { State::T1I } else { State::T1 };
        self.addr = match from {
            From::Counter => {
                let pc = self.core.pc();
                if !interrupt {
                    self.core.set_pc(pc + 1);
                }
                pc
            }
            From::Hl => self.core.hl(),
            From::Io => 0,
        };
    }

    /// The next instruction's fetch.
    fn fetch(&mut self, interrupt: bool) {
        self.begin(1, Cycle::Pci, From::Counter, interrupt);
    }

    /// The cycle after the current one, or the next fetch.
    fn next_cycle(&mut self, interrupt: bool) {
        let k = kind(self.ir);
        match (k, self.number) {
            (Kind::Halt, 1) => self.state = State::Stopped,
            (Kind::LoadM | Kind::AluM, 1) => self.begin(2, Cycle::Pcr, From::Hl, false),
            (Kind::StoreM, 1) | (Kind::StoreImmediate, 2) => {
                self.begin(self.number + 1, Cycle::Pcw, From::Hl, false)
            }
            (Kind::Immediate | Kind::StoreImmediate | Kind::Jump, 1) | (Kind::Jump, 2) => {
                self.begin(self.number + 1, Cycle::Pcr, From::Counter, false)
            }
            (Kind::Inp | Kind::Out, 1) => self.begin(2, Cycle::Pcc, From::Io, false),
            _ => self.fetch(interrupt),
        }
    }

    /// The states the current cycle has after T3: 0, 1 (T4) or 2.
    fn after_t3(&self) -> u8 {
        let k = kind(self.ir);
        match (k, self.number) {
            (Kind::Move | Kind::Register, 1) => 2,
            (Kind::StoreM, 1) => 1,
            (Kind::Return, 1) => {
                if self.taken {
                    2
                } else {
                    0
                }
            }
            (Kind::Restart, 1) => 2,
            (Kind::LoadM | Kind::AluM | Kind::Immediate | Kind::Inp, 2) => 2,
            (Kind::Jump, 3) if self.taken => 2,
            _ => 0,
        }
    }

    /// T3 is over: the bus brought `bus`.
    fn t3(&mut self, bus: u8) {
        match (self.cycle, self.number) {
            (Cycle::Pci, _) => {
                self.ir = bus;
                self.b = bus;
                self.taken = match kind(bus) {
                    Kind::Return if bus & 4 == 0 => self.core.condition(bus),
                    _ => true,
                };
            }
            (Cycle::Pcr, 3) => {
                self.a = bus;
                // JFc, JTc, CFc and CTc have a condition; JMP and CAL none.
                self.taken = self.ir & 4 != 0 || self.core.condition(self.ir);
            }
            (Cycle::Pcr | Cycle::Pcc, _) => self.b = bus,
            _ => {}
        }
    }

    /// T4 is over.
    fn t4(&mut self) {
        let ir = self.ir;
        match (kind(ir), self.number) {
            (Kind::Move | Kind::StoreM, 1) => self.b = self.core.reg(ir & 7),
            (Kind::Register, 1) if ir >> 6 == 0b10 => self.b = self.core.reg(ir & 7),
            (Kind::Return, 1) => self.core.pop(),
            (Kind::Restart, 1) => self.core.push(ir as u16 & 0x38),
            (Kind::Jump, 3) if ir & 2 != 0 => self.core.push(self.core.pc()),
            _ => {}
        }
    }

    /// T5 is over.
    fn t5(&mut self) {
        let ir = self.ir;
        let (mid, low) = ((ir >> 3) & 7, ir & 7);
        match (kind(ir), self.number) {
            (Kind::Move, 1) if ir >> 6 == 0b11 => self.core.set_reg(mid, self.b),
            (Kind::Register, 1) => match (ir >> 6, low) {
                (0b10, _) => self.core.alu(mid, self.b),
                (_, 0) => self.core.inc(mid),
                (_, 1) => self.core.dec(mid),
                _ => self.core.rotate(mid),
            },
            (Kind::LoadM, 2) => self.core.set_reg(mid, self.b),
            (Kind::Immediate, 2) if low == 6 => self.core.set_reg(mid, self.b),
            (Kind::Immediate | Kind::AluM, 2) => self.core.alu(mid, self.b),
            (Kind::Inp, 2) => self.core.set_reg(0, self.b),
            (Kind::Jump, 3) => self.core.set_pc(((self.a as u16) << 8 | self.b as u16) & 0x3fff),
            _ => {}
        }
    }

    /// The state is over: what the processor read, and where it goes.
    #[inline(always)]
    fn end_state(&mut self, pins: &impl Pins) {
        let ready = high(pins, READY, true);
        let interrupt = high(pins, INTERRUPT, false);
        match self.state {
            State::T1 | State::T1I => self.state = State::T2,
            State::T2 | State::Wait => self.state = if ready { State::T3 } else { State::Wait },
            State::T3 => {
                self.t3(pins.pulled_up(D) as u8);
                match self.after_t3() {
                    0 => self.next_cycle(interrupt),
                    _ => self.state = State::T4,
                }
            }
            State::T4 => {
                self.t4();
                match self.after_t3() {
                    1 => self.next_cycle(interrupt),
                    _ => self.state = State::T5,
                }
            }
            State::T5 => {
                self.t5();
                self.next_cycle(interrupt);
            }
            State::Stopped => {
                if interrupt {
                    self.fetch(true);
                }
            }
        }
    }

    /// What the processor drives on the bus in the state now.
    fn bus(&self) -> Option<u8> {
        match (self.state, self.from) {
            (State::T1 | State::T1I, From::Io) => Some(self.core.reg(0)),
            (State::T1 | State::T1I, _) => Some(self.addr as u8),
            (State::T2, From::Io) => Some(self.ir),
            (State::T2, _) => Some((self.addr >> 8) as u8 & 0x3f | (self.cycle as u8) << 6),
            (State::T3, _) if self.cycle == Cycle::Pcw => Some(self.b),
            (State::T4, From::Io) if kind(self.ir) == Kind::Inp => Some(0xf0 | self.core.flag_bits()),
            (State::T4 | State::T5, _) => Some(self.b),
            _ => None,
        }
    }

    #[inline(always)]
    fn drive(&mut self, pins: &mut impl Pins) {
        match self.bus() {
            Some(v) => drive_changed(pins, D, 8, &mut self.shown_d, v as u64, 0xff),
            None => drive_changed(pins, D, 8, &mut self.shown_d, 0, 0),
        }
        drive_changed(pins, S, 3, &mut self.shown_s, self.state as u64, 7);
    }

    fn start(&mut self, pins: &mut impl Pins) {
        self.phi1 = pins.level(PHI1);
        self.phi2 = pins.level(PHI2);
        self.drive(pins);
        drive_changed(pins, SYNC, 1, &mut self.shown_sync, self.sync as u64, 1);
    }

    #[inline(always)]
    fn run(&mut self, pins: &mut impl Pins) {
        let (one, two) = (pins.level(PHI1), pins.level(PHI2));
        let fell1 = self.phi1 == Logic::One && one == Logic::Zero;
        let rose2 = self.phi2 == Logic::Zero && two == Logic::One;
        let fell2 = self.phi2 == Logic::One && two == Logic::Zero;
        (self.phi1, self.phi2) = (one, two);
        if rose2 {
            self.sync = !self.sync;
            drive_changed(pins, SYNC, 1, &mut self.shown_sync, self.sync as u64, 1);
        }
        // The second φ2 of a state, SYNC low again, ends it; the first φ1
        // after that begins the next.
        if fell2 && !self.sync {
            self.end_state(pins);
            drive_changed(pins, D, 8, &mut self.shown_d, 0, 0);
        }
        if fell1 && !self.sync {
            self.drive(pins);
        }
    }
}

impl Component for I8008 {
    dls_core::snapshot_by_clone!();
    bit_code!("I8008");

    fn is_timeless(&self) -> bool {
        true
    }

    fn is_sequential(&self) -> bool {
        true
    }

    /// Nothing happens as φ1 rises.
    fn idle_edges(&self) -> IdleEdges {
        IdleEdges { falls: 0, rises: 1 << PHI1 }
    }

    fn clocks_moved(&mut self, _fell: u64, _rose: u64) {
        self.phi1 = Logic::One;
    }

    fn type_name(&self) -> &'static str {
        "i8008"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![
            PinSpec { sampled: true, ..PinSpec::inout("d", 8) },
            PinSpec::input("phi1", 1),
            PinSpec::input("phi2", 1),
            PinSpec::output("sync", 1),
            PinSpec::output("s", 3),
            PinSpec::sampled("ready", 1),
            PinSpec::sampled("interrupt", 1),
        ]
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(200 * NS)
    }

    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        self.start(ctx);
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        self.run(ctx);
    }
}

impl BitCode for I8008 {
    #[inline]
    fn init_code(&mut self, io: &mut impl PinBits) {
        self.start(&mut Bits(io));
    }

    #[inline(always)]
    fn eval_code(&mut self, io: &mut impl PinBits) {
        self.run(&mut Bits(io));
    }
}
