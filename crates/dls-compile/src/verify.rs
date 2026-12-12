//! Verification: a circuit run compiled and in the interactive simulator,
//! side by side, and compared at its clock edges.

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::fmt;

use dls_core::{NullObserver, Simulator, Time, format_time};
use dls_format::CircuitFile;

use crate::kernel::{Code, Kernel};

/// A net that differs between the two runs.
#[derive(Clone, Debug, PartialEq)]
pub struct Mismatch {
    /// When: just before a rising clock edge.
    pub time: Time,
    pub net: String,
    pub compiled: u64,
    /// The value in the interactive simulator, which may have unknown
    /// bits.
    pub interactive: String,
}

/// What [`verify`] found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Verified {
    /// The circuit's clocks.
    pub clocks: usize,
    /// How many times the runs were compared: once before each rising
    /// clock edge, or once at the end without a clock.
    pub compared: usize,
    /// The edges passed over because the simulator was still changing
    /// before them, as when another clock's edge came just before.
    pub skipped: usize,
    /// The nets compared each time.
    pub nets: usize,
    /// The nets that differed, the first time any did.
    pub mismatches: Vec<Mismatch>,
}

impl fmt::Display for Verified {
    /// Each net that differed, then a line of totals.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for m in &self.mismatches {
            let time = format_time(m.time);
            writeln!(f, "{} at {time}: compiled {:#x}, interactive {}", m.net, m.compiled, m.interactive)?;
        }
        let count = |n: usize, what: &str| format!("{n} {what}{}", if n == 1 { "" } else { "s" });
        write!(f, "{} compared ", count(self.nets, "net"))?;
        if self.clocks == 0 {
            write!(f, "at the end")?;
        } else {
            write!(f, "before {}", count(self.compared, "clock edge"))?;
        }
        if self.skipped > 0 {
            write!(f, " ({} passed over, the simulator still changing)", self.skipped)?;
        }
        match self.mismatches.len() {
            0 => write!(f, ": alike"),
            n => write!(f, ": {n} differ before the last"),
        }
    }
}

/// Runs `kernel`, built from `file` and not yet run, and the interactive
/// simulator side by side until `until`, and compares them just before
/// each rising edge of each clock: every bit of every net that the
/// simulator knows (that is not `X` or `Z`). It passes over an edge
/// before which the simulator has not settled ([`Simulator::is_settled`]),
/// and stops at the first edge where any net differs. Without a clock, it
/// compares once, at `until`.
pub fn verify<C: Code>(file: &CircuitFile, kernel: &mut Kernel<C>, until: Time) -> Result<Verified, String> {
    let mut sim = Simulator::new(file.build().map_err(|e| e.to_string())?);
    let names = kernel.net_names().to_vec();
    let nets: Vec<_> =
        names.iter().enumerate().filter_map(|(n, name)| Some((n as u32, sim.net(name)?))).collect();
    let clocks = kernel.clocks();
    let mut verified = Verified { clocks: clocks.len(), nets: nets.len(), ..Verified::default() };
    for at in times(clocks, until) {
        sim.run_until(at, &mut NullObserver).map_err(|e| format!("in the interactive simulator: {e}"))?;
        kernel.run_until(at).map_err(|e| format!("compiled: {e}"))?;
        if !sim.is_settled() {
            verified.skipped += 1;
            continue;
        }
        verified.compared += 1;
        for &(n, id) in &nets {
            let Some((value, unknown)) = sim.value(id).to_planes_u64() else { continue };
            let compiled = kernel.value(n);
            if (compiled ^ value) & !unknown != 0 {
                let interactive = sim.value(id).to_string();
                verified.mismatches.push(Mismatch {
                    time: at,
                    net: names[n as usize].clone(),
                    compiled,
                    interactive,
                });
            }
        }
        if !verified.mismatches.is_empty() {
            break;
        }
    }
    Ok(verified)
}

/// The times to compare at, in order: just before each rising edge up to
/// `until` of each clock (its first rising edge, and its period), or
/// `until` alone without a clock.
fn times(clocks: Vec<(Time, Time)>, until: Time) -> impl Iterator<Item = Time> {
    let lone = clocks.is_empty().then_some(until);
    let mut next: BinaryHeap<_> = clocks.into_iter().map(Reverse).collect();
    let mut last = 0;
    let edges = std::iter::from_fn(move || {
        loop {
            let Reverse((t, period)) = next.pop()?;
            if t > until {
                return None;
            }
            next.push(Reverse((t + period, period)));
            // Two clocks rising at once are compared once; an edge at 0
            // has nothing before it.
            if t > last {
                last = t;
                return Some(t - 1);
            }
        }
    });
    lone.into_iter().chain(edges)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_merge_the_clocks_edges() {
        let all = |clocks: Vec<(Time, Time)>, until| times(clocks, until).collect::<Vec<_>>();
        assert_eq!(all(vec![(5, 10)], 30), [4, 14, 24]);
        assert_eq!(all(vec![(5, 10), (0, 4)], 16), [3, 4, 7, 11, 14, 15]);
        assert_eq!(all(vec![(5, 10), (5, 5)], 15), [4, 9, 14], "edges at once, once");
        assert_eq!(all(vec![], 15), [15], "no clock");
        assert_eq!(all(vec![(20, 10)], 15), [], "no edge yet");
    }
}
