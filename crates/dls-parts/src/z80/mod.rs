//! The Zilog Z80, an 8-bit processor with a 16-bit address bus.
//!
//! An instruction takes one or more machine cycles, and each of those
//! three or more T states, a clock period each:
//!
//! - An opcode fetch: the program counter goes out and M1 falls as T1
//!   begins, MREQ and RD half a clock later. The byte is read as T3
//!   begins, when the refresh address goes out instead, with RFSH, and
//!   with MREQ from the middle of T3 to that of T4.
//! - A memory read or write: the address goes out as T1 begins, MREQ and
//!   RD, or MREQ and the byte, half a clock later, and WR a clock after
//!   that. All end in the middle of T3, when a read takes its byte.
//! - An input or output: IORQ and RD or WR last from T2's beginning to
//!   the middle of T3, with a wait state between the two.
//! - An interrupt's answer: a fetch with IORQ in place of MREQ and RD,
//!   and two wait states before it.
//!
//! WAIT is read in the middle of T2 and of every wait state but the ones
//! that are always there. INT, NMI and BUSRQ are looked at as an
//! instruction's or a machine cycle's last T state begins.
//!
//! This follows the Z80 CPU User Manual, and for what Zilog leaves out,
//! Sean Young's The Undocumented Z80 Documented.

mod core;
#[cfg(test)]
mod tests;

pub use self::core::{Core, Index};

use crate::io::bus::{Bits, Pins, drive_bit, drive_changed, high};
use dls_core::{BitCode, Component, Delay, EvalContext, Logic, NS, PinBits, PinSpec};

const D: usize = 0;
const CLK: usize = 1;
const WAIT: usize = 2;
const BUSRQ: usize = 3;
const INT: usize = 4;
const NMI: usize = 5;
const RESET: usize = 6;
const A: usize = 7;
const M1: usize = 8;
const MREQ: usize = 9;
const IORQ: usize = 10;
const RD: usize = 11;
const WR: usize = 12;
const RFSH: usize = 13;
const HALT: usize = 14;
const BUSAK: usize = 15;

/// The kinds of machine cycle.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cycle {
    Fetch,
    /// The fetch that answers an INT.
    Acknowledge,
    Read,
    Write,
    Input,
    Output,
    /// The processor is busy with itself.
    Internal,
}

impl Cycle {
    fn writes(self) -> bool {
        matches!(self, Cycle::Write | Cycle::Output)
    }

    /// Opcodes come in, and a refresh follows.
    fn fetches(self) -> bool {
        matches!(self, Cycle::Fetch | Cycle::Acknowledge)
    }

    /// The wait states that are always there.
    fn waits(self) -> u8 {
        match self {
            Cycle::Input | Cycle::Output => 1,
            Cycle::Acknowledge => 2,
            _ => 0,
        }
    }
}

/// What the processor is doing.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Task {
    /// The two T states after a RESET.
    Start,
    Instruction,
    /// Going to 0066.
    Nmi,
    /// Going to 0038, or by the table I points to.
    Mode1,
    Mode2,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Prefix {
    None,
    Cb,
    Ed,
}

/// Where an instruction with an (IX+d) or (IY+d) is with it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Displace {
    /// It has none, or its address is worked out.
    No,
    /// The displacement is being read.
    Read,
    /// It is being added.
    Add,
    /// The opcode that comes after it (DD CB d op) is being read.
    Opcode,
}

/// The Zilog Z80 processor.
///
/// Pins: `d` (the data bus), `clk`, `wait_n`, `busrq_n`, `int_n`,
/// `nmi_n` and `reset_n` (unconnected is 1), and out, `a` (the address
/// bus), `m1_n`, `mreq_n`, `iorq_n`, `rd_n`, `wr_n`, `rfsh_n`, `halt_n`
/// and `busak_n`.
///
/// RESET is read as the clock rises, and the buses float while it lasts.
/// It clears the program counter, I, R, the interrupt enable and the
/// interrupt mode, and sets A, the flags and SP to ones. The part starts
/// as after a reset, its other registers cleared.
///
/// The undocumented instructions and flags are the NMOS chip's.
#[derive(Clone)]
pub struct Z80 {
    core: Core,
    clk: Logic,
    nmi: Logic,
    task: Task,
    cycle: Cycle,
    /// The T state, from 1; it stays at 2 for the wait states.
    t: u8,
    /// The T states of this machine cycle, wait states apart.
    len: u8,
    /// The next T state is a wait state.
    waiting: bool,
    /// The wait states there have been, up to 255.
    waits: u8,
    /// The number of the machine cycle that ends next in the instruction,
    /// from 1: its prefixes and displacement do not count.
    n: u8,
    /// The address the cycle sends, and the byte it writes or has read.
    addr: u16,
    data: u8,
    prefix: Prefix,
    index: Index,
    displace: Displace,
    ir: u8,
    /// A 16-bit operand's first byte.
    low: u8,
    /// HL, IX+d or IY+d, for an instruction that works on memory there.
    ea: u16,
    /// The instruction answers an interrupt, and the program counter does
    /// not step.
    jammed: bool,
    halted: bool,
    /// A LD A,I or LD A,R was last: an INT now clears its P flag.
    loaded_ir: bool,
    /// INT, NMI and BUSRQ, as the last T state found them.
    int_seen: bool,
    nmi_seen: bool,
    busrq_seen: bool,
    /// NMI has fallen, and not been answered.
    nmi_fell: bool,
    /// The buses are given to someone else; and they are about to be
    /// given back.
    given: bool,
    returned: bool,
    shown_d: Option<(u64, u64)>,
    shown_a: Option<(u64, u64)>,
    shown_m1: Option<bool>,
    shown_mreq: Option<(u64, u64)>,
    shown_iorq: Option<(u64, u64)>,
    shown_rd: Option<(u64, u64)>,
    shown_wr: Option<(u64, u64)>,
    shown_rfsh: Option<bool>,
    shown_halt: Option<bool>,
    shown_busak: Option<bool>,
}

impl Default for Z80 {
    fn default() -> Z80 {
        Z80::new()
    }
}

/// Whether the plain instruction `op` works on memory at HL, so that a DD
/// or FD makes that IX+d or IY+d.
fn uses_memory(op: u8) -> bool {
    let (y, z) = (op >> 3 & 7, op & 7);
    match op >> 6 {
        0 => y == 6 && matches!(z, 4..=6),
        1 => (y == 6) != (z == 6),
        2 => z == 6,
        _ => false,
    }
}

impl Z80 {
    pub fn new() -> Z80 {
        Z80 {
            core: Core::new(),
            clk: Logic::X,
            nmi: Logic::X,
            task: Task::Start,
            cycle: Cycle::Internal,
            t: 0,
            len: 2,
            waiting: false,
            waits: 0,
            n: 1,
            addr: 0,
            data: 0,
            prefix: Prefix::None,
            index: Index::Hl,
            displace: Displace::No,
            ir: 0,
            low: 0,
            ea: 0,
            jammed: false,
            halted: false,
            loaded_ir: false,
            int_seen: false,
            nmi_seen: false,
            busrq_seen: false,
            nmi_fell: false,
            given: false,
            returned: false,
            shown_d: None,
            shown_a: None,
            shown_m1: None,
            shown_mreq: None,
            shown_iorq: None,
            shown_rd: None,
            shown_wr: None,
            shown_rfsh: None,
            shown_halt: None,
            shown_busak: None,
        }
    }

    /// The processor's registers.
    pub fn core(&self) -> &Core {
        &self.core
    }

    /// The processor has met a HALT, and waits for an interrupt.
    pub fn is_halted(&self) -> bool {
        self.halted
    }

    // ---- Machine cycles -------------------------------------------------

    /// The next cycle is a `cycle` of `len` T states at `addr`.
    fn go(&mut self, cycle: Cycle, addr: u16, len: u8) {
        (self.cycle, self.addr, self.len) = (cycle, addr, len);
    }

    /// The program counter, which then steps.
    fn next_pc(&mut self) -> u16 {
        let pc = self.core.pc;
        if !self.jammed && !self.halted {
            self.core.pc = pc.wrapping_add(1);
        }
        pc
    }

    /// The next opcode, or the one after a prefix. Its cycle's length is
    /// known once it is in.
    fn fetch(&mut self) {
        let pc = self.next_pc();
        self.go(Cycle::Fetch, pc, 4);
    }

    /// Reads the instruction's next byte.
    fn next_byte(&mut self, len: u8) {
        let pc = self.next_pc();
        self.go(Cycle::Read, pc, len);
    }

    fn read(&mut self, addr: u16, len: u8) {
        self.go(Cycle::Read, addr, len);
    }

    fn write(&mut self, addr: u16, v: u8, len: u8) {
        self.data = v;
        self.go(Cycle::Write, addr, len);
    }

    fn internal(&mut self, len: u8) {
        self.go(Cycle::Internal, self.addr, len);
    }

    fn push(&mut self, v: u8, len: u8) {
        self.core.sp = self.core.sp.wrapping_sub(1);
        self.write(self.core.sp, v, len);
    }

    fn pop(&mut self, len: u8) {
        self.read(self.core.sp, len);
        self.core.sp = self.core.sp.wrapping_add(1);
    }

    /// The operand whose bytes were `low` and the one just read.
    fn word(&self) -> u16 {
        u16::from_be_bytes([self.data, self.low])
    }

    fn jump(&mut self, to: u16) {
        self.core.pc = to;
        self.core.wz = to;
    }

    fn begin(&mut self, task: Task) {
        self.task = task;
        self.n = 1;
        self.prefix = Prefix::None;
        self.index = Index::Hl;
        self.displace = Displace::No;
    }

    /// Sets up the next instruction, or what an interrupt does instead.
    fn next_instruction(&mut self) {
        self.core.end_instruction();
        let ei = self.task == Task::Instruction && self.prefix == Prefix::None && self.ir == 0xfb;
        let loaded_ir = std::mem::take(&mut self.loaded_ir);
        self.jammed = false;
        if self.nmi_seen {
            self.nmi_fell = false;
            self.core.iff1 = false;
            self.halted = false;
            self.begin(Task::Nmi);
            // The byte this fetches is dropped.
            self.go(Cycle::Fetch, self.core.pc, 5);
        } else if self.int_seen && self.core.iff1 && !ei {
            if loaded_ir {
                self.core.f &= !core::P;
            }
            (self.core.iff1, self.core.iff2) = (false, false);
            self.halted = false;
            self.jammed = true;
            self.begin(match self.core.im {
                0 => Task::Instruction,
                1 => Task::Mode1,
                _ => Task::Mode2,
            });
            self.go(Cycle::Acknowledge, self.core.pc, 5);
        } else {
            self.begin(Task::Instruction);
            self.fetch();
        }
    }

    /// The T states of the fetch of `ir`.
    fn fetch_length(&self) -> u8 {
        if self.task != Task::Instruction {
            return 5;
        }
        match (self.prefix, self.ir) {
            // LD A,I and the like; INI, IND, OUTI, OUTD and their repeats.
            (Prefix::Ed, 0x47 | 0x4f | 0x57 | 0x5f) => 5,
            (Prefix::Ed, ir) if ir & 0xe6 == 0xa2 => 5,
            (Prefix::Cb | Prefix::Ed, _) => 4,
            // INC and DEC of a pair, and LD SP,HL.
            (_, ir) if ir & 0xc7 == 0x03 => 6,
            (_, 0xf9) => 6,
            // DJNZ, RET cc, RST and PUSH.
            (_, 0x10) => 5,
            (_, ir) if ir >> 6 == 3 && (matches!(ir & 7, 0 | 7) || ir & 0xf == 5) => 5,
            _ => 4,
        }
    }

    /// The machine cycle is over: does what the instruction does then,
    /// and sets up its next cycle. False if it has no more.
    fn next_cycle(&mut self) -> bool {
        let n = self.n;
        match self.task {
            Task::Start => return false,
            Task::Instruction => {}
            Task::Nmi | Task::Mode1 | Task::Mode2 => {
                if n == 1 {
                    self.low = self.data;
                }
                self.n += 1;
                match (n, self.task) {
                    (1, _) => self.push((self.core.pc >> 8) as u8, 3),
                    (2, _) => self.push(self.core.pc as u8, 3),
                    (3, Task::Mode2) => self.read(u16::from_be_bytes([self.core.i, self.low]), 3),
                    (4, Task::Mode2) => {
                        self.low = self.data;
                        self.read(self.addr.wrapping_add(1), 3);
                    }
                    (_, task) => {
                        self.jump(match task {
                            Task::Nmi => 0x66,
                            Task::Mode1 => 0x38,
                            _ => self.word(),
                        });
                        return false;
                    }
                }
                return true;
            }
        }
        if self.cycle.fetches() && self.take_prefix() {
            return true;
        }
        match self.displace {
            Displace::No => {}
            Displace::Read => {
                self.ea = self.core.index(self.index).wrapping_add_signed(self.data as i8 as i16);
                self.core.wz = self.ea;
                match (self.prefix, self.ir) {
                    (Prefix::Cb, _) => {
                        self.displace = Displace::Opcode;
                        self.next_byte(5);
                    }
                    // LD (IX+d),n reads its other byte while it adds.
                    (_, 0x36) => {
                        self.displace = Displace::No;
                        self.n = 2;
                        self.next_byte(5);
                    }
                    _ => {
                        self.displace = Displace::Add;
                        self.internal(5);
                    }
                }
                return true;
            }
            Displace::Add => self.displace = Displace::No,
            Displace::Opcode => {
                self.displace = Displace::No;
                self.ir = self.data;
            }
        }
        self.n += 1;
        match self.prefix {
            Prefix::None => self.plain(n),
            Prefix::Cb => self.bits(n),
            Prefix::Ed => self.extended(n),
        }
    }

    /// An opcode is in. If it is a prefix, or a displacement follows it,
    /// sets up the cycle that reads what comes next.
    fn take_prefix(&mut self) -> bool {
        if self.prefix != Prefix::None {
            return false;
        }
        match self.ir {
            0xdd | 0xfd => {
                self.index = if self.ir == 0xdd { Index::Ix } else { Index::Iy };
                // To a SCF or CCF after it, it set no flags.
                self.core.end_instruction();
                self.fetch();
            }
            0xed => {
                (self.prefix, self.index) = (Prefix::Ed, Index::Hl);
                self.fetch();
            }
            0xcb if self.index == Index::Hl => {
                (self.prefix, self.ea) = (Prefix::Cb, self.core.hl());
                self.fetch();
            }
            0xcb => {
                (self.prefix, self.displace) = (Prefix::Cb, Displace::Read);
                self.next_byte(3);
            }
            ir if self.index != Index::Hl && uses_memory(ir) => {
                self.displace = Displace::Read;
                self.next_byte(3);
            }
            _ => {
                self.ea = self.core.hl();
                return false;
            }
        }
        true
    }

    /// The instructions with no prefix but a DD or FD, their machine
    /// cycle `n` over.
    fn plain(&mut self, n: u8) -> bool {
        let ir = self.ir;
        let (y, z, p) = (ir >> 3 & 7, ir & 7, ir >> 4 & 3);
        let ix = self.index;
        // With an (IX+d), H and L are themselves.
        let halves = if uses_memory(ir) { Index::Hl } else { ix };
        match ir >> 6 {
            0 => match (z, y, n) {
                (0, 0, _) => return false,
                (0, 1, _) => {
                    self.core.exchange_af();
                    return false;
                }
                // DJNZ, JR and JR cc
                (0, _, 1) => {
                    if y == 2 {
                        self.core.regs[0] = self.core.regs[0].wrapping_sub(1);
                    }
                    self.next_byte(3);
                }
                (0, _, 2) => {
                    let taken = match y {
                        2 => self.core.regs[0] != 0,
                        3 => true,
                        _ => self.core.condition(y - 4),
                    };
                    if !taken {
                        return false;
                    }
                    self.internal(5);
                }
                (0, _, _) => {
                    self.jump(self.core.pc.wrapping_add_signed(self.data as i8 as i16));
                    return false;
                }
                // LD rr,nn
                (1, 0 | 2 | 4 | 6, 1) => self.next_byte(3),
                (1, 0 | 2 | 4 | 6, 2) => {
                    self.low = self.data;
                    self.next_byte(3);
                }
                (1, 0 | 2 | 4 | 6, _) => {
                    self.core.set_pair(p, ix, self.word());
                    return false;
                }
                // ADD HL,rr
                (1, _, 1) => self.internal(4),
                (1, _, 2) => self.internal(3),
                (1, _, _) => {
                    self.core.add16(ix, self.core.pair(p, ix));
                    return false;
                }
                // LD (BC),A and LD (DE),A, and the other way
                (2, 0 | 2, 1) => {
                    let to = self.core.pair(p, ix);
                    self.stored_a(to);
                    self.write(to, self.core.a(), 3);
                }
                (2, 1 | 3, 1) => self.read(self.core.pair(p, ix), 3),
                (2, 1 | 3, 2) => {
                    self.core.set_a(self.data);
                    self.core.wz = self.addr.wrapping_add(1);
                    return false;
                }
                // LD (nn),HL, LD HL,(nn), LD (nn),A and LD A,(nn)
                (2, 4.., 1) => self.next_byte(3),
                (2, 4.., 2) => {
                    self.low = self.data;
                    self.next_byte(3);
                }
                (2, 4, 3) => self.write(self.word(), self.core.index(ix) as u8, 3),
                (2, 4, 4) => {
                    self.core.wz = self.addr.wrapping_add(1);
                    self.write(self.core.wz, (self.core.index(ix) >> 8) as u8, 3);
                }
                (2, 6, 3) => {
                    let to = self.word();
                    self.stored_a(to);
                    self.write(to, self.core.a(), 3);
                }
                (2, 5 | 7, 3) => self.read(self.word(), 3),
                (2, 5, 4) => {
                    self.low = self.data;
                    self.core.wz = self.addr.wrapping_add(1);
                    self.read(self.core.wz, 3);
                }
                (2, 5, 5) => {
                    self.core.set_index(ix, self.word());
                    return false;
                }
                (2, 7, 4) => {
                    self.core.set_a(self.data);
                    self.core.wz = self.addr.wrapping_add(1);
                    return false;
                }
                // INC and DEC of a pair
                (3, _, _) => {
                    let by = if y & 1 == 0 { 1 } else { 0xffff };
                    self.core.set_pair(p, ix, self.core.pair(p, ix).wrapping_add(by));
                    return false;
                }
                // INC and DEC
                (4 | 5, 6, 1) => self.read(self.ea, 4),
                (4 | 5, 6, 2) => {
                    let v = self.step(z, self.data);
                    self.write(self.ea, v, 3);
                }
                (4 | 5, 0..=5 | 7, _) => {
                    let v = self.step(z, self.core.reg(y, ix));
                    self.core.set_reg(y, ix, v);
                    return false;
                }
                // LD r,n
                (6, _, 1) => self.next_byte(3),
                (6, 6, 2) => self.write(self.ea, self.data, 3),
                (6, 0..=5 | 7, _) => {
                    self.core.set_reg(y, ix, self.data);
                    return false;
                }
                (7, _, _) => {
                    self.core.accumulator(y);
                    return false;
                }
                _ => return false,
            },
            1 => match (y, z, n) {
                (6, 6, _) => {
                    self.halted = true;
                    return false;
                }
                (_, 6, 1) => self.read(self.ea, 3),
                (_, 6, _) => {
                    self.core.set_reg(y, halves, self.data);
                    return false;
                }
                (6, _, 1) => self.write(self.ea, self.core.reg(z, halves), 3),
                (6, _, _) => return false,
                _ => {
                    self.core.set_reg(y, ix, self.core.reg(z, ix));
                    return false;
                }
            },
            2 => match (z, n) {
                (6, 1) => self.read(self.ea, 3),
                (6, _) => {
                    self.core.alu(y, self.data);
                    return false;
                }
                _ => {
                    self.core.alu(y, self.core.reg(z, ix));
                    return false;
                }
            },
            _ => match (z, y, n) {
                // RET cc, RET and POP
                (0, _, 1) if !self.core.condition(y) => return false,
                (0, _, 1) | (1, 0 | 1 | 2 | 4 | 6, 1) => self.pop(3),
                (0, _, 2) | (1, _, 2) => {
                    self.low = self.data;
                    self.pop(3);
                }
                (0, _, _) | (1, 1, _) => {
                    self.jump(self.word());
                    return false;
                }
                (1, 6, _) => {
                    self.core.set_a(self.data);
                    self.core.f = self.low;
                    return false;
                }
                (1, 0 | 2 | 4, _) => {
                    self.core.set_pair(p, ix, self.word());
                    return false;
                }
                (1, 3, _) => {
                    self.core.exchange();
                    return false;
                }
                // JP (HL) and LD SP,HL
                (1, 5, _) => {
                    self.core.pc = self.core.index(ix);
                    return false;
                }
                (1, _, _) => {
                    self.core.sp = self.core.index(ix);
                    return false;
                }
                // JP cc and JP, CALL cc and CALL
                (2 | 4, _, 1) | (3, 0, 1) | (5, 1, 1) => self.next_byte(3),
                (2 | 4, _, 2) | (3, 0, 2) | (5, 1, 2) => {
                    self.low = self.data;
                    let calls = z == 5 || z == 4 && self.core.condition(y);
                    self.next_byte(if calls { 4 } else { 3 });
                }
                (2, _, _) | (3, 0, _) => {
                    self.core.wz = self.word();
                    if z == 3 || self.core.condition(y) {
                        self.core.pc = self.core.wz;
                    }
                    return false;
                }
                (4, _, 3) | (5, 1, 3) => {
                    self.core.wz = self.word();
                    if z == 4 && !self.core.condition(y) {
                        return false;
                    }
                    self.push((self.core.pc >> 8) as u8, 3);
                }
                (4, _, 4) | (5, 1, 4) => self.push(self.core.pc as u8, 3),
                (4, _, _) | (5, 1, _) => {
                    self.core.pc = self.core.wz;
                    return false;
                }
                // OUT (n),A and IN A,(n): A is on the address bus's upper
                // half.
                (3, 2 | 3, 1) => self.next_byte(3),
                (3, 2, 2) => {
                    let port = u16::from_be_bytes([self.core.a(), self.data]);
                    self.stored_a(port);
                    self.data = self.core.a();
                    self.go(Cycle::Output, port, 3);
                }
                (3, 3, 2) => {
                    let port = u16::from_be_bytes([self.core.a(), self.data]);
                    self.core.wz = port.wrapping_add(1);
                    self.go(Cycle::Input, port, 3);
                }
                (3, 3, _) => {
                    self.core.set_a(self.data);
                    return false;
                }
                // EX (SP),HL
                (3, 4, 1) => self.read(self.core.sp, 3),
                (3, 4, 2) => {
                    self.low = self.data;
                    self.read(self.core.sp.wrapping_add(1), 4);
                }
                (3, 4, 3) => {
                    self.core.wz = self.word();
                    self.write(self.addr, (self.core.index(ix) >> 8) as u8, 3);
                }
                (3, 4, 4) => self.write(self.core.sp, self.core.index(ix) as u8, 5),
                (3, 4, _) => {
                    self.core.set_index(ix, self.core.wz);
                    return false;
                }
                // EX DE,HL, whatever the prefix
                (3, 5, _) => {
                    let (de, hl) = (self.core.de(), self.core.hl());
                    self.core.set_pair(1, Index::Hl, hl);
                    self.core.set_index(Index::Hl, de);
                    return false;
                }
                (3, 6 | 7, _) => {
                    (self.core.iff1, self.core.iff2) = (y == 7, y == 7);
                    return false;
                }
                // PUSH
                (5, 0 | 2 | 4 | 6, 1 | 2) => {
                    let v = if y == 6 {
                        u16::from_be_bytes([self.core.a(), self.core.f])
                    } else {
                        self.core.pair(p, ix)
                    };
                    self.push(if n == 1 { (v >> 8) as u8 } else { v as u8 }, 3);
                }
                (6, _, 1) => self.next_byte(3),
                (6, _, _) => {
                    self.core.alu(y, self.data);
                    return false;
                }
                // RST
                (7, _, 1) => self.push((self.core.pc >> 8) as u8, 3),
                (7, _, 2) => self.push(self.core.pc as u8, 3),
                (7, _, _) => {
                    self.jump(y as u16 * 8);
                    return false;
                }
                _ => return false,
            },
        }
        true
    }

    /// INC (`z` 4) or DEC (5) of `v`.
    fn step(&mut self, z: u8, v: u8) -> u8 {
        if z == 4 { self.core.inc(v) } else { self.core.dec(v) }
    }

    /// What storing A at `to` leaves in the temporary register.
    fn stored_a(&mut self, to: u16) {
        self.core.wz = u16::from_be_bytes([self.core.a(), (to as u8).wrapping_add(1)]);
    }

    /// The instructions after a CB.
    fn bits(&mut self, n: u8) -> bool {
        let (y, z) = (self.ir >> 3 & 7, self.ir & 7);
        let kind = self.ir >> 6;
        // After a DD or FD they all work on memory.
        let memory = z == 6 || self.index != Index::Hl;
        match n {
            1 if memory => self.read(self.ea, 4),
            1 | 2 => {
                let v = if memory { self.data } else { self.core.regs[z as usize] };
                let r = match kind {
                    0 => self.core.rotate(y, v),
                    1 => {
                        self.core.bit(y, v, if memory { (self.core.wz >> 8) as u8 } else { v });
                        return false;
                    }
                    2 => v & !(1 << y),
                    _ => v | 1 << y,
                };
                // After a DD or FD, a register gets the result as well.
                if z != 6 {
                    self.core.regs[z as usize] = r;
                }
                if !memory {
                    return false;
                }
                self.write(self.ea, r, 3);
            }
            _ => return false,
        }
        true
    }

    /// The instructions after an ED.
    fn extended(&mut self, n: u8) -> bool {
        let ir = self.ir;
        let (y, z, p) = (ir >> 3 & 7, ir & 7, ir >> 4 & 3);
        match (ir >> 6, z, n) {
            // IN r,(C) and OUT (C),r
            (1, 0, 1) => self.go(Cycle::Input, self.core.bc(), 3),
            (1, 0, _) => {
                self.core.wz = self.addr.wrapping_add(1);
                self.core.input(self.data);
                if y != 6 {
                    self.core.regs[y as usize] = self.data;
                }
                return false;
            }
            (1, 1, 1) => {
                self.data = if y == 6 { 0 } else { self.core.regs[y as usize] };
                self.core.wz = self.core.bc().wrapping_add(1);
                self.go(Cycle::Output, self.core.bc(), 3);
            }
            // SBC HL,rr and ADC HL,rr
            (1, 2, 1) => self.internal(4),
            (1, 2, 2) => self.internal(3),
            (1, 2, _) => {
                self.core.adc16(self.core.pair(p, Index::Hl), y & 1 == 0);
                return false;
            }
            // LD (nn),rr and LD rr,(nn)
            (1, 3, 1) => self.next_byte(3),
            (1, 3, 2) => {
                self.low = self.data;
                self.next_byte(3);
            }
            (1, 3, 3) if y & 1 == 0 => self.write(self.word(), self.core.pair(p, Index::Hl) as u8, 3),
            (1, 3, 3) => self.read(self.word(), 3),
            (1, 3, 4) => {
                self.low = self.data;
                self.core.wz = self.addr.wrapping_add(1);
                if y & 1 == 0 {
                    self.write(self.core.wz, (self.core.pair(p, Index::Hl) >> 8) as u8, 3);
                } else {
                    self.read(self.core.wz, 3);
                }
            }
            (1, 3, _) => {
                if y & 1 == 1 {
                    self.core.set_pair(p, Index::Hl, self.word());
                }
                return false;
            }
            (1, 4, _) => {
                self.core.neg();
                return false;
            }
            // RETN and RETI
            (1, 5, 1) => {
                self.core.iff1 = self.core.iff2;
                self.pop(3);
            }
            (1, 5, 2) => {
                self.low = self.data;
                self.pop(3);
            }
            (1, 5, _) => {
                self.jump(self.word());
                return false;
            }
            (1, 6, _) => {
                self.core.im = (y & 3).saturating_sub(1);
                return false;
            }
            (1, 7, 1) => match y {
                0 => {
                    self.core.i = self.core.a();
                    return false;
                }
                1 => {
                    self.core.r = self.core.a();
                    return false;
                }
                2 | 3 => {
                    self.core.load_ir(if y == 2 { self.core.i } else { self.core.r });
                    self.loaded_ir = true;
                    return false;
                }
                4 | 5 => self.read(self.core.hl(), 3),
                _ => return false,
            },
            (1, 7, 2) => self.internal(4),
            (1, 7, 3) => {
                let v = self.core.rotate_digits(y == 4, self.data);
                self.write(self.core.hl(), v, 3);
            }
            (2, 0..=3, _) if y >= 4 => return self.block(n),
            _ => return false,
        }
        true
    }

    /// LDI, CPI, INI, OUTI, their opposites and their repeats.
    fn block(&mut self, n: u8) -> bool {
        let (z, down, repeats) = (self.ir & 7, self.ir & 8 != 0, self.ir & 0x10 != 0);
        let turn = |bc: u16| if down { bc.wrapping_sub(1) } else { bc.wrapping_add(1) };
        let again = match (z, n) {
            (0 | 1, 1) => {
                self.read(self.core.hl(), 3);
                return true;
            }
            (0, 2) => {
                self.write(self.core.de(), self.data, 5);
                return true;
            }
            (1, 2) => {
                self.internal(5);
                return true;
            }
            (2, 1) => {
                self.core.wz = turn(self.core.bc());
                self.go(Cycle::Input, self.core.bc(), 3);
                self.core.regs[0] = self.core.regs[0].wrapping_sub(1);
                return true;
            }
            (2, 2) => {
                self.write(self.core.hl(), self.data, 3);
                return true;
            }
            (3, 1) => {
                self.read(self.core.hl(), 3);
                self.core.regs[0] = self.core.regs[0].wrapping_sub(1);
                self.core.wz = turn(self.core.bc());
                return true;
            }
            (3, 2) => {
                self.go(Cycle::Output, self.core.bc(), 3);
                return true;
            }
            (0, 3) => self.core.block_load(down, self.data),
            (1, 3) => self.core.block_compare(down, self.data),
            (2, 3) => self.core.block_in(down, self.data),
            (3, 3) => self.core.block_out(down, self.data),
            // The five T states that go back.
            _ => {
                self.core.repeat((z >= 2).then_some(self.data));
                return false;
            }
        };
        if again && repeats {
            self.internal(5);
        }
        again && repeats
    }

    // ---- T states -------------------------------------------------------

    /// Drives MREQ, IORQ, RD or WR, which float with the buses.
    #[inline(always)]
    fn strobe(&mut self, pins: &mut impl Pins, pin: usize, active: bool) {
        let shown = match pin {
            MREQ => &mut self.shown_mreq,
            IORQ => &mut self.shown_iorq,
            RD => &mut self.shown_rd,
            _ => &mut self.shown_wr,
        };
        drive_changed(pins, pin, 1, shown, !active as u64, 1);
    }

    #[inline(always)]
    fn drive_address(&mut self, pins: &mut impl Pins, v: u16) {
        drive_changed(pins, A, 16, &mut self.shown_a, v as u64, 0xffff);
    }

    #[inline(always)]
    fn drive_data(&mut self, pins: &mut impl Pins, v: Option<u8>) {
        let enabled = if v.is_some() { 0xff } else { 0 };
        drive_changed(pins, D, 8, &mut self.shown_d, v.unwrap_or(0) as u64, enabled);
    }

    /// Lets go of the address and data buses.
    #[inline(always)]
    fn float(&mut self, pins: &mut impl Pins) {
        drive_changed(pins, A, 16, &mut self.shown_a, 0, 0);
        self.drive_data(pins, None);
    }

    /// RESET, as the clock rises.
    #[inline(always)]
    fn reset(&mut self, pins: &mut impl Pins) {
        self.core.reset();
        self.begin(Task::Start);
        self.go(Cycle::Internal, 0, 2);
        (self.t, self.waiting, self.halted, self.jammed) = (0, false, false, false);
        (self.int_seen, self.nmi_seen, self.busrq_seen, self.nmi_fell) = (false, false, false, false);
        (self.given, self.returned) = (false, false);
        self.idle(pins);
    }

    /// The buses float, and nothing is asked for.
    #[inline(always)]
    fn idle(&mut self, pins: &mut impl Pins) {
        self.float(pins);
        for pin in [MREQ, IORQ, RD, WR] {
            self.strobe(pins, pin, false);
        }
        drive_bit(pins, M1, &mut self.shown_m1, true);
        drive_bit(pins, RFSH, &mut self.shown_rfsh, true);
        drive_bit(pins, HALT, &mut self.shown_halt, true);
        drive_bit(pins, BUSAK, &mut self.shown_busak, true);
    }

    /// The machine cycle is over: on to the next.
    fn end_cycle(&mut self) {
        if !self.next_cycle() {
            self.next_instruction();
        }
        (self.t, self.waits) = (1, 0);
    }

    /// Gives the buses away, between two machine cycles.
    #[inline(always)]
    fn give(&mut self, pins: &mut impl Pins) {
        self.given = true;
        self.float(pins);
        for (pin, shown) in [
            (MREQ, &mut self.shown_mreq),
            (IORQ, &mut self.shown_iorq),
            (RD, &mut self.shown_rd),
            (WR, &mut self.shown_wr),
        ] {
            drive_changed(pins, pin, 1, shown, 0, 0);
        }
        drive_bit(pins, RFSH, &mut self.shown_rfsh, true);
        drive_bit(pins, BUSAK, &mut self.shown_busak, false);
    }

    /// The clock rises: a T state begins.
    #[inline(always)]
    fn rise(&mut self, pins: &mut impl Pins) {
        if !high(pins, RESET, true) {
            self.reset(pins);
            return;
        }
        if self.given {
            if !self.returned {
                self.returned = high(pins, BUSRQ, true);
                return;
            }
            (self.given, self.returned) = (false, false);
            for pin in [MREQ, IORQ, RD, WR] {
                self.strobe(pins, pin, false);
            }
        } else if self.waiting {
            self.waits = self.waits.saturating_add(1);
            return;
        } else if self.t < self.len {
            self.t += 1;
        } else {
            self.end_cycle();
            if self.busrq_seen {
                self.busrq_seen = false;
                self.give(pins);
                return;
            }
        }
        match (self.t, self.cycle) {
            (1, cycle) => {
                self.drive_data(pins, None);
                drive_bit(pins, RFSH, &mut self.shown_rfsh, true);
                if cycle != Cycle::Internal {
                    self.drive_address(pins, self.addr);
                }
                if cycle.fetches() {
                    drive_bit(pins, M1, &mut self.shown_m1, false);
                }
            }
            (2, Cycle::Input) => {
                self.strobe(pins, IORQ, true);
                self.strobe(pins, RD, true);
            }
            (2, Cycle::Output) => {
                self.strobe(pins, IORQ, true);
                self.strobe(pins, WR, true);
            }
            (3, Cycle::Fetch | Cycle::Acknowledge) => {
                self.data = pins.pulled_up(D) as u8;
                self.opcode();
                drive_bit(pins, M1, &mut self.shown_m1, true);
                for pin in [MREQ, IORQ, RD] {
                    self.strobe(pins, pin, false);
                }
                self.drive_address(pins, u16::from_be_bytes([self.core.i, self.core.r]));
                self.core.refresh();
                drive_bit(pins, RFSH, &mut self.shown_rfsh, false);
            }
            _ => {}
        }
        if self.t == self.len {
            self.int_seen = !high(pins, INT, true);
            self.nmi_seen = self.nmi_fell;
            self.busrq_seen = !high(pins, BUSRQ, true);
        }
    }

    /// The byte a fetch read is in `data`. One read in a halt, or as an
    /// NMI is taken, is dropped.
    fn opcode(&mut self) {
        self.ir = if self.halted || self.task != Task::Instruction { 0 } else { self.data };
        self.len = self.fetch_length();
    }

    /// The clock falls: the middle of a T state.
    #[inline(always)]
    fn fall(&mut self, pins: &mut impl Pins) {
        if self.given {
            if self.returned {
                drive_bit(pins, BUSAK, &mut self.shown_busak, true);
            }
            return;
        }
        let cycle = self.cycle;
        match (self.t, cycle) {
            (1, Cycle::Fetch | Cycle::Read) => {
                self.strobe(pins, MREQ, true);
                self.strobe(pins, RD, true);
            }
            (1, Cycle::Write) => {
                self.strobe(pins, MREQ, true);
                self.drive_data(pins, Some(self.data));
            }
            (1, Cycle::Output) => self.drive_data(pins, Some(self.data)),
            (2, Cycle::Write) => self.strobe(pins, WR, true),
            (2, Cycle::Acknowledge) if self.waits == 1 => self.strobe(pins, IORQ, true),
            (3, Cycle::Fetch | Cycle::Acknowledge) => self.strobe(pins, MREQ, true),
            (4, Cycle::Fetch | Cycle::Acknowledge) => {
                self.strobe(pins, MREQ, false);
                // A halt begins, or an interrupt ends it.
                let halts = self.prefix == Prefix::None && self.ir == 0x76;
                let interrupted = self.nmi_seen || self.int_seen && self.core.iff1;
                let halted = (self.halted || halts) && !interrupted;
                drive_bit(pins, HALT, &mut self.shown_halt, !halted);
            }
            (3, Cycle::Read | Cycle::Input | Cycle::Write | Cycle::Output) => {
                if !cycle.writes() {
                    self.data = pins.pulled_up(D) as u8;
                }
                for pin in [MREQ, IORQ, RD, WR] {
                    self.strobe(pins, pin, false);
                }
            }
            _ => {}
        }
        if self.t == 2 && cycle != Cycle::Internal {
            self.waiting = self.waits < cycle.waits() || !high(pins, WAIT, true);
        }
    }

    fn start(&mut self, pins: &mut impl Pins) {
        self.clk = pins.level(CLK);
        self.nmi = pins.level(NMI);
        self.idle(pins);
    }

    #[inline(always)]
    fn run(&mut self, pins: &mut impl Pins) {
        let (clk, nmi) = (pins.level(CLK), pins.level(NMI));
        self.nmi_fell |= self.nmi == Logic::One && nmi == Logic::Zero;
        self.nmi = nmi;
        match (std::mem::replace(&mut self.clk, clk), clk) {
            (Logic::Zero, Logic::One) => self.rise(pins),
            (Logic::One, Logic::Zero) => self.fall(pins),
            _ => {}
        }
    }
}

impl Component for Z80 {
    dls_core::snapshot_by_clone!();
    bit_code!("Z80");

    fn is_timeless(&self) -> bool {
        true
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn type_name(&self) -> &'static str {
        "z80"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![
            PinSpec { sampled: true, ..PinSpec::inout("d", 8) },
            PinSpec::input("clk", 1),
            PinSpec::sampled("wait_n", 1),
            PinSpec::sampled("busrq_n", 1),
            PinSpec::sampled("int_n", 1),
            // An edge is enough, at any time.
            PinSpec::input("nmi_n", 1),
            PinSpec::sampled("reset_n", 1),
            PinSpec::output("a", 16),
            PinSpec::output("m1_n", 1),
            PinSpec::output("mreq_n", 1),
            PinSpec::output("iorq_n", 1),
            PinSpec::output("rd_n", 1),
            PinSpec::output("wr_n", 1),
            PinSpec::output("rfsh_n", 1),
            PinSpec::output("halt_n", 1),
            PinSpec::output("busak_n", 1),
        ]
    }

    /// Short enough for a 6 MHz clock's half period.
    fn default_delay(&self) -> Delay {
        Delay::uniform(80 * NS)
    }

    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        self.start(ctx);
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        self.run(ctx);
    }
}

impl BitCode for Z80 {
    #[inline]
    fn init_code(&mut self, io: &mut impl PinBits) {
        self.start(&mut Bits(io));
    }

    #[inline(always)]
    fn eval_code(&mut self, io: &mut impl PinBits) {
        self.run(&mut Bits(io));
    }
}
