//! Intel's MCS-4 set: the 4004 processor, the 4001 ROM, the 4002 RAM and
//! the 4003 shift register.
//!
//! The chips share a 4-bit data bus and an instruction cycle of eight
//! clock periods: A1, A2 and A3, when the processor sends a 12-bit address
//! a nibble at a time, low first; M1 and M2, when the selected ROM sends
//! back the instruction, its high nibble (OPR) first; and X1, X2 and X3,
//! when it is carried out. The processor raises SYNC during X3, from which
//! the ROMs and RAMs count the periods of the next cycle.
//!
//! The real chips are PMOS and use negative logic: a 1 is the more
//! negative voltage. Here every pin is given in those logical levels, as
//! the datasheet gives them, so RESET is active at 1 and a 1 on the bus is
//! a 1 in the data.
//!
//! Each clock period begins as φ1 rises and ends as φ2 falls. A chip that
//! drives the bus in a period drives it from the beginning to the end, and
//! lets go at the end, so two drivers of successive periods never overlap:
//! the gap between φ2 falling and φ1 rising lies between them. Left
//! unconnected, φ2 is taken to be φ1 inverted: a period then begins as φ1
//! rises and ends as it falls.

mod i4001;
mod i4002;
mod i4003;
pub mod i4004;

#[cfg(test)]
mod tests;

pub use i4001::I4001;
pub use i4002::I4002;
pub use i4003::I4003;
pub use i4004::I4004;

use crate::io::bus::Pins;
use dls_core::{IdleEdges, Logic};

/// The periods of an instruction cycle.
pub const A1: u8 = 0;
pub const A2: u8 = 1;
pub const A3: u8 = 2;
pub const M1: u8 = 3;
pub const M2: u8 = 4;
pub const X1: u8 = 5;
pub const X2: u8 = 6;
pub const X3: u8 = 7;

/// What the two clock phases did since they were last looked at.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Edge {
    None,
    /// φ1 rose: a clock period begins.
    Start,
    /// φ2 fell (or φ1, with φ2 unconnected): the period ends.
    End,
}

/// The levels last seen on φ1 and φ2.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Phases {
    phi1: Logic,
    phi2: Logic,
}

impl Default for Phases {
    fn default() -> Phases {
        Phases { phi1: Logic::X, phi2: Logic::X }
    }
}

impl Phases {
    /// Looks at the clock pins `phi1` and `phi2`.
    #[inline(always)]
    pub(crate) fn edge(&mut self, pins: &impl Pins, phi1: usize, phi2: usize) -> Edge {
        let (one, two) = (pins.level(phi1), pins.level(phi2));
        let (was1, was2) = (std::mem::replace(&mut self.phi1, one), std::mem::replace(&mut self.phi2, two));
        let rose = was1 == Logic::Zero && one == Logic::One;
        let fell = match two {
            Logic::Zero | Logic::One => was2 == Logic::One && two == Logic::Zero,
            // Unconnected: the period ends as φ1 falls.
            _ => was1 == Logic::One && one == Logic::Zero,
        };
        if rose {
            Edge::Start
        } else if fell {
            Edge::End
        } else {
            Edge::None
        }
    }

    /// The edges that never start or end a period, for
    /// [`dls_core::Component::idle_edges`]: φ2 rising. φ1 falling ends it
    /// if φ2 is unconnected.
    pub(crate) fn idle(phi2: usize) -> IdleEdges {
        IdleEdges { falls: 0, rises: 1 << phi2 }
    }

    /// Notes that φ2 has risen, for [`dls_core::Component::clocks_moved`].
    pub(crate) fn phi2_rose(&mut self) {
        self.phi2 = Logic::One;
    }

    /// Notes the clock levels without taking them as edges.
    #[inline(always)]
    pub(crate) fn note(&mut self, pins: &impl Pins, phi1: usize, phi2: usize) {
        self.phi1 = pins.level(phi1);
        self.phi2 = pins.level(phi2);
    }
}

/// A ROM's or RAM's count of the periods, kept from SYNC.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Count {
    /// The period now, once a SYNC has been seen.
    period: Option<u8>,
}

impl Count {
    pub(crate) fn period(&self) -> Option<u8> {
        self.period
    }

    /// Moves on at the end of a period, in which SYNC was `sync`: the
    /// period after SYNC is A1.
    pub(crate) fn end(&mut self, sync: bool) {
        self.period = if sync { Some(A1) } else { self.period.map(|p| (p + 1) % 8) };
    }
}

/// The 4 bits on the data bus `d`; bits nothing drives read as 1.
#[inline(always)]
pub(crate) fn nibble(pins: &impl Pins, d: usize) -> u8 {
    (pins.pulled_up(d) & 0xf) as u8
}

/// True if 1-bit input `pin` is at 1; unconnected reads as 0.
#[inline(always)]
pub(crate) fn one(pins: &impl Pins, pin: usize) -> bool {
    pins.level(pin) == Logic::One
}
