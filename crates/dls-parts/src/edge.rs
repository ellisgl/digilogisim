//! Clock edges, when the clock's level may not be known.
//!
//! A clock that goes from 0 to `X` may have risen, and so may one that goes
//! from `X` to 1: a part then works out both what it holds without the edge
//! and with it, and what differs between them is unknown.
//!
//! The first level a clock ever has is no edge. Everything is unknown when
//! the simulation starts, and if it were one, every counter and register
//! whose clock starts high would begin with an unknown count.

use dls_core::Logic;

/// Whether a clock had the edge that a part works on. In order of how sure
/// it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Edge {
    No,
    Maybe,
    Yes,
}

impl Edge {
    /// Whether a clock that went from `before` to `now` rose. `seen`: it
    /// has had a known level before.
    #[inline]
    pub fn rising(before: Logic, now: Logic, seen: bool) -> Edge {
        match (before, now) {
            (Logic::Zero, Logic::One) => Edge::Yes,
            (Logic::Zero, Logic::X | Logic::Z) | (Logic::X | Logic::Z, Logic::One) if seen => Edge::Maybe,
            _ => Edge::No,
        }
    }

    /// Whether it fell.
    #[inline]
    pub fn falling(before: Logic, now: Logic, seen: bool) -> Edge {
        match (before, now) {
            (Logic::One, Logic::Zero) => Edge::Yes,
            (Logic::One, Logic::X | Logic::Z) | (Logic::X | Logic::Z, Logic::Zero) if seen => Edge::Maybe,
            _ => Edge::No,
        }
    }

    /// This edge if `enabled`, and none otherwise; it may be one if it is
    /// not known whether it is enabled (`None`).
    #[inline]
    pub fn when(self, enabled: impl Into<Option<bool>>) -> Edge {
        match enabled.into() {
            Some(true) => self,
            Some(false) => Edge::No,
            None => self.min(Edge::Maybe),
        }
    }

    /// What a part holds after the edge: `next` is what the edge would
    /// make of `held`, and `unknown` what it holds if the two differ and
    /// the edge may not have been.
    #[inline]
    pub fn hold<T: PartialEq>(self, held: T, next: T, unknown: T) -> T {
        match self {
            Edge::No => held,
            Edge::Yes => next,
            Edge::Maybe if held == next => held,
            Edge::Maybe => unknown,
        }
    }
}

/// The clock input of a part that works on its rising edge.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Clock {
    level: Logic,
    /// It has had a known level.
    seen: bool,
}

impl Clock {
    pub fn new() -> Clock {
        Clock::at(Logic::X)
    }

    /// A clock whose first level is `level`.
    #[inline]
    pub fn at(level: Logic) -> Clock {
        Clock { level, seen: level.is_known() }
    }

    /// The clock is at `level` now: whether it rose.
    #[inline]
    pub fn step(&mut self, level: Logic) -> Edge {
        let edge = Edge::rising(self.level, level, self.seen);
        self.level = level;
        self.seen |= level.is_known();
        edge
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_through_an_unknown_level_may_be_an_edge() {
        let [o, i, x, z] = [Logic::Zero, Logic::One, Logic::X, Logic::Z];
        for (before, now, rises, falls) in [
            (o, i, Edge::Yes, Edge::No),
            (i, o, Edge::No, Edge::Yes),
            (o, x, Edge::Maybe, Edge::No),
            (o, z, Edge::Maybe, Edge::No),
            (x, i, Edge::Maybe, Edge::No),
            (z, i, Edge::Maybe, Edge::No),
            (i, x, Edge::No, Edge::Maybe),
            (x, o, Edge::No, Edge::Maybe),
            (x, z, Edge::No, Edge::No),
            (i, i, Edge::No, Edge::No),
        ] {
            assert_eq!(Edge::rising(before, now, true), rises, "{before:?} to {now:?}");
            assert_eq!(Edge::falling(before, now, true), falls, "{before:?} to {now:?}");
        }
    }

    #[test]
    fn a_clocks_first_level_is_no_edge() {
        let mut clock = Clock::new();
        assert_eq!(clock.step(Logic::Z), Edge::No);
        assert_eq!(clock.step(Logic::One), Edge::No);
        assert_eq!(clock.step(Logic::X), Edge::No);
        assert_eq!(clock.step(Logic::One), Edge::Maybe);
        assert_eq!(clock.step(Logic::Zero), Edge::No);
        assert_eq!(clock.step(Logic::One), Edge::Yes);
    }

    #[test]
    fn an_edge_that_changes_nothing_is_no_matter() {
        assert_eq!(Edge::Maybe.hold(1, 1, 9), 1);
        assert_eq!(Edge::Maybe.hold(1, 0, 9), 9);
        assert_eq!(Edge::Yes.hold(1, 0, 9), 0);
        assert_eq!(Edge::No.hold(1, 0, 9), 1);
        assert_eq!(Edge::Yes.when(true), Edge::Yes);
        assert_eq!(Edge::Yes.when(false), Edge::No);
        assert_eq!(Edge::Yes.when(None), Edge::Maybe);
        assert_eq!(Edge::No.when(None), Edge::No);
    }
}
