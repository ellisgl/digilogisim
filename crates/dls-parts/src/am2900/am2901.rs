//! The Am2901 four-bit microprocessor slice.

use super::{Bits, levels};
use crate::edge::{Clock, Edge};
use dls_core::{BitCode, Component, Delay, EvalContext, Logic, NS, PinBits, PinSpec, Value};

const A: usize = 0;
const B: usize = 1;
const I: usize = 2;
const D: usize = 3;
const CN: usize = 4;
const OE_N: usize = 5;
const CP: usize = 6;
const RAM0: usize = 7;
const RAM3: usize = 8;
const Q0: usize = 9;
const Q3: usize = 10;
const Y: usize = 11;
const F3: usize = 12;
const F_ZERO: usize = 13;
const CN4: usize = 14;
const OVR: usize = 15;
const P_N: usize = 16;
const G_N: usize = 17;

/// The pins after [`Q3`], in order, are outputs of their own, but for `y`
/// and `f_zero`, plain ones that show a bit of [`alu`]'s result.
const FLAGS: [(usize, u32); 5] = [(F3, 3), (CN4, 4), (OVR, 5), (P_N, 6), (G_N, 7)];
/// The bit of [`alu`]'s result that says that F is 0.
const ZERO: u32 = 8;

/// The Am2901: sixteen 4-bit registers and a Q register, an ALU of eight
/// functions, and shifters for what goes back into them. Slices side by
/// side, sharing `a`, `b`, `i` and `cp`, make a wider processor.
///
/// Pins: `a` and `b` (register addresses; `b` is also the one written),
/// `i` (nine bits of the microinstruction: source, function and
/// destination, three bits each from the bottom), `d` (data in), `cn`
/// (carry in), `oe_n` (0 enables `y`), `cp` (the clock), the shifters' ends
/// `ram0`, `ram3`, `q0` and `q3`, which join the next slice's, `y` (data
/// out), and the flags: `f3` (the sign), `f_zero` (open collector, so that
/// the slices' join with one pull-up), `cn4` (carry out), `ovr`, and `p_n`
/// and `g_n` for an Am2902.
///
/// The registers and Q change as `cp` rises; everything else follows from
/// the inputs and the registers at any time. The real chip writes a register
/// while `cp` is low, and holds what was read then in latches: with inputs
/// that keep still while it is low, as they must, it is the same. The
/// registers start at 0.
#[derive(Clone)]
pub struct Am2901 {
    ram: [Bits; 16],
    q: Bits,
    clock: Clock,
    /// What it last drove on each pin.
    shown: [Option<(u16, u16)>; 18],
}

/// The ALU, functions 0 to 7 (ADD, SUBR, SUBS, OR, AND, NOTRS, EXOR,
/// EXNOR): F in bits 0 to 3, then Cn+4, OVR, ~P, ~G and F = 0.
///
/// Each function is an addition of R and S, with one of them complemented
/// for some, whose carries the logic functions leave out of F; the flags
/// are those the datasheet's figure 9 gives for all of them.
#[inline(always)]
pub(super) fn alu(function: u16, r: u16, s: u16, cn: u16) -> u16 {
    let r = if matches!(function, 1 | 5 | 6) { !r & 0xf } else { r };
    let s = if function == 2 { !s & 0xf } else { s };
    let (any, both) = (r | s, r & s);
    let carry_3 = |r: u16, s: u16, cn: u16| ((r & 7) + (s & 7) + cn) >> 3;
    let carry_4 = |r: u16, s: u16, cn: u16| (r + s + cn) >> 4;
    let (f, cn4, ovr, p_n, g_n) = match function {
        0..=2 => {
            let c = carry_4(r, s, cn);
            ((r + s + cn) & 0xf, c, carry_3(r, s, cn) ^ c, (any != 0xf) as u16, carry_4(r, s, 0) ^ 1)
        }
        3 => {
            let c = (any != 0xf) as u16 | cn;
            (any, c, c, 0, (any == 0xf) as u16)
        }
        4 | 5 => {
            let c = (both != 0) as u16 | cn;
            (both, c, c, 0, (both == 0) as u16)
        }
        _ => {
            let (nr, ns) = (!r & 0xf, !s & 0xf);
            let ovr = carry_3(nr, ns, cn) ^ carry_4(nr, ns, cn);
            (!(r ^ s) & 0xf, carry_4(r, s, cn ^ 1) ^ 1, ovr, (both != 0) as u16, carry_4(r, s, 1))
        }
    };
    f | cn4 << 4 | ovr << 5 | p_n << 6 | g_n << 7 | ((f == 0) as u16) << ZERO
}

/// Where the ALU's operands come from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Zero,
    A,
    B,
    D,
    Q,
}

/// R and S for each source code.
const SOURCES: [(Source, Source); 8] = {
    use Source::*;
    [(A, Q), (A, B), (Zero, Q), (Zero, B), (Zero, A), (D, A), (D, Q), (D, Zero)]
};

/// Which way the shifters move, and which of the shift pins the chip then
/// drives: `ram0` and `q0` moving down, `ram3` and `q3` moving up.
#[inline(always)]
fn shift(destination: u16) -> (bool, bool) {
    (destination >> 1 == 2, destination >> 1 == 3)
}

impl Default for Am2901 {
    fn default() -> Am2901 {
        Am2901 { ram: [Bits::default(); 16], q: Bits::default(), clock: Clock::new(), shown: [None; 18] }
    }
}

impl Am2901 {
    pub fn new() -> Am2901 {
        Am2901::default()
    }

    /// Register `n`, if it is known.
    pub fn register(&self, n: usize) -> Option<u8> {
        self.ram[n].get().map(|v| v as u8)
    }

    /// The Q register, if it is known.
    pub fn q(&self) -> Option<u8> {
        self.q.get().map(|v| v as u8)
    }

    // ---- Four-state -----------------------------------------------------

    /// The register `address` picks.
    fn read(&self, address: Bits) -> Bits {
        address.get().map_or(Bits::unknown(0xf), |n| self.ram[n as usize & 0xf])
    }

    /// The ALU's result, as far as it is known.
    fn result(&self, i: u16, a: Bits, b: Bits, d: Bits, cn: Bits) -> Bits {
        let (r, s) = SOURCES[i as usize & 7];
        let operand = |source| match source {
            Source::Zero => Bits::default(),
            Source::A => self.read(a),
            Source::B => self.read(b),
            Source::D => d,
            Source::Q => self.q,
        };
        let function = i >> 3 & 7;
        let same = (r, s) == (Source::A, Source::B) && a.x | b.x == 0 && a.v == b.v;
        let (r, s) = (operand(r), operand(s));
        let of = |r: u16, s: u16| cn.possible().map(move |cn| alu(function, r, s, cn));
        if same {
            // One register twice: an unknown one is still equal to itself.
            Bits::of(r.possible().flat_map(|r| of(r, r)))
        } else {
            Bits::of(r.possible().flat_map(|r| s.possible().flat_map(move |s| of(r, s))))
        }
    }

    /// The rising edge of the clock, or what may be one.
    fn clock(&mut self, edge: Edge, ctx: &EvalContext<'_>, inputs: [Bits; 5]) {
        let [i, a, b, d, cn] = inputs;
        let held = |held: Bits, next: Bits| edge.hold(held, next, held.or_maybe(next));
        let Some(i) = i.get() else {
            // It may do anything with them.
            self.ram = [Bits::unknown(0xf); 16];
            self.q = Bits::unknown(0xf);
            return;
        };
        let f = self.result(i, a, b, d, cn).mask(0xf);
        let destination = i >> 6 & 7;
        let (down, up) = shift(destination);
        let shifted = |v: Bits, low: usize, high: usize| {
            if down {
                v.shr(1).with(Bits::read(ctx, high).shl(3))
            } else if up {
                v.shl(1).mask(0xf).with(Bits::read(ctx, low))
            } else {
                v
            }
        };
        if destination >= 2 {
            let next = shifted(f, RAM0, RAM3);
            for address in b.possible() {
                let register = &mut self.ram[address as usize & 0xf];
                let next = if b.x == 0 { next } else { register.or_maybe(next) };
                *register = held(*register, next);
            }
        }
        match destination {
            0 => self.q = held(self.q, f),
            4 | 6 => self.q = held(self.q, shifted(self.q, Q0, Q3)),
            _ => {}
        }
    }

    /// Drives `bits` on a pin, if that is new.
    fn show(&mut self, ctx: &mut EvalContext<'_>, pin: usize, width: u32, bits: Option<Bits>) {
        let value = bits.map_or(Value::z(width), |bits| bits.value(width));
        let planes = (value.val_words()[0] as u16, value.mask_words()[0] as u16);
        if self.shown[pin].replace(planes) != Some(planes) {
            ctx.drive(pin, value);
        }
    }

    // ---- Two-state ------------------------------------------------------

    /// The ALU's result in a compiled circuit, where all is known.
    #[inline(always)]
    fn known_result(&self, io: &impl PinBits, i: u16) -> u16 {
        let a = self.ram[levels(io, A) as usize & 0xf].v;
        let b = self.ram[levels(io, B) as usize & 0xf].v;
        let d = levels(io, D) & 0xf;
        let (r, s) = match i & 7 {
            0 => (a, self.q.v),
            1 => (a, b),
            2 => (0, self.q.v),
            3 => (0, b),
            4 => (0, a),
            5 => (d, a),
            6 => (d, self.q.v),
            _ => (d, 0),
        };
        alu(i >> 3 & 7, r, s, levels(io, CN) & 1)
    }

    #[inline(always)]
    fn known_clock(&mut self, io: &impl PinBits, i: u16) {
        let f = self.known_result(io, i) & 0xf;
        let destination = i >> 6 & 7;
        let (down, up) = shift(destination);
        let shifted = |v: u16, low: usize, high: usize| {
            if down {
                v >> 1 | (levels(io, high) & 1) << 3
            } else if up {
                v << 1 & 0xf | levels(io, low) & 1
            } else {
                v
            }
        };
        if destination >= 2 {
            self.ram[levels(io, B) as usize & 0xf] = Bits::known(shifted(f, RAM0, RAM3));
        }
        match destination {
            0 => self.q = Bits::known(f),
            4 | 6 => self.q = Bits::known(shifted(self.q.v, Q0, Q3)),
            _ => {}
        }
    }

    #[inline(always)]
    fn known_drive(&self, io: &mut impl PinBits, i: u16) {
        let result = self.known_result(io, i);
        let y = if i >> 6 & 7 == 2 { self.ram[levels(io, A) as usize & 0xf].v } else { result & 0xf };
        io.drive_enabled(Y, y as u64, if levels(io, OE_N) & 1 == 0 { 0xf } else { 0 });
        for (pin, bit) in FLAGS {
            io.drive_enabled(pin, (result >> bit & 1) as u64, 1);
        }
        io.drive_enabled(F_ZERO, 0, (result >> ZERO & 1 ^ 1) as u64);
        let (down, up) = shift(i >> 6 & 7);
        for (pin, bits, bit, on) in
            [(RAM0, result, 0, down), (Q0, self.q.v, 0, down), (RAM3, result, 3, up), (Q3, self.q.v, 3, up)]
        {
            io.drive_enabled(pin, (bits >> bit & 1) as u64, on as u64);
        }
    }
}

impl Component for Am2901 {
    dls_core::snapshot_by_clone!();
    bit_code!("Am2901");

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
        "am2901"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![
            PinSpec::input("a", 4),
            PinSpec::input("b", 4),
            PinSpec::input("i", 9),
            PinSpec::input("d", 4),
            PinSpec::input("cn", 1),
            PinSpec::input("oe_n", 1),
            PinSpec::input("cp", 1),
            PinSpec { sampled: true, ..PinSpec::inout("ram0", 1) },
            PinSpec { sampled: true, ..PinSpec::inout("ram3", 1) },
            PinSpec { sampled: true, ..PinSpec::inout("q0", 1) },
            PinSpec { sampled: true, ..PinSpec::inout("q3", 1) },
            PinSpec::output("y", 4),
            PinSpec::output("f3", 1),
            PinSpec::output("f_zero", 1),
            PinSpec::output("cn4", 1),
            PinSpec::output("ovr", 1),
            PinSpec::output("p_n", 1),
            PinSpec::output("g_n", 1),
        ]
    }

    /// The Am2901C's longest ways through, from an address or the clock.
    /// From `cn` the real chip takes about half as long.
    fn default_delay(&self) -> Delay {
        Delay::uniform(40 * NS)
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let inputs = [I, A, B, D, CN].map(|pin| Bits::read(ctx, pin));
        let edge = self.clock.step(ctx.input(CP).get(0));
        if edge != Edge::No {
            self.clock(edge, ctx, inputs);
        }
        let [i, a, b, d, cn] = inputs;
        let (result, y, down, up) = match i.get() {
            Some(i) => {
                let result = self.result(i, a, b, d, cn);
                let (down, up) = shift(i >> 6 & 7);
                let y = if i >> 6 & 7 == 2 { self.read(a) } else { result.mask(0xf) };
                (result, y, Some(down), Some(up))
            }
            None => (Bits::unknown(0x1ff), Bits::unknown(0xf), None, None),
        };
        let y = match Bits::read(ctx, OE_N).get() {
            Some(0) => Some(y),
            Some(_) => None,
            None => Some(Bits::unknown(0xf)),
        };
        self.show(ctx, Y, 4, y);
        for (pin, bit) in FLAGS {
            self.show(ctx, pin, 1, Some(result.bit(bit)));
        }
        let zero = result.bit(ZERO);
        self.show(ctx, F_ZERO, 1, (zero != Bits::known(1)).then_some(zero));
        let q = self.q;
        for (pin, bit, on) in
            [(RAM0, result.bit(0), down), (Q0, q.bit(0), down), (RAM3, result.bit(3), up), (Q3, q.bit(3), up)]
        {
            let bit = match on {
                Some(on) => on.then_some(bit),
                None => Some(Bits::unknown(1)),
            };
            self.show(ctx, pin, 1, bit);
        }
    }
}

impl BitCode for Am2901 {
    #[inline]
    fn init_code(&mut self, io: &mut impl PinBits) {
        self.known_drive(io, levels(io, I));
    }

    #[inline(always)]
    fn eval_code(&mut self, io: &mut impl PinBits) {
        let i = levels(io, I);
        if io.rose(CP) {
            self.known_clock(io, i);
        }
        self.known_drive(io, i);
    }
}
