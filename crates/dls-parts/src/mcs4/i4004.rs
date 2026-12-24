//! The Intel 4004 processor.

use super::{A1, A2, A3, Edge, M1, M2, Phases, X1, X2, X3, nibble, one};
use crate::io::bus::{Bits, Pins, drive_changed};
use dls_core::{BitCode, Component, Delay, EvalContext, IdleEdges, NS, PinBits, PinSpec};

/// The 4004's registers, and its instructions carried out on them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Core {
    /// The sixteen 4-bit index registers; pairs are R0R1, R2R3, and so
    /// on, the even register the high nibble.
    pub r: [u8; 16],
    pub acc: u8,
    pub cy: bool,
    /// The address registers: the program counter and three levels of
    /// stack, `sp` pointing at the one now the program counter.
    stack: [u16; 4],
    sp: usize,
    /// The last DCL's accumulator bits 0 to 2: the RAM bank selected.
    pub dcl: u8,
}

impl Default for Core {
    fn default() -> Core {
        Core::new()
    }
}

/// True for the first word of a two-word instruction: JCN, FIM, JUN, JMS
/// and ISZ. FIN takes two cycles too, but is one word.
pub fn two_words(op: u8) -> bool {
    matches!(op >> 4, 1 | 4 | 5 | 7) || (op >> 4 == 2 && op & 1 == 0)
}

/// True for FIN, which fetches its data in a second cycle.
pub fn is_fin(op: u8) -> bool {
    op >> 4 == 3 && op & 1 == 0
}

/// True for SRC.
pub fn is_src(op: u8) -> bool {
    op >> 4 == 2 && op & 1 == 1
}

impl Core {
    pub fn new() -> Core {
        Core { r: [0; 16], acc: 0, cy: false, stack: [0; 4], sp: 0, dcl: 0 }
    }

    /// What RESET clears: everything.
    pub fn reset(&mut self) {
        *self = Core::new();
    }

    /// The program counter.
    pub fn pc(&self) -> u16 {
        self.stack[self.sp]
    }

    pub fn set_pc(&mut self, addr: u16) {
        self.stack[self.sp] = addr & 0xfff;
    }

    fn advance(&mut self) {
        self.set_pc(self.pc() + 1);
    }

    /// Index register pair `p` (0 to 7) as a byte.
    pub fn pair(&self, p: u8) -> u8 {
        let p = (p & 7) as usize * 2;
        self.r[p] << 4 | self.r[p + 1]
    }

    pub fn set_pair(&mut self, p: u8, v: u8) {
        let p = (p & 7) as usize * 2;
        (self.r[p], self.r[p + 1]) = (v >> 4, v & 0xf);
    }

    /// The CM-RAM lines the last DCL selected, CM-RAM0 in bit 0.
    pub fn cm_ram(&self) -> u8 {
        if self.dcl == 0 { 1 } else { self.dcl << 1 }
    }

    /// `acc` + `v` + `carry`, into the accumulator and the carry.
    fn add(&mut self, v: u8, carry: bool) {
        let sum = self.acc + v + carry as u8;
        (self.acc, self.cy) = (sum & 0xf, sum > 0xf);
    }

    /// A jump within the page of the next instruction: one at the end of
    /// a page jumps into the next.
    fn jump_in_page(&mut self, low: u8) {
        self.set_pc(self.pc() & 0xf00 | low as u16);
    }

    /// Carries out a one-word instruction that is not FIN, SRC or one of
    /// the I/O and RAM group, the program counter already past it.
    pub fn one_word(&mut self, op: u8) {
        let (opr, opa) = (op >> 4, op & 0xf);
        let r = opa as usize;
        match opr {
            // JIN.
            3 => self.jump_in_page(self.pair(opa >> 1)),
            // INC.
            6 => self.r[r] = (self.r[r] + 1) & 0xf,
            // ADD.
            8 => self.add(self.r[r], self.cy),
            // SUB: the register complemented, added with the borrow
            // complemented; the carry is set if there was no borrow.
            9 => self.add(!self.r[r] & 0xf, !self.cy),
            // LD.
            0xa => self.acc = self.r[r],
            // XCH.
            0xb => std::mem::swap(&mut self.acc, &mut self.r[r]),
            // BBL.
            0xc => {
                self.sp = (self.sp + 3) % 4;
                self.acc = opa;
            }
            // LDM.
            0xd => self.acc = opa,
            0xf => self.accumulator(opa),
            // NOP, and the codes the 4004 does not use.
            _ => {}
        }
    }

    /// The accumulator group, `1111 opa`.
    fn accumulator(&mut self, opa: u8) {
        match opa {
            // CLB.
            0x0 => (self.acc, self.cy) = (0, false),
            // CLC.
            0x1 => self.cy = false,
            // IAC.
            0x2 => self.add(1, false),
            // CMC.
            0x3 => self.cy = !self.cy,
            // CMA.
            0x4 => self.acc = !self.acc & 0xf,
            // RAL.
            0x5 => (self.acc, self.cy) = ((self.acc << 1 | self.cy as u8) & 0xf, self.acc & 8 != 0),
            // RAR.
            0x6 => (self.acc, self.cy) = (self.acc >> 1 | (self.cy as u8) << 3, self.acc & 1 != 0),
            // TCC.
            0x7 => (self.acc, self.cy) = (self.cy as u8, false),
            // DAC: the carry is set if there is no borrow.
            0x8 => (self.acc, self.cy) = ((self.acc + 0xf) & 0xf, self.acc != 0),
            // TCS.
            0x9 => (self.acc, self.cy) = (if self.cy { 10 } else { 9 }, false),
            // STC.
            0xa => self.cy = true,
            // DAA: the carry is set by a carry out, and left alone otherwise.
            0xb => {
                if self.acc > 9 || self.cy {
                    let sum = self.acc + 6;
                    self.acc = sum & 0xf;
                    self.cy |= sum > 0xf;
                }
            }
            // KBP: one line of four to its number, more than one to 15.
            0xc => {
                self.acc = match self.acc {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    4 => 3,
                    8 => 4,
                    _ => 15,
                }
            }
            // DCL.
            0xd => self.dcl = self.acc & 7,
            _ => {}
        }
    }

    /// Carries out a two-word instruction, the program counter already
    /// past its second word. `test` is the TEST pin's level.
    pub fn two_word(&mut self, first: u8, second: u8, test: bool) {
        let opa = first & 0xf;
        match first >> 4 {
            // JCN: C1 inverts; C2 accumulator zero; C3 carry; C4 TEST at 0.
            1 => {
                let met =
                    (opa & 4 != 0 && self.acc == 0) || (opa & 2 != 0 && self.cy) || (opa & 1 != 0 && !test);
                if met != (opa & 8 != 0) {
                    self.jump_in_page(second);
                }
            }
            // FIM.
            2 => self.set_pair(opa >> 1, second),
            // JUN.
            4 => self.set_pc((opa as u16) << 8 | second as u16),
            // JMS: the address after it stays on the stack.
            5 => {
                self.sp = (self.sp + 1) % 4;
                self.set_pc((opa as u16) << 8 | second as u16);
            }
            // ISZ.
            7 => {
                let r = opa as usize;
                self.r[r] = (self.r[r] + 1) & 0xf;
                if self.r[r] != 0 {
                    self.jump_in_page(second);
                }
            }
            _ => {}
        }
    }

    /// Finishes an I/O or RAM instruction that reads, `1110 opa` with
    /// `opa` 8 or more, with `v` from the bus.
    pub fn io_read(&mut self, opa: u8, v: u8) {
        match opa {
            // SBM.
            0x8 => self.add(!v & 0xf, !self.cy),
            // ADM.
            0xb => self.add(v, self.cy),
            // RDM, RDR, RD0 to RD3.
            _ => self.acc = v,
        }
    }
}

/// What the current instruction cycle fetches.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Plan {
    /// An instruction, from the program counter.
    Fetch,
    /// The second word of the two-word instruction given.
    Second(u8),
    /// FIN's data, from the address in register pair 0.
    Fin(u8),
}

const D: usize = 0;
const PHI1: usize = 1;
const PHI2: usize = 2;
const SYNC: usize = 3;
const RESET: usize = 4;
const TEST: usize = 5;
const CM_ROM: usize = 6;
const CM_RAM: usize = 7;

/// The Intel 4004, the first single-chip processor: 4 bits, 46
/// instructions, sixteen index registers and a three-level stack.
///
/// Pins: `d` (the 4-bit data bus), `phi1` and `phi2` (the two clock
/// phases), `sync` (out, 1 during X3), `reset` (1 resets; unconnected is
/// 0), `test` (read by JCN), `cm_rom` and `cm_ram` (4 bits, CM-RAM0 in bit
/// 0), the command lines.
///
/// CM-ROM is 1 during A3, as the chip number goes out. For an I/O or RAM
/// instruction, CM-ROM and the CM-RAM lines the last DCL picked are 1
/// during M2, telling the ROMs and RAMs to take its OPA; for SRC they are
/// 1 during X2, when the register pair's high nibble goes out, and its low
/// nibble follows in X3. The processor drives the bus in A1 to A3, X1, X2
/// (unless an I/O instruction reads) and X3 of an SRC.
///
/// RESET clears every register while it is held, and the processor
/// starts from address 0 in the first cycle after it is let go. SYNC goes
/// on through a reset, so the ROMs and RAMs stay in step; and the first
/// clock period after power-up is an X3, with SYNC, so they are in step
/// from the start without one.
#[derive(Clone)]
pub struct I4004 {
    core: Core,
    phases: Phases,
    /// The clock period now, A1 to X3.
    period: u8,
    plan: Plan,
    /// The address sent in A1 to A3.
    addr: u16,
    opr: u8,
    /// The word fetched in M1 and M2.
    word: u8,
    /// The I/O or RAM instruction of this cycle, by its OPA.
    io: Option<u8>,
    /// The address an SRC of this cycle sends.
    src: Option<u8>,
    /// RESET was held at the end of a period of this cycle.
    in_reset: bool,
    shown_d: Option<(u64, u64)>,
    shown_sync: Option<(u64, u64)>,
    shown_rom: Option<(u64, u64)>,
    shown_ram: Option<(u64, u64)>,
}

impl Default for I4004 {
    fn default() -> I4004 {
        I4004::new()
    }
}

impl I4004 {
    pub fn new() -> I4004 {
        I4004 {
            core: Core::new(),
            phases: Phases::default(),
            // It starts with a SYNC, so the ROMs and RAMs count its first
            // cycle with it.
            period: X3,
            plan: Plan::Fetch,
            addr: 0,
            opr: 0,
            word: 0,
            io: None,
            src: None,
            in_reset: true,
            shown_d: None,
            shown_sync: None,
            shown_rom: None,
            shown_ram: None,
        }
    }

    /// The processor's registers.
    pub fn core(&self) -> &Core {
        &self.core
    }

    /// Lines up the cycle about to begin.
    fn begin_cycle(&mut self) {
        self.io = None;
        self.src = None;
        self.addr = match self.plan {
            Plan::Fin(_) => self.core.pc() & 0xf00 | self.core.pair(0) as u16,
            _ => self.core.pc(),
        };
    }

    /// The word fetched in M1 and M2 has come in.
    fn fetched(&mut self, test: bool) {
        let word = self.word;
        match self.plan {
            Plan::Fetch => {
                self.core.advance();
                self.plan = if two_words(word) {
                    Plan::Second(word)
                } else if is_fin(word) {
                    Plan::Fin(word)
                } else {
                    if word >> 4 == 0xe {
                        self.io = Some(word & 0xf);
                    } else if is_src(word) {
                        self.src = Some(self.core.pair(word >> 1 & 7));
                    } else {
                        self.core.one_word(word);
                    }
                    Plan::Fetch
                };
            }
            Plan::Second(first) => {
                self.core.advance();
                self.core.two_word(first, word, test);
                self.plan = Plan::Fetch;
            }
            Plan::Fin(first) => {
                self.core.set_pair(first >> 1 & 7, word);
                self.plan = Plan::Fetch;
            }
        }
    }

    /// The end of a clock period: what the bus brought in that period.
    #[inline(always)]
    fn end_period(&mut self, pins: &impl Pins) {
        let reset = one(pins, RESET);
        let bus = nibble(pins, D);
        if !self.in_reset {
            match self.period {
                M1 => self.opr = bus,
                M2 => {
                    self.word = self.opr << 4 | bus;
                    if !reset {
                        self.fetched(one(pins, TEST));
                    }
                }
                X2 => {
                    if let Some(op) = self.io.filter(|&op| op >= 8) {
                        self.core.io_read(op, bus);
                    }
                }
                _ => {}
            }
        }
        if reset {
            self.core.reset();
            self.plan = Plan::Fetch;
            self.io = None;
            self.src = None;
            self.in_reset = true;
        }
        self.period = (self.period + 1) % 8;
        if self.period == A1 {
            self.in_reset = reset;
            self.begin_cycle();
        }
    }

    /// Whether the current cycle is fetching an I/O or RAM instruction,
    /// known once its OPR is in.
    fn io_fetch(&self) -> bool {
        self.plan == Plan::Fetch && self.opr == 0xe
    }

    /// What the pins show in the period now: the bus (if driven), SYNC,
    /// CM-ROM and the CM-RAM lines.
    fn levels(&self) -> (Option<u8>, bool, bool, u8) {
        let sync = self.period == X3;
        if self.in_reset {
            return (None, sync, false, 0);
        }
        let bus = match self.period {
            A1 => Some(self.addr as u8 & 0xf),
            A2 => Some((self.addr >> 4) as u8 & 0xf),
            A3 => Some((self.addr >> 8) as u8 & 0xf),
            X1 => Some(self.word & 0xf),
            X2 => match (self.src, self.io) {
                (Some(a), _) => Some(a >> 4),
                (_, Some(op)) if op < 8 => Some(self.core.acc),
                _ => None,
            },
            X3 => self.src.map(|a| a & 0xf),
            _ => None,
        };
        let command = (self.period == M2 && self.io_fetch()) || (self.period == X2 && self.src.is_some());
        let rom = self.period == A3 || command;
        let ram = if command { self.core.cm_ram() } else { 0 };
        (bus, sync, rom, ram)
    }

    #[inline(always)]
    fn drive(&mut self, pins: &mut impl Pins) {
        let (bus, sync, rom, ram) = self.levels();
        match bus {
            Some(v) => drive_changed(pins, D, 4, &mut self.shown_d, v as u64, 0xf),
            None => drive_changed(pins, D, 4, &mut self.shown_d, 0, 0),
        }
        drive_changed(pins, SYNC, 1, &mut self.shown_sync, sync as u64, 1);
        drive_changed(pins, CM_ROM, 1, &mut self.shown_rom, rom as u64, 1);
        drive_changed(pins, CM_RAM, 4, &mut self.shown_ram, ram as u64, 0xf);
    }

    fn start(&mut self, pins: &mut impl Pins) {
        self.phases.note(pins, PHI1, PHI2);
        self.drive(pins);
    }

    #[inline(always)]
    fn run(&mut self, pins: &mut impl Pins) {
        match self.phases.edge(pins, PHI1, PHI2) {
            Edge::Start => self.drive(pins),
            Edge::End => {
                self.end_period(pins);
                // Let go of the bus between periods.
                drive_changed(pins, D, 4, &mut self.shown_d, 0, 0);
            }
            Edge::None => {}
        }
    }
}

impl Component for I4004 {
    dls_core::snapshot_by_clone!();
    bit_code!("I4004");

    fn is_timeless(&self) -> bool {
        true
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn idle_edges(&self) -> IdleEdges {
        Phases::idle(PHI2)
    }

    fn clocks_moved(&mut self, _fell: u64, _rose: u64) {
        self.phases.phi2_rose();
    }

    fn type_name(&self) -> &'static str {
        "i4004"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![
            PinSpec { sampled: true, ..PinSpec::inout("d", 4) },
            PinSpec::input("phi1", 1),
            PinSpec::input("phi2", 1),
            PinSpec::output("sync", 1),
            PinSpec::sampled("reset", 1),
            PinSpec::sampled("test", 1),
            PinSpec::output("cm_rom", 1),
            PinSpec::output("cm_ram", 4),
        ]
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(100 * NS)
    }

    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        self.start(ctx);
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        self.run(ctx);
    }
}

impl BitCode for I4004 {
    #[inline]
    fn init_code(&mut self, io: &mut impl PinBits) {
        self.start(&mut Bits(io));
    }

    #[inline(always)]
    fn eval_code(&mut self, io: &mut impl PinBits) {
        self.run(&mut Bits(io));
    }
}
