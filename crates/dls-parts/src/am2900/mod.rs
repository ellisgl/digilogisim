//! AMD's Am2900 bit-slice family: the chips whose pins are grouped. The
//! small ones, drawn and wired as packages, are in [`crate::dip`].
//!
//! A processor is built from slices of four bits side by side, told what to
//! do by the fields of a microinstruction. The chips are bipolar, so an
//! input left unconnected reads 1.
//!
//! The parts follow AMD's datasheets, and where those are unclear, the
//! readings of <https://github.com/ellisgl/Am29XXX>, whose reference models
//! the tests are checked against (`scripts/am2900_vectors.py`).

mod am2901;
mod am2903;
mod am2904;
mod am2909;
mod am2910;
mod am2914;
mod am29705;

#[cfg(test)]
mod tests;

pub use am2901::Am2901;
pub use am2903::Am2903;
pub use am2904::Am2904;
pub use am2909::Am2909;
pub use am2910::Am2910;
pub use am2914::Am2914;
pub use am29705::Am29705;

use dls_core::{EvalContext, PinBits, Value};

/// Bits of which some may not be known: a 1 in `x` is an unknown bit, whose
/// bit in `v` means nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Bits {
    v: u16,
    x: u16,
}

impl Bits {
    const fn known(v: u16) -> Bits {
        Bits { v, x: 0 }
    }

    const fn unknown(x: u16) -> Bits {
        Bits { v: 0, x }
    }

    /// What pin `pin` reads: open bits are 1.
    fn read(ctx: &EvalContext<'_>, pin: usize) -> Bits {
        let value = ctx.input(pin);
        let (val, mask) = (value.val_words()[0], value.mask_words()[0]);
        // Of the bits that are no level, X has a 1 in the first plane and Z
        // a 0.
        Bits { v: (val | mask) as u16, x: (val & mask) as u16 }
    }

    fn get(self) -> Option<u16> {
        (self.x == 0).then_some(self.v)
    }

    /// Bit `n`, as the lowest of a number.
    fn bit(self, n: u32) -> Bits {
        Bits { v: self.v >> n & 1, x: self.x >> n & 1 }
    }

    fn mask(self, bits: u16) -> Bits {
        Bits { v: self.v & bits, x: self.x & bits }
    }

    fn shl(self, n: u32) -> Bits {
        Bits { v: self.v << n, x: self.x << n }
    }

    fn shr(self, n: u32) -> Bits {
        Bits { v: self.v >> n, x: self.x >> n }
    }

    /// These bits and `other`, which has none in common with them.
    fn with(self, other: Bits) -> Bits {
        Bits { v: self.v & !self.x | other.v & !other.x, x: self.x | other.x }
    }

    /// What is known if it is either this or `other`.
    fn or_maybe(self, other: Bits) -> Bits {
        Bits { v: self.v, x: self.x | other.x | (self.v ^ other.v) }
    }

    fn or(self, other: Bits) -> Bits {
        let ones = self.v & !self.x | other.v & !other.x;
        Bits { v: ones, x: (self.x | other.x) & !ones }
    }

    fn and(self, other: Bits) -> Bits {
        let zeros = !(self.v | self.x) | !(other.v | other.x);
        Bits { v: self.v & other.v & !zeros, x: (self.x | other.x) & !zeros }
    }

    fn xor(self, other: Bits) -> Bits {
        Bits { v: self.v ^ other.v, x: self.x | other.x }
    }

    /// One bit: 1 if they are all 0.
    fn is_zero(self) -> Bits {
        let ones = self.v & !self.x != 0;
        Bits { v: (self.v | self.x == 0) as u16, x: (self.x != 0 && !ones) as u16 }
    }

    /// These `width` bits and a carry in; the bit above them is the carry
    /// out.
    fn plus(self, carry: Bits, width: u32) -> Bits {
        let (mut sum, mut carry) = (Bits::default(), carry.bit(0));
        for n in 0..width {
            let bit = self.bit(n);
            let level = match (bit.get(), carry.get()) {
                (Some(bit), Some(carry)) => Bits::known(bit ^ carry),
                _ => Bits::unknown(1),
            };
            sum = sum.with(level.shl(n));
            carry = match (bit.get(), carry.get()) {
                (Some(0), _) | (_, Some(0)) => Bits::default(),
                (Some(_), Some(_)) => Bits::known(1),
                _ => Bits::unknown(1),
            };
        }
        sum.with(carry.shl(width))
    }

    fn not(self, all: u16) -> Bits {
        Bits { v: !self.v & all, x: self.x }
    }

    /// These `width` bits less one, 0 going round to all ones.
    fn less_one(self, width: u32) -> Bits {
        let all = !0 >> (16 - width);
        // -(-n + 1) of the ones' complement.
        self.not(all).plus(Bits::known(1), width).mask(all).not(all)
    }

    /// What a three-state output shows of them, of its `all` bits, enabled
    /// by a 0 on `off`.
    fn enabled(self, off: Bits, all: u16) -> Option<Bits> {
        match off.get() {
            Some(0) => Some(self),
            Some(_) => None,
            None => Some(Bits::unknown(all)),
        }
    }

    /// Every number it may be.
    fn possible(self) -> impl Iterator<Item = u16> + Clone {
        let Bits { v, x } = self;
        let mut next = Some(0);
        std::iter::from_fn(move || {
            let subset = next?;
            next = (subset != x).then(|| (subset.wrapping_sub(x)) & x);
            Some(v & !x | subset)
        })
    }

    /// What is known of a result that is one of `results`.
    fn of(results: impl Iterator<Item = u16>) -> Bits {
        Bits::any(results.map(Bits::known))
    }

    /// What is known of what is one of `ways`.
    fn any(ways: impl Iterator<Item = Bits>) -> Bits {
        ways.reduce(Bits::or_maybe).unwrap_or_default()
    }

    /// Its `width` bits as a pin's value.
    fn value(self, width: u32) -> Value {
        Value::from_planes_u64(width, (self.v | self.x) as u64, self.x as u64)
    }
}

/// What a chip last drove on each of its `N` pins, in planes.
#[derive(Clone, Copy, Debug)]
struct Shown<const N: usize>([Option<(u16, u16)>; N]);

impl<const N: usize> Shown<N> {
    const fn new() -> Shown<N> {
        Shown([None; N])
    }

    /// Drives `bits` on a pin, or lets go of it, if that is new.
    fn show(&mut self, ctx: &mut EvalContext<'_>, pin: usize, width: u32, bits: Option<Bits>) {
        let value = bits.map_or(Value::z(width), |bits| bits.value(width));
        let planes = (value.val_words()[0] as u16, value.mask_words()[0] as u16);
        if self.0[pin].replace(planes) != Some(planes) {
            ctx.drive(pin, value);
        }
    }
}

/// What pin `pin` reads in a compiled circuit: open bits are 1.
#[inline(always)]
fn levels(io: &impl PinBits, pin: usize) -> u16 {
    (io.input(pin) | io.floating(pin)) as u16
}
