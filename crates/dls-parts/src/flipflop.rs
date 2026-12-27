//! Flip-flops and latches (1 bit).
//!
//! Unconnected (`Z`) control inputs are inactive: asynchronous `set` and
//! `reset` read as 0, a latch's `en` reads as 0.

use dls_core::{BitIo, Component, Delay, EvalContext, Logic, PinSpec, Value};

use crate::GATE_DELAY;
use crate::edge::{Clock, Edge};

/// `Z` (unconnected) reads as `0`.
fn z_low(l: Logic) -> Logic {
    if l == Logic::Z { Logic::Zero } else { l }
}

fn not(l: Logic) -> Logic {
    match l {
        Logic::Zero => Logic::One,
        Logic::One => Logic::Zero,
        _ => Logic::X,
    }
}

/// Unknown stays unknown; `Z` on a data input latches as `X`.
fn known(l: Logic) -> Logic {
    if l == Logic::Z { Logic::X } else { l }
}

/// What an edge-triggered flip-flop does on a rising clock edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlipFlopKind {
    /// `q` takes `d`. Pins: `d`.
    D,
    /// `q` toggles while `t` is 1. Pins: `t`.
    T,
    /// `j k`: 00 holds, 01 resets, 10 sets, 11 toggles. Pins: `j`, `k`.
    Jk,
}

/// A rising-edge flip-flop with asynchronous, active-high `set` and
/// `reset` (both active: `q` and `nq` are both 1, as on a 74x74).
///
/// Pins: data input(s) (see [`FlipFlopKind`]), `clk`, `set`, `reset`, `q`,
/// `nq`.
#[derive(Clone)]
pub struct FlipFlop {
    kind: FlipFlopKind,
    initial: Logic,
    state: Logic,
    clock: Clock,
    /// True while set or reset is (or may be) overriding the state.
    forced: bool,
}

impl FlipFlop {
    /// `initial` is the power-on state; `X` if `None`.
    pub fn new(kind: FlipFlopKind, initial: Option<bool>) -> FlipFlop {
        let initial = initial.map_or(Logic::X, Logic::from);
        FlipFlop { kind, initial, state: initial, clock: Clock::new(), forced: false }
    }

    fn data_pins(&self) -> usize {
        if self.kind == FlipFlopKind::Jk { 2 } else { 1 }
    }

    fn drive(&self, ctx: &mut EvalContext<'_>, q: Logic, nq: Logic, delay: Option<u64>) {
        let n = self.data_pins();
        match delay {
            Some(d) => {
                ctx.drive_after(n + 3, Value::bit(q), d);
                ctx.drive_after(n + 4, Value::bit(nq), d);
            }
            None => {
                ctx.drive(n + 3, Value::bit(q));
                ctx.drive(n + 4, Value::bit(nq));
            }
        }
    }
}

impl Component for FlipFlop {
    dls_core::snapshot_by_clone!();
    bits_by_type!("FlipFlop");

    fn is_timeless(&self) -> bool {
        true
    }

    fn type_name(&self) -> &'static str {
        match self.kind {
            FlipFlopKind::D => "d_flip_flop",
            FlipFlopKind::T => "t_flip_flop",
            FlipFlopKind::Jk => "jk_flip_flop",
        }
    }

    fn pins(&self) -> Vec<PinSpec> {
        let mut pins = match self.kind {
            FlipFlopKind::D => vec![PinSpec::sampled("d", 1)],
            FlipFlopKind::T => vec![PinSpec::sampled("t", 1)],
            FlipFlopKind::Jk => vec![PinSpec::sampled("j", 1), PinSpec::sampled("k", 1)],
        };
        pins.extend([
            PinSpec::input("clk", 1),
            PinSpec::input("set", 1),
            PinSpec::input("reset", 1),
            PinSpec::output("q", 1),
            PinSpec::output("nq", 1),
        ]);
        pins
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(GATE_DELAY)
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        // Inputs are not settled yet at time 0; their changes evaluate the
        // part again.
        let n = self.data_pins();
        self.clock = Clock::at(ctx.input(n).get(0));
        self.state = self.initial;
        self.forced = false;
        self.drive(ctx, self.state, not(self.state), Some(0));
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let n = self.data_pins();
        let edge = self.clock.step(ctx.input(n).get(0));
        if self.evaluate_async(ctx) {
            return;
        }
        if edge != Edge::No {
            let input = |i: usize| known(ctx.input(i).get(0));
            let next = match self.kind {
                FlipFlopKind::D => input(0),
                FlipFlopKind::T => match input(0) {
                    Logic::Zero => self.state,
                    Logic::One => not(self.state),
                    _ => Logic::X,
                },
                FlipFlopKind::Jk => match (input(0), input(1)) {
                    (Logic::Zero, Logic::Zero) => self.state,
                    (Logic::Zero, Logic::One) => Logic::Zero,
                    (Logic::One, Logic::Zero) => Logic::One,
                    (Logic::One, Logic::One) => not(self.state),
                    _ => Logic::X,
                },
            };
            self.state = edge.hold(self.state, next, Logic::X);
            let toggles = match self.kind {
                FlipFlopKind::D => false,
                FlipFlopKind::T => input(0) != Logic::Zero,
                FlipFlopKind::Jk => input(0) != Logic::Zero && input(1) != Logic::Zero,
            };
            self.drive(ctx, self.state, not(self.state), None);
            if !toggles && edge == Edge::Yes {
                let data = (1 << n) - 1;
                ctx.settle(data | 1 << (n + 1) | 1 << (n + 2));
            }
        }
    }

    fn has_bits(&self) -> bool {
        true
    }

    fn init_bits(&mut self, io: &mut BitIo<'_>) {
        let n = self.data_pins();
        self.clock = Clock::at(Logic::from(io.input(n) & 1 == 1));
        self.state = Logic::from(self.initial == Logic::One);
        self.forced = false;
        self.drive_bits(io, self.state == Logic::One, self.state != Logic::One);
    }

    fn rising_clocks(&self) -> u64 {
        1 << self.data_pins()
    }

    fn clocks_moved(&mut self, _fell: u64, rose: u64) {
        self.clock = Clock::at(Logic::from(rose != 0)); // its one rising clock
    }

    /// An unknown state is 0 here.
    #[inline]
    fn eval_bits(&mut self, io: &mut BitIo<'_>) {
        let n = self.data_pins();
        // The engine tells it of a rising `clk` and notes a falling one
        // itself (`rising_clocks`).
        let edge = io.rose(n);
        let (set, reset) = (io.input(n + 1) & 1 == 1, io.input(n + 2) & 1 == 1);
        if set || reset {
            self.state = Logic::from(set && !reset);
            self.forced = true;
            return self.drive_bits(io, set, reset);
        }
        let mut q = self.state == Logic::One;
        if edge {
            let input = |i: usize| io.input(i) & 1 == 1;
            q = match self.kind {
                FlipFlopKind::D => input(0),
                FlipFlopKind::T => q ^ input(0),
                FlipFlopKind::Jk => (input(0) && !q) || (!input(1) && q),
            };
            self.state = Logic::from(q);
        }
        if edge || std::mem::take(&mut self.forced) {
            self.drive_bits(io, q, !q);
        }
    }
}

impl FlipFlop {
    fn drive_bits(&self, io: &mut BitIo<'_>, q: bool, nq: bool) {
        let n = self.data_pins();
        io.drive(n + 3, q as u64);
        io.drive(n + 4, nq as u64);
    }

    /// Applies `set` / `reset`. Returns true if either may be active (the
    /// clock is then ignored).
    fn evaluate_async(&mut self, ctx: &mut EvalContext<'_>) -> bool {
        let n = self.data_pins();
        let set = z_low(ctx.input(n + 1).get(0));
        let reset = z_low(ctx.input(n + 2).get(0));
        let (q, nq) = match (set, reset) {
            (Logic::Zero, Logic::Zero) => {
                if std::mem::take(&mut self.forced) {
                    self.drive(ctx, self.state, not(self.state), None);
                }
                return false;
            }
            (Logic::One, Logic::Zero) => (Logic::One, Logic::Zero),
            (Logic::Zero, Logic::One) => (Logic::Zero, Logic::One),
            (Logic::One, Logic::One) => (Logic::One, Logic::One),
            // An unknown set or reset spoils the state only if it could
            // change it.
            (_, Logic::Zero) if self.state == Logic::One => (Logic::One, Logic::Zero),
            (Logic::Zero, _) if self.state == Logic::Zero => (Logic::Zero, Logic::One),
            _ => (Logic::X, Logic::X),
        };
        self.state = if q == nq { Logic::X } else { q };
        self.forced = true;
        self.drive(ctx, q, nq, None);
        true
    }
}

/// A level-sensitive latch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LatchKind {
    /// `q` follows `d` while `en` is 1 and holds while it is 0. Pins: `d`,
    /// `en`.
    D,
    /// Set-reset latch: `s` sets, `r` resets; both active gives `q` and
    /// `nq` both 0, as with cross-coupled NOR gates. Pins: `s`, `r`.
    Sr,
}

/// A latch. Pins: inputs (see [`LatchKind`]), `q`, `nq`. Starts unknown.
#[derive(Clone)]
pub struct Latch {
    kind: LatchKind,
    state: Logic,
}

impl Latch {
    pub fn new(kind: LatchKind) -> Latch {
        Latch { kind, state: Logic::X }
    }
}

impl Component for Latch {
    dls_core::snapshot_by_clone!();
    bits_by_type!("Latch");

    fn is_timeless(&self) -> bool {
        true
    }

    fn type_name(&self) -> &'static str {
        match self.kind {
            LatchKind::D => "d_latch",
            LatchKind::Sr => "sr_latch",
        }
    }

    fn pins(&self) -> Vec<PinSpec> {
        let (a, b) = match self.kind {
            LatchKind::D => ("d", "en"),
            LatchKind::Sr => ("s", "r"),
        };
        vec![PinSpec::input(a, 1), PinSpec::input(b, 1), PinSpec::output("q", 1), PinSpec::output("nq", 1)]
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(GATE_DELAY)
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let a = ctx.input(0).get(0);
        let b = z_low(ctx.input(1).get(0));
        let (q, nq) = match self.kind {
            LatchKind::D => {
                match b {
                    Logic::One => self.state = known(a),
                    Logic::Zero => {}
                    _ => {
                        if known(a) != self.state {
                            self.state = Logic::X;
                        }
                    }
                }
                (self.state, not(self.state))
            }
            LatchKind::Sr => match (z_low(a), b) {
                (Logic::Zero, Logic::Zero) => (self.state, not(self.state)),
                (Logic::One, Logic::Zero) => {
                    self.state = Logic::One;
                    (Logic::One, Logic::Zero)
                }
                (Logic::Zero, Logic::One) => {
                    self.state = Logic::Zero;
                    (Logic::Zero, Logic::One)
                }
                (Logic::One, Logic::One) => {
                    self.state = Logic::X;
                    (Logic::Zero, Logic::Zero)
                }
                _ => {
                    self.state = Logic::X;
                    (Logic::X, Logic::X)
                }
            },
        };
        ctx.drive(2, Value::bit(q));
        ctx.drive(3, Value::bit(nq));
    }

    fn has_bits(&self) -> bool {
        true
    }

    /// An unknown state is 0 here.
    #[inline]
    fn eval_bits(&mut self, io: &mut BitIo<'_>) {
        let (a, b) = (io.input(0) & 1 == 1, io.input(1) & 1 == 1);
        let (q, nq) = match self.kind {
            LatchKind::D => {
                let q = if b { a } else { self.state == Logic::One };
                (q, !q)
            }
            LatchKind::Sr if a || b => (a && !b, b && !a),
            LatchKind::Sr => (self.state == Logic::One, self.state != Logic::One),
        };
        self.state = Logic::from(q);
        io.drive(2, q as u64);
        io.drive(3, nq as u64);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::Bench;

    #[test]
    fn d_flip_flop_samples_on_rising_edges() {
        let mut b = Bench::new(FlipFlop::new(FlipFlopKind::D, None), &["set", "reset"]);
        assert_eq!((b.get("q"), b.get("nq")), ("x".into(), "x".into()));
        b.set(&[("d", "1")]);
        assert_eq!(b.get("q"), "x", "no edge yet");
        b.clock("clk");
        assert_eq!((b.get("q"), b.get("nq")), ("1".into(), "0".into()));
        b.set(&[("d", "0")]);
        assert_eq!(b.get("q"), "1", "holds between edges");
        b.set(&[("clk", "1")]);
        assert_eq!(b.get("q"), "0");
        b.set(&[("d", "1")]);
        assert_eq!(b.get("q"), "0", "only the edge samples");
    }

    #[test]
    fn async_set_and_reset_override_the_clock() {
        let mut b = Bench::new(FlipFlop::new(FlipFlopKind::D, Some(false)), &[]);
        assert_eq!(b.get("q"), "0", "initial state");
        b.set(&[("set", "1")]);
        assert_eq!((b.get("q"), b.get("nq")), ("1".into(), "0".into()));
        b.set(&[("d", "0")]).clock("clk");
        assert_eq!(b.get("q"), "1", "clock ignored while set");
        b.set(&[("reset", "1")]);
        assert_eq!((b.get("q"), b.get("nq")), ("1".into(), "1".into()), "both active");
        b.set(&[("set", "0")]);
        assert_eq!((b.get("q"), b.get("nq")), ("0".into(), "1".into()));
        b.set(&[("reset", "0"), ("d", "1")]).clock("clk");
        assert_eq!(b.get("q"), "1");
    }

    #[test]
    fn t_flip_flop_divides_by_two() {
        let mut b = Bench::new(FlipFlop::new(FlipFlopKind::T, Some(false)), &["set", "reset"]);
        b.set(&[("t", "1")]);
        let mut seen = Vec::new();
        for _ in 0..4 {
            b.clock("clk");
            seen.push(b.get("q"));
        }
        assert_eq!(seen, ["1", "0", "1", "0"]);
        b.set(&[("t", "0")]).clock("clk");
        assert_eq!(b.get("q"), "0");
    }

    #[test]
    fn jk_flip_flop_truth_table() {
        let mut b = Bench::new(FlipFlop::new(FlipFlopKind::Jk, Some(false)), &["set", "reset"]);
        let mut step = |j: &str, k: &str| {
            b.set(&[("j", j), ("k", k)]).clock("clk");
            b.get("q")
        };
        assert_eq!(step("1", "0"), "1", "set");
        assert_eq!(step("0", "0"), "1", "hold");
        assert_eq!(step("0", "1"), "0", "reset");
        assert_eq!(step("1", "1"), "1", "toggle");
        assert_eq!(step("1", "1"), "0", "toggle");
        assert_eq!(step("x", "0"), "x");
    }

    #[test]
    fn d_latch_is_transparent_while_enabled() {
        let mut b = Bench::new(Latch::new(LatchKind::D), &[]);
        b.set(&[("en", "1"), ("d", "1")]);
        assert_eq!(b.get("q"), "1");
        b.set(&[("d", "0")]);
        assert_eq!((b.get("q"), b.get("nq")), ("0".into(), "1".into()));
        b.set(&[("en", "0")]).set(&[("d", "1")]);
        assert_eq!(b.get("q"), "0", "holds");
    }

    #[test]
    fn sr_latch() {
        let mut b = Bench::new(Latch::new(LatchKind::Sr), &[]);
        assert_eq!(b.get("q"), "x");
        b.set(&[("s", "1")]).set(&[("s", "0")]);
        assert_eq!((b.get("q"), b.get("nq")), ("1".into(), "0".into()));
        b.set(&[("r", "1")]).set(&[("r", "0")]);
        assert_eq!((b.get("q"), b.get("nq")), ("0".into(), "1".into()));
        b.set(&[("s", "1"), ("r", "1")]);
        assert_eq!((b.get("q"), b.get("nq")), ("0".into(), "0".into()));
    }
}
