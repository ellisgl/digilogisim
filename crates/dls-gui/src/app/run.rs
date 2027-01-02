//! A run of the simulation: the simulator, where it has to get to, and what
//! is watched on the way.

use dls_core::{NetId, Observer, Simulator, Time, Value};

use super::cycles::{CycleRun, Slice};
use crate::waves::Waves;

/// Watches the nets of the enabled breakpoints during a run.
pub(super) struct BreakWatch {
    /// Each with the value to wait for, if any, and the breakpoint's number.
    pub targets: Vec<(NetId, Option<Value>, usize)>,
    /// The first breakpoint hit, and when.
    pub hit: Option<(usize, Time, Value)>,
}

impl Observer for BreakWatch {
    fn net_changed(&mut self, time: Time, net: NetId, value: &Value) {
        if self.hit.is_some() {
            return;
        }
        if let Some(&(_, _, i)) =
            self.targets.iter().find(|(n, v, _)| *n == net && v.as_ref().is_none_or(|v| v == value))
        {
            self.hit = Some((i, time, value.clone()));
        }
    }
}

/// Records waveforms and, during a run, checks breakpoints.
pub(super) struct Recorder<'a> {
    pub waves: &'a mut Waves,
    pub breaks: Option<&'a mut BreakWatch>,
}

impl Recorder<'_> {
    /// True once a breakpoint was hit.
    pub fn stopped(&self) -> bool {
        self.breaks.as_ref().is_some_and(|b| b.hit.is_some())
    }
}

impl Observer for Recorder<'_> {
    fn net_changed(&mut self, time: Time, net: NetId, value: &Value) {
        self.waves.record(time, net, value);
        if let Some(b) = &mut self.breaks {
            b.net_changed(time, net, value);
        }
    }
}

/// Where a run has to get to.
pub(super) enum Goal {
    Time(Time),
    Cycles(CycleRun),
}

pub(super) struct Run {
    pub sim: Box<Simulator>,
    pub waves: Waves,
    pub watch: BreakWatch,
    pub goal: Goal,
}

impl Run {
    /// Runs on to the goal, unless a breakpoint is hit or `stop`, asked now
    /// and then, says so.
    pub fn go_on(&mut self, stop: &dyn Fn() -> bool) -> Result<Slice, String> {
        let Run { sim, waves, watch, goal } = self;
        match goal {
            Goal::Time(time) => {
                let mut steps = 0u32;
                let mut rec = Recorder { waves, breaks: Some(watch) };
                let there = sim
                    .run_while(*time, &mut rec, |rec| {
                        steps = steps.wrapping_add(1);
                        !rec.stopped() && !(steps.is_multiple_of(64) && stop())
                    })
                    .map_err(|e| format!("Simulation stopped: {e}"))?;
                Ok(if there { Slice::Done(None) } else { Slice::Going })
            }
            Goal::Cycles(run) => {
                // A single cycle is a step, which goes past breakpoints.
                let rec = Recorder { waves, breaks: (run.total > 1).then_some(watch) };
                run.go_on(sim, rec, stop)
            }
        }
    }
}
