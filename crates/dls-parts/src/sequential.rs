//! Registers and counters.

use dls_core::{BitIo, Component, Delay, EvalContext, Logic, PinSpec, Value};

use crate::edge::{Clock, Edge};
use crate::{GATE_DELAY, known_bits, ones};

/// Edge-triggered register: on each rising edge of `clk` (see [`Edge`])
/// while `en` is 1, `q` takes the value of `d`. `clr` sets `q` to 0 at
/// once, whatever the clock. `q` starts at `initial`, or `X` if none is
/// given.
///
/// Pins: `d`, `clk` (1 bit), `q`, `en` (1 bit; unconnected means enabled),
/// `clr` (1 bit; unconnected means inactive).
#[derive(Clone)]
pub struct Register {
    width: u32,
    initial: Option<Value>,
    clock: Clock,
    state: Value,
}

impl Register {
    pub fn new(width: u32, initial: Option<Value>) -> Register {
        if let Some(v) = &initial {
            assert_eq!(v.width(), width, "initial value width must match register width");
        }
        Register { width, initial, clock: Clock::new(), state: Value::x(width) }
    }
}

impl Component for Register {
    dls_core::snapshot_by_clone!();
    bits_by_type!("Register");

    fn is_timeless(&self) -> bool {
        true
    }

    fn type_name(&self) -> &'static str {
        "register"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![
            PinSpec::sampled("d", self.width),
            PinSpec::input("clk", 1),
            PinSpec::output("q", self.width),
            PinSpec::sampled("en", 1),
            PinSpec::input("clr", 1),
        ]
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(GATE_DELAY)
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        self.clock = Clock::at(ctx.input(1).get(0));
        self.state = self.initial.clone().unwrap_or_else(|| Value::x(self.width));
        ctx.drive_after(2, self.state.clone(), 0);
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let edge = self.clock.step(ctx.input(1).get(0));
        let before = self.state.clone();
        match ctx.input(4).get(0) {
            Logic::One => {
                self.state = Value::zero(self.width);
                ctx.settle(1 << 4);
            }
            Logic::X => {
                if self.state != Value::zero(self.width) {
                    self.state = Value::x(self.width);
                }
            }
            _ => {
                if edge != Edge::No {
                    let mut d = ctx.input(0).clone();
                    d.and_assign(&Value::ones(self.width)); // Z on d latches as X
                    match ctx.input(3).get(0) {
                        Logic::One | Logic::Z if edge == Edge::Yes => {
                            self.state = d;
                            ctx.settle(1 << 0 | 1 << 3 | 1 << 4);
                        }
                        Logic::Zero => ctx.settle(1 << 3 | 1 << 4),
                        // It may take `d`, or not.
                        _ => {
                            if d != self.state {
                                self.state = Value::x(self.width);
                            }
                        }
                    }
                }
            }
        }
        if self.state != before {
            ctx.drive(2, self.state.clone());
        }
    }

    fn has_bits(&self) -> bool {
        self.width <= 64
    }

    fn init_bits(&mut self, io: &mut BitIo<'_>) {
        self.clock = Clock::at(Logic::from(io.input(1) & 1 == 1));
        let q = self.initial.as_ref().map_or(0, known_bits);
        self.state = Value::from_u64(self.width, q);
        io.drive(2, q);
    }

    fn rising_clocks(&self) -> u64 {
        1 << 1
    }

    fn clocks_moved(&mut self, _fell: u64, rose: u64) {
        self.clock = Clock::at(Logic::from(rose != 0)); // its one rising clock
    }

    #[inline]
    fn eval_bits(&mut self, io: &mut BitIo<'_>) {
        // The engine tells it of a rising `clk` and notes a falling one
        // itself (`rising_clocks`).
        let edge = io.rose(1);
        let q = if io.input(4) & 1 == 1 {
            0
        } else if edge && (io.input(3) | io.floating(3)) & 1 == 1 {
            io.input(0)
        } else {
            return;
        };
        self.state = Value::from_u64(self.width, q);
        io.drive(2, q);
    }
}

/// A synchronous binary counter (like a 74x161, any width). On each
/// rising edge of `clk`: if `load` is 1, `q` takes `d`; otherwise, if `en`
/// is 1, `q` counts up, wrapping to 0. `clr` sets `q` to 0 at once.
/// `carry` is 1 while `en` is 1 and `q` is all ones.
///
/// Pins: `d`, `clk`, `q`, `carry`, `load`, `en`, `clr` (control pins 1 bit;
/// unconnected `load` and `clr` are inactive, unconnected `en` enables).
#[derive(Clone)]
pub struct Counter {
    width: u32,
    initial: Option<Value>,
    clock: Clock,
    state: Value,
}

impl Counter {
    pub fn new(width: u32, initial: Option<Value>) -> Counter {
        if let Some(v) = &initial {
            assert_eq!(v.width(), width, "initial value width must match counter width");
        }
        Counter { width, initial, clock: Clock::new(), state: Value::x(width) }
    }

    fn outputs(&self, ctx: &mut EvalContext<'_>) {
        let en = match ctx.input(5).get(0) {
            Logic::Z => Logic::One,
            l => l,
        };
        let full = if self.state == Value::ones(self.width) {
            Logic::One
        } else if self.state.is_known() {
            Logic::Zero
        } else {
            Logic::X
        };
        let carry = match (en, full) {
            (Logic::Zero, _) | (_, Logic::Zero) => Logic::Zero,
            (Logic::One, Logic::One) => Logic::One,
            _ => Logic::X,
        };
        ctx.drive(2, self.state.clone());
        ctx.drive(3, Value::bit(carry));
    }
}

impl Component for Counter {
    dls_core::snapshot_by_clone!();
    bits_by_type!("Counter");

    fn is_timeless(&self) -> bool {
        true
    }

    fn type_name(&self) -> &'static str {
        "counter"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![
            PinSpec::sampled("d", self.width),
            PinSpec::input("clk", 1),
            PinSpec::output("q", self.width),
            PinSpec::output("carry", 1),
            PinSpec::sampled("load", 1),
            PinSpec::input("en", 1),
            PinSpec::input("clr", 1),
        ]
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(2 * GATE_DELAY)
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        self.clock = Clock::at(ctx.input(1).get(0));
        self.state = self.initial.clone().unwrap_or_else(|| Value::x(self.width));
        ctx.drive_after(2, self.state.clone(), 0);
        ctx.drive_after(3, Value::x(1), 0);
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let edge = self.clock.step(ctx.input(1).get(0));
        let w = self.width;
        match ctx.input(6).get(0) {
            Logic::One => self.state = Value::zero(w),
            Logic::X => {
                if self.state != Value::zero(w) {
                    self.state = Value::x(w);
                }
            }
            _ if edge != Edge::No => {
                let load = ctx.input(4).get(0);
                let en = ctx.input(5).get(0);
                let incremented = self.state.add(&Value::zero(w), Logic::One).0;
                let next = match (load, en) {
                    (Logic::One, _) => {
                        // Only once it surely has `d` does another edge
                        // change nothing.
                        if edge == Edge::Yes {
                            ctx.settle(1 << 0 | 1 << 4 | 1 << 5 | 1 << 6);
                        }
                        let mut d = ctx.input(0).clone();
                        d.and_assign(&Value::ones(w));
                        d
                    }
                    (Logic::Zero | Logic::Z, Logic::One | Logic::Z) => incremented,
                    (Logic::Zero | Logic::Z, Logic::Zero) => {
                        ctx.settle(1 << 4 | 1 << 5 | 1 << 6);
                        self.state.clone()
                    }
                    _ => Value::x(w),
                };
                let held = std::mem::replace(&mut self.state, Value::x(w));
                self.state = edge.hold(held, next, Value::x(w));
            }
            _ => {}
        }
        self.outputs(ctx);
    }

    fn has_bits(&self) -> bool {
        self.width <= 64
    }

    fn init_bits(&mut self, io: &mut BitIo<'_>) {
        self.clock = Clock::at(Logic::from(io.input(1) & 1 == 1));
        let q = self.initial.as_ref().map_or(0, known_bits);
        self.state = Value::from_u64(self.width, q);
        let en = (io.input(5) | io.floating(5)) & 1 == 1;
        io.drive(2, q);
        io.drive(3, (en && q == ones(self.width)) as u64);
    }

    fn rising_clocks(&self) -> u64 {
        1 << 1
    }

    fn clocks_moved(&mut self, _fell: u64, rose: u64) {
        self.clock = Clock::at(Logic::from(rose != 0)); // its one rising clock
    }

    #[inline]
    fn eval_bits(&mut self, io: &mut BitIo<'_>) {
        let edge = io.rose(1);
        let all = ones(self.width);
        let en = (io.input(5) | io.floating(5)) & 1 == 1;
        let mut q = known_bits(&self.state);
        if io.input(6) & 1 == 1 {
            q = 0;
        } else if edge {
            if io.input(4) & 1 == 1 {
                q = io.input(0);
            } else if en {
                q = q.wrapping_add(1) & all;
            }
        }
        self.state = Value::from_u64(self.width, q);
        io.drive(2, q);
        io.drive(3, (en && q == all) as u64);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::Bench;

    #[test]
    fn register_enable_and_clear() {
        let mut b = Bench::new(Register::new(4, Some(Value::from_u64(4, 9))), &[]);
        assert_eq!(b.get("q"), "1001");
        b.set(&[("d", "5"), ("en", "1")]).clock("clk");
        assert_eq!(b.get("q"), "0101");
        b.set(&[("d", "7"), ("en", "0")]).clock("clk");
        assert_eq!(b.get("q"), "0101", "disabled");
        b.set(&[("clr", "1")]);
        assert_eq!(b.get("q"), "0000", "cleared without a clock");
        b.set(&[("en", "1")]).clock("clk");
        assert_eq!(b.get("q"), "0000", "clear wins");
        b.set(&[("clr", "0")]).clock("clk");
        assert_eq!(b.get("q"), "0111");
        // Unconnected en and clr: a plain register.
        let mut b = Bench::new(Register::new(2, None), &["en", "clr"]);
        b.set(&[("d", "2")]).clock("clk");
        assert_eq!(b.get("q"), "10");
    }

    #[test]
    fn counter_counts_loads_and_clears() {
        let mut b = Bench::new(Counter::new(4, Some(Value::from_u64(4, 13))), &["d", "load", "en"]);
        let mut seen = Vec::new();
        for _ in 0..4 {
            seen.push((b.get("q"), b.get("carry")));
            b.clock("clk");
        }
        let s = |q: &str, c: &str| (q.to_string(), c.to_string());
        assert_eq!(seen, [s("1101", "0"), s("1110", "0"), s("1111", "1"), s("0000", "0")]);
        b.set(&[("clr", "1")]).set(&[("clr", "0")]);

        let mut b = Bench::new(Counter::new(4, None), &[]);
        assert_eq!(b.get("q"), "xxxx", "unknown until cleared or loaded");
        b.set(&[("d", "0xa"), ("load", "1")]).clock("clk");
        assert_eq!(b.get("q"), "1010");
        b.set(&[("load", "0"), ("en", "0")]).clock("clk");
        assert_eq!(b.get("q"), "1010", "disabled");
        b.set(&[("en", "1")]).clock("clk");
        assert_eq!(b.get("q"), "1011");
        b.set(&[("clr", "1")]);
        assert_eq!(b.get("q"), "0000");
    }
}
