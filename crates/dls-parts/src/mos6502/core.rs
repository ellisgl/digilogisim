//! An NMOS 6502 instruction set core with the real chip's bus cycles.
//!
//! [`Core::step`] runs one instruction (or interrupt / reset sequence) and
//! makes exactly the bus accesses the chip makes, in order, one per clock
//! cycle, dummy reads and writes included. That lets the circuit part run
//! it one cycle at a time (see the parent module).
//!
//! Decimal mode follows the NMOS chip, including its N, V and Z flags.
//! Undocumented opcodes act as one-byte, two-cycle `NOP`s, except the `JAM`
//! opcodes, which stop the processor until reset.
//!
//! With [`Core::cmos`] set it is a 65C02 (the WDC W65C02S, with the
//! Rockwell bit instructions): the new instructions and `(zp)` mode,
//! `JMP (ind)` without the page wrap, valid N and Z in decimal mode (one
//! cycle longer), D cleared by interrupts, read-modify-write by reading
//! twice, `WAI` and `STP`, and every other opcode a `NOP` of the chip's
//! length and timing.

/// One bus cycle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// An opcode fetch (the chip raises `SYNC`).
    Fetch(u16),
    Read(u16),
    Write(u16, u8),
}

impl Access {
    pub fn addr(self) -> u16 {
        match self {
            Access::Fetch(a) | Access::Read(a) | Access::Write(a, _) => a,
        }
    }
}

/// What the core is connected to. Each call is one clock cycle.
pub trait Bus {
    /// Performs `access`. Returns the byte read (ignored for writes).
    fn access(&mut self, access: Access) -> u8;
}

pub const FLAG_C: u8 = 0x01;
pub const FLAG_Z: u8 = 0x02;
pub const FLAG_I: u8 = 0x04;
pub const FLAG_D: u8 = 0x08;
pub const FLAG_B: u8 = 0x10;
pub const FLAG_U: u8 = 0x20;
pub const FLAG_V: u8 = 0x40;
pub const FLAG_N: u8 = 0x80;

pub const NMI_VECTOR: u16 = 0xfffa;
pub const RESET_VECTOR: u16 = 0xfffc;
pub const IRQ_VECTOR: u16 = 0xfffe;

/// Registers and the interrupt lines' latched state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Core {
    pub a: u8,
    pub x: u8,
    pub y: u8,
    pub s: u8,
    pub p: u8,
    pub pc: u16,
    /// Run the reset sequence next.
    pub reset: bool,
    /// An NMI edge was seen and not yet serviced.
    pub nmi: bool,
    /// The IRQ line is active (low).
    pub irq: bool,
    /// Stopped by a `JAM` opcode (or the 65C02's `STP`).
    pub jammed: bool,
    /// A 65C02 rather than an NMOS 6502.
    pub cmos: bool,
    /// Waiting for an interrupt after a 65C02 `WAI`.
    pub waiting: bool,
}

impl Default for Core {
    fn default() -> Core {
        Core::new()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Imm,
    Zp,
    ZpX,
    ZpY,
    Abs,
    AbsX,
    AbsY,
    IndX,
    IndY,
    /// The 65C02's `(zp)`.
    ZpInd,
}

/// How an instruction uses its operand.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Read,
    Write,
    Modify,
    /// A shift or rotate: on the 65C02, `abs,X` takes the extra cycle
    /// only when it crosses a page.
    Shift,
}

impl Core {
    /// A core that runs the reset sequence first.
    pub fn new() -> Core {
        Core {
            a: 0,
            x: 0,
            y: 0,
            s: 0xfd,
            p: FLAG_U | FLAG_I,
            pc: 0,
            reset: true,
            nmi: false,
            irq: false,
            jammed: false,
            cmos: false,
            waiting: false,
        }
    }

    /// A 65C02 that runs the reset sequence first.
    pub fn cmos() -> Core {
        Core { cmos: true, ..Core::new() }
    }

    fn set_nz(&mut self, v: u8) {
        self.p = (self.p & !(FLAG_N | FLAG_Z)) | (v & FLAG_N) | if v == 0 { FLAG_Z } else { 0 };
    }

    fn flag(&self, f: u8) -> bool {
        self.p & f != 0
    }

    fn set_flag(&mut self, f: u8, on: bool) {
        if on {
            self.p |= f;
        } else {
            self.p &= !f;
        }
    }

    fn read_pc<B: Bus>(&mut self, bus: &mut B) -> u8 {
        let v = bus.access(Access::Read(self.pc));
        self.pc = self.pc.wrapping_add(1);
        v
    }

    fn push<B: Bus>(&mut self, bus: &mut B, v: u8) {
        bus.access(Access::Write(0x100 | self.s as u16, v));
        self.s = self.s.wrapping_sub(1);
    }

    fn pull<B: Bus>(&mut self, bus: &mut B) -> u8 {
        self.s = self.s.wrapping_add(1);
        bus.access(Access::Read(0x100 | self.s as u16))
    }

    /// Runs one instruction, or a pending reset or interrupt.
    pub fn step<B: Bus>(&mut self, bus: &mut B) {
        if self.reset {
            self.interrupt(bus, RESET_VECTOR, false, true);
            self.reset = false;
            self.nmi = false;
            self.jammed = false;
            self.waiting = false;
            return;
        }
        if self.waiting {
            // WAI: idle until an interrupt line is active, then go on (to
            // the handler, unless IRQ is masked).
            if !(self.nmi || self.irq) {
                bus.access(Access::Read(self.pc));
                return;
            }
            self.waiting = false;
        }
        if self.jammed {
            // The address bus stays put while the chip is stuck.
            bus.access(Access::Read(self.pc));
            return;
        }
        let opcode = bus.access(Access::Fetch(self.pc));
        if self.nmi {
            self.nmi = false;
            self.interrupt(bus, NMI_VECTOR, false, false);
            return;
        }
        if self.irq && !self.flag(FLAG_I) {
            self.interrupt(bus, IRQ_VECTOR, false, false);
            return;
        }
        self.pc = self.pc.wrapping_add(1);
        self.execute(bus, opcode);
    }

    /// The sequence shared by BRK, IRQ, NMI and reset, after the opcode
    /// fetch. Reset reads where the others push.
    fn interrupt<B: Bus>(&mut self, bus: &mut B, vector: u16, brk: bool, reset: bool) {
        if reset {
            bus.access(Access::Fetch(self.pc));
        }
        bus.access(Access::Read(self.pc));
        if brk {
            self.pc = self.pc.wrapping_add(1); // skip the padding byte
        }
        let p = ((self.p | FLAG_U) & !FLAG_B) | if brk { FLAG_B } else { 0 };
        for v in [(self.pc >> 8) as u8, self.pc as u8, p] {
            if reset {
                bus.access(Access::Read(0x100 | self.s as u16));
                self.s = self.s.wrapping_sub(1);
            } else {
                self.push(bus, v);
            }
        }
        self.p |= FLAG_I;
        if self.cmos {
            self.p &= !FLAG_D;
        }
        let lo = bus.access(Access::Read(vector));
        let hi = bus.access(Access::Read(vector + 1));
        self.pc = u16::from_le_bytes([lo, hi]);
    }

    /// Works out an operand address, making the chip's bus cycles up to
    /// (not including) the access to the operand itself.
    fn address<B: Bus>(&mut self, bus: &mut B, mode: Mode, kind: Kind) -> u16 {
        // Indexed modes: a dummy read at the un-carried address when the
        // index crosses a page, or always for writes and read-modify-write.
        // The 65C02 reads the instruction's last byte instead, and skips
        // the extra cycle of a shift that stays in its page.
        let cmos = self.cmos;
        let last = self.pc.wrapping_add(match mode {
            Mode::Abs | Mode::AbsX | Mode::AbsY => 1,
            _ => 0,
        });
        let indexed = |bus: &mut B, base: u16, index: u8| -> u16 {
            let addr = base.wrapping_add(index as u16);
            let crossed = addr & 0xff00 != base & 0xff00;
            let read = kind == Kind::Read || (cmos && kind == Kind::Shift);
            if !read || crossed {
                let dummy = if cmos { last } else { (base & 0xff00) | (addr & 0x00ff) };
                bus.access(Access::Read(dummy));
            }
            addr
        };
        match mode {
            Mode::Imm => {
                let addr = self.pc;
                self.pc = self.pc.wrapping_add(1);
                addr
            }
            Mode::Zp => self.read_pc(bus) as u16,
            Mode::ZpX | Mode::ZpY => {
                let base = self.read_pc(bus);
                bus.access(Access::Read(base as u16));
                let index = if mode == Mode::ZpX { self.x } else { self.y };
                base.wrapping_add(index) as u16
            }
            Mode::Abs => {
                let lo = self.read_pc(bus);
                let hi = self.read_pc(bus);
                u16::from_le_bytes([lo, hi])
            }
            Mode::AbsX | Mode::AbsY => {
                let lo = self.read_pc(bus);
                let hi = self.read_pc(bus);
                let index = if mode == Mode::AbsX { self.x } else { self.y };
                indexed(bus, u16::from_le_bytes([lo, hi]), index)
            }
            Mode::IndX => {
                let ptr = self.read_pc(bus);
                bus.access(Access::Read(ptr as u16));
                let ptr = ptr.wrapping_add(self.x);
                let lo = bus.access(Access::Read(ptr as u16));
                let hi = bus.access(Access::Read(ptr.wrapping_add(1) as u16));
                u16::from_le_bytes([lo, hi])
            }
            Mode::IndY => {
                let ptr = self.read_pc(bus);
                let lo = bus.access(Access::Read(ptr as u16));
                let hi = bus.access(Access::Read(ptr.wrapping_add(1) as u16));
                indexed(bus, u16::from_le_bytes([lo, hi]), self.y)
            }
            Mode::ZpInd => {
                let ptr = self.read_pc(bus);
                let lo = bus.access(Access::Read(ptr as u16));
                let hi = bus.access(Access::Read(ptr.wrapping_add(1) as u16));
                u16::from_le_bytes([lo, hi])
            }
        }
    }

    fn load<B: Bus>(&mut self, bus: &mut B, mode: Mode) -> u8 {
        let addr = self.address(bus, mode, Kind::Read);
        bus.access(Access::Read(addr))
    }

    fn store<B: Bus>(&mut self, bus: &mut B, mode: Mode, v: u8) {
        let addr = self.address(bus, mode, Kind::Write);
        bus.access(Access::Write(addr, v));
    }

    /// Read-modify-write: the NMOS chip writes the old value back before
    /// the new one; the 65C02 reads it twice.
    fn modify<B: Bus>(&mut self, bus: &mut B, kind: Kind, mode: Mode, f: fn(&mut Core, u8) -> u8) {
        let addr = self.address(bus, mode, kind);
        let old = bus.access(Access::Read(addr));
        if self.cmos {
            bus.access(Access::Read(addr));
        } else {
            bus.access(Access::Write(addr, old));
        }
        let new = f(self, old);
        bus.access(Access::Write(addr, new));
    }

    /// Accumulator mode of a shift or rotate.
    fn modify_a<B: Bus>(&mut self, bus: &mut B, f: fn(&mut Core, u8) -> u8) {
        bus.access(Access::Read(self.pc));
        self.a = f(self, self.a);
    }

    /// A two-cycle instruction with no operand.
    fn implied<B: Bus>(&mut self, bus: &mut B, f: impl FnOnce(&mut Core)) {
        bus.access(Access::Read(self.pc));
        f(self);
    }

    fn branch<B: Bus>(&mut self, bus: &mut B, taken: bool) {
        let offset = self.read_pc(bus) as i8;
        if !taken {
            return;
        }
        bus.access(Access::Read(self.pc));
        let target = self.pc.wrapping_add(offset as u16);
        if target & 0xff00 != self.pc & 0xff00 {
            bus.access(Access::Read((self.pc & 0xff00) | (target & 0x00ff)));
        }
        self.pc = target;
    }

    fn compare(&mut self, reg: u8, v: u8) {
        let (r, borrow) = reg.overflowing_sub(v);
        self.set_nz(r);
        self.set_flag(FLAG_C, !borrow);
    }

    fn adc(&mut self, v: u8) {
        let a = self.a;
        let c = self.p & FLAG_C;
        let binary = a as u16 + v as u16 + c as u16;
        if !self.flag(FLAG_D) {
            let r = binary as u8;
            self.set_flag(FLAG_C, binary > 0xff);
            self.set_flag(FLAG_V, (a ^ r) & (v ^ r) & 0x80 != 0);
            self.set_nz(r);
            self.a = r;
            return;
        }
        // NMOS decimal mode: Z from the binary sum, N and V from the sum
        // before the high digit is adjusted.
        let mut lo = (a & 0x0f) as i16 + (v & 0x0f) as i16 + c as i16;
        if lo >= 0x0a {
            lo = ((lo + 0x06) & 0x0f) + 0x10;
        }
        let mut sum = (a & 0xf0) as i16 + (v & 0xf0) as i16 + lo;
        let signed = (a & 0xf0) as i8 as i16 + (v & 0xf0) as i8 as i16 + lo;
        self.set_flag(FLAG_N, sum & 0x80 != 0);
        self.set_flag(FLAG_V, !(-128..=127).contains(&signed));
        self.set_flag(FLAG_Z, binary as u8 == 0);
        if sum >= 0xa0 {
            sum += 0x60;
        }
        self.set_flag(FLAG_C, sum >= 0x100);
        self.a = sum as u8;
    }

    fn sbc(&mut self, v: u8) {
        let a = self.a;
        let borrow = 1 - (self.p & FLAG_C) as i16;
        let binary = a as i16 - v as i16 - borrow;
        let r = binary as u8;
        // Flags are the binary ones, in decimal mode too.
        self.set_flag(FLAG_C, binary >= 0);
        self.set_flag(FLAG_V, (a ^ v) & (a ^ r) & 0x80 != 0);
        self.set_nz(r);
        if !self.flag(FLAG_D) {
            self.a = r;
            return;
        }
        let mut lo = (a & 0x0f) as i16 - (v & 0x0f) as i16 - borrow;
        if lo < 0 {
            lo = ((lo - 0x06) & 0x0f) - 0x10;
        }
        let mut diff = (a & 0xf0) as i16 - (v & 0xf0) as i16 + lo;
        if diff < 0 {
            diff -= 0x60;
        }
        self.a = diff as u8;
    }

    fn asl(&mut self, v: u8) -> u8 {
        self.set_flag(FLAG_C, v & 0x80 != 0);
        let r = v << 1;
        self.set_nz(r);
        r
    }

    fn lsr(&mut self, v: u8) -> u8 {
        self.set_flag(FLAG_C, v & 1 != 0);
        let r = v >> 1;
        self.set_nz(r);
        r
    }

    fn rol(&mut self, v: u8) -> u8 {
        let r = (v << 1) | (self.p & FLAG_C);
        self.set_flag(FLAG_C, v & 0x80 != 0);
        self.set_nz(r);
        r
    }

    fn ror(&mut self, v: u8) -> u8 {
        let r = (v >> 1) | ((self.p & FLAG_C) << 7);
        self.set_flag(FLAG_C, v & 1 != 0);
        self.set_nz(r);
        r
    }

    fn inc(&mut self, v: u8) -> u8 {
        let r = v.wrapping_add(1);
        self.set_nz(r);
        r
    }

    fn dec(&mut self, v: u8) -> u8 {
        let r = v.wrapping_sub(1);
        self.set_nz(r);
        r
    }

    fn bit(&mut self, v: u8) {
        self.p = (self.p & !(FLAG_N | FLAG_V | FLAG_Z))
            | (v & (FLAG_N | FLAG_V))
            | if self.a & v == 0 { FLAG_Z } else { 0 };
    }

    /// The addressing mode of the ALU group (`ORA`, `AND`, `EOR`, `ADC`,
    /// `STA`, `LDA`, `CMP`, `SBC`) from opcode bits 2..4.
    fn group1_mode(opcode: u8) -> Mode {
        match (opcode >> 2) & 7 {
            0 => Mode::IndX,
            1 => Mode::Zp,
            2 => Mode::Imm,
            3 => Mode::Abs,
            4 => Mode::IndY,
            5 => Mode::ZpX,
            6 => Mode::AbsY,
            _ => Mode::AbsX,
        }
    }

    /// The addressing mode of `CPX` / `CPY`.
    fn compare_mode(opcode: u8) -> Mode {
        match opcode & 0x0c {
            0x00 => Mode::Imm,
            0x04 => Mode::Zp,
            _ => Mode::Abs,
        }
    }

    /// The ALU group (`ORA`, `AND`, `EOR`, `ADC`, `STA`, `LDA`, `CMP`,
    /// `SBC`, from opcode bits 5..7) in an addressing mode.
    fn alu<B: Bus>(&mut self, bus: &mut B, op: u8, mode: Mode) {
        match op {
            0 => {
                let v = self.load(bus, mode);
                self.a |= v;
                self.set_nz(self.a);
            }
            1 => {
                let v = self.load(bus, mode);
                self.a &= v;
                self.set_nz(self.a);
            }
            2 => {
                let v = self.load(bus, mode);
                self.a ^= v;
                self.set_nz(self.a);
            }
            3 | 7 => {
                let v = self.load(bus, mode);
                if op == 3 {
                    self.adc(v);
                } else {
                    self.sbc(v);
                }
                if self.cmos && self.flag(FLAG_D) {
                    // The 65C02 takes a cycle to make N and Z valid.
                    bus.access(Access::Read(self.pc));
                    self.set_nz(self.a);
                }
            }
            4 if mode == Mode::Imm => {
                self.load(bus, mode); // undocumented NOP #imm
            }
            4 => self.store(bus, mode, self.a),
            5 => {
                let v = self.load(bus, mode);
                self.a = v;
                self.set_nz(v);
            }
            _ => {
                let v = self.load(bus, mode);
                self.compare(self.a, v);
            }
        }
    }

    fn tsb(&mut self, v: u8) -> u8 {
        self.set_flag(FLAG_Z, self.a & v == 0);
        v | self.a
    }

    fn trb(&mut self, v: u8) -> u8 {
        self.set_flag(FLAG_Z, self.a & v == 0);
        v & !self.a
    }

    /// The 65C02's own instructions and timings. Returns false for the
    /// ones it shares with the NMOS chip.
    fn execute_cmos<B: Bus>(&mut self, bus: &mut B, opcode: u8) -> bool {
        use Mode::*;
        match opcode {
            // (zp) mode of the ALU group.
            0x12 | 0x32 | 0x52 | 0x72 | 0x92 | 0xb2 | 0xd2 | 0xf2 => self.alu(bus, opcode >> 5, ZpInd),
            0x89 => {
                // BIT #imm sets only Z.
                let v = self.load(bus, Imm);
                self.set_flag(FLAG_Z, self.a & v == 0);
            }
            0x34 | 0x3c => {
                let v = self.load(bus, if opcode == 0x34 { ZpX } else { AbsX });
                self.bit(v);
            }
            0x80 => self.branch(bus, true),
            0x1a => self.implied(bus, |c| {
                c.a = c.a.wrapping_add(1);
                c.set_nz(c.a)
            }),
            0x3a => self.implied(bus, |c| {
                c.a = c.a.wrapping_sub(1);
                c.set_nz(c.a)
            }),
            0xda | 0x5a => {
                bus.access(Access::Read(self.pc));
                self.push(bus, if opcode == 0xda { self.x } else { self.y });
            }
            0xfa | 0x7a => {
                bus.access(Access::Read(self.pc));
                bus.access(Access::Read(0x100 | self.s as u16));
                let v = self.pull(bus);
                self.set_nz(v);
                if opcode == 0xfa {
                    self.x = v;
                } else {
                    self.y = v;
                }
            }
            0x64 => self.store(bus, Zp, 0),
            0x74 => self.store(bus, ZpX, 0),
            0x9c => self.store(bus, Abs, 0),
            0x9e => self.store(bus, AbsX, 0),
            0x04 => self.modify(bus, Kind::Modify, Zp, Core::tsb),
            0x0c => self.modify(bus, Kind::Modify, Abs, Core::tsb),
            0x14 => self.modify(bus, Kind::Modify, Zp, Core::trb),
            0x1c => self.modify(bus, Kind::Modify, Abs, Core::trb),
            0x6c | 0x7c => {
                // JMP (abs) and JMP (abs,X), carrying into the next page.
                let lo = self.read_pc(bus);
                let hi = self.read_pc(bus);
                bus.access(Access::Read(self.pc.wrapping_sub(1)));
                let index = if opcode == 0x7c { self.x } else { 0 };
                let ptr = u16::from_le_bytes([lo, hi]).wrapping_add(index as u16);
                let lo2 = bus.access(Access::Read(ptr));
                let hi2 = bus.access(Access::Read(ptr.wrapping_add(1)));
                self.pc = u16::from_le_bytes([lo2, hi2]);
            }
            0xcb | 0xdb => {
                // WAI, STP.
                bus.access(Access::Read(self.pc));
                bus.access(Access::Read(self.pc));
                if opcode == 0xcb {
                    self.waiting = true;
                } else {
                    self.jammed = true;
                }
            }
            _ if opcode & 0x0f == 0x07 => {
                // RMB0..7, SMB0..7.
                let bit = 1u8 << ((opcode >> 4) & 7);
                let addr = self.read_pc(bus) as u16;
                let v = bus.access(Access::Read(addr));
                bus.access(Access::Read(addr));
                let v = if opcode & 0x80 != 0 { v | bit } else { v & !bit };
                bus.access(Access::Write(addr, v));
            }
            _ if opcode & 0x0f == 0x0f => {
                // BBR0..7, BBS0..7.
                let bit = 1u8 << ((opcode >> 4) & 7);
                let addr = self.read_pc(bus) as u16;
                let v = bus.access(Access::Read(addr));
                bus.access(Access::Read(addr));
                let set = v & bit != 0;
                self.branch(bus, set == (opcode & 0x80 != 0));
            }
            // NOPs: two bytes, two cycles.
            0x02 | 0x22 | 0x42 | 0x62 | 0x82 | 0xc2 | 0xe2 => {
                self.read_pc(bus);
            }
            0x44 => {
                self.load(bus, Zp);
            }
            0x54 | 0xd4 | 0xf4 => {
                self.load(bus, ZpX);
            }
            0xdc | 0xfc => {
                self.load(bus, Abs);
            }
            0x5c => {
                // Eight cycles, reading at the top of memory.
                let lo = self.read_pc(bus);
                self.read_pc(bus);
                for _ in 0..5 {
                    bus.access(Access::Read(u16::from_le_bytes([lo, 0xff])));
                }
            }
            // The rest of columns 3 and B: one byte, one cycle.
            _ if opcode & 0x07 == 0x03 => {}
            _ => return false,
        }
        true
    }

    fn execute<B: Bus>(&mut self, bus: &mut B, opcode: u8) {
        use Mode::*;
        if self.cmos && self.execute_cmos(bus, opcode) {
            return;
        }
        // INC and DEC, or a shift or rotate.
        let rmw = if opcode & 0xc0 == 0xc0 { Kind::Modify } else { Kind::Shift };
        // The ALU group: opcodes ending in binary 01.
        if opcode & 3 == 1 {
            self.alu(bus, opcode >> 5, Core::group1_mode(opcode));
            return;
        }
        match opcode {
            // Shifts and rotates.
            0x0a => self.modify_a(bus, Core::asl),
            0x4a => self.modify_a(bus, Core::lsr),
            0x2a => self.modify_a(bus, Core::rol),
            0x6a => self.modify_a(bus, Core::ror),
            0x06 => self.modify(bus, rmw, Zp, Core::asl),
            0x16 => self.modify(bus, rmw, ZpX, Core::asl),
            0x0e => self.modify(bus, rmw, Abs, Core::asl),
            0x1e => self.modify(bus, rmw, AbsX, Core::asl),
            0x46 => self.modify(bus, rmw, Zp, Core::lsr),
            0x56 => self.modify(bus, rmw, ZpX, Core::lsr),
            0x4e => self.modify(bus, rmw, Abs, Core::lsr),
            0x5e => self.modify(bus, rmw, AbsX, Core::lsr),
            0x26 => self.modify(bus, rmw, Zp, Core::rol),
            0x36 => self.modify(bus, rmw, ZpX, Core::rol),
            0x2e => self.modify(bus, rmw, Abs, Core::rol),
            0x3e => self.modify(bus, rmw, AbsX, Core::rol),
            0x66 => self.modify(bus, rmw, Zp, Core::ror),
            0x76 => self.modify(bus, rmw, ZpX, Core::ror),
            0x6e => self.modify(bus, rmw, Abs, Core::ror),
            0x7e => self.modify(bus, rmw, AbsX, Core::ror),
            0xe6 => self.modify(bus, rmw, Zp, Core::inc),
            0xf6 => self.modify(bus, rmw, ZpX, Core::inc),
            0xee => self.modify(bus, rmw, Abs, Core::inc),
            0xfe => self.modify(bus, rmw, AbsX, Core::inc),
            0xc6 => self.modify(bus, rmw, Zp, Core::dec),
            0xd6 => self.modify(bus, rmw, ZpX, Core::dec),
            0xce => self.modify(bus, rmw, Abs, Core::dec),
            0xde => self.modify(bus, rmw, AbsX, Core::dec),

            // Loads and stores of X and Y.
            0xa2 | 0xa6 | 0xb6 | 0xae | 0xbe => {
                let mode = match opcode {
                    0xa2 => Imm,
                    0xa6 => Zp,
                    0xb6 => ZpY,
                    0xae => Abs,
                    _ => AbsY,
                };
                self.x = self.load(bus, mode);
                self.set_nz(self.x);
            }
            0xa0 | 0xa4 | 0xb4 | 0xac | 0xbc => {
                let mode = match opcode {
                    0xa0 => Imm,
                    0xa4 => Zp,
                    0xb4 => ZpX,
                    0xac => Abs,
                    _ => AbsX,
                };
                self.y = self.load(bus, mode);
                self.set_nz(self.y);
            }
            0x86 => self.store(bus, Zp, self.x),
            0x96 => self.store(bus, ZpY, self.x),
            0x8e => self.store(bus, Abs, self.x),
            0x84 => self.store(bus, Zp, self.y),
            0x94 => self.store(bus, ZpX, self.y),
            0x8c => self.store(bus, Abs, self.y),

            // Compares of X and Y, and BIT.
            0xe0 | 0xe4 | 0xec => {
                let v = self.load(bus, Core::compare_mode(opcode));
                self.compare(self.x, v);
            }
            0xc0 | 0xc4 | 0xcc => {
                let v = self.load(bus, Core::compare_mode(opcode));
                self.compare(self.y, v);
            }
            0x24 => {
                let v = self.load(bus, Zp);
                self.bit(v);
            }
            0x2c => {
                let v = self.load(bus, Abs);
                self.bit(v);
            }

            // Branches.
            0x10 => self.branch(bus, !self.flag(FLAG_N)),
            0x30 => self.branch(bus, self.flag(FLAG_N)),
            0x50 => self.branch(bus, !self.flag(FLAG_V)),
            0x70 => self.branch(bus, self.flag(FLAG_V)),
            0x90 => self.branch(bus, !self.flag(FLAG_C)),
            0xb0 => self.branch(bus, self.flag(FLAG_C)),
            0xd0 => self.branch(bus, !self.flag(FLAG_Z)),
            0xf0 => self.branch(bus, self.flag(FLAG_Z)),

            // Jumps, calls and returns.
            0x4c => {
                let lo = self.read_pc(bus);
                let hi = bus.access(Access::Read(self.pc));
                self.pc = u16::from_le_bytes([lo, hi]);
            }
            0x6c => {
                let lo = self.read_pc(bus);
                let hi = self.read_pc(bus);
                // The pointer's high byte is read without carrying into
                // its page, as on the real chip.
                let lo2 = bus.access(Access::Read(u16::from_le_bytes([lo, hi])));
                let hi2 = bus.access(Access::Read(u16::from_le_bytes([lo.wrapping_add(1), hi])));
                self.pc = u16::from_le_bytes([lo2, hi2]);
            }
            0x20 => {
                let lo = self.read_pc(bus);
                bus.access(Access::Read(0x100 | self.s as u16));
                self.push(bus, (self.pc >> 8) as u8);
                self.push(bus, self.pc as u8);
                let hi = bus.access(Access::Read(self.pc));
                self.pc = u16::from_le_bytes([lo, hi]);
            }
            0x60 => {
                bus.access(Access::Read(self.pc));
                bus.access(Access::Read(0x100 | self.s as u16));
                let lo = self.pull(bus);
                let hi = self.pull(bus);
                self.pc = u16::from_le_bytes([lo, hi]);
                bus.access(Access::Read(self.pc));
                self.pc = self.pc.wrapping_add(1);
            }
            0x40 => {
                bus.access(Access::Read(self.pc));
                bus.access(Access::Read(0x100 | self.s as u16));
                self.p = (self.pull(bus) | FLAG_U) & !FLAG_B;
                let lo = self.pull(bus);
                let hi = self.pull(bus);
                self.pc = u16::from_le_bytes([lo, hi]);
            }
            0x00 => self.interrupt(bus, IRQ_VECTOR, true, false),

            // Stack.
            0x48 => {
                bus.access(Access::Read(self.pc));
                self.push(bus, self.a);
            }
            0x08 => {
                bus.access(Access::Read(self.pc));
                self.push(bus, self.p | FLAG_B | FLAG_U);
            }
            0x68 => {
                bus.access(Access::Read(self.pc));
                bus.access(Access::Read(0x100 | self.s as u16));
                self.a = self.pull(bus);
                self.set_nz(self.a);
            }
            0x28 => {
                bus.access(Access::Read(self.pc));
                bus.access(Access::Read(0x100 | self.s as u16));
                self.p = (self.pull(bus) | FLAG_U) & !FLAG_B;
            }

            // Register transfers, increments and flags.
            0xaa => self.implied(bus, |c| {
                c.x = c.a;
                c.set_nz(c.x)
            }),
            0xa8 => self.implied(bus, |c| {
                c.y = c.a;
                c.set_nz(c.y)
            }),
            0x8a => self.implied(bus, |c| {
                c.a = c.x;
                c.set_nz(c.a)
            }),
            0x98 => self.implied(bus, |c| {
                c.a = c.y;
                c.set_nz(c.a)
            }),
            0xba => self.implied(bus, |c| {
                c.x = c.s;
                c.set_nz(c.x)
            }),
            0x9a => self.implied(bus, |c| c.s = c.x),
            0xe8 => self.implied(bus, |c| {
                c.x = c.x.wrapping_add(1);
                c.set_nz(c.x)
            }),
            0xc8 => self.implied(bus, |c| {
                c.y = c.y.wrapping_add(1);
                c.set_nz(c.y)
            }),
            0xca => self.implied(bus, |c| {
                c.x = c.x.wrapping_sub(1);
                c.set_nz(c.x)
            }),
            0x88 => self.implied(bus, |c| {
                c.y = c.y.wrapping_sub(1);
                c.set_nz(c.y)
            }),
            0x18 => self.implied(bus, |c| c.set_flag(FLAG_C, false)),
            0x38 => self.implied(bus, |c| c.set_flag(FLAG_C, true)),
            0x58 => self.implied(bus, |c| c.set_flag(FLAG_I, false)),
            0x78 => self.implied(bus, |c| c.set_flag(FLAG_I, true)),
            0xb8 => self.implied(bus, |c| c.set_flag(FLAG_V, false)),
            0xd8 => self.implied(bus, |c| c.set_flag(FLAG_D, false)),
            0xf8 => self.implied(bus, |c| c.set_flag(FLAG_D, true)),
            0xea => self.implied(bus, |_| {}),

            // JAM: the chip locks up until reset.
            0x02 | 0x12 | 0x22 | 0x32 | 0x42 | 0x52 | 0x62 | 0x72 | 0x92 | 0xb2 | 0xd2 | 0xf2 => {
                bus.access(Access::Read(self.pc));
                self.jammed = true;
            }

            // Other undocumented opcodes.
            _ => self.implied(bus, |_| {}),
        }
    }
}
