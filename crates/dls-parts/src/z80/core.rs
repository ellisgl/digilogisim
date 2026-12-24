//! The Z80's registers and what its instructions do to them.

/// The flags' bits. Y and X are copies of bits 5 and 3 of a result, which
/// Zilog does not document.
pub const S: u8 = 0x80;
pub const Z: u8 = 0x40;
pub const Y: u8 = 0x20;
pub const H: u8 = 0x10;
pub const X: u8 = 0x08;
pub const P: u8 = 0x04;
pub const N: u8 = 0x02;
pub const C: u8 = 0x01;

const A: usize = 7;

/// Which register pair HL stands for: a DD or FD prefix makes it IX or IY.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Index {
    #[default]
    Hl,
    Ix,
    Iy,
}

/// The registers, and what else an instruction can see or change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Core {
    /// By the numbers instructions use: B, C, D, E, H, L, then a place
    /// that stands for memory and is not a register, and A.
    pub regs: [u8; 8],
    pub f: u8,
    /// The other set, of the registers and the flags.
    pub alt: [u8; 8],
    pub alt_f: u8,
    pub ix: u16,
    pub iy: u16,
    pub sp: u16,
    pub pc: u16,
    /// The temporary address register, which shows in the Y and X flags
    /// of BIT n,(HL).
    pub wz: u16,
    pub i: u8,
    /// The refresh counter: the low seven bits count.
    pub r: u8,
    pub iff1: bool,
    pub iff2: bool,
    /// The interrupt mode.
    pub im: u8,
    /// The flags, if the last instruction set them, or 0: SCF and CCF
    /// show it.
    pub q: u8,
    set_flags: bool,
}

impl Default for Core {
    fn default() -> Core {
        Core::new()
    }
}

fn parity(v: u8) -> u8 {
    if v.count_ones().is_multiple_of(2) { P } else { 0 }
}

/// S, Z, Y and X as `v` has them.
fn szyx(v: u8) -> u8 {
    v & (S | Y | X) | if v == 0 { Z } else { 0 }
}

fn flag(on: bool, f: u8) -> u8 {
    if on { f } else { 0 }
}

impl Core {
    pub fn new() -> Core {
        Core {
            regs: [0, 0, 0, 0, 0, 0, 0, 0xff],
            f: 0xff,
            alt: [0; 8],
            alt_f: 0,
            ix: 0,
            iy: 0,
            sp: 0xffff,
            pc: 0,
            wz: 0,
            i: 0,
            r: 0,
            iff1: false,
            iff2: false,
            im: 0,
            q: 0,
            set_flags: false,
        }
    }

    /// What RESET does: the other registers are not touched.
    pub fn reset(&mut self) {
        self.regs[A] = 0xff;
        self.f = 0xff;
        self.sp = 0xffff;
        (self.pc, self.wz, self.i, self.r, self.im, self.q) = (0, 0, 0, 0, 0, 0);
        (self.iff1, self.iff2) = (false, false);
    }

    pub fn a(&self) -> u8 {
        self.regs[A]
    }

    pub fn set_a(&mut self, v: u8) {
        self.regs[A] = v;
    }

    /// The flags an instruction leaves.
    fn flags(&mut self, f: u8) {
        self.f = f;
        self.set_flags = true;
    }

    /// The instruction is over.
    pub fn end_instruction(&mut self) {
        self.q = if self.set_flags { self.f } else { 0 };
        self.set_flags = false;
    }

    /// The refresh counter steps.
    pub fn refresh(&mut self) {
        self.r = self.r & 0x80 | self.r.wrapping_add(1) & 0x7f;
    }

    pub fn bc(&self) -> u16 {
        u16::from_be_bytes([self.regs[0], self.regs[1]])
    }

    pub fn de(&self) -> u16 {
        u16::from_be_bytes([self.regs[2], self.regs[3]])
    }

    pub fn hl(&self) -> u16 {
        u16::from_be_bytes([self.regs[4], self.regs[5]])
    }

    /// HL, IX or IY.
    pub fn index(&self, ix: Index) -> u16 {
        match ix {
            Index::Hl => self.hl(),
            Index::Ix => self.ix,
            Index::Iy => self.iy,
        }
    }

    pub fn set_index(&mut self, ix: Index, v: u16) {
        match ix {
            Index::Hl => [self.regs[4], self.regs[5]] = v.to_be_bytes(),
            Index::Ix => self.ix = v,
            Index::Iy => self.iy = v,
        }
    }

    /// Register pair BC, DE, HL (or IX or IY) or SP (0 to 3).
    pub fn pair(&self, p: u8, ix: Index) -> u16 {
        match p & 3 {
            0 => self.bc(),
            1 => self.de(),
            2 => self.index(ix),
            _ => self.sp,
        }
    }

    pub fn set_pair(&mut self, p: u8, ix: Index, v: u16) {
        match p & 3 {
            0 => [self.regs[0], self.regs[1]] = v.to_be_bytes(),
            1 => [self.regs[2], self.regs[3]] = v.to_be_bytes(),
            2 => self.set_index(ix, v),
            _ => self.sp = v,
        }
    }

    /// Register `r`; H and L are the halves of `ix`.
    pub fn reg(&self, r: u8, ix: Index) -> u8 {
        match (r & 7, ix) {
            (4, Index::Ix | Index::Iy) => (self.index(ix) >> 8) as u8,
            (5, Index::Ix | Index::Iy) => self.index(ix) as u8,
            (r, _) => self.regs[r as usize],
        }
    }

    pub fn set_reg(&mut self, r: u8, ix: Index, v: u8) {
        match (r & 7, ix) {
            (4, Index::Ix | Index::Iy) => self.set_index(ix, self.index(ix) & 0xff | (v as u16) << 8),
            (5, Index::Ix | Index::Iy) => self.set_index(ix, self.index(ix) & 0xff00 | v as u16),
            (r, _) => self.regs[r as usize] = v,
        }
    }

    /// EX AF,AF'.
    pub fn exchange_af(&mut self) {
        std::mem::swap(&mut self.regs[A], &mut self.alt[A]);
        std::mem::swap(&mut self.f, &mut self.alt_f);
    }

    /// EXX.
    pub fn exchange(&mut self) {
        for r in 0..6 {
            std::mem::swap(&mut self.regs[r], &mut self.alt[r]);
        }
    }

    /// Whether condition NZ, Z, NC, C, PO, PE, P or M (0 to 7) holds.
    pub fn condition(&self, c: u8) -> bool {
        let f = [Z, C, P, S][(c >> 1 & 3) as usize];
        (self.f & f != 0) == (c & 1 == 1)
    }

    fn add(&mut self, b: u8, c: u8) {
        let a = self.a();
        let sum = a as u16 + b as u16 + c as u16;
        let r = sum as u8;
        self.set_a(r);
        self.flags(szyx(r) | (a ^ b ^ r) & H | ((a ^ r) & (b ^ r) & 0x80) >> 5 | (sum >> 8) as u8);
    }

    /// A - `b` - `c`, and its flags.
    fn sub(&mut self, b: u8, c: u8) -> u8 {
        let a = self.a();
        let (d, borrow) = a.overflowing_sub(b);
        let (r, borrow2) = d.overflowing_sub(c);
        let carry = flag(borrow | borrow2, C);
        self.flags(szyx(r) | (a ^ b ^ r) & H | ((a ^ b) & (a ^ r) & 0x80) >> 5 | N | carry);
        r
    }

    /// ALU operation `op` (ADD, ADC, SUB, SBC, AND, XOR, OR, CP) of the
    /// accumulator and `v`.
    pub fn alu(&mut self, op: u8, v: u8) {
        let c = self.f & C;
        match op & 7 {
            0 => self.add(v, 0),
            1 => self.add(v, c),
            2 => {
                let r = self.sub(v, 0);
                self.set_a(r);
            }
            3 => {
                let r = self.sub(v, c);
                self.set_a(r);
            }
            // CP's Y and X are the operand's.
            7 => {
                self.sub(v, 0);
                self.f = self.f & !(Y | X) | v & (Y | X);
            }
            op => {
                let r = match op {
                    4 => self.a() & v,
                    5 => self.a() ^ v,
                    _ => self.a() | v,
                };
                self.set_a(r);
                self.flags(szyx(r) | parity(r) | flag(op == 4, H));
            }
        }
    }

    pub fn neg(&mut self) {
        let v = self.a();
        self.set_a(0);
        let r = self.sub(v, 0);
        self.set_a(r);
    }

    pub fn inc(&mut self, v: u8) -> u8 {
        let r = v.wrapping_add(1);
        self.flags(self.f & C | szyx(r) | flag(r & 0xf == 0, H) | flag(r == 0x80, P));
        r
    }

    pub fn dec(&mut self, v: u8) -> u8 {
        let r = v.wrapping_sub(1);
        self.flags(self.f & C | szyx(r) | flag(r & 0xf == 0xf, H) | flag(r == 0x7f, P) | N);
        r
    }

    /// ADD HL (or IX or IY): S, Z and P stay.
    pub fn add16(&mut self, ix: Index, v: u16) {
        let a = self.index(ix);
        let (r, carry) = a.overflowing_add(v);
        self.wz = a.wrapping_add(1);
        self.set_index(ix, r);
        let high = (r >> 8) as u8;
        self.flags(self.f & (S | Z | P) | high & (Y | X) | ((a ^ v ^ r) >> 8) as u8 & H | flag(carry, C));
    }

    /// ADC HL and SBC HL.
    pub fn adc16(&mut self, v: u16, subtract: bool) {
        let a = self.hl();
        let c = (self.f & C) as u32;
        // A subtraction adds the complement: its carries are borrows.
        let (b, c) = if subtract { (!v, c ^ 1) } else { (v, c) };
        let sum = a as u32 + b as u32 + c;
        let r = sum as u16;
        self.wz = a.wrapping_add(1);
        self.set_index(Index::Hl, r);
        let high = (r >> 8) as u8;
        let invert = if subtract { H | C } else { 0 };
        let carries = (((a ^ b ^ r) >> 8) as u8 & H | (sum >> 16) as u8) ^ invert;
        let overflow = ((a ^ r) & (b ^ r) & 0x8000) >> 13;
        self.flags(high & (S | Y | X) | flag(r == 0, Z) | carries | overflow as u8 | flag(subtract, N));
    }

    /// RLC, RRC, RL, RR, SLA, SRA, SLL or SRL (0 to 7) of `v`.
    pub fn rotate(&mut self, op: u8, v: u8) -> u8 {
        let (r, carry) = self.shifted(op, v);
        self.flags(szyx(r) | parity(r) | carry);
        r
    }

    fn shifted(&self, op: u8, v: u8) -> (u8, u8) {
        let c = self.f & C;
        let r = match op & 7 {
            0 => v.rotate_left(1),
            1 => v.rotate_right(1),
            2 => v << 1 | c,
            3 => v >> 1 | c << 7,
            4 => v << 1,
            5 => v >> 1 | v & 0x80,
            // Undocumented: a 1 comes in.
            6 => v << 1 | 1,
            _ => v >> 1,
        };
        (r, if op & 1 == 0 { v >> 7 } else { v & 1 })
    }

    /// BIT `b` of `v`; Y and X come from `yx`.
    pub fn bit(&mut self, b: u8, v: u8, yx: u8) {
        let r = v & 1 << b;
        self.flags(self.f & C | r & S | flag(r == 0, Z | P) | H | yx & (Y | X));
    }

    /// RLCA, RRCA, RLA, RRA, DAA, CPL, SCF or CCF (0 to 7).
    pub fn accumulator(&mut self, op: u8) {
        let a = self.a();
        let kept = self.f & (S | Z | P);
        match op & 7 {
            op @ 0..=3 => {
                let (r, carry) = self.shifted(op, a);
                self.set_a(r);
                self.flags(kept | r & (Y | X) | carry);
            }
            4 => {
                let carry = self.f & C != 0 || a > 0x99;
                let low = self.f & H != 0 || a & 0xf > 9;
                let by = flag(low, 0x06) | flag(carry, 0x60);
                let r = if self.f & N != 0 { a.wrapping_sub(by) } else { a.wrapping_add(by) };
                self.set_a(r);
                self.flags(self.f & N | szyx(r) | parity(r) | (a ^ r) & H | flag(carry, C));
            }
            5 => {
                self.set_a(!a);
                self.flags(self.f & (S | Z | P | C) | !a & (Y | X) | H | N);
            }
            op => {
                let c = self.f & C;
                let yx = ((self.q ^ self.f) | a) & (Y | X);
                self.flags(kept | yx | if op == 6 || c == 0 { C } else { H });
            }
        }
    }

    /// The flags of LD A,I and LD A,R.
    pub fn load_ir(&mut self, v: u8) {
        self.set_a(v);
        self.flags(self.f & C | szyx(v) | flag(self.iff2, P));
    }

    /// The flags of IN r,(C) and of RLD and RRD.
    pub fn input(&mut self, v: u8) {
        self.flags(self.f & C | szyx(v) | parity(v));
    }

    /// RLD, or RRD if `right`, with the byte at HL: what goes back there.
    pub fn rotate_digits(&mut self, right: bool, v: u8) -> u8 {
        let a = self.a();
        let (digit, back) = if right { (v & 0xf, a << 4 | v >> 4) } else { (v >> 4, v << 4 | a & 0xf) };
        self.set_a(a & 0xf0 | digit);
        self.input(self.a());
        self.wz = self.hl().wrapping_add(1);
        back
    }

    /// HL or DE one on, or back if `down`.
    fn moved(v: u16, down: bool) -> u16 {
        if down { v.wrapping_sub(1) } else { v.wrapping_add(1) }
    }

    /// LDI and LDD, with the byte moved. True if LDIR or LDDR goes on.
    pub fn block_load(&mut self, down: bool, v: u8) -> bool {
        self.set_index(Index::Hl, Self::moved(self.hl(), down));
        self.set_pair(1, Index::Hl, Self::moved(self.de(), down));
        self.set_pair(0, Index::Hl, self.bc().wrapping_sub(1));
        let n = self.a().wrapping_add(v);
        self.flags(self.f & (S | Z | C) | n << 4 & Y | n & X | flag(self.bc() != 0, P));
        self.bc() != 0
    }

    /// CPI and CPD, with the byte at HL. True if CPIR or CPDR goes on.
    pub fn block_compare(&mut self, down: bool, v: u8) -> bool {
        self.set_index(Index::Hl, Self::moved(self.hl(), down));
        self.set_pair(0, Index::Hl, self.bc().wrapping_sub(1));
        self.wz = Self::moved(self.wz, down);
        let c = self.f & C;
        let r = self.sub(v, 0);
        let n = r.wrapping_sub(self.f >> 4 & 1);
        self.flags(self.f & (S | Z | H) | n << 4 & Y | n & X | flag(self.bc() != 0, P) | N | c);
        self.bc() != 0 && r != 0
    }

    /// The flags of INI, IND, OUTI and OUTD, B having been counted down:
    /// `v` is the byte moved, `other` what the chip adds to it.
    fn block_io(&mut self, v: u8, other: u8) {
        let b = self.regs[0];
        let k = v as u16 + other as u16;
        self.flags(szyx(b) | v >> 6 & N | flag(k > 0xff, H | C) | parity(k as u8 & 7 ^ b));
    }

    /// INI and IND, once the byte is in. True if INIR or INDR goes on.
    pub fn block_in(&mut self, down: bool, v: u8) -> bool {
        self.set_index(Index::Hl, Self::moved(self.hl(), down));
        self.block_io(v, Self::moved(self.regs[1] as u16, down) as u8);
        self.regs[0] != 0
    }

    /// OUTI and OUTD, once the byte is read. True if OTIR or OTDR goes on.
    pub fn block_out(&mut self, down: bool, v: u8) -> bool {
        self.set_index(Index::Hl, Self::moved(self.hl(), down));
        self.block_io(v, self.regs[5]);
        self.regs[0] != 0
    }

    /// A block instruction goes round again: the program counter goes back
    /// to it, which shows in the flags. `v` is the byte an INIR, INDR,
    /// OTIR or OTDR moved.
    pub fn repeat(&mut self, io: Option<u8>) {
        self.pc = self.pc.wrapping_sub(2);
        self.wz = self.pc.wrapping_add(1);
        let mut f = self.f & !(Y | X) | (self.pc >> 8) as u8 & (Y | X);
        if let Some(v) = io {
            let b = self.regs[0];
            let next = match (f & C != 0, v & 0x80 != 0) {
                (false, _) => b,
                (true, true) => b.wrapping_sub(1),
                (true, false) => b.wrapping_add(1),
            };
            if f & C != 0 {
                f = f & !H | (b ^ next) & H;
            }
            f ^= parity(next & 7) ^ P;
        }
        self.flags(f);
    }
}
