//! The Intel 8080, an 8-bit processor with a 16-bit address bus.
//!
//! An instruction takes one to five machine cycles, each of three to five
//! states, and a state is one clock period: φ1, then φ2.
//!
//! - T1: as φ2 rises the address goes out, and the cycle's status word on
//!   the data bus with SYNC, for the circuit to latch.
//! - T2: as φ2 rises SYNC falls, and DBIN rises if the cycle reads, or
//!   the byte goes out if it writes. As φ2 falls READY and HOLD are read.
//! - TW: more of the same, for as long as READY is 0, with WAIT high.
//! - T3: WR is low from φ1's rise (of the first TW, if there were any)
//!   to φ1's rise after it. The bus is read as φ2 rises, and DBIN falls.
//! - T4 and T5: the processor is busy with itself.
//!
//! This follows chapter 2 of Intel's 8080 Microcomputer Systems User's
//! Manual.

mod core;
#[cfg(test)]
mod tests;

pub use self::core::Core;

use crate::io::bus::{Bits, Pins, drive_bit, drive_changed, high};
use dls_core::{BitCode, Component, Delay, EvalContext, IdleEdges, Logic, NS, PinBits, PinSpec};

const D: usize = 0;
const PHI1: usize = 1;
const PHI2: usize = 2;
const READY: usize = 3;
const HOLD: usize = 4;
const INT: usize = 5;
const RESET: usize = 6;
const A: usize = 7;
const SYNC: usize = 8;
const DBIN: usize = 9;
const WR: usize = 10;
const WAIT: usize = 11;
const HLDA: usize = 12;
const INTE: usize = 13;

/// The processor's states.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    T1,
    T2,
    Tw,
    T3,
    T4,
    T5,
    /// Stopped by a HLT.
    Halted,
    /// The buses given to someone else, between machine cycles or in a
    /// halt.
    Hold,
    Reset,
}

/// The kinds of machine cycle.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cycle {
    Fetch,
    Read,
    Write,
    StackRead,
    StackWrite,
    Input,
    Output,
    Halt,
    /// DAD's second and third: the bus is not used.
    Internal,
}

impl Cycle {
    /// The status word: MEMR, INP, M1, OUT, HLTA, STACK, WO (low for a
    /// write or an output) and INTA, from bit 7 to bit 0.
    fn status(self) -> u8 {
        match self {
            Cycle::Fetch => 0xa2,
            Cycle::Read => 0x82,
            Cycle::Write => 0x00,
            Cycle::StackRead => 0x86,
            Cycle::StackWrite => 0x04,
            Cycle::Input => 0x42,
            Cycle::Output => 0x10,
            Cycle::Halt => 0x8a,
            Cycle::Internal => 0x00,
        }
    }

    fn writes(self) -> bool {
        matches!(self, Cycle::Write | Cycle::StackWrite | Cycle::Output)
    }

    fn reads(self) -> bool {
        matches!(self, Cycle::Fetch | Cycle::Read | Cycle::StackRead | Cycle::Input)
    }
}

/// The Intel 8080 processor.
///
/// Pins: `d` (the data bus), `phi1` and `phi2` (the two clock phases),
/// `ready` (unconnected is 1), `hold`, `int` and `reset` (unconnected is
/// 0), and out, `a` (the address bus), `sync`, `dbin`, `wr_n`, `wait`,
/// `hlda` and `inte`.
///
/// RESET clears the program counter and the interrupt enable, and leaves
/// the registers. It is read as φ2 falls, and the buses float while it
/// lasts. The part starts as after a reset, its registers cleared.
///
/// INT, if interrupts are enabled, makes the next fetch an interrupt
/// cycle: INTA is up in its status word, MEMR is not, and the program
/// counter does not step, for the instruction's other bytes either, so
/// the circuit can put a RST, or a whole CALL, on the bus. INT is not
/// taken straight after an EI or a DI.
///
/// The codes Intel leaves out do what the chip does with them: NOP, JMP,
/// RET and CALL again.
#[derive(Clone)]
pub struct I8080 {
    core: Core,
    phi1: Logic,
    phi2: Logic,
    state: State,
    cycle: Cycle,
    /// The machine cycle's number in the instruction, from 1.
    number: u8,
    /// The address the cycle sends, and the byte it writes or has read.
    addr: u16,
    data: u8,
    ir: u8,
    /// The temporary registers.
    w: u8,
    z: u8,
    /// The instruction answers an interrupt.
    jammed: bool,
    /// INTA, up from an interrupt's acceptance until INT is let go.
    inta: bool,
    /// The interrupt ended a halt.
    woke: bool,
    /// A HOLD has been accepted.
    held: bool,
    /// HLDA, as it is on its pin.
    hlda: bool,
    shown_d: Option<(u64, u64)>,
    shown_a: Option<(u64, u64)>,
    shown_sync: Option<bool>,
    shown_dbin: Option<bool>,
    shown_wr: Option<bool>,
    shown_wait: Option<bool>,
    shown_hlda: Option<bool>,
    shown_inte: Option<bool>,
}

impl Default for I8080 {
    fn default() -> I8080 {
        I8080::new()
    }
}

impl I8080 {
    pub fn new() -> I8080 {
        let mut cpu = I8080 {
            core: Core::new(),
            phi1: Logic::X,
            phi2: Logic::X,
            state: State::T1,
            cycle: Cycle::Fetch,
            number: 1,
            addr: 0,
            data: 0,
            ir: 0,
            w: 0,
            z: 0,
            jammed: false,
            inta: false,
            woke: false,
            held: false,
            hlda: false,
            shown_d: None,
            shown_a: None,
            shown_sync: None,
            shown_dbin: None,
            shown_wr: None,
            shown_wait: None,
            shown_hlda: None,
            shown_inte: None,
        };
        cpu.fetch(false);
        cpu
    }

    /// The processor's registers.
    pub fn core(&self) -> &Core {
        &self.core
    }

    /// The state now.
    pub fn state(&self) -> State {
        self.state
    }

    /// The next instruction's fetch, or an interrupt's.
    fn fetch(&mut self, interrupt: bool) {
        self.woke = interrupt && self.cycle == Cycle::Halt;
        self.jammed = interrupt;
        self.inta = interrupt;
        self.number = 1;
        self.next_byte(Cycle::Fetch);
    }

    /// A cycle that reads at the program counter and steps it.
    fn next_byte(&mut self, cycle: Cycle) {
        self.cycle = cycle;
        self.addr = self.core.pc;
        if !self.jammed {
            self.core.pc = self.core.pc.wrapping_add(1);
        }
    }

    fn read(&mut self, addr: u16) {
        (self.cycle, self.addr) = (Cycle::Read, addr);
    }

    fn write(&mut self, addr: u16, v: u8) {
        (self.cycle, self.addr, self.data) = (Cycle::Write, addr, v);
    }

    fn push(&mut self, v: u8) {
        self.core.sp = self.core.sp.wrapping_sub(1);
        (self.cycle, self.addr, self.data) = (Cycle::StackWrite, self.core.sp, v);
    }

    fn pop(&mut self) {
        (self.cycle, self.addr) = (Cycle::StackRead, self.core.sp);
        self.core.sp = self.core.sp.wrapping_add(1);
    }

    fn wz(&self) -> u16 {
        u16::from_be_bytes([self.w, self.z])
    }

    /// The states of the current machine cycle, waits apart.
    fn states(&self) -> u8 {
        let ir = self.ir;
        match self.number {
            1 => match ir {
                0x76 => 4,
                // MOV between registers, INR and DCR of one, INX and DCX.
                0x40..=0x7f if ir & 7 != 6 && ir & 0x38 != 0x30 => 5,
                0x00..=0x3f if matches!(ir & 7, 4 | 5) && ir & 0x38 != 0x30 => 5,
                0x00..=0x3f if ir & 7 == 3 => 5,
                // Rcc, Ccc, PUSH and CALL, RST, PCHL, SPHL.
                0xc0..=0xff if matches!(ir & 7, 0 | 4 | 5 | 7) => 5,
                0xe9 | 0xf9 => 5,
                _ => 4,
            },
            5 if ir == 0xe3 => 5,
            _ => 3,
        }
    }

    /// The machine cycle is over: does what the instruction does then,
    /// and sets up its next cycle. False if it has no more.
    fn next_cycle(&mut self) -> bool {
        let ir = self.ir;
        let (y, z) = ((ir >> 3) & 7, ir & 7);
        let n = self.number;
        self.number += 1;
        match ir >> 6 {
            0 => match (z, y, n) {
                // LXI
                (1, 0 | 2 | 4 | 6, 1) => self.next_byte(Cycle::Read),
                (1, 0 | 2 | 4 | 6, 2) => {
                    self.z = self.data;
                    self.next_byte(Cycle::Read);
                }
                (1, 0 | 2 | 4 | 6, _) => {
                    self.core.set_pair(y >> 1, u16::from_be_bytes([self.data, self.z]));
                    return false;
                }
                // DAD
                (1, _, 1 | 2) => self.cycle = Cycle::Internal,
                (1, _, _) => {
                    self.core.dad(self.core.pair(y >> 1));
                    return false;
                }
                // STAX and LDAX
                (2, 0 | 2, 1) => self.write(self.core.pair(y >> 1), self.core.a()),
                (2, 1 | 3, 1) => self.read(self.core.pair(y >> 1)),
                (2, 1 | 3, 2) => {
                    self.core.set_a(self.data);
                    return false;
                }
                // SHLD, LHLD, STA and LDA
                (2, 4.., 1) => self.next_byte(Cycle::Read),
                (2, 4.., 2) => {
                    self.z = self.data;
                    self.next_byte(Cycle::Read);
                }
                (2, 4.., 3) => {
                    self.w = self.data;
                    match y {
                        4 => self.write(self.wz(), self.core.regs[5]),
                        6 => self.write(self.wz(), self.core.a()),
                        _ => self.read(self.wz()),
                    }
                }
                (2, 4, 4) => self.write(self.wz().wrapping_add(1), self.core.regs[4]),
                (2, 5, 4) => {
                    self.core.regs[5] = self.data;
                    self.read(self.wz().wrapping_add(1));
                }
                (2, 5, 5) => {
                    self.core.regs[4] = self.data;
                    return false;
                }
                (2, 7, 4) => {
                    self.core.set_a(self.data);
                    return false;
                }
                // INX and DCX
                (3, _, _) => {
                    let by = if y & 1 == 0 { 1 } else { 0xffff };
                    self.core.set_pair(y >> 1, self.core.pair(y >> 1).wrapping_add(by));
                    return false;
                }
                // INR and DCR
                (4 | 5, 6, 1) => self.read(self.core.hl()),
                (4 | 5, 6, 2) => {
                    let v = self.step(z, self.data);
                    self.write(self.core.hl(), v);
                }
                (4 | 5, 0..=5 | 7, _) => {
                    self.core.regs[y as usize] = self.step(z, self.core.regs[y as usize]);
                    return false;
                }
                // MVI
                (6, _, 1) => self.next_byte(Cycle::Read),
                (6, 6, 2) => self.write(self.core.hl(), self.data),
                (6, 0..=5 | 7, _) => {
                    self.core.regs[y as usize] = self.data;
                    return false;
                }
                (7, _, _) => {
                    self.core.accumulator(y);
                    return false;
                }
                _ => return false,
            },
            1 => match (y, z, n) {
                (6, 6, _) => (self.cycle, self.addr) = (Cycle::Halt, self.core.pc),
                (_, 6, 1) => self.read(self.core.hl()),
                (_, 6, _) => {
                    self.core.regs[y as usize] = self.data;
                    return false;
                }
                (6, _, 1) => self.write(self.core.hl(), self.core.regs[z as usize]),
                (6, _, _) => return false,
                _ => {
                    self.core.regs[y as usize] = self.core.regs[z as usize];
                    return false;
                }
            },
            2 => match (z, n) {
                (6, 1) => self.read(self.core.hl()),
                (6, _) => {
                    self.core.alu(y, self.data);
                    return false;
                }
                _ => {
                    self.core.alu(y, self.core.regs[z as usize]);
                    return false;
                }
            },
            _ => match (z, y, n) {
                // Rcc and RET
                (0, _, 1) if !self.core.condition(y) => return false,
                (0, _, 1) | (1, 0 | 1 | 2 | 3 | 4 | 6, 1) => self.pop(),
                (0, _, 2) | (1, _, 2) => {
                    self.z = self.data;
                    self.pop();
                }
                (0, _, _) | (1, 1 | 3, _) => {
                    self.core.pc = u16::from_be_bytes([self.data, self.z]);
                    return false;
                }
                // PCHL and SPHL
                (1, 5, _) => {
                    self.core.pc = self.core.hl();
                    return false;
                }
                (1, 7, _) => {
                    self.core.sp = self.core.hl();
                    return false;
                }
                // POP
                (1, 6, _) => {
                    self.core.set_a(self.data);
                    self.core.set_flags(self.z);
                    return false;
                }
                (1, _, _) => {
                    self.core.set_pair(y >> 1, u16::from_be_bytes([self.data, self.z]));
                    return false;
                }
                // Jcc and JMP, Ccc and CALL
                (2 | 4, _, 1) | (3, 0 | 1, 1) | (5, 1 | 3 | 5 | 7, 1) => self.next_byte(Cycle::Read),
                (2 | 4, _, 2) | (3, 0 | 1, 2) | (5, 1 | 3 | 5 | 7, 2) => {
                    self.z = self.data;
                    self.next_byte(Cycle::Read);
                }
                (2, _, _) | (3, 0 | 1, _) => {
                    self.w = self.data;
                    if z == 3 || self.core.condition(y) {
                        self.core.pc = self.wz();
                    }
                    return false;
                }
                (4 | 5, _, 3) if z == 4 || y & 1 == 1 => {
                    self.w = self.data;
                    if z == 4 && !self.core.condition(y) {
                        return false;
                    }
                    self.push((self.core.pc >> 8) as u8);
                }
                (4, _, 4) | (5, 1 | 3 | 5 | 7, 4) => self.push(self.core.pc as u8),
                (4, _, _) | (5, 1 | 3 | 5 | 7, _) => {
                    self.core.pc = self.wz();
                    return false;
                }
                // OUT and IN: the port's number is on both halves of the
                // address bus.
                (3, 2 | 3, 1) => self.next_byte(Cycle::Read),
                (3, 2, 2) => {
                    self.addr = self.data as u16 * 0x101;
                    (self.cycle, self.data) = (Cycle::Output, self.core.a());
                }
                (3, 3, 2) => (self.cycle, self.addr) = (Cycle::Input, self.data as u16 * 0x101),
                (3, 3, _) => {
                    self.core.set_a(self.data);
                    return false;
                }
                // XTHL
                (3, 4, 1) => self.pop(),
                (3, 4, 2) => {
                    self.z = self.data;
                    (self.cycle, self.addr) = (Cycle::StackRead, self.core.sp);
                }
                (3, 4, 3) => {
                    self.w = self.data;
                    self.core.sp = self.core.sp.wrapping_add(1);
                    self.push(self.core.regs[4]);
                }
                (3, 4, 4) => self.push(self.core.regs[5]),
                (3, 4, _) => {
                    self.core.set_pair(2, self.wz());
                    return false;
                }
                // XCHG
                (3, 5, _) => {
                    let (de, hl) = (self.core.pair(1), self.core.hl());
                    self.core.set_pair(1, hl);
                    self.core.set_pair(2, de);
                    return false;
                }
                (3, 6 | 7, _) => {
                    self.core.ie = y == 7;
                    return false;
                }
                // PUSH
                (5, 6, 1) => self.push(self.core.a()),
                (5, 6, 2) => self.push(self.core.flags()),
                (5, _, 1) => self.push((self.core.pair(y >> 1) >> 8) as u8),
                (5, _, 2) => self.push(self.core.pair(y >> 1) as u8),
                (6, _, 1) => self.next_byte(Cycle::Read),
                (6, _, _) => {
                    self.core.alu(y, self.data);
                    return false;
                }
                // RST
                (7, _, 1) => self.push((self.core.pc >> 8) as u8),
                (7, _, 2) => self.push(self.core.pc as u8),
                (7, _, _) => {
                    self.core.pc = y as u16 * 8;
                    return false;
                }
                _ => return false,
            },
        }
        true
    }

    /// INR (`z` 4) or DCR (5) of `v`.
    fn step(&mut self, z: u8, v: u8) -> u8 {
        if z == 4 { self.core.inc(v) } else { self.core.dec(v) }
    }

    /// The machine cycle's last state is over.
    fn end_cycle(&mut self, int: bool, hold: bool) {
        // Neither an EI nor a DI lets an interrupt in after it.
        let int = int && self.core.ie && self.ir & 0xf7 != 0xf3;
        if !self.next_cycle() {
            self.fetch(int);
        }
        self.held &= hold;
        self.state = if self.held { State::Hold } else { State::T1 };
    }

    /// φ2 falls: the control inputs are read, and the next state chosen.
    #[inline(always)]
    fn end_state(&mut self, pins: &impl Pins) {
        let int = high(pins, INT, false);
        let hold = high(pins, HOLD, false);
        if high(pins, RESET, false) {
            self.state = State::Reset;
            self.held = false;
            return;
        }
        self.inta &= int;
        match self.state {
            State::Reset => {
                self.core.reset();
                self.fetch(false);
                self.state = State::T1;
            }
            State::T1 => self.state = State::T2,
            State::T2 if self.cycle == Cycle::Halt => self.state = State::Halted,
            State::T2 | State::Tw => {
                if self.cycle == Cycle::Internal || high(pins, READY, true) {
                    self.held = hold && !self.inta;
                    self.state = State::T3;
                } else {
                    self.state = State::Tw;
                }
            }
            State::T3 if self.states() > 3 => self.state = State::T4,
            State::T4 if self.states() > 4 => self.state = State::T5,
            State::T3 | State::T4 | State::T5 => self.end_cycle(int, hold),
            State::Halted if hold => {
                self.held = true;
                self.state = State::Hold;
            }
            State::Halted => {
                if int && self.core.ie {
                    self.fetch(true);
                    self.state = State::T1;
                }
            }
            State::Hold => {
                if !hold {
                    self.held = false;
                    self.state = if self.cycle == Cycle::Halt { State::Halted } else { State::T1 };
                }
            }
        }
    }

    #[inline(always)]
    fn drive_address(&mut self, pins: &mut impl Pins, v: Option<u16>) {
        let enabled = if v.is_some() { 0xffff } else { 0 };
        drive_changed(pins, A, 16, &mut self.shown_a, v.unwrap_or(0) as u64, enabled);
    }

    #[inline(always)]
    fn drive_data(&mut self, pins: &mut impl Pins, v: Option<u8>) {
        let enabled = if v.is_some() { 0xff } else { 0 };
        drive_changed(pins, D, 8, &mut self.shown_d, v.unwrap_or(0) as u64, enabled);
    }

    /// φ1 rises: a state begins, with the outputs that follow φ1.
    #[inline(always)]
    fn begin_state(&mut self, pins: &mut impl Pins) {
        let halted = self.state == State::Halted || self.state == State::Hold && self.cycle == Cycle::Halt;
        drive_bit(pins, WAIT, &mut self.shown_wait, halted || self.state == State::Tw);
        let writing = self.cycle.writes() && matches!(self.state, State::T3 | State::Tw);
        drive_bit(pins, WR, &mut self.shown_wr, !writing);
        // A cycle that reads is done with the bus in T3, any other after.
        self.hlda = self.held && (self.state != State::T3 || self.cycle.reads());
        drive_bit(pins, HLDA, &mut self.shown_hlda, self.hlda);
    }

    /// φ2 rises: the buses, and the outputs that follow φ2.
    #[inline(always)]
    fn middle(&mut self, pins: &mut impl Pins) {
        let used = self.cycle != Cycle::Internal;
        match self.state {
            State::T1 => {
                if self.jammed && self.number == 1 {
                    self.core.ie = false;
                }
                drive_bit(pins, INTE, &mut self.shown_inte, self.core.ie);
                self.drive_address(pins, Some(self.addr));
                let mut status = self.cycle.status();
                if self.jammed {
                    let halt = self.woke && self.number == 1;
                    status = (status & 0x7f) | self.inta as u8 | (halt as u8) << 3;
                }
                self.drive_data(pins, used.then_some(status));
                drive_bit(pins, SYNC, &mut self.shown_sync, used);
            }
            State::T2 => {
                drive_bit(pins, SYNC, &mut self.shown_sync, false);
                drive_bit(pins, DBIN, &mut self.shown_dbin, self.cycle.reads());
                self.drive_data(pins, self.cycle.writes().then_some(self.data));
                if self.cycle == Cycle::Halt {
                    self.drive_address(pins, None);
                }
            }
            State::Tw => {}
            State::T3 => {
                if self.cycle.reads() {
                    self.data = pins.pulled_up(D) as u8;
                    if self.cycle == Cycle::Fetch {
                        self.ir = self.data;
                    }
                    drive_bit(pins, DBIN, &mut self.shown_dbin, false);
                }
            }
            State::T4 | State::T5 => self.drive_data(pins, None),
            State::Halted | State::Hold => {}
            State::Reset => {
                self.drive_address(pins, None);
                self.drive_data(pins, None);
                drive_bit(pins, SYNC, &mut self.shown_sync, false);
                drive_bit(pins, DBIN, &mut self.shown_dbin, false);
                drive_bit(pins, INTE, &mut self.shown_inte, false);
            }
        }
        if self.hlda {
            self.drive_address(pins, None);
            self.drive_data(pins, None);
        }
    }

    fn start(&mut self, pins: &mut impl Pins) {
        self.phi1 = pins.level(PHI1);
        self.phi2 = pins.level(PHI2);
        self.drive_address(pins, None);
        self.drive_data(pins, None);
        for (pin, shown, level) in [
            (SYNC, &mut self.shown_sync, false),
            (DBIN, &mut self.shown_dbin, false),
            (WR, &mut self.shown_wr, true),
            (WAIT, &mut self.shown_wait, false),
            (HLDA, &mut self.shown_hlda, false),
            (INTE, &mut self.shown_inte, false),
        ] {
            drive_bit(pins, pin, shown, level);
        }
    }

    #[inline(always)]
    fn run(&mut self, pins: &mut impl Pins) {
        let (one, two) = (pins.level(PHI1), pins.level(PHI2));
        let rose1 = self.phi1 == Logic::Zero && one == Logic::One;
        let rose2 = self.phi2 == Logic::Zero && two == Logic::One;
        let fell2 = self.phi2 == Logic::One && two == Logic::Zero;
        (self.phi1, self.phi2) = (one, two);
        if fell2 {
            self.end_state(pins);
        }
        if rose1 {
            self.begin_state(pins);
        }
        if rose2 {
            self.middle(pins);
        }
    }
}

impl Component for I8080 {
    dls_core::snapshot_by_clone!();
    bit_code!("I8080");

    fn is_timeless(&self) -> bool {
        true
    }

    fn is_sequential(&self) -> bool {
        true
    }

    /// Nothing happens as φ1 falls.
    fn idle_edges(&self) -> IdleEdges {
        IdleEdges { falls: 1 << PHI1, rises: 0 }
    }

    fn clocks_moved(&mut self, _fell: u64, _rose: u64) {
        self.phi1 = Logic::Zero;
    }

    fn type_name(&self) -> &'static str {
        "i8080"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![
            PinSpec { sampled: true, ..PinSpec::inout("d", 8) },
            PinSpec::input("phi1", 1),
            PinSpec::input("phi2", 1),
            PinSpec::sampled("ready", 1),
            PinSpec::sampled("hold", 1),
            PinSpec::sampled("int", 1),
            PinSpec::sampled("reset", 1),
            PinSpec::output("a", 16),
            PinSpec::output("sync", 1),
            PinSpec::output("dbin", 1),
            PinSpec::output("wr_n", 1),
            PinSpec::output("wait", 1),
            PinSpec::output("hlda", 1),
            PinSpec::output("inte", 1),
        ]
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(120 * NS)
    }

    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        self.start(ctx);
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        self.run(ctx);
    }
}

impl BitCode for I8080 {
    #[inline]
    fn init_code(&mut self, io: &mut impl PinBits) {
        self.start(&mut Bits(io));
    }

    #[inline(always)]
    fn eval_code(&mut self, io: &mut impl PinBits) {
        self.run(&mut Bits(io));
    }
}
