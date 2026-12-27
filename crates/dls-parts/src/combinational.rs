//! Multiplexers, decoders, comparators, the ALU, and bus splitters /
//! mergers.

use std::borrow::Cow;

use dls_core::{BitIo, Component, Delay, EvalContext, Logic, PinSpec, Value, Wire};

use crate::{GATE_DELAY, ones};

/// `prefix0`, `prefix1`, ...
fn indexed(prefix: &str, i: usize) -> Cow<'static, str> {
    Cow::Owned(format!("{prefix}{i}"))
}

/// `Z` (unconnected) reads as `1`.
fn z_high(l: Logic) -> Logic {
    if l == Logic::Z { Logic::One } else { l }
}

/// Selects one of `2^select` inputs.
///
/// Pins: `in0` .. `in{n-1}` (`width`), `sel` (`select` bits), `out`. An
/// unknown select gives `X`.
#[derive(Clone)]
pub struct Mux {
    width: u32,
    select: u32,
}

impl Mux {
    pub fn new(width: u32, select: u32) -> Result<Mux, String> {
        if !(1..=8).contains(&select) {
            return Err("a multiplexer has 1 to 8 select bits".into());
        }
        Ok(Mux { width, select })
    }
}

impl Component for Mux {
    dls_core::snapshot_by_clone!();
    bits_by_type!("Mux");

    fn is_timeless(&self) -> bool {
        true
    }

    fn type_name(&self) -> &'static str {
        "mux"
    }

    fn pins(&self) -> Vec<PinSpec> {
        let n = 1usize << self.select;
        let mut pins: Vec<PinSpec> = (0..n).map(|i| PinSpec::input(indexed("in", i), self.width)).collect();
        pins.push(PinSpec::input("sel", self.select));
        pins.push(PinSpec::output("out", self.width));
        pins
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(2 * GATE_DELAY)
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let n = 1usize << self.select;
        let out = match ctx.input(n).to_u64() {
            Some(sel) => {
                ctx.hold(n, sel as usize);
                let mut v = ctx.input(sel as usize).clone();
                v.and_assign(&Value::ones(self.width)); // Z passes as X
                v
            }
            None => Value::x(self.width),
        };
        ctx.drive(n + 1, out);
    }

    fn has_bits(&self) -> bool {
        self.width <= 64
    }

    #[inline]
    fn eval_bits(&mut self, io: &mut BitIo<'_>) {
        let n = 1usize << self.select;
        io.drive(n + 1, io.input(io.input(n) as usize & (n - 1)));
    }
}

/// Sets the one output numbered by its input.
///
/// Pins: `in` (`select` bits), `en` (1 bit; unconnected means enabled),
/// `out0` .. `out{n-1}` (1 bit each). Disabled: all outputs 0. Unknown
/// input: all outputs `X`.
#[derive(Clone)]
pub struct Decoder {
    select: u32,
}

impl Decoder {
    pub fn new(select: u32) -> Result<Decoder, String> {
        if !(1..=8).contains(&select) {
            return Err("a decoder has 1 to 8 input bits".into());
        }
        Ok(Decoder { select })
    }
}

impl Component for Decoder {
    dls_core::snapshot_by_clone!();
    bits_by_type!("Decoder");

    fn is_timeless(&self) -> bool {
        true
    }

    fn type_name(&self) -> &'static str {
        "decoder"
    }

    fn pins(&self) -> Vec<PinSpec> {
        let mut pins = vec![PinSpec::input("in", self.select), PinSpec::input("en", 1)];
        pins.extend((0..1usize << self.select).map(|i| PinSpec::output(indexed("out", i), 1)));
        pins
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(2 * GATE_DELAY)
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let n = 1usize << self.select;
        let en = z_high(ctx.input(1).get(0));
        let sel = ctx.input(0).to_u64();
        for i in 0..n {
            let bit = match (en, sel) {
                (Logic::Zero, _) => Logic::Zero,
                (Logic::One, Some(s)) => Logic::from(s as usize == i),
                _ => Logic::X,
            };
            ctx.drive(2 + i, Value::bit(bit));
        }
    }

    fn has_bits(&self) -> bool {
        true
    }

    #[inline]
    fn eval_bits(&mut self, io: &mut BitIo<'_>) {
        let n = 1usize << self.select;
        let en = (io.input(1) | io.floating(1)) & 1 == 1;
        let sel = io.input(0) as usize;
        for i in 0..n {
            io.drive(2 + i, (en && sel == i) as u64);
        }
    }
}

/// Priority encoder: gives the number of the highest input that is `1`.
///
/// Pins: `in0` .. `in{n-1}` (1 bit each, `Z` reads as `0`), `out`
/// (`select` bits), `valid` (`1` when any input is `1`). An unknown input
/// above the highest `1` makes the outputs `X`.
#[derive(Clone)]
pub struct Encoder {
    select: u32,
}

impl Encoder {
    pub fn new(select: u32) -> Result<Encoder, String> {
        if !(1..=8).contains(&select) {
            return Err("an encoder has 1 to 8 output bits".into());
        }
        Ok(Encoder { select })
    }
}

impl Component for Encoder {
    dls_core::snapshot_by_clone!();
    bits_by_type!("Encoder");

    fn is_timeless(&self) -> bool {
        true
    }

    fn type_name(&self) -> &'static str {
        "encoder"
    }

    fn pins(&self) -> Vec<PinSpec> {
        let mut pins: Vec<PinSpec> =
            (0..1usize << self.select).map(|i| PinSpec::input(indexed("in", i), 1)).collect();
        pins.push(PinSpec::output("out", self.select));
        pins.push(PinSpec::output("valid", 1));
        pins
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(2 * GATE_DELAY)
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let n = 1usize << self.select;
        let mut found = None;
        for i in (0..n).rev() {
            match ctx.input(i).get(0) {
                Logic::One => {
                    found = Some(Some(i));
                    break;
                }
                Logic::Zero | Logic::Z => {}
                Logic::X => {
                    found = Some(None);
                    break;
                }
            }
        }
        let (out, valid) = match found {
            Some(Some(i)) => (Value::from_u64(self.select, i as u64), Value::bit(Logic::One)),
            None => (Value::from_u64(self.select, 0), Value::bit(Logic::Zero)),
            Some(None) => (Value::x(self.select), Value::bit(Logic::X)),
        };
        ctx.drive(n, out);
        ctx.drive(n + 1, valid);
    }

    fn has_bits(&self) -> bool {
        true
    }

    #[inline]
    fn eval_bits(&mut self, io: &mut BitIo<'_>) {
        let n = 1usize << self.select;
        let found = (0..n).rev().find(|&i| io.input(i) & 1 == 1);
        io.drive(n, found.unwrap_or(0) as u64);
        io.drive(n + 1, found.is_some() as u64);
    }
}

/// Compares two numbers, unsigned or two's complement.
///
/// Pins: `a`, `b`, `lt`, `eq`, `gt` (1 bit each). Unknown inputs give `X`
/// outputs.
#[derive(Clone)]
pub struct Comparator {
    width: u32,
    signed: bool,
}

impl Comparator {
    pub fn new(width: u32, signed: bool) -> Comparator {
        Comparator { width, signed }
    }
}

impl Component for Comparator {
    dls_core::snapshot_by_clone!();
    bits_by_type!("Comparator");

    fn is_timeless(&self) -> bool {
        true
    }

    fn type_name(&self) -> &'static str {
        "comparator"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![
            PinSpec::input("a", self.width),
            PinSpec::input("b", self.width),
            PinSpec::output("lt", 1),
            PinSpec::output("eq", 1),
            PinSpec::output("gt", 1),
        ]
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(2 * GATE_DELAY)
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        use std::cmp::Ordering::*;
        let (a, b) = (ctx.input(0), ctx.input(1));
        let sign = |v: &Value| v.get(self.width - 1);
        let order = a.cmp_unsigned(b).map(|order| match (sign(a), sign(b)) {
            (Logic::One, Logic::Zero) if self.signed => Less,
            (Logic::Zero, Logic::One) if self.signed => Greater,
            _ => order,
        });
        for (pin, want) in [(2, Less), (3, Equal), (4, Greater)] {
            let bit = order.map_or(Logic::X, |o| Logic::from(o == want));
            ctx.drive(pin, Value::bit(bit));
        }
    }

    fn has_bits(&self) -> bool {
        self.width <= 64
    }

    #[inline]
    fn eval_bits(&mut self, io: &mut BitIo<'_>) {
        // With their signs turned round, signed numbers compare as unsigned
        // ones do.
        let sign = (self.signed as u64) << (self.width - 1);
        let (a, b) = (io.input(0) ^ sign, io.input(1) ^ sign);
        io.drive(2, (a < b) as u64);
        io.drive(3, (a == b) as u64);
        io.drive(4, (a > b) as u64);
    }
}

/// An arithmetic / logic unit.
///
/// Pins: `a`, `b`, `op` (3 bits), `out`, `carry`, `zero` (1 bit each).
///
/// | op | out | carry |
/// |---|---|---|
/// | 0 | a + b | carry out |
/// | 1 | a - b | 1 when there is no borrow (a >= b), as with a + !b + 1 |
/// | 2 | a AND b | 0 |
/// | 3 | a OR b | 0 |
/// | 4 | a XOR b | 0 |
/// | 5 | NOT a | 0 |
/// | 6 | a shifted left one bit | the bit shifted out |
/// | 7 | a shifted right one bit | the bit shifted out |
///
/// `zero` is 1 when `out` is all zeros. An unknown `op` gives `X`.
#[derive(Clone)]
pub struct Alu {
    width: u32,
}

impl Alu {
    pub fn new(width: u32) -> Alu {
        Alu { width }
    }
}

impl Component for Alu {
    dls_core::snapshot_by_clone!();
    bits_by_type!("Alu");

    fn is_timeless(&self) -> bool {
        true
    }

    fn type_name(&self) -> &'static str {
        "alu"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![
            PinSpec::input("a", self.width),
            PinSpec::input("b", self.width),
            PinSpec::input("op", 3),
            PinSpec::output("out", self.width),
            PinSpec::output("carry", 1),
            PinSpec::output("zero", 1),
        ]
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(4 * GATE_DELAY)
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let w = self.width;
        let (a, b) = (ctx.input(0), ctx.input(1));
        let (out, carry) = match ctx.input(2).to_u64() {
            Some(0) => a.add(b, Logic::Zero),
            Some(1) => a.add(&b.not(), Logic::One),
            Some(2) => (with(a, |v| v.and_assign(b)), Logic::Zero),
            Some(3) => (with(a, |v| v.or_assign(b)), Logic::Zero),
            Some(4) => (with(a, |v| v.xor_assign(b)), Logic::Zero),
            Some(5) => (a.not(), Logic::Zero),
            Some(6) => {
                let mut v = Value::zero(w);
                if w > 1 {
                    v.splice(1, &a.slice(0, w - 1));
                }
                (known(v), known_bit(a.get(w - 1)))
            }
            Some(7) => {
                let mut v = Value::zero(w);
                if w > 1 {
                    v.splice(0, &a.slice(1, w - 1));
                }
                (known(v), known_bit(a.get(0)))
            }
            _ => (Value::x(w), Logic::X),
        };
        let zero = match out.to_u64() {
            Some(n) => Logic::from(n == 0),
            None if out.is_known() => Logic::Zero, // wider than 64 bits and not all zero
            None => Logic::X,
        };
        ctx.drive(3, out);
        ctx.drive(4, Value::bit(carry));
        ctx.drive(5, Value::bit(zero));
    }

    fn has_bits(&self) -> bool {
        self.width <= 64
    }

    #[inline]
    fn eval_bits(&mut self, io: &mut BitIo<'_>) {
        let (w, all) = (self.width, ones(self.width));
        let (a, b) = (io.input(0), io.input(1));
        let sum = |b: u64, carry: u128| {
            let sum = a as u128 + b as u128 + carry;
            (sum as u64 & all, (sum >> w) as u64 & 1)
        };
        let (out, carry) = match io.input(2) & 7 {
            0 => sum(b, 0),
            1 => sum(!b & all, 1),
            2 => (a & b, 0),
            3 => (a | b, 0),
            4 => (a ^ b, 0),
            5 => (!a & all, 0),
            6 => (a << 1 & all, a >> (w - 1) & 1),
            _ => (a >> 1, a & 1),
        };
        io.drive(3, out);
        io.drive(4, carry);
        io.drive(5, (out == 0) as u64);
    }
}

/// `f` applied to a copy of `v`.
fn with(v: &Value, f: impl FnOnce(&mut Value)) -> Value {
    let mut v = v.clone();
    f(&mut v);
    v
}

/// `Z` bits become `X`.
fn known(v: Value) -> Value {
    with(&v, |x| x.and_assign(&Value::ones(v.width())))
}

fn known_bit(l: Logic) -> Logic {
    if l == Logic::Z { Logic::X } else { l }
}

pub(crate) fn check_fields(fields: &[u32]) -> Result<u32, String> {
    if fields.is_empty() || fields.contains(&0) {
        return Err("give at least one field, each at least 1 bit wide".into());
    }
    if fields.len() > 256 {
        return Err("at most 256 fields".into());
    }
    fields.iter().try_fold(0u32, |sum, &f| sum.checked_add(f)).ok_or_else(|| "fields too wide".to_string())
}

/// Splits a bus into fields, least significant first.
///
/// Pins: `in` (sum of the field widths), `out0` .. `out{n-1}`. Signals
/// flow one way, from the bus to the fields.
#[derive(Clone)]
pub struct Split {
    fields: Vec<u32>,
    width: u32,
}

impl Split {
    pub fn new(fields: Vec<u32>) -> Result<Split, String> {
        let width = check_fields(&fields)?;
        Ok(Split { fields, width })
    }
}

impl Component for Split {
    dls_core::snapshot_by_clone!();

    fn type_name(&self) -> &'static str {
        "split"
    }

    fn pins(&self) -> Vec<PinSpec> {
        let mut pins = vec![PinSpec::input("in", self.width)];
        pins.extend(self.fields.iter().enumerate().map(|(i, &w)| PinSpec::output(indexed("out", i), w)));
        pins
    }

    fn wiring(&self) -> Option<Vec<Vec<Wire>>> {
        let mut lo = 0;
        Some(
            self.fields
                .iter()
                .map(|&width| {
                    let wire = Wire { input: 0, lo, width };
                    lo += width;
                    vec![wire]
                })
                .collect(),
        )
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let mut lo = 0;
        for (i, &w) in self.fields.iter().enumerate() {
            let field = ctx.input(0).slice(lo, w);
            ctx.drive(1 + i, field);
            lo += w;
        }
    }
}

/// Joins fields into a bus, least significant first.
///
/// Pins: `in0` .. `in{n-1}`, `out` (sum of the field widths). Signals flow
/// one way, from the fields to the bus.
#[derive(Clone)]
pub struct Merge {
    fields: Vec<u32>,
    width: u32,
}

impl Merge {
    pub fn new(fields: Vec<u32>) -> Result<Merge, String> {
        let width = check_fields(&fields)?;
        Ok(Merge { fields, width })
    }
}

impl Component for Merge {
    dls_core::snapshot_by_clone!();

    fn type_name(&self) -> &'static str {
        "merge"
    }

    fn pins(&self) -> Vec<PinSpec> {
        let mut pins: Vec<PinSpec> =
            self.fields.iter().enumerate().map(|(i, &w)| PinSpec::input(indexed("in", i), w)).collect();
        pins.push(PinSpec::output("out", self.width));
        pins
    }

    fn wiring(&self) -> Option<Vec<Vec<Wire>>> {
        let wires = self.fields.iter().enumerate().map(|(input, &width)| Wire { input, lo: 0, width });
        Some(vec![wires.collect()])
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let mut out = Value::zero(self.width);
        let mut lo = 0;
        for (i, &w) in self.fields.iter().enumerate() {
            out.splice(lo, ctx.input(i));
            lo += w;
        }
        ctx.drive(self.fields.len(), out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::Bench;

    #[test]
    fn mux_selects_an_input() {
        let mut b = Bench::new(Mux::new(4, 2).unwrap(), &[]);
        b.set(&[("in0", "0x1"), ("in1", "0x2"), ("in2", "0x4"), ("in3", "0x8")]);
        for (sel, out) in [("0", "0001"), ("1", "0010"), ("2", "0100"), ("3", "1000")] {
            b.set(&[("sel", sel)]);
            assert_eq!(b.get("out"), out, "sel {sel}");
        }
        b.set(&[("sel", "0bx1")]);
        assert_eq!(b.get("out"), "xxxx");
    }

    #[test]
    fn encoder_picks_highest() {
        let b = Bench::new(Encoder::new(2).unwrap(), &["in0", "in1", "in2", "in3"]);
        assert_eq!((b.get("out"), b.get("valid")), ("00".into(), "0".into()), "no inputs");
        let mut b = Bench::new(Encoder::new(2).unwrap(), &[]);
        b.set(&[("in0", "1"), ("in1", "0"), ("in2", "1"), ("in3", "0")]);
        assert_eq!((b.get("out"), b.get("valid")), ("10".into(), "1".into()));
        b.set(&[("in3", "x")]);
        assert_eq!((b.get("out"), b.get("valid")), ("xx".into(), "x".into()));
        b.set(&[("in3", "1")]);
        assert_eq!(b.get("out"), "11");
    }

    #[test]
    fn decoder_outputs() {
        let mut b = Bench::new(Decoder::new(2).unwrap(), &["en"]);
        b.set(&[("in", "2")]);
        let outs = |b: &Bench| (0..4).map(|i| b.get(&format!("out{i}"))).collect::<Vec<_>>().join("");
        assert_eq!(outs(&b), "0010", "enabled while en is unconnected");
        let mut b = Bench::new(Decoder::new(2).unwrap(), &[]);
        b.set(&[("in", "3"), ("en", "1")]);
        assert_eq!(outs(&b), "0001");
        b.set(&[("en", "0")]);
        assert_eq!(outs(&b), "0000");
        b.set(&[("en", "1"), ("in", "0bx0")]);
        assert_eq!(outs(&b), "xxxx");
    }

    #[test]
    fn comparator_of_signed_numbers() {
        let mut b = Bench::new(Comparator::new(4, true), &[]);
        for (x, y, want) in [("0xf", "1", "100"), ("1", "0xf", "001"), ("8", "0xf", "100"), ("9", "9", "010")]
        {
            b.set(&[("a", x), ("b", y)]);
            assert_eq!(b.get("lt") + &b.get("eq") + &b.get("gt"), want, "{x} {y}");
        }
        b.set(&[("a", "0bx000")]);
        assert_eq!(b.get("lt"), "x");
    }

    #[test]
    fn comparator() {
        let mut b = Bench::new(Comparator::new(8, false), &[]);
        let res = |b: &Bench| [b.get("lt"), b.get("eq"), b.get("gt")].concat();
        b.set(&[("a", "3"), ("b", "200")]);
        assert_eq!(res(&b), "100");
        b.set(&[("a", "200")]);
        assert_eq!(res(&b), "010");
        b.set(&[("b", "0")]);
        assert_eq!(res(&b), "001");
        b.set(&[("b", "x")]);
        assert_eq!(res(&b), "xxx");
    }

    #[test]
    fn alu_operations() {
        let mut b = Bench::new(Alu::new(8), &[]);
        b.set(&[("a", "0b1100_1010"), ("b", "0b0110_0110")]);
        let mut run = |op: &str| {
            b.set(&[("op", op)]);
            (b.get("out"), b.get("carry"), b.get("zero"))
        };
        let r = |o: &str, c: &str, z: &str| (o.to_string(), c.to_string(), z.to_string());
        assert_eq!(run("0"), r("00110000", "1", "0"), "202 + 102 = 304");
        assert_eq!(run("1"), r("01100100", "1", "0"), "202 - 102 = 100, no borrow");
        assert_eq!(run("2"), r("01000010", "0", "0"));
        assert_eq!(run("3"), r("11101110", "0", "0"));
        assert_eq!(run("4"), r("10101100", "0", "0"));
        assert_eq!(run("5"), r("00110101", "0", "0"));
        assert_eq!(run("6"), r("10010100", "1", "0"));
        assert_eq!(run("7"), r("01100101", "0", "0"));
        b.set(&[("a", "5"), ("b", "5"), ("op", "1")]);
        assert_eq!((b.get("out"), b.get("carry"), b.get("zero")), r("00000000", "1", "1"));
        b.set(&[("a", "4")]);
        assert_eq!(b.get("carry"), "0", "4 - 5 borrows");
        b.set(&[("op", "x")]);
        assert_eq!(b.get("zero"), "x");
    }

    #[test]
    fn split_and_merge() {
        let mut s = Bench::new(Split::new(vec![4, 3, 1]).unwrap(), &[]);
        s.set(&[("in", "0b1_010_0110")]);
        assert_eq!([s.get("out0"), s.get("out1"), s.get("out2")], ["0110", "010", "1"]);
        let mut m = Bench::new(Merge::new(vec![1, 2]).unwrap(), &[]);
        m.set(&[("in0", "1"), ("in1", "0bz0")]);
        assert_eq!(m.get("out"), "z01");
        assert!(Split::new(vec![]).is_err());
        assert!(Merge::new(vec![2, 0]).is_err());
    }
}
