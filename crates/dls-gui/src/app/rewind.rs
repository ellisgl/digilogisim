//! Rewinding: snapshots of the simulation to go back to.
//!
//! While the circuit runs, a snapshot is taken about every
//! [`FIRST_SPACING`] of wall-clock time, and after each step and switch
//! flip. At most [`MAX_POINTS`] are kept: when there are more, every other
//! one is dropped, oldest first, and the spacing doubles, so the history
//! always reaches back to the start, finer near the present.
//!
//! Everything done to the circuit from outside (switches flipped, keys
//! typed, the mouse moved) is kept too, with its time, so any moment can
//! be reached, not only the snapshots: the newest snapshot before it is
//! restored and the circuit run on from there, doing the same things at
//! the same times again.
//!
//! Going back leaves the later moments in place, to go forward to again,
//! until the circuit runs, steps or is changed from there, which starts a
//! new history.

use std::any::Any;
use std::collections::BTreeMap;

use dls_core::{Observer, PartId, SimError, Simulator, Snapshot, Time, Value};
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
    /// How many [`Event`]s came before it.
    pub done: usize,
}

impl Point {
    pub fn time(&self) -> Time {
        self.snapshot.time()
    }

    pub fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }
}

/// Something done to the circuit from outside, to do again on the way to
/// a moment between snapshots.
pub(super) struct Event {
    pub time: Time,
    pub action: Action,
}

pub(super) enum Action {
    /// A switch or button set. `settled`: it was set while paused, and the
    /// circuit settled after it; while running it only took effect.
    Input { part: PartId, name: String, value: Value, settled: bool },
    /// A device part changed (the mouse moved, ...), then woken.
    Device { part: PartId, change: Change },
    /// Keys typed on a part that takes them, then woken.
    Keys { part: PartId, codes: Vec<u8> },
}

/// A change made to a device part, given as `dyn Any` to downcast.
pub(super) type Change = Box<dyn Fn(&mut dyn Any)>;

impl Action {
    /// Does it to `sim`, now.
    pub fn apply<O: Observer + ?Sized>(&self, sim: &mut Simulator, obs: &mut O) -> Result<(), SimError> {
        match self {
            Action::Input { part, value, settled, .. } => {
                sim.set_input(*part, value.clone())?;
                if *settled {
                    sim.settle(super::session::SETTLE_LIMIT, obs).map(|_| ())
                } else {
                    sim.run_until(sim.now(), obs)
                }
            }
            Action::Device { part, change } => {
                if let Some(c) = sim.component_mut(*part) {
                    change(c);
                }
                // Seen at once, as a switch is, even while paused: a key
                // held down on a keypad shows on its pins.
                sim.wake(*part);
                sim.run_until(sim.now(), obs)
            }
            Action::Keys { part, codes } => {
                if let Some(device) = sim.device(*part) {
                    for &code in codes {
                        device.key(code);
                    }
                }
                sim.wake(*part);
                Ok(())
            }
        }
    }
}

/// Where the simulation is, after going back.
struct Past {
    /// How many events it has had.
    done: usize,
    /// The latest time reached before going back.
    end: Time,
}

pub(super) struct History {
    points: Vec<Point>,
    events: Vec<Event>,
    /// Set after going back.
    past: Option<Past>,
    spacing: Duration,
    /// When the last snapshot was taken while running.
    last: Option<Instant>,
    /// Why the circuit cannot be snapshot: a part that cannot be copied.
    pub unavailable: Option<&'static str>,
}

impl Default for History {
    fn default() -> History {
        History {
            points: Vec::new(),
            events: Vec::new(),
            past: None,
            spacing: FIRST_SPACING,
            last: None,
            unavailable: None,
        }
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

    /// Takes a snapshot of `sim` now.
    pub fn record(&mut self, sim: &Simulator, inputs: &BTreeMap<String, Value>) {
        if self.unavailable.is_some() {
            return;
        }
        self.branch(sim.now());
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
        self.points.push(Point { snapshot, inputs: inputs.clone(), done: self.events.len() });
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

    /// Keeps `action`, done to the circuit at `time`, to do again.
    pub fn push(&mut self, time: Time, action: Action) {
        if self.unavailable.is_some() {
            return;
        }
        self.branch(time);
        self.events.push(Event { time, action });
    }

    /// Before the simulation moves on from `now` after going back: drops
    /// the snapshots and events from later on, which will not happen now.
    pub fn branch(&mut self, now: Time) {
        let Some(past) = self.past.take() else { return };
        self.events.truncate(past.done);
        while self.points.last().is_some_and(|p| p.time() > now || p.done > past.done) {
            self.points.pop();
        }
    }

    /// True after going back, until the simulation moves on from there or
    /// is at the latest time again.
    pub fn is_back(&self) -> bool {
        self.past.is_some()
    }

    /// The latest time that can be gone to, the simulation being at `now`.
    pub fn end(&self, now: Time) -> Time {
        self.past.as_ref().map_or(now, |p| p.end)
    }

    /// Starts going from `now` to `target`, earlier or later, within the
    /// history: if it is earlier, goes back to the newest snapshot at or
    /// before it and sets `inputs` to the switch settings then. Returns the
    /// snapshot's time. [`History::replay`] goes the rest of the way.
    pub fn start(
        &mut self,
        sim: &mut Simulator,
        target: Time,
        inputs: &mut BTreeMap<String, Value>,
    ) -> Option<Time> {
        let now = sim.now();
        let past = self.past.get_or_insert(Past { done: self.events.len(), end: now });
        if target.min(past.end) >= now {
            return None;
        }
        let point = self.points.iter().rev().find(|p| p.time() <= target)?;
        sim.restore(point.snapshot());
        inputs.clone_from(&point.inputs);
        past.done = point.done;
        Some(point.time())
    }

    /// Runs on to `target` (no later than the latest time reached before
    /// going back), doing again what was done on the way.
    pub fn replay<O: Observer + ?Sized>(
        &mut self,
        sim: &mut Simulator,
        target: Time,
        inputs: &mut BTreeMap<String, Value>,
        obs: &mut O,
    ) -> Result<(), SimError> {
        let Some(past) = &mut self.past else { return Ok(()) };
        let target = target.min(past.end);
        for event in self.events[past.done..].iter().take_while(|e| e.time <= target) {
            if sim.now() < event.time {
                sim.run_until(event.time, obs)?;
            }
            event.action.apply(sim, obs)?;
            if let Action::Input { name, value, .. } = &event.action {
                inputs.insert(name.clone(), value.clone());
            }
            past.done += 1;
        }
        sim.run_until(target, obs)?;
        if past.done == self.events.len() && sim.now() == past.end {
            // Back at the present.
            self.past = None;
        }
        Ok(())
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
