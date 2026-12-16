//! An RCA CDP1802 (COSMAC) instruction set core, a machine cycle at a time.
//!
//! The 1802 divides its work into machine cycles of eight clock pulses,
//! and every cycle puts an address on the bus whether or not it touches
//! memory. [`Core::step`] runs exactly one of those cycles and makes at
//! most one bus access, so the circuit part around it can drive the
//! address, the timing pulses and the memory strobes for eight clocks and
//! then hand over the byte (see the parent module).
//!
//! An instruction is a fetch cycle and one execute cycle, except the long
//! branches and skips, which take two execute cycles. Interrupts and DMA
//! are cycles of their own, asked for from outside: see [`Core::dma_in`],
//! [`Core::dma_out`] and [`Core::interrupt`].
//!
//! The processor has sixteen 16-bit registers and no stack of its own.
//! `P` says which register is the program counter and `X` which is the
//! data pointer, so a program moves between routines by changing `P`
//! rather than by calling.

/// What a machine cycle does on the bus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// The fetch cycle: reads the opcode at `M(R(P))`.
    Fetch(u16),
    /// A memory read: the chip holds `MRD` low and memory drives the bus.
    Read(u16),
    /// A memory write: the chip holds `MWR` low and drives the byte.
    Write(u16, u8),
    /// A cycle that drives an address and touches no memory: `MRD` and
    /// `MWR` both stay high. The register instructions, the shifts, `SEQ`,
    /// `REQ` and the skips spend their execute cycle this way.
    ///
    /// The address is `R(N)` where the instruction names a register and
    /// `R(P)` otherwise. Nothing latches it, since neither strobe goes
    /// low, so it matters only to anyone watching the address bus.
    Address(u16),
    /// `OUT N`: memory drives the bus, as for a read, and the N lines
    /// carry 1 to 7 so that an output device takes the byte.
    Out(u16, u8),
    /// `INP N`: an input device drives the bus and the N lines carry 1 to
    /// 7. The byte goes to `D` and, because `MWR` is low, to memory.
    In(u16, u8),
}

impl Access {
    /// The address the cycle drives.
    pub fn addr(self) -> u16 {
        match self {
            Access::Fetch(a)
            | Access::Read(a)
            | Access::Write(a, _)
            | Access::Address(a)
            | Access::Out(a, _)
            | Access::In(a, _) => a,
        }
    }

    /// What the N lines carry: 0 unless this is an I/O cycle.
    pub fn n_lines(self) -> u8 {
        match self {
            Access::Out(_, n) | Access::In(_, n) => n,
            _ => 0,
        }
    }

    /// True while `MRD` is low: memory is being read onto the bus.
    pub fn reads_memory(self) -> bool {
        matches!(self, Access::Fetch(_) | Access::Read(_) | Access::Out(..))
    }

    /// True while `MWR` is low: the bus is being written to memory.
    pub fn writes_memory(self) -> bool {
        matches!(self, Access::Write(..) | Access::In(..))
    }
}

/// What the core is wired to. Each call is one machine cycle.
pub trait Bus {
    /// Performs `access` and returns the byte on the bus, which is
    /// ignored for a write.
    fn access(&mut self, access: Access) -> u8;
}

/// The state code the chip puts on `SC1`, `SC0`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// S0, fetch.
    Fetch = 0,
    /// S1, execute.
    Execute = 1,
    /// S2, a DMA cycle.
    Dma = 2,
    /// S3, the interrupt cycle.
    Interrupt = 3,
}

/// Which machine cycle the core runs next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// The one cycle the chip takes to settle after `CLEAR` is released.
    Init,
    /// Fetch the next opcode.
    Fetch,
    /// The execute cycle of the instruction in `i` and `n`.
    Execute,
    /// The second execute cycle, which only the long branches and skips
    /// (`I = C`) take.
    LongExecute,
}

/// The processor's registers.
///
/// `r`, `d`, `df`, `p`, `x`, `t`, `ie` and `q` are the programmer's
/// state; `i` and `n` hold the instruction being executed, as the chip's
/// own I and N registers do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Core {
    /// The sixteen scratchpad registers.
    pub r: [u16; 16],
    /// The data register, which is the accumulator.
    pub d: u8,
    /// The data flag: the carry or borrow out of the last arithmetic.
    pub df: bool,
    /// Which register is the program counter.
    pub p: u8,
    /// Which register points at data.
    pub x: u8,
    /// Holds the old `X` and `P` across an interrupt.
    pub t: u8,
    /// Interrupts are allowed.
    pub ie: bool,
    /// The output flip-flop, which drives the `Q` pin.
    pub q: bool,
    /// The high nibble of the instruction being executed.
    pub i: u8,
    /// Its low nibble.
    pub n: u8,
    /// Stopped by `IDL`, waiting for an interrupt or a DMA request.
    pub idle: bool,
    /// `EF1` to `EF4` in bits 0 to 3, as the short branches of `B1` to
    /// `B4` test them. The pins are active low, so the part around the
    /// core inverts them on the way in.
    pub ef_lines: u8,
    phase: Phase,
    /// The high byte of a long branch, between its two execute cycles.
    branch_high: u8,
}

impl Default for Core {
    fn default() -> Core {
        Core::new()
    }
}

impl Core {
    /// A core as `CLEAR` leaves it: `Q`, `X`, `P` and `R(0)` cleared,
    /// interrupts enabled, with the chip's initialization cycle still to
    /// run.
    pub fn new() -> Core {
        let mut core = Core {
            r: [0; 16],
            d: 0,
            df: false,
            p: 0,
            x: 0,
            t: 0,
            ie: true,
            q: false,
            i: 0,
            n: 0,
            idle: false,
            ef_lines: 0,
            phase: Phase::Init,
            branch_high: 0,
        };
        core.reset();
        core
    }

    /// Clears the processor, as holding `CLEAR` low does. `D` and the
    /// scratchpad registers other than `R(0)` are left alone, which is
    /// what the chip does: they come up undefined and keep their value
    /// across a reset.
    pub fn reset(&mut self) {
        self.i = 0;
        self.n = 0;
        self.q = false;
        self.ie = true;
        self.x = 0;
        self.p = 0;
        self.r[0] = 0;
        self.idle = false;
        self.phase = Phase::Init;
    }

    /// The state code this cycle will put on the `SC` pins. An idled
    /// processor shows execute, not fetch: `IDL` repeats its execute
    /// cycle rather than fetching again.
    pub fn state(&self) -> State {
        match self.phase {
            Phase::Fetch if !self.idle => State::Fetch,
            _ => State::Execute,
        }
    }

    /// True between instructions, where an interrupt may be taken.
    pub fn between_instructions(&self) -> bool {
        self.phase == Phase::Fetch
    }

    /// Runs the interrupt cycle (S3): `T` keeps the old `X` and `P`,
    /// which become 2 and 1, and interrupts are turned off. It makes no
    /// memory access, and leaves `IDL` behind.
    pub fn interrupt<B: Bus>(&mut self, bus: &mut B) {
        bus.access(Access::Address(self.r[self.p as usize]));
        self.t = (self.x << 4) | self.p;
        self.p = 1;
        self.x = 2;
        self.ie = false;
        self.idle = false;
    }

    /// Runs a DMA-in cycle (S2): the byte a device puts on the bus goes
    /// to `M(R(0))`, and `R(0)` counts up. Returns the byte.
    pub fn dma_in<B: Bus>(&mut self, bus: &mut B) -> u8 {
        let byte = bus.access(Access::In(self.r[0], 0));
        self.r[0] = self.r[0].wrapping_add(1);
        self.idle = false;
        byte
    }

    /// Runs a DMA-out cycle (S2): `M(R(0))` goes onto the bus for a
    /// device to take, and `R(0)` counts up.
    pub fn dma_out<B: Bus>(&mut self, bus: &mut B) -> u8 {
        let byte = bus.access(Access::Read(self.r[0]));
        self.r[0] = self.r[0].wrapping_add(1);
        self.idle = false;
        byte
    }

    /// Runs one machine cycle.
    pub fn step<B: Bus>(&mut self, bus: &mut B) {
        match self.phase {
            Phase::Init => {
                // The chip takes one cycle to settle before it fetches.
                bus.access(Access::Address(self.r[0]));
                self.phase = Phase::Fetch;
            }
            Phase::Fetch => {
                if self.idle {
                    // IDL holds the processor here, showing M(R(0)), until
                    // an interrupt or a DMA request wakes it.
                    bus.access(Access::Read(self.r[0]));
                    return;
                }
                let opcode = bus.access(Access::Fetch(self.r[self.p as usize]));
                self.i = opcode >> 4;
                self.n = opcode & 0x0f;
                self.bump_p();
                self.phase = Phase::Execute;
            }
            Phase::Execute => {
                self.execute(bus);
                if self.phase != Phase::LongExecute {
                    self.phase = Phase::Fetch;
                }
            }
            Phase::LongExecute => {
                self.long_execute(bus);
                self.phase = Phase::Fetch;
            }
        }
    }

    /// `R(P)` counts up.
    fn bump_p(&mut self) {
        let p = self.p as usize;
        self.r[p] = self.r[p].wrapping_add(1);
    }

    /// `R(X)` counts up.
    fn bump_x(&mut self) {
        let x = self.x as usize;
        self.r[x] = self.r[x].wrapping_add(1);
    }

    /// The byte at `M(R(P))`, with `R(P)` left where it was.
    fn read_p<B: Bus>(&mut self, bus: &mut B) -> u8 {
        bus.access(Access::Read(self.r[self.p as usize]))
    }

    /// The byte at `M(R(X))`.
    fn read_x<B: Bus>(&mut self, bus: &mut B) -> u8 {
        bus.access(Access::Read(self.r[self.x as usize]))
    }

    /// Adds, with `DF` taking the carry out.
    fn add(&mut self, a: u8, b: u8, carry: bool) {
        let sum = a as u16 + b as u16 + carry as u16;
        self.d = sum as u8;
        self.df = sum > 0xff;
    }

    /// Subtracts `b` from `a`, with `DF` set when there was no borrow,
    /// which is how the 1802 reports it.
    fn sub(&mut self, a: u8, b: u8, borrow_in: bool) {
        let diff = a as i16 - b as i16 - !borrow_in as i16;
        self.d = diff as u8;
        self.df = diff >= 0;
    }

    /// The execute cycle, by the instruction's high nibble.
    fn execute<B: Bus>(&mut self, bus: &mut B) {
        let (i, n) = (self.i, self.n as usize);
        match i {
            // IDL, and LDN: D = M(R(N)).
            0x0 => {
                if n == 0 {
                    self.idle = true;
                    bus.access(Access::Read(self.r[0]));
                } else {
                    self.d = bus.access(Access::Read(self.r[n]));
                }
            }
            // INC and DEC: no memory, the address following the register.
            0x1 => {
                self.r[n] = self.r[n].wrapping_add(1);
                bus.access(Access::Address(self.r[n]));
            }
            0x2 => {
                self.r[n] = self.r[n].wrapping_sub(1);
                bus.access(Access::Address(self.r[n]));
            }
            // Short branches: the byte at M(R(P)) replaces the low half of
            // R(P) when taken, so a branch cannot leave its own page.
            0x3 => {
                let target = self.read_p(bus);
                if self.short_branch_taken() {
                    let p = self.p as usize;
                    self.r[p] = (self.r[p] & 0xff00) | target as u16;
                } else {
                    self.bump_p();
                }
            }
            // LDA: D = M(R(N)), then R(N) counts up.
            0x4 => {
                self.d = bus.access(Access::Read(self.r[n]));
                self.r[n] = self.r[n].wrapping_add(1);
            }
            // STR: M(R(N)) = D.
            0x5 => {
                bus.access(Access::Write(self.r[n], self.d));
            }
            0x6 => self.execute_io(bus),
            0x7 => self.execute_seven(bus),
            // GLO and GHI.
            0x8 => {
                self.d = self.r[n] as u8;
                bus.access(Access::Address(self.r[n]));
            }
            0x9 => {
                self.d = (self.r[n] >> 8) as u8;
                bus.access(Access::Address(self.r[n]));
            }
            // PLO and PHI.
            0xa => {
                self.r[n] = (self.r[n] & 0xff00) | self.d as u16;
                bus.access(Access::Address(self.r[n]));
            }
            0xb => {
                self.r[n] = (self.r[n] & 0x00ff) | (self.d as u16) << 8;
                bus.access(Access::Address(self.r[n]));
            }
            // The long branches and skips, which take a second cycle.
            0xc => {
                if self.long_branch() {
                    self.branch_high = self.read_p(bus);
                    self.bump_p();
                } else {
                    bus.access(Access::Address(self.r[self.p as usize]));
                }
                self.phase = Phase::LongExecute;
            }
            // SEP and SEX.
            0xd => {
                bus.access(Access::Address(self.r[n]));
                self.p = n as u8;
            }
            0xe => {
                bus.access(Access::Address(self.r[n]));
                self.x = n as u8;
            }
            _ => self.execute_alu(bus),
        }
    }

    /// `I = 6`: IRX, and the seven output and seven input ports.
    fn execute_io<B: Bus>(&mut self, bus: &mut B) {
        match self.n {
            0 => {
                // IRX: R(X) counts up.
                self.bump_x();
                let x = self.x as usize;
                bus.access(Access::Address(self.r[x]));
            }
            n if n < 8 => {
                // OUT N: M(R(X)) goes to the port, then R(X) counts up.
                bus.access(Access::Out(self.r[self.x as usize], n));
                self.bump_x();
            }
            n => {
                // INP N: the port's byte goes to D and to M(R(X)).
                self.d = bus.access(Access::In(self.r[self.x as usize], n & 7));
            }
        }
    }

    /// `I = 7`: the control and carry instructions.
    fn execute_seven<B: Bus>(&mut self, bus: &mut B) {
        match self.n {
            // RET and DIS: M(R(X)) sets X and P, then R(X) counts up.
            0x0 | 0x1 => {
                let v = self.read_x(bus);
                self.bump_x();
                self.x = v >> 4;
                self.p = v & 0x0f;
                self.ie = self.n == 0;
            }
            // LDXA: D = M(R(X)), then R(X) counts up.
            0x2 => {
                self.d = self.read_x(bus);
                self.bump_x();
            }
            // STXD: M(R(X)) = D, then R(X) counts down.
            0x3 => {
                let x = self.x as usize;
                bus.access(Access::Write(self.r[x], self.d));
                self.r[x] = self.r[x].wrapping_sub(1);
            }
            // ADC: D = M(R(X)) + D + DF.
            0x4 => {
                let m = self.read_x(bus);
                self.add(m, self.d, self.df);
            }
            // SDB: D = M(R(X)) - D - not DF.
            0x5 => {
                let m = self.read_x(bus);
                self.sub(m, self.d, self.df);
            }
            // SHRC: D right one, DF into the top, the old bit 0 out.
            0x6 => {
                bus.access(Access::Address(self.r[self.p as usize]));
                let carry = self.df;
                self.df = self.d & 1 == 1;
                self.d = (self.d >> 1) | (carry as u8) << 7;
            }
            // SMB: D = D - M(R(X)) - not DF.
            0x7 => {
                let m = self.read_x(bus);
                self.sub(self.d, m, self.df);
            }
            // SAV: M(R(X)) = T.
            0x8 => {
                bus.access(Access::Write(self.r[self.x as usize], self.t));
            }
            // MARK: T = (X,P) saved at M(R(2)), X = P, R(2) counts down.
            0x9 => {
                self.t = (self.x << 4) | self.p;
                bus.access(Access::Write(self.r[2], self.t));
                self.x = self.p;
                self.r[2] = self.r[2].wrapping_sub(1);
            }
            // REQ and SEQ.
            0xa | 0xb => {
                bus.access(Access::Address(self.r[self.p as usize]));
                self.q = self.n == 0xb;
            }
            // ADCI, SDBI and SMBI take their byte from M(R(P)).
            0xc => {
                let m = self.read_p(bus);
                self.bump_p();
                self.add(m, self.d, self.df);
            }
            0xd => {
                let m = self.read_p(bus);
                self.bump_p();
                self.sub(m, self.d, self.df);
            }
            // SHLC: D left one, DF into the bottom, the old bit 7 out.
            0xe => {
                bus.access(Access::Address(self.r[self.p as usize]));
                let carry = self.df;
                self.df = self.d & 0x80 != 0;
                self.d = (self.d << 1) | carry as u8;
            }
            _ => {
                let m = self.read_p(bus);
                self.bump_p();
                self.sub(self.d, m, self.df);
            }
        }
    }

    /// `I = F`: the ALU, taking its byte from `M(R(X))` for `N < 8` and
    /// from `M(R(P))` for the immediate half.
    fn execute_alu<B: Bus>(&mut self, bus: &mut B) {
        let n = self.n;
        // SHR and SHL touch no memory.
        if n == 0x6 || n == 0xe {
            bus.access(Access::Address(self.r[self.p as usize]));
            if n == 0x6 {
                self.df = self.d & 1 == 1;
                self.d >>= 1;
            } else {
                self.df = self.d & 0x80 != 0;
                self.d <<= 1;
            }
            return;
        }
        let m = if n < 8 {
            self.read_x(bus)
        } else {
            let m = self.read_p(bus);
            self.bump_p();
            m
        };
        match n & 7 {
            0 => self.d = m,                 // LDX, LDI
            1 => self.d |= m,                // OR, ORI
            2 => self.d &= m,                // AND, ANI
            3 => self.d ^= m,                // XOR, XRI
            4 => self.add(m, self.d, false), // ADD, ADI
            5 => self.sub(m, self.d, true),  // SD, SDI
            _ => self.sub(self.d, m, true),  // SM, SMI
        }
    }

    /// Whether a short branch (`I = 3`) is taken.
    fn short_branch_taken(&self) -> bool {
        let taken = match self.n & 0x7 {
            0 => true,
            1 => self.q,
            2 => self.d == 0,
            3 => self.df,
            // B1 to B4 test the external flag inputs, which the part
            // keeps in the low four bits of `ef`.
            flag => self.ef(flag - 4),
        };
        // The top bit of N inverts the test; 38 is SKP, which never
        // branches and so steps past the byte.
        taken != (self.n & 0x8 != 0)
    }

    /// `EF1` to `EF4`, which the part writes into [`Core::ef_lines`].
    fn ef(&self, index: u8) -> bool {
        self.ef_lines & 1 << index != 0
    }

    /// True for the long branches of `I = C`, false for its skips.
    fn long_branch(&self) -> bool {
        self.n & 0x4 == 0
    }

    /// The second execute cycle of a long branch or skip.
    fn long_execute<B: Bus>(&mut self, bus: &mut B) {
        if self.long_branch() {
            let low = self.read_p(bus);
            if self.long_taken() {
                self.r[self.p as usize] = (self.branch_high as u16) << 8 | low as u16;
            } else {
                self.bump_p();
            }
        } else {
            bus.access(Access::Address(self.r[self.p as usize]));
            if self.long_taken() {
                self.bump_p();
                self.bump_p();
            }
        }
    }

    /// Whether a long branch or skip (`I = C`) acts.
    ///
    /// Bits 0 and 1 of N pick the test, bit 2 says branch or skip, and
    /// bit 3 inverts — but the two halves invert the opposite way round,
    /// which is what makes `C0` LBR an unconditional branch while `C4`,
    /// with the same test, is NOP and `C8` steps past both bytes.
    fn long_taken(&self) -> bool {
        // CC is LSIE, the one test that is not among the other four.
        if self.n == 0xc {
            return self.ie;
        }
        let condition = match self.n & 0x3 {
            0 => true,
            1 => self.q,
            2 => self.d == 0,
            _ => self.df,
        };
        let invert = (self.n & 0x8 != 0) != (self.n & 0x4 != 0);
        condition != invert
    }
}
