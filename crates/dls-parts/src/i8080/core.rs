//! The 8080's registers and what its instructions do to them.

/// The registers: B, C, D, E, H, L and A, the flags, the stack pointer,
/// the program counter and the interrupt enable.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Core {
    /// By the numbers instructions use: B, C, D, E, H, L, then a place
    /// that stands for memory and is not a register, and A.
    pub regs: [u8; 8],
    pub sp: u16,
    pub pc: u16,
    pub carry: bool,
    /// Set when a result has even parity.
    pub parity: bool,
    /// The carry out of bit 3, for DAA.
    pub aux: bool,
    pub zero: bool,
    pub sign: bool,
    /// Interrupts are enabled.
    pub ie: bool,
}

const A: usize = 7;

impl Core {
    pub fn new() -> Core {
        Core::default()
    }

    /// What RESET does: nothing but these is touched.
    pub fn reset(&mut self) {
        self.pc = 0;
        self.ie = false;
    }

    pub fn a(&self) -> u8 {
        self.regs[A]
    }

    pub fn set_a(&mut self, v: u8) {
        self.regs[A] = v;
    }

    /// Register pair BC, DE, HL or SP (0 to 3).
    pub fn pair(&self, p: u8) -> u16 {
        match p & 3 {
            3 => self.sp,
            p => {
                let i = p as usize * 2;
                u16::from_be_bytes([self.regs[i], self.regs[i + 1]])
            }
        }
    }

    pub fn set_pair(&mut self, p: u8, v: u16) {
        match p & 3 {
            3 => self.sp = v,
            p => {
                let i = p as usize * 2;
                [self.regs[i], self.regs[i + 1]] = v.to_be_bytes();
            }
        }
    }

    pub fn hl(&self) -> u16 {
        self.pair(2)
    }

    /// The flags as PUSH PSW stores them: S Z 0 AC 0 P 1 C.
    pub fn flags(&self) -> u8 {
        (self.sign as u8) << 7
            | (self.zero as u8) << 6
            | (self.aux as u8) << 4
            | (self.parity as u8) << 2
            | 0b10
            | self.carry as u8
    }

    pub fn set_flags(&mut self, v: u8) {
        self.sign = v & 0x80 != 0;
        self.zero = v & 0x40 != 0;
        self.aux = v & 0x10 != 0;
        self.parity = v & 0x04 != 0;
        self.carry = v & 0x01 != 0;
    }

    /// Whether condition NZ, Z, NC, C, PO, PE, P or M (0 to 7) holds.
    pub fn condition(&self, c: u8) -> bool {
        let flag = match (c >> 1) & 3 {
            0 => self.zero,
            1 => self.carry,
            2 => self.parity,
            _ => self.sign,
        };
        flag == (c & 1 == 1)
    }

    /// Sets zero, sign and parity from `v`.
    fn result(&mut self, v: u8) {
        self.zero = v == 0;
        self.sign = v & 0x80 != 0;
        self.parity = v.count_ones().is_multiple_of(2);
    }

    /// `a` + `b` + `c`, and its carries.
    fn add(&mut self, b: u8, c: bool) -> u8 {
        let a = self.a();
        let sum = a as u16 + b as u16 + c as u16;
        self.aux = (a & 0xf) + (b & 0xf) + c as u8 > 0xf;
        self.carry = sum > 0xff;
        self.result(sum as u8);
        sum as u8
    }

    /// ALU operation `op` (ADD, ADC, SUB, SBB, ANA, XRA, ORA, CMP) of the
    /// accumulator and `v`. A subtraction adds the complement: its
    /// auxiliary carry is that addition's, its carry the borrow.
    pub fn alu(&mut self, op: u8, v: u8) {
        let a = self.a();
        let r = match op & 7 {
            0 => self.add(v, false),
            1 => self.add(v, self.carry),
            2 | 3 | 7 => {
                let borrow = op & 7 == 3 && self.carry;
                let r = self.add(!v, !borrow);
                self.carry = !self.carry;
                r
            }
            logic => {
                let r = match logic {
                    4 => a & v,
                    5 => a ^ v,
                    _ => a | v,
                };
                self.carry = false;
                // On the 8080, ANA's is bit 3 of the operands ORed.
                self.aux = logic == 4 && (a | v) & 8 != 0;
                self.result(r);
                r
            }
        };
        if op & 7 != 7 {
            self.set_a(r);
        }
    }

    /// INR: every flag but the carry follows.
    pub fn inc(&mut self, v: u8) -> u8 {
        let r = v.wrapping_add(1);
        self.aux = r & 0xf == 0;
        self.result(r);
        r
    }

    /// DCR.
    pub fn dec(&mut self, v: u8) -> u8 {
        let r = v.wrapping_sub(1);
        self.aux = r & 0xf != 0xf;
        self.result(r);
        r
    }

    /// DAD: only the carry follows.
    pub fn dad(&mut self, v: u16) {
        let (sum, carry) = self.hl().overflowing_add(v);
        self.set_pair(2, sum);
        self.carry = carry;
    }

    /// RLC, RRC, RAL, RAR, DAA, CMA, STC or CMC (0 to 7).
    pub fn accumulator(&mut self, op: u8) {
        let a = self.a();
        let c = self.carry as u8;
        match op & 7 {
            0 => {
                self.carry = a & 0x80 != 0;
                self.set_a(a.rotate_left(1));
            }
            1 => {
                self.carry = a & 1 != 0;
                self.set_a(a.rotate_right(1));
            }
            2 => {
                self.carry = a & 0x80 != 0;
                self.set_a(a << 1 | c);
            }
            3 => {
                self.carry = a & 1 != 0;
                self.set_a(a >> 1 | c << 7);
            }
            4 => {
                let low = self.aux || a & 0xf > 9;
                let high = self.carry || a > 0x99;
                let r = self.add(low as u8 * 0x06 + high as u8 * 0x60, false);
                self.carry = high;
                self.set_a(r);
            }
            5 => self.set_a(!a),
            6 => self.carry = true,
            _ => self.carry = !self.carry,
        }
    }
}
