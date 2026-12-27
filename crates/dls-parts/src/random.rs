//! The source of random numbers.

use dls_core::{BitCode, Component, Delay, EvalContext, Logic, PinBits, PinSpec, Value};

use crate::GATE_DELAY;
use crate::edge::{Clock, Edge};

/// Gives a new random number on each rising edge of `clk` while `en` is 1.
/// The numbers look random, but are the same in every run, and different
/// for each `seed`. `clr` goes back to the first of them at once.
///
/// Pins: `clk`, `en` (unconnected means enabled), `clr` (unconnected means
/// inactive), `q`.
#[derive(Clone)]
pub struct Random {
    width: u32,
    seed: u64,
    clock: Clock,
    /// How many numbers it has given; `None` if that is not known.
    given: Option<u64>,
}

impl Random {
    pub fn new(width: u32, seed: u64) -> Result<Random, String> {
        if !(1..=64).contains(&width) {
            return Err("a random source is 1 to 64 bits wide".into());
        }
        Ok(Random { width, seed, clock: Clock::new(), given: Some(0) })
    }

    /// Number `n` of the sequence: a count from the seed in large steps,
    /// its bits mixed as in the SplitMix64 generator.
    #[inline]
    fn number(&self, n: u64) -> u64 {
        let mut v = self.seed.wrapping_add(n.wrapping_add(1).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        v = (v ^ v >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        v = (v ^ v >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
        (v ^ v >> 31) >> (64 - self.width)
    }

    fn output(&self, ctx: &mut EvalContext<'_>) {
        let v = self.given.map_or(Value::x(self.width), |n| Value::from_u64(self.width, self.number(n)));
        ctx.drive(3, v);
    }
}

impl Component for Random {
    dls_core::snapshot_by_clone!();
    bit_code!("Random");

    fn is_timeless(&self) -> bool {
        true
    }

    fn type_name(&self) -> &'static str {
        "random"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![
            PinSpec::input("clk", 1),
            PinSpec::sampled("en", 1),
            PinSpec::input("clr", 1),
            PinSpec::output("q", self.width),
        ]
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(GATE_DELAY)
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        self.clock = Clock::at(ctx.input(0).get(0));
        self.given = Some(0);
        self.output(ctx);
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let edge = self.clock.step(ctx.input(0).get(0));
        let clear = ctx.input(2).get(0);
        match clear {
            Logic::One => {
                self.given = Some(0);
                ctx.settle(1 << 2);
            }
            // It may have gone back, or not.
            Logic::X if self.given != Some(0) => self.given = None,
            _ if edge != Edge::No => {
                let next = self.given.map(|n| n.wrapping_add(1));
                let edge = match ctx.input(1).get(0) {
                    Logic::One | Logic::Z => edge,
                    Logic::Zero => {
                        ctx.settle(1 << 1 | 1 << 2);
                        Edge::No
                    }
                    Logic::X => Edge::Maybe,
                };
                self.given = edge.hold(self.given, next, None);
                // Nor is it known whether it went on.
                if clear == Logic::X && edge != Edge::No {
                    self.given = None;
                }
            }
            _ => {}
        }
        self.output(ctx);
    }

    fn rising_clocks(&self) -> u64 {
        1
    }

    fn clocks_moved(&mut self, _fell: u64, rose: u64) {
        self.clock = Clock::at(Logic::from(rose != 0)); // its one rising clock
    }
}

impl BitCode for Random {
    fn init_code(&mut self, io: &mut impl PinBits) {
        self.clock = Clock::at(Logic::from(io.input(0) & 1 == 1));
        self.given = Some(0);
        io.drive(3, self.number(0));
    }

    #[inline(always)]
    fn eval_code(&mut self, io: &mut impl PinBits) {
        let n = if io.input(2) & 1 == 1 {
            0
        } else if io.rose(0) && (io.input(1) | io.floating(1)) & 1 == 1 {
            self.given.unwrap_or(0).wrapping_add(1)
        } else {
            return;
        };
        self.given = Some(n);
        io.drive(3, self.number(n));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::Bench;

    fn numbers(b: &mut Bench, n: usize) -> Vec<String> {
        let mut next = || {
            let v = b.get("q");
            b.clock("clk");
            v
        };
        (0..n).map(|_| next()).collect()
    }

    #[test]
    fn random_numbers_are_the_same_in_every_run() {
        let run =
            |width, seed| numbers(&mut Bench::new(Random::new(width, seed).unwrap(), &["en", "clr"]), 64);
        assert_eq!(run(8, 7), run(8, 7));
        assert_ne!(run(8, 7), run(8, 8));
        // Of 64 bits, about half are 1.
        let ones = run(1, 0).iter().filter(|v| *v == "1").count();
        assert!((20..45).contains(&ones), "{ones}");
        let mut wide = run(64, 0);
        wide.sort();
        wide.dedup();
        assert_eq!(wide.len(), 64, "no number twice");
        assert!(Random::new(0, 0).is_err() && Random::new(65, 0).is_err());
    }

    #[test]
    fn a_random_source_can_wait_and_start_again() {
        let mut b = Bench::new(Random::new(16, 1).unwrap(), &[]);
        b.set(&[("en", "1")]);
        let first = numbers(&mut b, 5);
        b.set(&[("en", "0")]);
        let now = b.get("q");
        assert_eq!(b.clock("clk").get("q"), now, "waits");
        b.set(&[("clr", "1")]);
        assert_eq!(b.get("q"), first[0], "goes back without a clock");
        b.set(&[("clr", "0"), ("en", "1")]);
        assert_eq!(numbers(&mut b, 5), first);
        b.set(&[("en", "x")]).clock("clk");
        assert!(b.get("q").contains('x'), "it may have gone on");
        assert_eq!(b.set(&[("clr", "1")]).get("q"), first[0]);
    }
}
