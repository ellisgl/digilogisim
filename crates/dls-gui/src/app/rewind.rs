//! Rewinding: snapshots of the simulation to go back to.
//!
//! While the circuit runs, a snapshot is taken about every
//! [`FIRST_SPACING`] of wall-clock time, and after each step and switch
//! flip. At most [`MAX_POINTS`] are kept: when there are more, every other
//! one is dropped, oldest first, and the spacing doubles, so the history
//! always reaches back to the start, finer near the present.
//!
//! Going back restores a snapshot; the later ones stay, to go forward to
//! again, until the circuit runs or steps from there and starts a new
//! history.

use std::collections::BTreeMap;

use dls_core::{Simulator, Snapshot, Time, Value};
use web_time::{Duration, Instant};

/// Snapshots kept.
const MAX_POINTS: usize = 64;

/// Wall-clock time between snapshots while running, at first.
const FIRST_SPACING: Duration = Duration::from_millis(100);

/// A time to go back to.
pub(super) struct Point {
    snapshot: Snapshot,
    /// The switch and button settings then.
    pub inputs: BTreeMap<String, Value>,
}

impl Point {
    pub fn time(&self) -> Time {
        self.snapshot.time()
    }

    pub fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }
}

pub(super) struct History {
    points: Vec<Point>,
    spacing: Duration,
    /// When the last snapshot was taken while running.
    last: Option<Instant>,
    /// Why the circuit cannot be snapshot: a part that cannot be copied.
    pub unavailable: Option<&'static str>,
}

impl Default for History {
    fn default() -> History {
        History { points: Vec::new(), spacing: FIRST_SPACING, last: None, unavailable: None }
    }
}

impl History {
    /// Forgets every snapshot, for a new simulation.
    pub fn clear(&mut self) {
        *self = History::default();
    }

    pub fn points(&self) -> &[Point] {
        &self.points
    }

    /// Takes a snapshot of `sim` now. Snapshots from later times (left by
    /// going back) are dropped: the simulation has moved on from there.
    pub fn record(&mut self, sim: &Simulator, inputs: &BTreeMap<String, Value>) {
        if self.unavailable.is_some() {
            return;
        }
        let snapshot = match sim.snapshot() {
            Ok(s) => s,
            Err(part) => {
                self.unavailable = Some(part);
                self.points.clear();
                return;
            }
        };
        let now = snapshot.time();
        while self.points.last().is_some_and(|p| p.time() >= now) {
            self.points.pop();
        }
        self.points.push(Point { snapshot, inputs: inputs.clone() });
        if self.points.len() > MAX_POINTS {
            // Keep the first and the newest; drop every other between.
            let newest = self.points.len() - 1;
            let mut i = 0;
            self.points.retain(|_| {
                let keep = i % 2 == 0 || i == newest;
                i += 1;
                keep
            });
            self.spacing *= 2;
        }
    }

    /// While running: takes a snapshot if the last was long enough ago.
    pub fn record_due(&mut self, sim: &Simulator, inputs: &BTreeMap<String, Value>, wall: Instant) {
        if self.last.is_none_or(|last| wall.duration_since(last) >= self.spacing) {
            self.last = Some(wall);
            self.record(sim, inputs);
        }
    }

    /// The newest snapshot from before `time`.
    pub fn before(&self, time: Time) -> Option<usize> {
        self.points.iter().rposition(|p| p.time() < time)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counter() -> Simulator {
        let file = dls_format::CircuitFile::from_ron(
            r#"Circuit(format_version: 1, name: "c", nets: { "clk": 1, "q": 4, "d": 4, "one": 4 }, parts: {
                "clock": (kind: Clock(frequency: "1MHz"), pins: { "out": "clk" }),
                "one": (kind: Constant(width: 4, value: "1"), pins: { "out": "one" }),
                "add": (kind: Adder(width: 4), pins: { "a": "q", "b": "one", "sum": "d" }),
                "reg": (kind: Register(width: 4, initial: "0"), pins: { "d": "d", "clk": "clk", "q": "q" }),
            })"#,
        )
        .unwrap();
        Simulator::new(file.build().unwrap())
    }

    #[test]
    fn the_history_thins_out_but_keeps_the_start_and_the_newest() {
        let mut sim = counter();
        let mut history = History::default();
        let inputs = BTreeMap::new();
        for _ in 0..200 {
            history.record(&sim, &inputs);
            sim.run_for(dls_core::US, &mut dls_core::NullObserver).unwrap();
        }
        let times: Vec<Time> = history.points().iter().map(Point::time).collect();
        assert!(times.len() <= MAX_POINTS, "{}", times.len());
        assert_eq!(times[0], 0);
        assert_eq!(*times.last().unwrap(), 199 * dls_core::US);
        assert!(times.windows(2).all(|w| w[0] < w[1]));
        assert!(history.spacing > FIRST_SPACING);
    }

    #[test]
    fn recording_after_going_back_drops_the_later_snapshots() {
        let mut sim = counter();
        let mut history = History::default();
        let inputs = BTreeMap::new();
        for _ in 0..5 {
            history.record(&sim, &inputs);
            sim.run_for(dls_core::US, &mut dls_core::NullObserver).unwrap();
        }
        let back = history.before(3 * dls_core::US).unwrap();
        assert_eq!(history.points()[back].time(), 2 * dls_core::US);
        sim.restore(history.points()[back].snapshot());
        sim.run_for(dls_core::US / 2, &mut dls_core::NullObserver).unwrap();
        history.record(&sim, &inputs);
        let times: Vec<Time> = history.points().iter().map(Point::time).collect();
        assert_eq!(
            times,
            [0, 1, 2].map(|k| k * dls_core::US).into_iter().chain([2_500_000]).collect::<Vec<_>>()
        );
    }
}
