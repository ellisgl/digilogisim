//! The 8008's registers and what its instructions do to them.

/// The registers: A, B, C, D, E, H and L (0 to 6, as instructions number
/// them), the four flags, and the stack of eight 14-bit addresses, one of
/// them the program counter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Core {
    pub regs: [u8; 7],
    pub carry: bool,
    pub zero: bool,
    pub sign: bool,
    /// Set when a result has even parity.
    pub parity: bool,
    stack: [u16; 8],
    sp: usize,
}

impl Default for Core {
    fn default() -> Core {
        Core::new()
    }
}

impl Core {
    pub fn new() -> Core {
        Core { regs: [0; 7], carry: false, zero: false, sign: false, parity: false, stack: [0; 8], sp: 0 }
    }

    pub fn pc(&self) -> u16 {
        self.stack[self.sp]
    }

    pub fn set_pc(&mut self, addr: u16) {
        self.stack[self.sp] = addr & 0x3fff;
    }

    /// Goes up a level of the stack, to `target`: the address left below
    /// is where a return comes back to.
    pub fn push(&mut self, target: u16) {
        self.sp = (self.sp + 1) % 8;
        self.set_pc(target);
    }

    /// Goes back down a level.
    pub fn pop(&mut self) {
        self.sp = (self.sp + 7) % 8;
    }

    /// The address in H and L: the low six bits of H, then L.
    pub fn hl(&self) -> u16 {
        ((self.regs[5] as u16 & 0x3f) << 8) | self.regs[6] as u16
    }

    /// Register `r`, numbered as instructions number them; 7, the memory,
    /// is not a register and reads 0.
    pub fn reg(&self, r: u8) -> u8 {
        self.regs.get(r as usize).copied().unwrap_or(0)
    }

    pub fn set_reg(&mut self, r: u8, v: u8) {
        if let Some(reg) = self.regs.get_mut(r as usize) {
            *reg = v;
        }
    }

    /// Sets zero, sign and parity from `v`.
    fn flags(&mut self, v: u8) {
        self.zero = v == 0;
        self.sign = v & 0x80 != 0;
        self.parity = v.count_ones().is_multiple_of(2);
    }

    /// The flags as an INP's T4 shows them: S, Z, P and C in bits 0 to 3.
    pub fn flag_bits(&self) -> u8 {
        self.sign as u8 | (self.zero as u8) << 1 | (self.parity as u8) << 2 | (self.carry as u8) << 3
    }

    /// Whether the condition of a conditional jump, call or return holds:
    /// flag C4 C3 (carry, zero, sign, parity) equal to bit 5 (true or
    /// false).
    pub fn condition(&self, ir: u8) -> bool {
        let flag = match (ir >> 3) & 3 {
            0 => self.carry,
            1 => self.zero,
            2 => self.sign,
            _ => self.parity,
        };
        flag == (ir & 0x20 != 0)
    }

    /// ALU operation `op` (AD, AC, SU, SB, ND, XR, OR, CP) of the
    /// accumulator and `v`. Every flag follows the result; the logic
    /// operations clear the carry, and a subtraction sets it on a borrow.
    pub fn alu(&mut self, op: u8, v: u8) {
        let a = self.regs[0];
        let c = self.carry as u16;
        let (result, carry) = match op & 7 {
            0 => sum(a as u16 + v as u16),
            1 => sum(a as u16 + v as u16 + c),
            2 | 7 => difference(a as u16, v as u16),
            3 => difference(a as u16, v as u16 + c),
            4 => (a & v, false),
            5 => (a ^ v, false),
            _ => (a | v, false),
        };
        self.carry = carry;
        self.flags(result);
        if op & 7 != 7 {
            self.regs[0] = result;
        }
    }

    /// INr: every flag but the carry follows.
    pub fn inc(&mut self, r: u8) {
        let v = self.reg(r).wrapping_add(1);
        self.set_reg(r, v);
        self.flags(v);
    }

    /// DCr.
    pub fn dec(&mut self, r: u8) {
        let v = self.reg(r).wrapping_sub(1);
        self.set_reg(r, v);
        self.flags(v);
    }

    /// RLC, RRC, RAL or RAR (0 to 3): only the carry changes.
    pub fn rotate(&mut self, op: u8) {
        let a = self.regs[0];
        let c = self.carry as u8;
        let (result, carry) = match op {
            0 => (a.rotate_left(1), a & 0x80 != 0),
            1 => (a.rotate_right(1), a & 1 != 0),
            2 => (a << 1 | c, a & 0x80 != 0),
            3 => (a >> 1 | c << 7, a & 1 != 0),
            _ => return,
        };
        self.regs[0] = result;
        self.carry = carry;
    }
}

fn sum(total: u16) -> (u8, bool) {
    (total as u8, total > 0xff)
}

fn difference(a: u16, b: u16) -> (u8, bool) {
    (a.wrapping_sub(b) as u8, b > a)
}
