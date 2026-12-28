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

#[cfg(test)]
mod tests;

pub use am2901::Am2901;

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
    fn of(mut results: impl Iterator<Item = u16>) -> Bits {
        let first = Bits::known(results.next().unwrap_or(0));
        results.fold(first, |all, one| all.or_maybe(Bits::known(one)))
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
