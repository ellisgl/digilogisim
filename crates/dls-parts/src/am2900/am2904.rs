//! The Am2904 status and shift control unit.

use super::{Bits, Shown, levels};
use crate::edge::{Clock, Edge};
use dls_core::{BitCode, Component, Delay, EvalContext, Logic, NS, PinBits, PinSpec};

const I: usize = 0;
const IZ: usize = 1;
const IC: usize = 2;
const IN: usize = 3;
const IOVR: usize = 4;
const CEU_N: usize = 5;
const CEM_N: usize = 6;
const EZ_N: usize = 7;
const EC_N: usize = 8;
const EN_N: usize = 9;
const EOVR_N: usize = 10;
const CX: usize = 11;
const OEY_N: usize = 12;
const OECT_N: usize = 13;
const SE_N: usize = 14;
const CP: usize = 15;
const Y: usize = 16;
const SIO0: usize = 17;
const SION: usize = 18;
const QIO0: usize = 19;
const QION: usize = 20;
const CT: usize = 21;
const C0: usize = 22;

/// The Am2904: what a processor of Am2901 or Am2903 slices needs around it.
/// It holds their flags in two registers, tests them for a condition, gives
/// the slices their carry in, and joins the ends of their shifters.
///
/// Pins: `i` (thirteen bits of the microinstruction: `i0` to `i5` for the
/// registers and the test, `i6` to `i10` for the shift, `i11` and `i12` for
/// the carry), `iz`, `ic`, `in` and `iovr` (the slices' flags), `ceu_n` (0
/// loads the micro status register), `cem_n` (0 loads the machine status
/// register, those of its bits whose `ez_n`, `ec_n`, `en_n` and `eovr_n` are
/// 0), `cx` (a carry from outside), `oey_n` (0 enables `y`), `oect_n` (0
/// enables `ct`), `se_n` (0 enables the shift pins), `cp` (the clock), `y`
/// (a register or the flags out, or the machine status register's in: Z, C,
/// N and OVR from bit 0 up), the ends of the slices' shifters `sio0`, `sion`,
/// `qio0` and `qion` (N is the highest bit of the word), `ct` (the
/// condition) and `c0` (the slices' carry in).
///
/// The registers change as `cp` rises, and start at 0.
#[derive(Clone)]
pub struct Am2904 {
    /// The micro status register: Z, C, N and OVR from bit 0 up.
    micro: Bits,
    /// The machine status register, the same way.
    machine: Bits,
    clock: Clock,
    shown: Shown<23>,
}

/// What the end of a shifter takes in.
#[derive(Clone, Copy)]
enum End {
    Zero,
    One,
    /// The machine status register's carry and sign.
    Carry,
    Sign,
    /// The flag `ic`, and the sign of the true sum, `in` ^ `iovr`.
    CarryIn,
    TrueSign,
    /// The ends of the shifters.
    Sio0,
    SioN,
    Qio0,
    QioN,
}

/// The datasheet's table 6: for each code on `i6` to `i10`, what goes into
/// the registers' shifter and Q's, at the top for the first sixteen, which
/// shift down, and at the bottom for the others, and into the machine
/// status register's carry.
const SHIFTS: [(End, End, Option<End>); 32] = {
    use End::*;
    [
        (Zero, Zero, None),
        (One, One, None),
        (Zero, Sign, Some(Sio0)),
        (One, Sio0, None),
        (Carry, Sio0, None),
        (Sign, Sio0, None),
        (Zero, Sio0, None),
        (Zero, Sio0, Some(Qio0)),
        (Sio0, Qio0, Some(Sio0)),
        (Carry, Qio0, Some(Sio0)),
        (Sio0, Qio0, None),
        (CarryIn, Sio0, None),
        (Carry, Sio0, Some(Qio0)),
        (Qio0, Sio0, Some(Qio0)),
        (TrueSign, Sio0, None),
        (Qio0, Sio0, None),
        (Zero, Zero, Some(SioN)),
        (One, One, Some(SioN)),
        (Zero, Zero, None),
        (One, One, None),
        (QioN, Zero, Some(SioN)),
        (QioN, One, Some(SioN)),
        (QioN, Zero, None),
        (QioN, One, None),
        (SioN, QioN, Some(SioN)),
        (Carry, QioN, Some(SioN)),
        (SioN, QioN, None),
        (Carry, Zero, None),
        (QioN, Carry, Some(SioN)),
        (QioN, SioN, Some(SioN)),
        (QioN, Carry, None),
        (QioN, SioN, None),
    ]
};

/// The low six bits of the instruction where the carry is loaded inverted,
/// as a borrow.
#[inline(always)]
fn inverts_carry(low: u16) -> bool {
    matches!(low, 0o10 | 0o11 | 0o30 | 0o31 | 0o50 | 0o51 | 0o70 | 0o71)
}

/// The condition that the low six bits of the instruction ask for, of the
/// `flags` they pick: the datasheet's table 4. `sign_in` is `in`, and `sign`
/// the machine status register's N.
#[inline(always)]
fn condition(low: u16, flags: u16, sign_in: u16, sign: u16) -> u16 {
    let [z, c, n, v] = [0, 1, 2, 3].map(|bit| flags >> bit & 1);
    let level = match (low >> 1 & 7, low >> 4 & 3) {
        (0, _) => n ^ v | z,
        (1, _) => n ^ v,
        (2, _) => z,
        (3, _) => v,
        (5, _) => c,
        // For the flags as they come in, code 8 is the same as C.
        (6, _) | (4, 3) => c ^ 1 | z,
        (4, _) => c | z,
        (_, 0) => sign_in ^ sign,
        _ => n,
    };
    level ^ low & 1
}

/// What the pins read, but for the instruction.
struct Inputs {
    flags: Bits,
    cx: Bits,
    sio0: Bits,
    sion: Bits,
    qio0: Bits,
    qion: Bits,
}

impl Default for Am2904 {
    fn default() -> Am2904 {
        let zero = Bits::default();
        Am2904 { micro: zero, machine: zero, clock: Clock::new(), shown: Shown::new() }
    }
}

impl Am2904 {
    pub fn new() -> Am2904 {
        Am2904::default()
    }

    /// The micro status register, Z, C, N and OVR from bit 0 up, if it is
    /// known.
    pub fn micro_status(&self) -> Option<u8> {
        self.micro.get().map(|v| v as u8)
    }

    /// The machine status register, the same way.
    pub fn machine_status(&self) -> Option<u8> {
        self.machine.get().map(|v| v as u8)
    }

    // What follows is shared by the simulator and compiled circuits, where
    // nothing is unknown.

    #[inline(always)]
    fn inputs(read: impl Fn(usize) -> Bits) -> Inputs {
        let flags = read(IZ).with(read(IC).shl(1)).with(read(IN).shl(2)).with(read(IOVR).shl(3));
        let [cx, sio0, sion, qio0, qion] = [CX, SIO0, SION, QIO0, QION].map(read);
        Inputs { flags, cx, sio0, sion, qio0, qion }
    }

    /// The flags that the low six bits of the instruction pick, for `y` and
    /// for the test.
    #[inline(always)]
    fn picked(&self, low: u16, given: &Inputs) -> Bits {
        match low >> 4 & 3 {
            0 | 1 => self.micro,
            2 => self.machine,
            _ => given.flags,
        }
    }

    #[inline(always)]
    fn level(&self, from: End, given: &Inputs) -> Bits {
        match from {
            End::Zero => Bits::known(0),
            End::One => Bits::known(1),
            End::Carry => self.machine.bit(1),
            End::Sign => self.machine.bit(2),
            End::CarryIn => given.flags.bit(1),
            End::TrueSign => given.flags.bit(2).xor(given.flags.bit(3)),
            End::Sio0 => given.sio0,
            End::SioN => given.sion,
            End::Qio0 => given.qio0,
            End::QioN => given.qion,
        }
    }

    /// The slices' carry in, by the top two bits of the instruction and the
    /// low six.
    #[inline(always)]
    fn carry(&self, source: u16, low: Option<u16>, given: &Inputs) -> Bits {
        let Some(low) = low.or((source < 3).then_some(0)) else {
            return Bits::unknown(1);
        };
        match source {
            0 | 1 => Bits::known(source),
            2 => given.cx,
            _ => {
                let register = if low >> 5 & 1 == 0 { self.micro } else { self.machine };
                let inverted = low >> 1 & 7 == 4;
                register.bit(1).xor(Bits::known(inverted as u16))
            }
        }
    }

    /// What the clock makes of the micro status register: table 1.
    #[inline(always)]
    fn next_micro(&self, low: u16, flags: Bits) -> Bits {
        match low {
            0 | 2 => self.machine,
            1 => Bits::known(0xf),
            3 => Bits::known(0),
            // An overflow stays.
            6 | 7 => flags.or(self.micro.mask(8)),
            0o10..=0o17 => {
                let bit = low >> 1 & 3;
                self.micro.mask(!(1 << bit) & 0xf).with(Bits::known((low & 1) << bit))
            }
            _ if inverts_carry(low) => flags.xor(Bits::known(2)),
            _ => flags,
        }
    }

    /// What it makes of the machine status register's enabled bits: table 2.
    #[inline(always)]
    fn next_machine(&self, low: u16, flags: Bits, y: Bits) -> Bits {
        match low {
            0 => y,
            1 => Bits::known(0xf),
            2 => self.micro,
            3 => Bits::known(0),
            // C and OVR change places, for a shift through OVR.
            4 => flags.mask(5).with(self.machine.bit(3).shl(1)).with(self.machine.bit(1).shl(3)),
            5 => self.machine.not(0xf),
            _ if inverts_carry(low) => flags.xor(Bits::known(2)),
            _ => flags,
        }
    }

    // ---- Four-state -----------------------------------------------------

    fn clock(&mut self, edge: Edge, ctx: &EvalContext<'_>, low: Option<u16>, shift: Option<u16>) {
        let read = |pin| Bits::read(ctx, pin);
        let enabled = |edge: Edge, pin| edge.when(read(pin).get().map(|level| level == 0));
        let hold = |edge: Edge, held: Bits, next: Bits| edge.hold(held, next, held.or_maybe(next));
        let given = Am2904::inputs(read);
        let unknown = Bits::unknown(0xf);
        let micro = low.map_or(unknown, |low| self.next_micro(low, given.flags));
        let next = low.map_or(unknown, |low| self.next_machine(low, given.flags, read(Y)));
        let loads = enabled(edge, CEM_N);
        let mut machine = Bits::default();
        for (n, pin) in [EZ_N, EC_N, EN_N, EOVR_N].into_iter().enumerate() {
            let n = n as u32;
            let bit = hold(enabled(loads, pin), self.machine.bit(n), next.bit(n));
            machine = machine.with(bit.shl(n));
        }
        // A shift that loads the carry does so whatever the enables.
        let shifted = match shift {
            Some(shift) => SHIFTS[shift as usize & 31].2.map(|from| self.level(from, &given)),
            None => Some(Bits::unknown(1)),
        };
        if let Some(carry) = shifted {
            // Without the shift the carry is what the enables make of it.
            let carry = match enabled(edge, SE_N) {
                Edge::No => machine.bit(1),
                Edge::Yes => carry,
                Edge::Maybe => machine.bit(1).or_maybe(carry),
            };
            machine = machine.mask(!2).with(carry.shl(1));
        }
        self.micro = hold(enabled(edge, CEU_N), self.micro, micro);
        self.machine = machine;
    }

    // ---- Two-state ------------------------------------------------------

    /// The same registers, whose bits are known to be known.
    #[inline(always)]
    fn known(&self) -> Am2904 {
        let known = |bits: Bits| Bits::known(bits.v);
        Am2904 { micro: known(self.micro), machine: known(self.machine), ..*self }
    }

    #[inline(always)]
    fn known_clock(&mut self, io: &impl PinBits) {
        let high = |pin| levels(io, pin) & 1 == 1;
        let old = self.known();
        let given = Am2904::inputs(|pin| Bits::known(levels(io, pin)));
        let i = levels(io, I);
        let low = i & 0o77;
        if !high(CEU_N) {
            self.micro = old.next_micro(low, given.flags);
        }
        let mut machine = old.machine.v;
        if !high(CEM_N) {
            let held = [EZ_N, EC_N, EN_N, EOVR_N].map(|pin| levels(io, pin) & 1);
            let held = held[0] | held[1] << 1 | held[2] << 2 | held[3] << 3;
            let next = old.next_machine(low, given.flags, Bits::known(levels(io, Y) & 0xf));
            machine = machine & held | next.v & !held;
        }
        if let (false, Some(from)) = (high(SE_N), SHIFTS[i as usize >> 6 & 31].2) {
            machine = machine & !2 | old.level(from, &given).v << 1;
        }
        self.machine = Bits::known(machine);
    }

    #[inline(always)]
    fn known_drive(&self, io: &mut impl PinBits) {
        let state = self.known();
        let given = Am2904::inputs(|pin| Bits::known(levels(io, pin)));
        let i = levels(io, I);
        let low = i & 0o77;
        let picked = state.picked(low, &given);
        let shows = levels(io, OEY_N) & 1 == 0 && low != 0;
        io.drive_enabled(Y, picked.v as u64, if shows { 0xf } else { 0 });
        let ct = condition(low, picked.v, given.flags.v >> 2 & 1, state.machine.v >> 2 & 1);
        io.drive_enabled(CT, ct as u64, (levels(io, OECT_N) & 1 ^ 1) as u64);
        io.drive_enabled(C0, state.carry(i >> 11 & 3, Some(low), &given).v as u64, 1);
        let shift = i >> 6 & 31;
        let (sio, qio, _) = SHIFTS[shift as usize];
        let on = levels(io, SE_N) & 1 ^ 1;
        let (down, up) = (on & (shift < 16) as u16, on & (shift >= 16) as u16);
        let (sio, qio) = (state.level(sio, &given).v as u64, state.level(qio, &given).v as u64);
        for (pin, level, on) in [(SION, sio, down), (QION, qio, down), (SIO0, sio, up), (QIO0, qio, up)] {
            io.drive_enabled(pin, level, on as u64);
        }
    }
}

impl Component for Am2904 {
    dls_core::snapshot_by_clone!();
    bit_code!("Am2904");

    fn is_timeless(&self) -> bool {
        true
    }

    /// Its registers make it so. Its outputs do follow its inputs too, but
    /// with the slices it is joined to it would else look like a loop.
    fn is_sequential(&self) -> bool {
        true
    }

    fn rising_clocks(&self) -> u64 {
        1 << CP
    }

    fn clocks_moved(&mut self, _fell: u64, rose: u64) {
        self.clock = Clock::at(Logic::from(rose != 0)); // its one clock
    }

    fn type_name(&self) -> &'static str {
        "am2904"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![
            PinSpec::input("i", 13),
            PinSpec::input("iz", 1),
            PinSpec::input("ic", 1),
            PinSpec::input("in", 1),
            PinSpec::input("iovr", 1),
            PinSpec::sampled("ceu_n", 1),
            PinSpec::sampled("cem_n", 1),
            PinSpec::sampled("ez_n", 1),
            PinSpec::sampled("ec_n", 1),
            PinSpec::sampled("en_n", 1),
            PinSpec::sampled("eovr_n", 1),
            PinSpec::input("cx", 1),
            PinSpec::input("oey_n", 1),
            PinSpec::input("oect_n", 1),
            PinSpec::input("se_n", 1),
            PinSpec::input("cp", 1),
            PinSpec { sampled: true, ..PinSpec::inout("y", 4) },
            PinSpec::inout("sio0", 1),
            PinSpec::inout("sion", 1),
            PinSpec::inout("qio0", 1),
            PinSpec::inout("qion", 1),
            PinSpec::output("ct", 1),
            PinSpec::output("c0", 1),
        ]
    }

    /// About its longest ways through, from the instruction.
    fn default_delay(&self) -> Delay {
        Delay::uniform(40 * NS)
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        // Each field of the instruction does its part, known or not.
        let i = Bits::read(ctx, I);
        let low = i.mask(0o77).get();
        let shift = i.shr(6).mask(31).get();
        let edge = self.clock.step(ctx.input(CP).get(0));
        if edge != Edge::No {
            self.clock(edge, ctx, low, shift);
        }
        let given = Am2904::inputs(|pin| Bits::read(ctx, pin));
        let off = |pin| Bits::read(ctx, pin);
        let (oey_n, oect_n, se_n) = (off(OEY_N), off(OECT_N), off(SE_N));
        let (y, ct) = match low {
            Some(low) => {
                let picked = self.picked(low, &given);
                let (sign_in, sign) = (given.flags.bit(2), self.machine.bit(2));
                let ct = Bits::of(picked.possible().flat_map(|flags| {
                    let each = move |s| sign.possible().map(move |sign| condition(low, flags, s, sign));
                    sign_in.possible().flat_map(each)
                }));
                (if low == 0 { None } else { picked.enabled(oey_n, 0xf) }, ct)
            }
            None if oey_n == Bits::known(1) => (None, Bits::unknown(1)),
            None => (Some(Bits::unknown(0xf)), Bits::unknown(1)),
        };
        let c0 = match i.shr(11).get() {
            Some(source) => self.carry(source, low, &given),
            None => Bits::unknown(1),
        };
        self.shown.show(ctx, Y, 4, y);
        self.shown.show(ctx, CT, 1, ct.enabled(oect_n, 1));
        self.shown.show(ctx, C0, 1, Some(c0));
        let ends = match shift {
            Some(shift) => {
                let (sio, qio, _) = SHIFTS[shift as usize];
                let [sio, qio] = [sio, qio].map(|from| self.level(from, &given).enabled(se_n, 1));
                if shift < 16 {
                    [(SION, sio), (QION, qio), (SIO0, None), (QIO0, None)]
                } else {
                    [(SIO0, sio), (QIO0, qio), (SION, None), (QION, None)]
                }
            }
            None => [SIO0, SION, QIO0, QION].map(|pin| (pin, Bits::unknown(1).enabled(se_n, 1))),
        };
        for (pin, level) in ends {
            self.shown.show(ctx, pin, 1, level);
        }
    }
}

impl BitCode for Am2904 {
    #[inline]
    fn init_code(&mut self, io: &mut impl PinBits) {
        self.known_drive(io);
    }

    #[inline(always)]
    fn eval_code(&mut self, io: &mut impl PinBits) {
        if io.rose(CP) {
            self.known_clock(io);
        }
        self.known_drive(io);
    }
}
