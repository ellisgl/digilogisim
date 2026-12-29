//! A circuit run compiled and in the interactive simulator, side by side,
//! and compared at its clock edges: to verify a program ([`verify`]), and
//! to see which timing a circuit needs ([`needs`]).

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::fmt;

use dls_core::{NetId, NullObserver, SEC, Simulator, Time, US, format_time};
use dls_format::CircuitFile;

use crate::kernel::{Code, Kernel, KernelError, Timing};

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

impl fmt::Display for Mismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Mismatch { net, compiled, interactive, .. } = self;
        write!(f, "{net} at {}: compiled {compiled:#x}, interactive {interactive}", format_time(self.time))
    }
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
    /// before them, as when another clock's edge came just before: only
    /// with the same timing are the runs alike then.
    pub skipped: usize,
    /// The nets compared each time.
    pub nets: usize,
    /// The nets that differed, the first time any did.
    pub mismatches: Vec<Mismatch>,
}

impl fmt::Display for Verified {
    /// Each net that differed, then a line of totals.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for mismatch in &self.mismatches {
            writeln!(f, "{mismatch}")?;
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

/// Why a circuit runs no further.
enum Stopped {
    Interactive(String),
    Compiled(KernelError),
}

impl fmt::Display for Stopped {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Stopped::Interactive(e) => write!(f, "in the interactive simulator: {e}"),
            Stopped::Compiled(e) => write!(f, "compiled: {e}"),
        }
    }
}

/// A circuit running compiled and in the interactive simulator.
struct Beside<'a, C: Code> {
    sim: Simulator,
    kernel: &'a mut Kernel<C>,
    /// The nets that both have, by their number in the kernel.
    nets: Vec<(u32, NetId)>,
    verified: Verified,
}

impl<'a, C: Code> Beside<'a, C> {
    /// With `kernel` built from `file` and not yet run.
    fn new(file: &CircuitFile, kernel: &'a mut Kernel<C>) -> Result<Beside<'a, C>, String> {
        let sim = Simulator::new(file.build().map_err(|e| e.to_string())?);
        let names = kernel.net_names().iter().enumerate();
        let nets: Vec<_> = names.filter_map(|(n, name)| Some((n as u32, sim.net(name)?))).collect();
        let verified = Verified { clocks: kernel.clocks().len(), nets: nets.len(), ..Verified::default() };
        Ok(Beside { sim, kernel, nets, verified })
    }

    /// Whether both are alike even while the circuit has not settled: with
    /// the simulator's timing, and while it knows every net. A bit that it
    /// does not know can hold back a change of others.
    fn moves_alike(&self) -> bool {
        let known = |&(_, id): &(u32, NetId)| {
            self.sim.value(id).to_planes_u64().is_some_and(|(_, unknown)| unknown == 0)
        };
        self.kernel.timing() == Timing::Delays && self.nets.iter().all(known)
    }

    /// Runs both until `at`, and compares them.
    fn compare(&mut self, at: Time) -> Result<(), Stopped> {
        let simulated = self.sim.run_until(at, &mut NullObserver);
        simulated.map_err(|e| Stopped::Interactive(e.to_string()))?;
        self.kernel.run_until(at).map_err(Stopped::Compiled)?;
        if !self.sim.is_settled() && !self.moves_alike() {
            self.verified.skipped += 1;
            return Ok(());
        }
        self.verified.compared += 1;
        for &(n, id) in &self.nets {
            let Some((value, unknown)) = self.sim.value(id).to_planes_u64() else { continue };
            let compiled = self.kernel.value(n);
            if (compiled ^ value) & !unknown != 0 {
                self.verified.mismatches.push(Mismatch {
                    time: at,
                    net: self.kernel.net_names()[n as usize].clone(),
                    compiled,
                    interactive: self.sim.value(id).to_string(),
                });
            }
        }
        Ok(())
    }
}

/// Runs `kernel`, built from `file` and not yet run, and the interactive
/// simulator side by side until `until`, and compares them just before
/// each rising edge of each clock: every bit of every net that the
/// simulator knows (that is not `X` or `Z`). It stops at the first edge
/// where any net differs, and passes over one before which the simulator
/// has not settled ([`Simulator::is_settled`]), but with
/// [`Timing::Delays`] only if there is a net that it does not know. Without
/// a clock, it compares once, at `until`.
pub fn verify<C: Code>(file: &CircuitFile, kernel: &mut Kernel<C>, until: Time) -> Result<Verified, String> {
    let clocks = kernel.clocks();
    let mut runs = Beside::new(file, kernel)?;
    for at in times(clocks, until) {
        runs.compare(at).map_err(|e| e.to_string())?;
        if !runs.verified.mismatches.is_empty() {
            break;
        }
    }
    Ok(runs.verified)
}

/// The timing that a circuit needs, compiled, to do what it does in the
/// interactive simulator ([`needs`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Needs {
    pub timing: Timing,
    /// How it was seen to differ from the interactive simulator: with
    /// [`Timing::Delays`], if it had the other; with [`Timing::Steps`],
    /// whichever it has.
    pub differs: Option<String>,
}

/// How long [`needs`] runs a circuit for: until so many parts have been
/// computed, or for so long. It compares the runs this often, if no clock
/// has it do so sooner.
const EVALUATIONS: u64 = 1_000_000;
const TIME: Time = SEC;
const OFTEN: Time = 100 * US;

/// Finds the timing that the circuit in `file` needs, by running it beside
/// the interactive simulator for a moment: [`Timing::Steps`], which is
/// faster, unless it goes wrong with that and gets further with
/// [`Timing::Delays`]. What it only does later, or once its switches are
/// worked, is not seen.
///
/// An error is a circuit that the kernel cannot run.
pub fn needs(file: &CircuitFile) -> Result<Needs, KernelError> {
    let Some((at, differs)) = first_difference(file, Timing::Steps, TIME)? else {
        return Ok(Needs { timing: Timing::Steps, differs: None });
    };
    let better = first_difference(file, Timing::Delays, at + 1)?.is_none();
    let timing = if better { Timing::Delays } else { Timing::Steps };
    Ok(Needs { timing, differs: Some(differs) })
}

/// When the circuit in `file`, run with `timing` until `until` at the
/// longest, first differs from the interactive simulator, and how, if it
/// does.
fn first_difference(
    file: &CircuitFile,
    timing: Timing,
    until: Time,
) -> Result<Option<(Time, String)>, KernelError> {
    let netlist = file.netlist().map_err(|e| KernelError::Build(e.to_string()))?;
    let mut kernel = match Kernel::with_timing(netlist, timing) {
        Ok(kernel) => kernel,
        Err(e @ KernelError::Unsettled { time, .. }) => return Ok(Some((time, e.to_string()))),
        Err(e) => return Err(e),
    };
    let mut clocks = kernel.clocks();
    clocks.push((OFTEN, OFTEN));
    // With no simulator to compare it with, nothing says that it differs.
    let Ok(mut runs) = Beside::new(file, &mut kernel) else { return Ok(None) };
    for at in times(clocks, until) {
        match runs.compare(at) {
            Ok(()) => {}
            Err(Stopped::Interactive(_)) => break,
            Err(Stopped::Compiled(e)) => return Ok(Some((at, e.to_string()))),
        }
        if let Some(mismatch) = runs.verified.mismatches.first() {
            return Ok(Some((at, mismatch.to_string())));
        }
        if runs.kernel.evaluations() > EVALUATIONS {
            break;
        }
    }
    Ok(None)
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
