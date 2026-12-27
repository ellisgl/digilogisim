//! The shifter, the multiplier and the divider.

use dls_core::{BitCode, Component, Delay, EvalContext, PinBits, PinSpec, Value};

use crate::{GATE_DELAY, ones};

/// What a [`Shifter`] does with the bits of its input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShiftKind {
    /// Towards the highest bit, with zeros coming in.
    Left,
    /// Towards bit 0, with zeros coming in.
    Right,
    /// Towards bit 0, with copies of the highest bit coming in: the sign of
    /// a two's complement number.
    Arithmetic,
    /// Towards the highest bit, those that go out coming in below.
    RotateLeft,
    /// Towards bit 0, those that go out coming in above.
    RotateRight,
}

/// Shifts a value by any number of bits.
///
/// Pins: `in`, `by` (as many bits as it takes to shift by one less than the
/// width), `out`. An unknown `by` gives `X`; an unknown bit of `in` only
/// where it goes to.
#[derive(Clone)]
pub struct Shifter {
    width: u32,
    kind: ShiftKind,
}

impl Shifter {
    pub fn new(width: u32, kind: ShiftKind) -> Shifter {
        Shifter { width, kind }
    }

    fn by_width(&self) -> u32 {
        (u32::BITS - (self.width - 1).leading_zeros()).max(1)
    }
}

impl Component for Shifter {
    dls_core::snapshot_by_clone!();
    bit_code!("Shifter", |s: &Shifter| s.width <= 64);

    fn is_timeless(&self) -> bool {
        true
    }

    fn type_name(&self) -> &'static str {
        "shifter"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![
            PinSpec::input("in", self.width),
            PinSpec::input("by", self.by_width()),
            PinSpec::output("out", self.width),
        ]
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(2 * GATE_DELAY)
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let w = self.width;
        let Some(by) = ctx.input(1).to_u64() else {
            return ctx.drive(2, Value::x(w));
        };
        let mut v = ctx.input(0).clone();
        v.and_assign(&Value::ones(w)); // Z on `in` goes out as X
        let (by, turn) = (by.min(w as u64) as u32, by as u32 % w);
        // The bits that come in, then those of `v` from bit `from` up, put
        // at bit `to`.
        let moved = |mut out: Value, from: u32, to: u32| {
            if from.max(to) < w {
                out.splice(to, &v.slice(from, w - from.max(to)));
            }
            out
        };
        let out = match self.kind {
            ShiftKind::Left => moved(Value::zero(w), 0, by),
            ShiftKind::Right => moved(Value::zero(w), by, 0),
            ShiftKind::Arithmetic => moved(Value::filled(w, v.get(w - 1)), by, 0),
            ShiftKind::RotateLeft => moved(moved(Value::zero(w), (w - turn) % w, 0), 0, turn),
            ShiftKind::RotateRight => moved(moved(Value::zero(w), 0, (w - turn) % w), turn, 0),
        };
        ctx.drive(2, out);
    }
}

impl BitCode for Shifter {
    #[inline(always)]
    fn eval_code(&mut self, io: &mut impl PinBits) {
        let (w, all) = (self.width, ones(self.width));
        let (v, by) = (io.input(0), io.input(1) as u32);
        // The highest bit at the top of the word, for its copies.
        let signed = (v << (64 - w)) as i64;
        let rotated = |left: u32| if left == 0 { v } else { v << left | v >> (w - left) };
        let out = match self.kind {
            ShiftKind::Left => v.checked_shl(by).unwrap_or(0),
            ShiftKind::Right => v.checked_shr(by).unwrap_or(0),
            ShiftKind::Arithmetic => (signed >> (64 - w) >> by.min(63)) as u64,
            ShiftKind::RotateLeft => rotated(by % w),
            ShiftKind::RotateRight => rotated((w - by % w) % w),
        };
        io.drive(2, out & all);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::Bench;

    #[test]
    fn a_shifter_moves_bits() {
        use ShiftKind::*;
        let run = |width: u32, kind: ShiftKind, v: &str, by: &str| {
            Bench::new(Shifter::new(width, kind), &[]).set(&[("in", v), ("by", by)]).get("out")
        };
        for (kind, by, want) in [
            (Left, "0", "10010110"),
            (Left, "3", "10110000"),
            (Right, "3", "00010010"),
            (Arithmetic, "3", "11110010"),
            (Arithmetic, "7", "11111111"),
            (RotateLeft, "3", "10110100"),
            (RotateRight, "3", "11010010"),
            (RotateRight, "0", "10010110"),
        ] {
            assert_eq!(run(8, kind, "0b10010110", by), want, "{kind:?} by {by}");
        }
        assert_eq!(run(8, Arithmetic, "0b01101001", "3"), "00001101", "a positive number");
        // Five bits can be shifted by up to 7.
        for (kind, want) in [
            (Left, "00000"),
            (Right, "00000"),
            (Arithmetic, "11111"),
            (RotateLeft, "01010"),
            (RotateRight, "10010"),
        ] {
            assert_eq!(
                run(5, kind, "0b10010", if kind == RotateRight { "5" } else { "7" }),
                want,
                "{kind:?}"
            );
        }
        assert_eq!(run(4, Left, "0b1x01", "1"), "x010", "an unknown bit moves along");
        assert_eq!(run(4, Left, "0b1001", "x"), "xxxx");
        assert_eq!(run(1, Left, "1", "1"), "0", "one bit wide");
        assert_eq!(run(100, RotateLeft, "1", "99").find('1'), Some(0));
    }
}
