//! The Am2903 four-bit microprocessor slice.

use super::{Bits, Shown, levels};
use crate::edge::{Clock, Edge};
use dls_core::{BitCode, Component, Delay, EvalContext, Logic, NS, PinBits, PinSpec};

const A: usize = 0;
const B: usize = 1;
const I: usize = 2;
const DA: usize = 3;
const CN: usize = 4;
const IEN_N: usize = 5;
const WE_N: usize = 6;
const EA_N: usize = 7;
const OEB_N: usize = 8;
const OEY_N: usize = 9;
const LSS_N: usize = 10;
const CP: usize = 11;
const DB: usize = 12;
const Y: usize = 13;
const Z: usize = 14;
const WRITE_N: usize = 15;
const SIO0: usize = 16;
const SIO3: usize = 17;
const QIO0: usize = 18;
const QIO3: usize = 19;
const CN4: usize = 20;
const G_N: usize = 21;
const P_N: usize = 22;

/// The Am2903: sixteen 4-bit registers and a Q register, an ALU of sixteen
/// functions, and shifters, with special functions that multiply, divide
/// and normalize a bit at each clock pulse. Slices side by side make a
/// wider processor.
///
/// Pins: `a` and `b` (register addresses; `b` is also the one written), `i`
/// (nine bits of the microinstruction: `i0` picks Q for the S operand, `i1`
/// to `i4` are the function, `i5` to `i8` the destination, or the special
/// function if the rest are 0), `da` (data in), `cn` (carry in), `ien_n` (0
/// lets Q change and `write_n` go low), `we_n` (0 writes the register),
/// `ea_n` (0: R is register `a`, 1: `da`), `oeb_n` (0 puts register `b` on
/// `db`), `oey_n` (0 enables `y`), `lss_n` (0 at the least significant
/// slice), `cp` (the clock).
///
/// These go both ways: `db` (register `b` out, or the S operand in), `y`
/// (the result out; what is on it goes into the register), `z` (open
/// collector, for a pull-up shared by the slices: 1 while `y` is 0, and in
/// the special functions what one slice tells the others), `write_n` (out
/// at the least significant slice, for every slice's `we_n`; elsewhere an
/// input, 0 at the most significant slice and 1 between), and the
/// shifters' ends `sio0`, `sio3`, `qio0` and `qio3`, which join the next
/// slice's.
///
/// The flags: `cn4` (carry out), and `g_n` and `p_n` for an Am2902, which at
/// the most significant slice are the sign N and the overflow OVR instead.
///
/// The registers, Q and the divisor's sign compare flip-flop change as `cp`
/// rises; everything else follows from them and the inputs at any time. The
/// real chip writes a register while `cp` is low: with inputs that keep
/// still then, as they must, it is the same. They all start at 0.
#[derive(Clone)]
pub struct Am2903 {
    ram: [Bits; 16],
    q: Bits,
    /// The sign compare flip-flop.
    signs_differ: Bits,
    clock: Clock,
    shown: Shown<23>,
}

/// Which of the slices side by side a chip is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    Least,
    Between,
    Most,
}

// Bits of [`alu`]'s result, above F.
const CARRY: u32 = 4;
/// The levels at `p_n` and `g_n`, whatever they mean at the slice's place.
const P_PIN: u32 = 5;
const G_PIN: u32 = 6;
/// What the special functions put in the most significant bit of Y.
const TOP: u32 = 7;
/// The signs of R and F differ.
const DIFFER: u32 = 8;
const F_ZERO: u32 = 9;
const PARITY: u32 = 10;
const S_SIGN: u32 = 11;

/// The special function that an instruction is, if it is one.
#[inline(always)]
fn special(i: u16) -> Option<u16> {
    (i & 0x1f == 0).then_some(i >> 5 & 0xf)
}

/// The ALU, whose special functions depend on Z: F in bits 0 to 3, and then
/// what else follows from R and S.
///
/// Each function is given as the bits that propagate a carry and those that
/// generate one, as in the datasheet's table 5. The sum of those two numbers
/// is that of the operands, so that it has F for the arithmetic functions
/// and the carries for all.
#[inline(always)]
fn alu(i: u16, place: Place, z: bool, r: u16, s: u16, cn: u16) -> u16 {
    let (nr, ns) = (!r & 0xf, !s & 0xf);
    let least = (place == Place::Least) as u16;
    let special = special(i);
    let function = i >> 1 & 0xf;
    let (propagate, generate) = match (special, function) {
        (Some(0 | 2), _) if z => (r | s, r & s),
        (Some(4), _) => (s | least, s & least),
        (Some(5), _) if z => (ns, 0),
        (Some(6 | 0xc | 0xe), _) if z => (nr | s, nr & s),
        (Some(0xc | 0xe), _) => (r | s, r & s),
        (Some(_), _) => (s, 0),
        (None, 0x1) => (nr | s, nr & s),
        (None, 0x2) => (r | ns, r & ns),
        (None, 0x3 | 0xa) => (r | s, r & s),
        (None, 0x4) => (s, 0),
        (None, 0x5) => (ns, 0),
        (None, 0x6) => (r, 0),
        (None, 0x7) => (nr, 0),
        (None, 0x9) => (0xf, nr & s),
        (None, 0xb) => (r | s, nr & s),
        (None, 0xc | 0xe) => (0xf, r & s),
        (None, 0xd | 0xf) => (0xf, nr & ns),
        (None, _) => (0xf, 0),
    };
    let sum = propagate + generate + cn;
    let carry = sum >> 4;
    let overflow = ((propagate & 7) + (generate & 7) + cn) >> 3 ^ carry;
    let sum = sum & 0xf;
    let (f, arithmetic) = match (special, function) {
        (Some(_), _) | (None, 1..=7) => (sum, 1),
        (None, 0x0) => (0xf, 0),
        (None, 0x8) => (0, 0),
        (None, 0x9) => (nr & s, 0),
        (None, 0xa) => (!(r ^ s) & 0xf, 0),
        (None, 0xb) => (r ^ s, 0),
        (None, 0xc) => (r & s, 0),
        (None, 0xd) => (nr & ns, 0),
        (None, 0xe) => (nr | ns, 0),
        (None, _) => (r | s, 0),
    };
    let bit = |word: u16, n: u32| word >> n & 1;
    let sign = bit(f, 3);
    let top = match special {
        Some(0) => carry,
        Some(2 | 6) => sign ^ overflow,
        Some(5) => sign ^ bit(s, 3),
        Some(0xa | 0xc) => bit(f, 2),
        _ => sign,
    };
    let (mut cn4, mut p_pin, mut g_pin) = (carry & arithmetic, overflow & arithmetic, sign);
    if place != Place::Most {
        p_pin = (propagate != 0xf) as u16;
        g_pin = (propagate + generate) >> 4 ^ 1;
    } else if special == Some(0xa) {
        cn4 = sign ^ bit(f, 2);
        p_pin = bit(f, 2) ^ bit(f, 1);
    } else if special == Some(5) && z {
        g_pin = top;
    }
    f | cn4 << CARRY
        | p_pin << P_PIN
        | g_pin << G_PIN
        | top << TOP
        | (bit(r, 3) ^ sign) << DIFFER
        | ((f == 0) as u16) << F_ZERO
        | (f.count_ones() as u16 & 1) << PARITY
        | bit(s, 3) << S_SIGN
}

/// Which way a shifter moves.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shift {
    No,
    Down,
    Up,
}

/// What an instruction does with the ALU's result: the datasheet's tables 3
/// and 4.
#[derive(Clone, Copy)]
struct Destination {
    /// How Y is F shifted.
    y: Shift,
    /// How Q is shifted.
    q: Shift,
    /// F goes into Q.
    loads_q: bool,
    /// `write_n` stays high.
    keeps: bool,
    /// Unshifted, `sio3` is an input that goes into the parity on `sio0`.
    parity: bool,
    /// Unshifted, `sio3` shows the sign.
    sign_out: bool,
}

#[inline(always)]
fn destination(i: u16) -> Destination {
    use Shift::*;
    let code = i >> 5 & 0xf;
    if special(i).is_some() {
        let valid = matches!(code, 0 | 2 | 4 | 5 | 6 | 8 | 0xa | 0xc | 0xe);
        let multiply = matches!(code, 0 | 2 | 6);
        let divide = valid && code >= 8;
        return Destination {
            y: if multiply {
                Down
            } else if matches!(code, 0xa | 0xc) {
                Up
            } else {
                No
            },
            q: if multiply {
                Down
            } else if divide {
                Up
            } else {
                No
            },
            loads_q: false,
            keeps: !valid,
            parity: matches!(code, 4 | 5),
            sign_out: matches!(code, 8 | 0xe),
        };
    }
    Destination {
        y: match code {
            0..=3 => Down,
            8..=0xb => Up,
            _ => No,
        },
        q: match code {
            2 | 3 | 5 => Down,
            0xa | 0xb | 0xd => Up,
            _ => No,
        },
        loads_q: matches!(code, 6 | 7),
        keeps: matches!(code, 5 | 6 | 0xc | 0xd),
        parity: matches!(code, 4..=7),
        sign_out: matches!(code, 0xc | 0xd | 0xf),
    }
}

/// What a chip drives. `None` is a pin that it lets go of.
struct Outputs {
    y: Bits,
    /// What is on the pins of `y`, whoever drives them.
    y_pins: Bits,
    z: Bits,
    cn4: Bits,
    g_n: Bits,
    p_n: Bits,
    sio0: Option<Bits>,
    sio3: Option<Bits>,
    qio0: Option<Bits>,
    qio3: Option<Bits>,
}

/// What a chip's pins read, but for those that make R and S.
struct Inputs {
    i: u16,
    place: Place,
    oey_n: Bits,
    y: Bits,
    sio0: Bits,
    sio3: Bits,
}

impl Default for Am2903 {
    fn default() -> Am2903 {
        let zero = Bits::default();
        Am2903 { ram: [zero; 16], q: zero, signs_differ: zero, clock: Clock::new(), shown: Shown::new() }
    }
}

impl Am2903 {
    pub fn new() -> Am2903 {
        Am2903::default()
    }

    /// Register `n`, if it is known.
    pub fn register(&self, n: usize) -> Option<u8> {
        self.ram[n].get().map(|v| v as u8)
    }

    /// The Q register, if it is known.
    pub fn q(&self) -> Option<u8> {
        self.q.get().map(|v| v as u8)
    }

    /// What the chip drives, given the ALU's `result`. The simulator and
    /// compiled circuits share this; in those nothing is unknown.
    #[inline(always)]
    fn outputs(&self, given: &Inputs, result: Bits, q: Bits, signs_differ: Bits) -> Outputs {
        let Inputs { i, place, .. } = *given;
        let special = special(i);
        let destination = destination(i);
        let f = result.mask(0xf);
        let most = place == Place::Most;
        // The arithmetic shifts leave the sign where it is.
        let keeps_sign = most && special.is_none() && i >> 5 & 1 == 0;
        let (y, sio0, sio3) = match destination.y {
            Shift::Down if special.is_some() => {
                let top = if most { result.bit(TOP) } else { given.sio3 };
                (f.shr(1).with(top.shl(3)), Some(f.bit(0)), None)
            }
            Shift::Down if keeps_sign => {
                let y = f.shr(1).mask(3).with(given.sio3.shl(2)).with(f.mask(8));
                (y, Some(f.bit(0)), None)
            }
            Shift::Down => (f.shr(1).with(given.sio3.shl(3)), Some(f.bit(0)), None),
            Shift::Up if keeps_sign => {
                let y = f.shl(1).mask(6).with(given.sio0).with(f.mask(8));
                (y, None, Some(f.bit(2)))
            }
            Shift::Up => {
                let out = match special {
                    Some(0xa) if most => result.bit(DIFFER),
                    Some(0xc) if most => result.bit(DIFFER).not(1),
                    _ => f.bit(3),
                };
                (f.shl(1).mask(0xf).with(given.sio0), None, Some(out))
            }
            Shift::No if special.is_none() && i >> 5 & 0xf == 0xe => {
                let all = given.sio0.with(given.sio0.shl(1));
                (all.with(all.shl(2)), None, Some(given.sio0))
            }
            Shift::No => {
                let y = if most && special == Some(5) { f.mask(7).with(result.bit(TOP).shl(3)) } else { f };
                let parity = destination.parity.then(|| result.bit(PARITY).xor(given.sio3));
                (y, parity, destination.sign_out.then(|| f.bit(3)))
            }
        };
        let y_pins = match given.oey_n.get() {
            Some(0) => y,
            Some(_) => given.y,
            None => y.or_maybe(given.y),
        };
        let one = Bits::known(1);
        let z = match special {
            Some(0 | 2 | 6) if place == Place::Least => q.bit(0),
            Some(5) if most => result.bit(S_SIGN),
            Some(0xc | 0xe) if most => signs_differ.not(1),
            Some(0 | 2 | 5 | 6 | 0xc | 0xe) => one,
            Some(8) => q.is_zero(),
            Some(0xa) => q.is_zero().and(result.bit(F_ZERO)),
            _ => y_pins.is_zero(),
        };
        let (mut cn4, mut g_n, mut p_n) = (result.bit(CARRY), result.bit(G_PIN), result.bit(P_PIN));
        if most && special == Some(8) {
            cn4 = q.bit(3).xor(q.bit(2));
            p_n = q.bit(2).xor(q.bit(1));
            g_n = q.bit(3);
        }
        let qio0 = (destination.q == Shift::Down).then(|| q.bit(0));
        let qio3 = (destination.q == Shift::Up).then(|| q.bit(3));
        Outputs { y, y_pins, z, cn4, g_n, p_n, sio0, sio3, qio0, qio3 }
    }

    /// What the clock makes of Q.
    #[inline(always)]
    fn next_q(i: u16, q: Bits, f: Bits, qio0: Bits, qio3: Bits) -> Bits {
        let destination = destination(i);
        match destination.q {
            Shift::Down => q.shr(1).with(qio3.shl(3)),
            Shift::Up => q.shl(1).mask(0xf).with(qio0),
            Shift::No if destination.loads_q => f,
            Shift::No => q,
        }
    }

    // ---- Four-state -----------------------------------------------------

    /// The register `address` picks.
    fn read(&self, address: Bits) -> Bits {
        address.get().map_or(Bits::unknown(0xf), |n| self.ram[n as usize & 0xf])
    }

    /// What the pins read, if it is known what the chip is to do.
    fn inputs(ctx: &EvalContext<'_>) -> Option<Inputs> {
        let read = |pin| Bits::read(ctx, pin);
        let place = match (read(LSS_N).get()?, read(WRITE_N).get()) {
            (0, _) => Place::Least,
            (_, level) => [Place::Most, Place::Between][level? as usize & 1],
        };
        let i = read(I).get()?;
        Some(Inputs { i, place, oey_n: read(OEY_N), y: read(Y), sio0: read(SIO0), sio3: read(SIO3) })
    }

    /// The ALU's result, as far as it is known.
    fn result(&self, ctx: &EvalContext<'_>, i: u16, place: Place) -> Bits {
        let read = |pin| Bits::read(ctx, pin);
        let pick = |choice: Bits, low: Bits, high: Bits| match choice.get() {
            Some(0) => low,
            Some(_) => high,
            None => low.or_maybe(high),
        };
        let (a, b, ea_n, oeb_n) = (read(A), read(B), read(EA_N), read(OEB_N));
        let r = pick(ea_n, self.read(a), read(DA));
        let from_q = i & 1 == 1;
        let s = if from_q { self.q } else { pick(oeb_n, self.read(b), read(DB)) };
        let same = !from_q && a.x | b.x == 0 && a.v == b.v && [ea_n, oeb_n] == [Bits::known(0); 2];
        let (z, cn) = (read(Z), read(CN));
        let of = |r: u16, s: u16| {
            let each = move |z| cn.possible().map(move |cn| alu(i, place, z != 0, r, s, cn));
            z.possible().flat_map(each)
        };
        if same {
            // One register twice: an unknown one is still equal to itself.
            Bits::of(r.possible().flat_map(|r| of(r, r)))
        } else {
            Bits::of(r.possible().flat_map(|r| s.possible().flat_map(move |s| of(r, s))))
        }
    }

    /// The rising edge of the clock, or what may be one.
    fn clock(&mut self, edge: Edge, ctx: &EvalContext<'_>, given: Option<&Inputs>) {
        let read = |pin| Bits::read(ctx, pin);
        let enabled = |pin| edge.when(read(pin).get().map(|level| level == 0));
        let hold = |edge: Edge, held: Bits, next: Bits| edge.hold(held, next, held.or_maybe(next));
        let (y, q, signs_differ) = match given {
            Some(given) => {
                let i = given.i;
                let result = self.result(ctx, i, given.place);
                let y = self.outputs(given, result, self.q, self.signs_differ).y_pins;
                let compares = matches!(special(i), Some(0xa | 0xc));
                let signs_differ = if compares { result.bit(DIFFER) } else { self.signs_differ };
                (y, Am2903::next_q(i, self.q, result.mask(0xf), read(QIO0), read(QIO3)), signs_differ)
            }
            None => {
                let y = if read(OEY_N) == Bits::known(1) { read(Y) } else { Bits::unknown(0xf) };
                (y, Bits::unknown(0xf), Bits::unknown(1))
            }
        };
        let b = read(B);
        for address in b.possible() {
            let register = &mut self.ram[address as usize & 0xf];
            let next = if b.x == 0 { y } else { register.or_maybe(y) };
            *register = hold(enabled(WE_N), *register, next);
        }
        self.q = hold(enabled(IEN_N), self.q, q);
        self.signs_differ = hold(enabled(IEN_N), self.signs_differ, signs_differ);
    }

    // ---- Two-state ------------------------------------------------------

    #[inline(always)]
    fn known(&self, io: &impl PinBits) -> (Inputs, u16, Outputs) {
        let read = |pin| Bits::known(levels(io, pin));
        let high = |pin| levels(io, pin) & 1 == 1;
        let i = levels(io, I);
        let place = match (high(LSS_N), high(WRITE_N)) {
            (false, _) => Place::Least,
            (true, false) => Place::Most,
            (true, true) => Place::Between,
        };
        let register = |pin| self.ram[levels(io, pin) as usize & 0xf].v;
        let r = if high(EA_N) { levels(io, DA) } else { register(A) };
        let s = match (i & 1 == 1, high(OEB_N)) {
            (true, _) => self.q.v,
            (false, true) => levels(io, DB),
            (false, false) => register(B),
        };
        let result = alu(i, place, high(Z), r & 0xf, s & 0xf, levels(io, CN) & 1);
        let given = Inputs { i, place, oey_n: read(OEY_N), y: read(Y), sio0: read(SIO0), sio3: read(SIO3) };
        let (q, signs_differ) = (Bits::known(self.q.v), Bits::known(self.signs_differ.v));
        let outputs = self.outputs(&given, Bits::known(result), q, signs_differ);
        (given, result, outputs)
    }

    #[inline(always)]
    fn known_clock(&mut self, io: &impl PinBits) {
        let (Inputs { i, .. }, result, outputs) = self.known(io);
        if levels(io, WE_N) & 1 == 0 {
            self.ram[levels(io, B) as usize & 0xf] = outputs.y_pins;
        }
        if levels(io, IEN_N) & 1 == 0 {
            let ends = [QIO0, QIO3].map(|pin| Bits::known(levels(io, pin)));
            self.q = Am2903::next_q(i, Bits::known(self.q.v), Bits::known(result & 0xf), ends[0], ends[1]);
            if matches!(special(i), Some(0xa | 0xc)) {
                self.signs_differ = Bits::known(result >> DIFFER & 1);
            }
        }
    }

    #[inline(always)]
    fn known_drive(&self, io: &mut impl PinBits) {
        let (Inputs { i, place, .. }, _, out) = self.known(io);
        let enable = |io: &_, pin| if levels(io, pin) & 1 == 0 { 0xf } else { 0 };
        io.drive_enabled(Y, out.y.v as u64, enable(io, OEY_N));
        io.drive_enabled(DB, self.ram[levels(io, B) as usize & 0xf].v as u64, enable(io, OEB_N));
        for (pin, bit) in [(CN4, out.cn4), (G_N, out.g_n), (P_N, out.p_n)] {
            io.drive_enabled(pin, bit.v as u64, 1);
        }
        io.drive_enabled(Z, 0, (out.z.v ^ 1) as u64);
        let write_n = levels(io, IEN_N) & 1 | destination(i).keeps as u16;
        io.drive_enabled(WRITE_N, write_n as u64, (place == Place::Least) as u64);
        for (pin, bit) in [(SIO0, out.sio0), (SIO3, out.sio3), (QIO0, out.qio0), (QIO3, out.qio3)] {
            io.drive_enabled(pin, bit.unwrap_or_default().v as u64, bit.is_some() as u64);
        }
    }
}

impl Component for Am2903 {
    dls_core::snapshot_by_clone!();
    bit_code!("Am2903");

    fn is_timeless(&self) -> bool {
        true
    }

    /// Its registers make it so. Its outputs do follow its inputs too, but
    /// slices joined by their shift pins would else look like a loop.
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
        "am2903"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![
            PinSpec::input("a", 4),
            PinSpec::input("b", 4),
            PinSpec::input("i", 9),
            PinSpec::input("da", 4),
            PinSpec::input("cn", 1),
            PinSpec::input("ien_n", 1),
            PinSpec::sampled("we_n", 1),
            PinSpec::input("ea_n", 1),
            PinSpec::input("oeb_n", 1),
            PinSpec::input("oey_n", 1),
            PinSpec::input("lss_n", 1),
            PinSpec::input("cp", 1),
            PinSpec::inout("db", 4),
            PinSpec::inout("y", 4),
            PinSpec::inout("z", 1),
            PinSpec::inout("write_n", 1),
            PinSpec::inout("sio0", 1),
            PinSpec::inout("sio3", 1),
            PinSpec { sampled: true, ..PinSpec::inout("qio0", 1) },
            PinSpec { sampled: true, ..PinSpec::inout("qio3", 1) },
            PinSpec::output("cn4", 1),
            PinSpec::output("g_n", 1),
            PinSpec::output("p_n", 1),
        ]
    }

    /// About the Am2903A's way from an address to its flags. From `cn`, `z`
    /// or a shift pin the real chip takes about half as long.
    fn default_delay(&self) -> Delay {
        Delay::uniform(40 * NS)
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let given = Am2903::inputs(ctx);
        let edge = self.clock.step(ctx.input(CP).get(0));
        if edge != Edge::No {
            self.clock(edge, ctx, given.as_ref());
        }
        let read = |ctx: &EvalContext<'_>, pin| Bits::read(ctx, pin);
        let db = self.read(read(ctx, B)).enabled(read(ctx, OEB_N), 0xf);
        let (oey_n, lss_n, ien_n) = (read(ctx, OEY_N), read(ctx, LSS_N), read(ctx, IEN_N));
        self.shown.show(ctx, DB, 4, db);
        let unknown = Bits::unknown(1);
        let keeps = match &given {
            Some(given) => Bits::known(destination(given.i).keeps as u16),
            None => unknown,
        };
        // Not while the slice's place is unknown: `lss_n` and `write_n` may
        // be tied to one high level, which would then never be known.
        let least = lss_n == Bits::known(0);
        self.shown.show(ctx, WRITE_N, 1, least.then(|| ien_n.or(keeps)));
        let out = match &given {
            Some(given) => {
                let result = self.result(ctx, given.i, given.place);
                self.outputs(given, result, self.q, self.signs_differ)
            }
            None => Outputs {
                y: Bits::unknown(0xf),
                y_pins: Bits::unknown(0xf),
                z: unknown,
                cn4: unknown,
                g_n: unknown,
                p_n: unknown,
                sio0: Some(unknown),
                sio3: Some(unknown),
                qio0: Some(unknown),
                qio3: Some(unknown),
            },
        };
        self.shown.show(ctx, Y, 4, out.y.enabled(oey_n, 0xf));
        self.shown.show(ctx, Z, 1, (out.z != Bits::known(1)).then_some(out.z));
        for (pin, bit) in [(CN4, out.cn4), (G_N, out.g_n), (P_N, out.p_n)] {
            self.shown.show(ctx, pin, 1, Some(bit));
        }
        for (pin, bit) in [(SIO0, out.sio0), (SIO3, out.sio3), (QIO0, out.qio0), (QIO3, out.qio3)] {
            self.shown.show(ctx, pin, 1, bit);
        }
    }
}

impl BitCode for Am2903 {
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
