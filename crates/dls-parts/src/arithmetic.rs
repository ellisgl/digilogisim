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

/// A number of `width` bits, at most 64: two's complement if `signed`.
#[inline(always)]
fn wide(v: u64, width: u32, signed: bool) -> i128 {
    if signed { ((v << (64 - width)) as i64 >> (64 - width)) as i128 } else { v as i128 }
}

/// The pin's value, if all of it is known.
fn known(ctx: &EvalContext<'_>, pin: usize) -> Option<u64> {
    ctx.input(pin).to_u64()
}

/// Whether nothing drives any bit of the pin.
fn is_open(ctx: &EvalContext<'_>, pin: usize) -> bool {
    let v = ctx.input(pin);
    v.has_z() && *v == Value::z(v.width())
}

fn check_width(width: u32, what: &str) -> Result<u32, String> {
    if (1..=64).contains(&width) { Ok(width) } else { Err(format!("a {what} is 1 to 64 bits wide")) }
}

/// Multiplies two numbers, unsigned or two's complement, and adds a third:
/// `a * b + add`, in two halves.
///
/// Pins: `a`, `b`, `add` (unconnected, 0), `low`, `high`, each as wide as
/// the others. The result always fits, so that products of parts of wider
/// numbers can be added up from one multiplier to the next. An unknown
/// input bit makes both outputs `X`.
#[derive(Clone)]
pub struct Multiplier {
    width: u32,
    signed: bool,
}

impl Multiplier {
    pub fn new(width: u32, signed: bool) -> Result<Multiplier, String> {
        Ok(Multiplier { width: check_width(width, "multiplier")?, signed })
    }

    /// The low and the high half.
    #[inline(always)]
    fn multiply(&self, a: u64, b: u64, add: u64) -> (u64, u64) {
        let [a, b, add] = [a, b, add].map(|v| wide(v, self.width, self.signed));
        // Unsigned numbers of 64 bits may need all 128 bits of it.
        let v = a.wrapping_mul(b).wrapping_add(add) as u128;
        (v as u64 & ones(self.width), (v >> self.width) as u64 & ones(self.width))
    }
}

impl Component for Multiplier {
    dls_core::snapshot_by_clone!();
    bit_code!("Multiplier");

    fn is_timeless(&self) -> bool {
        true
    }

    fn type_name(&self) -> &'static str {
        "multiplier"
    }

    fn pins(&self) -> Vec<PinSpec> {
        let w = self.width;
        vec![
            PinSpec::input("a", w),
            PinSpec::input("b", w),
            PinSpec::input("add", w),
            PinSpec::output("low", w),
            PinSpec::output("high", w),
        ]
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(4 * GATE_DELAY)
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let w = self.width;
        let add = if is_open(ctx, 2) { Some(0) } else { known(ctx, 2) };
        let (low, high) = match (known(ctx, 0), known(ctx, 1), add) {
            (Some(a), Some(b), Some(add)) => {
                let (low, high) = self.multiply(a, b, add);
                (Value::from_u64(w, low), Value::from_u64(w, high))
            }
            _ => (Value::x(w), Value::x(w)),
        };
        ctx.drive(3, low);
        ctx.drive(4, high);
    }
}

impl BitCode for Multiplier {
    #[inline(always)]
    fn eval_code(&mut self, io: &mut impl PinBits) {
        let (low, high) = self.multiply(io.input(0), io.input(1), io.input(2));
        io.drive(3, low);
        io.drive(4, high);
    }
}

/// Divides two numbers, unsigned or two's complement.
///
/// Pins: `a`, `b`, `high`, `q` (`a / b`), `r` (what is left), each as wide
/// as the others. `high` is the upper half of a dividend twice as wide,
/// whose lower half is `a`; unconnected, `a` is all of it. A quotient that
/// does not fit loses its upper bits. A signed quotient is rounded towards
/// 0, and what is left has the sign of the dividend. Divided by 0, a number
/// is as divided by 1. An unknown input bit makes both outputs `X`.
#[derive(Clone)]
pub struct Divider {
    width: u32,
    signed: bool,
}

impl Divider {
    pub fn new(width: u32, signed: bool) -> Result<Divider, String> {
        Ok(Divider { width: check_width(width, "divider")?, signed })
    }

    /// The quotient, and what is left.
    #[inline(always)]
    fn divide(&self, a: u64, b: u64, high: Option<u64>) -> (u64, u64) {
        let w = self.width;
        let dividend = match high {
            Some(high) => wide(high, w, self.signed) << w | a as i128,
            None => wide(a, w, self.signed),
        };
        let divisor = match wide(b, w, self.signed) {
            0 => 1,
            b => b,
        };
        let (q, r) = if self.signed {
            (dividend.wrapping_div(divisor) as u64, dividend.wrapping_rem(divisor) as u64)
        } else {
            let (dividend, divisor) = (dividend as u128, divisor as u128);
            ((dividend / divisor) as u64, (dividend % divisor) as u64)
        };
        (q & ones(w), r & ones(w))
    }
}

impl Component for Divider {
    dls_core::snapshot_by_clone!();
    bit_code!("Divider");

    fn is_timeless(&self) -> bool {
        true
    }

    fn type_name(&self) -> &'static str {
        "divider"
    }

    fn pins(&self) -> Vec<PinSpec> {
        let w = self.width;
        vec![
            PinSpec::input("a", w),
            PinSpec::input("b", w),
            PinSpec::input("high", w),
            PinSpec::output("q", w),
            PinSpec::output("r", w),
        ]
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(4 * GATE_DELAY)
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let w = self.width;
        let high = if is_open(ctx, 2) { Some(None) } else { known(ctx, 2).map(Some) };
        let (q, r) = match (known(ctx, 0), known(ctx, 1), high) {
            (Some(a), Some(b), Some(high)) => {
                let (q, r) = self.divide(a, b, high);
                (Value::from_u64(w, q), Value::from_u64(w, r))
            }
            _ => (Value::x(w), Value::x(w)),
        };
        ctx.drive(3, q);
        ctx.drive(4, r);
    }
}

impl BitCode for Divider {
    #[inline(always)]
    fn eval_code(&mut self, io: &mut impl PinBits) {
        let high = (io.floating(2) != ones(self.width)).then(|| io.input(2));
        let (q, r) = self.divide(io.input(0), io.input(1), high);
        io.drive(3, q);
        io.drive(4, r);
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

    /// Runs `part` on numbers of its width, and gives two of its outputs.
    fn run(part: impl Component + 'static, inputs: &[(&str, i64)], outs: [&str; 2]) -> [String; 2] {
        let width = part.pins()[0].width;
        let open: Vec<&str> =
            ["add", "high"].into_iter().filter(|p| inputs.iter().all(|(name, _)| name != p)).collect();
        // The multiplier's `high` is an output, which stays connected.
        let open: Vec<&str> = open.into_iter().filter(|p| !outs.contains(p)).collect();
        let mut b = Bench::new(part, &open);
        for (pin, v) in inputs {
            let text = format!("{:#x}", *v as u64 & ones(width));
            b.set(&[(pin, &text)]);
        }
        outs.map(|pin| u64::from_str_radix(&b.get(pin), 2).map_or("x".into(), |v| v.to_string()))
    }

    #[test]
    fn a_multiplier_gives_both_halves() {
        let run = |width, signed, a, b, add: Option<i64>| {
            let mut inputs = vec![("a", a), ("b", b)];
            inputs.extend(add.map(|v| ("add", v)));
            run(Multiplier::new(width, signed).unwrap(), &inputs, ["low", "high"])
        };
        assert_eq!(run(8, false, 200, 100, None), ["32", "78"], "20000");
        assert_eq!(run(8, false, 255, 255, Some(255)), ["0", "255"], "the greatest");
        assert_eq!(run(8, true, -3, 5, None), ["241", "255"], "-15");
        assert_eq!(run(8, true, -128, -128, None), ["0", "64"]);
        assert_eq!(run(8, true, -3, 5, Some(-2)), ["239", "255"], "-17");
        let most = u64::MAX.to_string();
        assert_eq!(run(64, false, -1, -1, Some(-1)), ["0", &most]);
        assert_eq!(run(64, true, -1, -1, None), ["1", "0"]);
        assert_eq!(run(1, false, 1, 1, Some(1)), ["0", "1"]);
        assert!(Multiplier::new(65, false).is_err());
        let mut b = Bench::new(Multiplier::new(4, false).unwrap(), &[]);
        assert_eq!(b.set(&[("a", "x"), ("b", "0")]).get("low"), "xxxx");
    }

    #[test]
    fn a_divider_gives_the_quotient_and_what_is_left() {
        let run = |width, signed, a, b, high: Option<i64>| {
            let mut inputs = vec![("a", a), ("b", b)];
            inputs.extend(high.map(|v| ("high", v)));
            run(Divider::new(width, signed).unwrap(), &inputs, ["q", "r"])
        };
        assert_eq!(run(8, false, 200, 7, None), ["28", "4"]);
        assert_eq!(run(8, false, 200, 0, None), ["200", "0"], "by 0");
        assert_eq!(run(8, false, 32, 100, Some(78)), ["200", "0"], "20000 / 100");
        assert_eq!(run(8, true, -7, 2, None), ["253", "255"], "-3, and -1 left");
        assert_eq!(run(8, true, 7, -2, None), ["253", "1"], "-3, and 1 left");
        assert_eq!(run(8, true, -15, 4, Some(-1)), ["253", "253"], "-3, and -3 left");
        assert_eq!(run(8, true, -128, -1, None), ["128", "0"], "128 does not fit");
        assert_eq!(run(64, true, 0, -1, Some(i64::MIN)), ["0", "0"], "nor does this");
        assert_eq!(run(64, false, 0, -1, Some(-2)), [(u64::MAX - 1).to_string(), (u64::MAX - 1).to_string()]);
        assert!(Divider::new(65, false).is_err());
    }
}
