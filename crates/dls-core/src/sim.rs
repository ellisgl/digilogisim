//! The event-driven simulation engine.
//!
//! # Model
//!
//! * Every output pin connected to a net is a *driver*. A net's value is
//!   the resolution of all its drivers (see [`Resolver`]); weak drivers
//!   (pull-ups) only fill bits left at `Z`.
//! * A part schedules a driver change with a delay. Pending changes sit in
//!   a priority queue ordered by time, then by the order they were
//!   scheduled.
//! * Time advances to the next pending event. All events at that time are
//!   processed in *delta cycles*: apply every pending change, re-resolve
//!   the nets that changed, then evaluate every part that reads those nets.
//!   Zero-delay changes made during a delta land in the next delta of the
//!   same timestep. A simulator with a compiled block ([`gates`]) then runs
//!   the block, and evaluates the parts it woke.
//!
//! # Oscillation detection
//!
//! * More than [`SimConfig::max_deltas`] delta cycles in one timestep means
//!   a zero-delay loop that never settles.
//! * A net changing more than [`SimConfig::oscillation_limit`] times with no
//!   clock edge or external input in between means a loop that oscillates
//!   by itself (for example a ring of inverters).

use std::collections::{BTreeMap, HashMap};

use crate::circuit::{Circuit, NetId, PartId};
use crate::component::{Component, Delay, DelayMode, Device, IdleEdges, PinDir, PinSpec, Strength, Wire};
use crate::groups::{Run, WireGroups};
use crate::queue::TimeQueue;
use crate::time::{FormatTime, Time};
use crate::value::{Logic, Resolver, Value};

/// Limits for oscillation detection, and how parts are run.
#[derive(Clone, Debug)]
pub struct SimConfig {
    /// Maximum delta cycles in a single timestep.
    pub max_deltas: u32,
    /// Maximum changes of one net without a clock edge or external input in
    /// between. `None` disables the check (for circuits with intentional
    /// free-running oscillators).
    pub oscillation_limit: Option<u32>,
    /// Do not wake a part for a clock edge that does nothing to it
    /// ([`Component::idle_edges`]). On by default; off computes
    /// every part on both edges, for comparison, but for those that take
    /// their pins as words ([`SimConfig::word_pins`]).
    pub skip_falls: bool,
    /// Keep the nets that two-way bus taps join as one net
    /// ([`Component::joins`]), and leave the taps out. On by default; off
    /// simulates every tap as a part, for comparison. Read when the
    /// simulator is built ([`Simulator::with_config`]).
    pub join_taps: bool,
    /// Let a part ask which of its nets changed since its last evaluation
    /// ([`EvalContext::changed_since`]), and look only at those. On by
    /// default; off has every part take every net as changed, for
    /// comparison.
    pub net_history: bool,
    /// Keep count of what the strong drivers of a net with many of them
    /// drive, bit by bit, as they change, so that resolving the net reads
    /// the count rather than every driver. On by default; off resolves
    /// every net from its drivers, for comparison. Read when the simulator
    /// is built.
    pub tally_drivers: bool,
    /// Have the parts that take their pins as words
    /// ([`Component::word_pins`]) do so. On by default; off has them read
    /// and drive pin by pin, for comparison. Read when the simulator is
    /// built.
    pub word_pins: bool,
}

impl Default for SimConfig {
    fn default() -> SimConfig {
        SimConfig {
            max_deltas: 10_000,
            oscillation_limit: Some(10_000),
            skip_falls: true,
            join_taps: true,
            net_history: true,
            tally_drivers: true,
            word_pins: true,
        }
    }
}

/// An error that stops the simulation.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SimError {
    #[error(
        "zero-delay loop did not settle after {deltas} delta cycles at {}; nets still changing: {}",
        FormatTime(*time), nets.join(", ")
    )]
    DeltaLimit { time: Time, deltas: u32, nets: Vec<String> },
    #[error(
        "net {net:?} changed {changes} times with no clock edge or input change (at {}); \
         the circuit is oscillating. Raise or disable the oscillation limit if this is intended",
        FormatTime(*time)
    )]
    Oscillation { time: Time, net: String, changes: u32 },
    #[error("part {part:?} does not take an external value")]
    NotAnInput { part: String },
    #[error("part {part:?} takes a {expected}-bit value, got {got} bit(s)")]
    InputWidth { part: String, expected: u32, got: u32 },
    #[error("cannot schedule at {} which is before the current time {}", FormatTime(*at), FormatTime(*now))]
    InPast { at: Time, now: Time },
}

/// A non-fatal problem found during simulation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Diagnostic {
    /// Strong drivers drove opposite values onto a net. One diagnostic per
    /// net covers every time it happened: brief overlaps while one driver
    /// turns off and another on are common and usually harmless; long ones
    /// are bus fights.
    Contention {
        net: String,
        /// When it first happened.
        first: Time,
        /// How many times it happened.
        count: u64,
        /// The longest it lasted.
        longest: Time,
        /// True if it is still happening.
        ongoing: bool,
    },
}

impl std::fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Diagnostic::Contention { net, first, count, longest, ongoing } => {
                write!(f, "contention on net {net:?} (drivers disagree) ")?;
                if *count == 1 {
                    write!(f, "at {}", FormatTime(*first))?;
                } else {
                    write!(f, "{count} times from {}", FormatTime(*first))?;
                }
                if *ongoing {
                    write!(f, ", still going after {}", FormatTime(*longest))
                } else if *count == 1 {
                    write!(f, ", lasting {}", FormatTime(*longest))
                } else {
                    write!(f, ", longest {}", FormatTime(*longest))
                }
            }
        }
    }
}

/// Contention seen on one net, for [`Diagnostic::Contention`].
#[derive(Debug, Clone)]
struct ContentionRecord {
    net: u32,
    first: Time,
    count: u64,
    longest: Time,
    /// When the last one began.
    began: Time,
}

/// Counters for performance measurement.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SimStats {
    /// Events taken from the queue (including cancelled ones).
    pub events: u64,
    /// Net value changes.
    pub net_changes: u64,
    /// Calls to [`Component::evaluate`].
    pub evaluations: u64,
    /// Clock edges a part was not woken for, as they do nothing to it
    /// ([`Component::idle_edges`], [`crate::WordPins::idle`]).
    pub falls_skipped: u64,
    /// Timesteps processed.
    pub timesteps: u64,
    /// Passes through a compiled block.
    pub block_passes: u64,
}

/// Receives net changes during a run. Only nets marked with
/// [`Simulator::watch`] are reported.
pub trait Observer {
    fn net_changed(&mut self, time: Time, net: NetId, value: &Value);
}

/// An observer that ignores everything.
pub struct NullObserver;

impl Observer for NullObserver {
    fn net_changed(&mut self, _: Time, _: NetId, _: &Value) {}
}

const NONE: u32 = u32::MAX;

mod assembled;
mod contacts;
pub mod gates;
pub mod host;
mod words;
use assembled::Assembled;
use contacts::Rings;
use gates::{BlockData, BlockLayout, BlockSlot};
use words::{WordPart, Words};

#[derive(Clone)]
struct NetState {
    value: Value,
    /// Range into `net_drivers`.
    drivers: (u32, u32),
    /// Its entry in [`Scheduler::tallies`], or `NONE`.
    tally: u32,
    /// Range into `net_readers`.
    readers: (u32, u32),
    /// Some of the readers are idle on one of its edges: see
    /// [`ClockNet`].
    clock: bool,
    /// Some of its bits are inputs of parts that take words ([`words`]).
    words: bool,
    /// Range into `net_passes`: parts with a pass pin on this net.
    passes: (u32, u32),
    /// For a net computed from other nets by a wiring part: range into
    /// `pieces`, which are of nets that are not computed themselves.
    /// Empty otherwise.
    source: (u32, u32),
    /// Range into `net_derived`: nets computed from this one, the lazy
    /// ones last, from `lazy_derived`.
    derived: (u32, u32),
    lazy_derived: u32,
    /// The wiring part that computes this net, `JOINED` for a net that is
    /// bits of the net standing for those it is joined with, or `NONE`.
    wired_by: u32,
    has_weak: bool,
    dirty: bool,
    /// A computed net that no part has a pin on, and that is not watched:
    /// it is only looked at from outside, so it is computed when a run
    /// method returns (see `Simulator::refresh`), not at every change.
    lazy: bool,
    /// It has changed, and the lazy nets computed from it wait to be.
    stale: bool,
    watched: bool,
    in_contention: bool,
    /// Index of this net's record in `contention`, or `NONE`.
    contention: u32,
    /// Oscillation window this net's `changes` counter belongs to.
    epoch: u64,
    changes: u32,
}

/// A net some of whose readers do nothing on one of its edges
/// ([`Component::idle_edges`]), and are left alone then.
#[derive(Clone)]
struct ClockNet {
    /// How many of its readers, which come last, are idle when it falls,
    /// and how many when it rises, in that order.
    idlers: [u32; 2],
    /// Its level when its readers were last woken.
    level: Logic,
    /// The stamps when it last fell, and last rose, without waking them.
    idled: [u64; 2],
}

#[derive(Clone)]
struct Driver {
    net: u32,
    /// Its first bit in the net: 0, but for a driver of a net joined with
    /// others, which drives its bits of the net standing for them all.
    /// With [`IN_RUNS`] set, its bits are not in a row there, and the rest
    /// says which of [`Scheduler::runs`] they are in.
    lo: u32,
    strength: Strength,
    /// Value currently applied to the net.
    value: Value,
    /// Value the driver will have once pending changes are applied.
    scheduled: Value,
    /// Generation counter; bumping it cancels pending inertial changes.
    generation: u32,
    /// The weak twin of a pass pin's strong driver.
    pass: bool,
    /// Its net's entry in [`Scheduler::tallies`], which keeps count of
    /// what it drives, or `NONE`.
    tally: u32,
}

/// The bit of a driver's `lo` that says its bits are in runs: see
/// [`Scheduler::runs`].
const IN_RUNS: u32 = 1 << 31;

#[derive(Clone)]
struct PartState {
    /// Range into `pin_nets` / `pin_drivers`.
    pins: (u32, u32),
    delay: Delay,
    /// Equal to the simulator's stamp when queued for evaluation.
    queued_stamp: u64,
    /// The nets that alone matter to the part until it is evaluated again
    /// ([`EvalContext::hold`]); `NONE` first if all of them do.
    held: [u32; 2],
    /// The pins of which one must change before a rise of its clock does
    /// anything to the part ([`EvalContext::settle`]), a bit for each; 0 if
    /// any rise may.
    settled: u64,
    /// The stamp of the last rise it was not evaluated for because of that.
    rose: u64,
    wake: bool,
    /// A wiring part whose outputs are computed as derived nets.
    wired: bool,
    /// The part's item in the compiled block, or `NONE`.
    block_item: u32,
    /// Its [`Component::idle_edges`], but for pins past the 64th.
    idle: IdleEdges,
    /// The stamp of its last evaluation. Kept only if it has idle edges.
    evaluated: u64,
}

/// In `NetState::wired_by`: the net is joined with others by parts that
/// only join wires ([`Component::joins`]), and is not computed by one part.
const JOINED: u32 = NONE - 1;

/// Bits `lo .. lo + width` of `net`, one piece of a derived net.
#[derive(Clone, Copy)]
struct Piece {
    net: u32,
    lo: u32,
    width: u32,
}

/// What happens at some time. `Word` is the next change on its way from a
/// part that takes words ([`words`]).
#[derive(Clone)]
enum EventKind {
    Drive { driver: u32, generation: u32, value: Value },
    Word { port: u32 },
    Wake { part: u32 },
    External { part: u32, value: Value },
}

/// The queue and driver state a part may touch while being evaluated.
#[derive(Clone)]
struct Scheduler {
    now: Time,
    queue: TimeQueue<EventKind>,
    drivers: Vec<Driver>,
    /// For each driver of a joined net whose bits are not in a row in the
    /// net standing for it, where each run of them goes there.
    runs: Vec<Box<[Run]>>,
    /// The stamp when each net's value or its drivers last changed, which
    /// is what [`EvalContext::changed_since`] compares against; empty in a
    /// [`host::PartHost`], which keeps no history. Kept apart from the
    /// nets so that a part asking about many of them reads a few cache
    /// lines, not one for each net, and here so that a part's context
    /// reaches it without another field to fill at every evaluation.
    touched: Vec<u64>,
    /// What a net that is a clock needs, for every net; empty in a
    /// [`host::PartHost`].
    clocks: Vec<ClockNet>,
    /// For each net with many strong drivers, what they drive, kept up to
    /// date as they change, so that resolving the net need not visit them.
    tallies: Vec<Tally>,
    /// The parts that take their pins as words.
    words: Words,
    /// The switch contacts that could close a ring.
    rings: Box<Rings>,
}

/// What the strong drivers of a net of up to 64 bits drive, bit by bit: how
/// many drive each bit 1, 0 and `X`, and the bits that at least one does,
/// which are what a [`Resolver`] would have once given them all.
#[derive(Clone)]
struct Tally {
    width: u32,
    /// Bits some driver drives 1, 0 and `X`.
    planes: [u64; 3],
    /// For each bit, how many drivers drive it 1, 0 and `X`.
    counts: Box<[[u16; 3]]>,
}

/// Nets with at least this many strong drivers keep a [`Tally`].
const TALLY_MIN: usize = 9;

impl Tally {
    /// Takes away a driver's planes `old` and adds its planes `new`.
    fn update(&mut self, old: [u64; 3], new: [u64; 3]) {
        for k in 0..3 {
            let mut gone = old[k] & !new[k];
            while gone != 0 {
                let b = gone.trailing_zeros() as usize;
                gone &= gone - 1;
                let c = &mut self.counts[b][k];
                *c -= 1;
                if *c == 0 {
                    self.planes[k] &= !(1 << b);
                }
            }
            let mut came = new[k] & !old[k];
            while came != 0 {
                let b = came.trailing_zeros() as usize;
                came &= came - 1;
                let c = &mut self.counts[b][k];
                *c += 1;
                self.planes[k] |= 1 << b;
            }
        }
    }
}

/// The bits driver `d` drives 1, 0 and `X` when it holds `value`, at its
/// bits of a net of `width` bits, at most 64.
fn driver_planes(runs: &[Box<[Run]>], d: &Driver, value: &Value, width: u32) -> [u64; 3] {
    let mut r = Resolver::new(width);
    if d.lo & IN_RUNS == 0 {
        r.add_at(value, d.lo);
    } else {
        for run in &runs[(d.lo & !IN_RUNS) as usize] {
            r.add_slice_at(value, run.from, run.width, run.to);
        }
    }
    let (ones, zeros, xs) = r.planes().expect("a tally is of a net of up to 64 bits");
    [ones, zeros, xs]
}

impl Scheduler {
    /// Gives driver `i` the value `value`, keeping its net's tally, if it
    /// has one, up to date.
    #[inline]
    fn set_value(&mut self, i: usize, value: Value) {
        if self.drivers[i].tally == NONE {
            self.drivers[i].value = value;
        } else {
            self.retally(i, value);
        }
    }

    #[inline(never)]
    fn retally(&mut self, i: usize, value: Value) {
        let d = &self.drivers[i];
        let tally = &mut self.tallies[d.tally as usize];
        let old = driver_planes(&self.runs, d, &d.value, tally.width);
        let new = driver_planes(&self.runs, d, &value, tally.width);
        tally.update(old, new);
        self.drivers[i].value = value;
    }

    /// Adds the value of driver `d` to `r`, at its bits of its net
    /// counted from bit `lo` of `r`.
    #[inline(always)]
    fn add_driver(&self, d: &Driver, r: &mut Resolver, lo: u32) {
        if d.lo & IN_RUNS == 0 {
            r.add_at(&d.value, lo + d.lo);
        } else {
            self.add_runs(d, r, lo);
        }
    }

    /// [`Scheduler::add_driver`] for a driver whose bits are in runs:
    /// kept apart, so that the usual case stays small where it is used.
    #[cold]
    #[inline(never)]
    fn add_runs(&self, d: &Driver, r: &mut Resolver, lo: u32) {
        for run in &self.runs[(d.lo & !IN_RUNS) as usize] {
            r.add_slice_at(&d.value, run.from, run.width, lo + run.to);
        }
    }

    /// Inlined, as is the queue's own, so that an event is written straight
    /// into its bucket rather than copied there.
    #[inline(always)]
    fn push(&mut self, time: Time, kind: EventKind) {
        self.queue.push(time, kind);
    }

    fn drive(&mut self, driver: u32, value: Value, delay: Time, mode: DelayMode) {
        let d = &mut self.drivers[driver as usize];
        assert_eq!(value.width(), d.value.width(), "part drove a value of the wrong width");
        if value == d.scheduled {
            return; // already heading there
        }
        if mode == DelayMode::Inertial {
            // Cancel anything pending: a pulse shorter than the delay is
            // swallowed.
            d.generation = d.generation.wrapping_add(1);
            if value == d.value {
                d.scheduled = value;
                return;
            }
        }
        d.scheduled.copy_from(&value);
        let generation = d.generation;
        let time = self.now + delay;
        self.push(time, EventKind::Drive { driver, generation, value });
    }
}

/// What a part sees while it is being evaluated.
pub struct EvalContext<'a> {
    sched: &'a mut Scheduler,
    nets: &'a [NetState],
    net_drivers: &'a [u32],
    pin_nets: &'a [u32],
    pin_drivers: &'a [u32],
    /// This evaluation's stamp, or zero where no history of the nets is
    /// kept -- which means a part must take every net as changed. Stamps
    /// the engine keeps start at one.
    stamp: u64,
    delay: Delay,
    part: u32,
    wake: bool,
    /// See [`PartState::held`].
    held: [u32; 2],
    /// See [`PartState::settled`].
    settled: u64,
    /// In a compiled block: the part's drives, as (driver, value), instead
    /// of events.
    capture: Option<&'a mut Vec<(u32, Value)>>,
    /// With `capture`: the delay each captured drive asked for, `None`
    /// for the part's own.
    capture_delays: Option<&'a mut Vec<Option<Time>>>,
    /// Run by a [`host::PartHost`], which takes wake-up requests.
    hosted: bool,
}

impl EvalContext<'_> {
    /// Current simulation time.
    pub fn now(&self) -> Time {
        self.sched.now
    }

    /// The part's propagation delay, for one that means something else by
    /// it than when what it drives changes.
    pub fn delay(&self) -> Delay {
        self.delay
    }

    /// True if this evaluation was caused by a wake-up the part requested.
    pub fn is_wakeup(&self) -> bool {
        self.wake
    }

    /// Tells the simulator that until the net on pin `a` or `b` changes, or
    /// the part is woken, evaluating it again would do nothing, so that it
    /// need not be: an AND gate with a 0 on `a` stays 0. Good until the next
    /// evaluation.
    #[inline(always)]
    pub fn hold(&mut self, a: usize, b: usize) {
        self.held = [self.pin_nets[a], self.pin_nets[b]];
    }

    /// Tells the simulator that until one of `pins` (a bit for each) has
    /// changed, or the part is woken, a rise of its clock does nothing to
    /// it: a flip-flop has already taken what is on its input. For a part
    /// with one of [`Component::rising_clocks`]; `pins` must have every
    /// other pin that evaluates the part, but for those
    /// [`EvalContext::hold`] leaves out. [`Component::clocks_moved`] tells
    /// the part of a rise it missed. Good until the next evaluation.
    #[inline(always)]
    pub fn settle(&mut self, pins: u64) {
        self.settled = pins;
    }

    /// The current value of the net on input pin `pin`.
    pub fn input(&self, pin: usize) -> &Value {
        &self.nets[self.pin_nets[pin] as usize].value
    }

    /// Changes output `pin` to `value` after the part's propagation delay.
    pub fn drive(&mut self, pin: usize, value: Value) {
        self.drive_with(pin, value, None);
    }

    /// Changes output `pin` to `value` after `delay`. A delay of 0 takes
    /// effect in the next delta cycle.
    pub fn drive_after(&mut self, pin: usize, value: Value, delay: Time) {
        self.drive_with(pin, value, Some(delay));
    }

    /// Changes output `pin` to `value` after `delay`, or after the part's
    /// own delay.
    fn drive_with(&mut self, pin: usize, value: Value, delay: Option<Time>) {
        let driver = self.pin_drivers[pin];
        assert_ne!(driver, NONE, "pin {pin} is not an output");
        if let Some(out) = &mut self.capture {
            out.push((driver, value));
            if let Some(delays) = &mut self.capture_delays {
                delays.push(delay);
            }
            return;
        }
        let delay = delay.unwrap_or_else(|| self.delay.for_value(&value));
        self.sched.drive(driver, value, delay, self.delay.mode);
    }

    /// This evaluation's mark, to keep and hand back to
    /// [`EvalContext::changed_since`] next time.
    #[inline]
    pub fn mark(&self) -> u64 {
        self.stamp
    }

    /// Whether anything on `pin`'s net has changed since the evaluation
    /// `mark` came from: its value, or what its other drivers hold. A part
    /// with pins on many nets usually has one of them to answer for, and
    /// can leave the rest as it worked them out last time. Always true
    /// where no history is kept, and for a mark of zero.
    #[inline]
    pub fn changed_since(&self, pin: usize, mark: u64) -> bool {
        self.stamp == 0 || mark == 0 || self.sched.touched[self.pin_nets[pin] as usize] > mark
    }

    /// What everything but this pass pin drives onto its net, resolved
    /// as the net would be: the strong drivers' value, then the weak
    /// drivers' (`Z` where none drive). For a pin that is not a pass pin,
    /// all of the net's drivers but this pin's.
    pub fn others(&self, pin: usize) -> (Value, Value) {
        let width = self.nets[self.pin_nets[pin] as usize].value.width();
        let (mut strong, mut weak) = (Resolver::new(width), Resolver::new(width));
        self.others_into(pin, 0, &mut strong, &mut weak);
        (strong.finish().0, weak.finish().0)
    }

    /// Adds what everything but pass pin `pin` drives onto its net to
    /// `strong` and `weak`, at bit `lo` of each. A part with a pin on
    /// several nets can gather them all into one pair of resolvers this
    /// way, instead of a value per net to splice together afterwards.
    pub fn others_into(&self, pin: usize, lo: u32, strong: &mut Resolver, weak: &mut Resolver) {
        let net = &self.nets[self.pin_nets[pin] as usize];
        debug_assert_ne!(net.wired_by, JOINED, "a joined net has no part working out its other drivers");
        let own = self.pin_drivers[pin];
        for &d in &self.net_drivers[net.drivers.0 as usize..net.drivers.1 as usize] {
            if d == own || (d == own.wrapping_add(1) && self.is_pass_twin(own)) {
                continue;
            }
            let d = &self.sched.drivers[d as usize];
            match d.strength {
                Strength::Strong => self.sched.add_driver(d, strong, lo),
                Strength::Weak => self.sched.add_driver(d, weak, lo),
            }
        }
    }

    /// True if driver `d` is the strong driver of a pass pin, so `d + 1`
    /// is its weak twin.
    fn is_pass_twin(&self, d: u32) -> bool {
        let drivers = &self.sched.drivers;
        d != NONE
            && drivers.get(d as usize + 1).is_some_and(|w| {
                let s = &drivers[d as usize];
                s.strength == Strength::Strong && w.strength == Strength::Weak && w.net == s.net && w.pass
            })
    }

    /// Drives pass pin `pin`: `strong` on its strong driver and `weak` on
    /// its weak one, after `delay`.
    pub fn drive_pass(&mut self, pin: usize, strong: Value, weak: Value, delay: Time) {
        let driver = self.pin_drivers[pin];
        assert!(self.is_pass_twin(driver), "pin {pin} is not a pass pin");
        if let Some(out) = &mut self.capture {
            out.push((driver, strong));
            out.push((driver + 1, weak));
            if let Some(delays) = &mut self.capture_delays {
                delays.extend([Some(delay), Some(delay)]);
            }
            return;
        }
        self.sched.drive(driver, strong, delay, self.delay.mode);
        self.sched.drive(driver + 1, weak, delay, self.delay.mode);
    }

    /// Has the common pin of a double-throw contact, `pole[0]`, meet
    /// `pole[1]`, or `pole[2]` if `to_b`: all three are pass pins, and the
    /// pole is one of the part's [`Component::contacts`]. Signals pass between
    /// the two that meet at once: each is driven with what others drive
    /// onto the other one's net, and the third is let go. To be told at
    /// every evaluation.
    pub fn throw(&mut self, pole: [usize; 3], to_b: bool) {
        let [c, a, b] = pole;
        if self.capture.is_none()
            && let Some(moves) = self.sched.rings.throw(self.pin_drivers[c], 1 + to_b as usize)
        {
            // The others of its ring take note in the next delta.
            if moves {
                self.wake_after(0);
            }
            return;
        }
        let (closed, open) = if to_b { (b, a) } else { (a, b) };
        let (cs, cw) = self.others(c);
        let (ts, tw) = self.others(closed);
        self.drive_pass(closed, cs, cw, 0);
        self.drive_pass(c, ts, tw, 0);
        let z = Value::z(self.input(open).width());
        self.drive_pass(open, z.clone(), z, 0);
    }

    /// Asks to be evaluated again after `delay`, with
    /// [`EvalContext::is_wakeup`] true. A compiled program keeps only the
    /// first in time of those asked for in one evaluation: ask for the rest
    /// then.
    pub fn wake_after(&mut self, delay: Time) {
        debug_assert!(self.capture.is_none() || self.hosted, "a part in a compiled block asked to be woken");
        let time = self.sched.now + delay;
        self.sched.push(time, EventKind::Wake { part: self.part });
    }
}

/// Groups `(net, item)` pairs by net. Returns each net's range into the
/// returned item list. Items keep their original order within a net.
fn group_by_net(net_count: usize, pairs: &[(u32, u32)]) -> (Vec<(u32, u32)>, Vec<u32>) {
    let mut starts = vec![0u32; net_count + 1];
    for &(net, _) in pairs {
        starts[net as usize + 1] += 1;
    }
    for i in 0..net_count {
        starts[i + 1] += starts[i];
    }
    let mut fill = starts.clone();
    let mut items = vec![0u32; pairs.len()];
    for &(net, item) in pairs {
        items[fill[net as usize] as usize] = item;
        fill[net as usize] += 1;
    }
    let ranges = (0..net_count).map(|i| (starts[i], starts[i + 1])).collect();
    (ranges, items)
}

/// A simulation's state at one time: see [`Simulator::snapshot`].
pub struct Snapshot {
    nets: Vec<NetState>,
    parts: Vec<PartState>,
    components: Vec<Box<dyn Component>>,
    sched: Scheduler,
    epoch: u64,
    stamp: u64,
    contention: Vec<ContentionRecord>,
    stats: SimStats,
    block: Option<gates::BlockState>,
}

impl Snapshot {
    /// The simulated time it was taken at.
    pub fn time(&self) -> Time {
        self.sched.now
    }
}

/// How a circuit's parts stand at some time: see
/// [`Simulator::into_standing`].
pub struct Standing {
    pub now: Time,
    /// By [`PartId`].
    pub parts: Vec<PartStanding>,
    /// The wake-ups that parts have asked for and are still to get.
    pub wakes: Vec<(Time, PartId)>,
}

/// See [`Standing`].
pub struct PartStanding {
    /// The part, with all that it holds.
    pub component: Box<dyn Component>,
    /// What each of its pins drives, in [`Component::pins`] order, and for
    /// a pass pin what it drives weakly besides. `None` for an input, and
    /// for the pins of a part that only joins wires.
    pub drives: Vec<Option<(Value, Option<Value>)>>,
    /// True if there is an `X` on a net that wakes it.
    pub unsure: bool,
}

/// A running simulation of a [`Circuit`].
pub struct Simulator {
    name: String,
    net_names: Vec<String>,
    /// Nets created for unconnected pins; hidden from listings.
    net_private: Vec<bool>,
    part_names: Vec<String>,
    net_index: HashMap<String, NetId>,
    part_index: HashMap<String, PartId>,

    nets: Vec<NetState>,
    net_drivers: Vec<u32>,
    net_readers: Vec<u32>,
    /// Range into `word_readers` of each net: the parts taking words with
    /// a pin on it that wakes them, for analysis. They are not among the
    /// net's readers.
    word_ranges: Vec<(u32, u32)>,
    word_readers: Vec<u32>,
    net_passes: Vec<u32>,
    pieces: Vec<Piece>,
    /// Derived nets of several pieces, in a circuit with parts that take
    /// words: chips' pins are what makes for nets of many pieces. Others
    /// gain nothing from it.
    assembled: Box<Assembled>,
    net_derived: Vec<u32>,
    /// For each entry of `net_derived`: the bits of the source net that
    /// the derived net is made of, or all bits for a source wider than a
    /// word. A derived net is worked out again only when one of these
    /// changes.
    net_derived_bits: Vec<u64>,
    /// Range into `wire_readers` of each net: the wiring parts that
    /// compute a net from it, for the loop check.
    wire_ranges: Vec<(u32, u32)>,
    wire_readers: Vec<u32>,
    parts: Vec<PartState>,
    pin_nets: Vec<u32>,
    pin_drivers: Vec<u32>,
    components: Vec<Box<dyn Component>>,
    /// The parts with a [`Component::device`].
    devices: Vec<PartId>,
    sched: Scheduler,

    config: SimConfig,
    epoch: u64,
    stamp: u64,
    /// Nets with a driver that has changed, and nets computed from one that
    /// words have changed.
    dirty: Vec<u32>,
    dirty_derived: Vec<u32>,
    /// Nets whose lazy nets wait to be computed.
    stale: Vec<u32>,
    eval_queue: Vec<u32>,
    /// Nets that have had contention.
    contention: Vec<ContentionRecord>,
    /// The first of the nets standing for nets joined together
    /// ([`join_nets`]), which come after all the others.
    first_group: usize,
    /// The first of the nets that are bundles ([`words::bundle_nets`]),
    /// which come last, and the nets of each one, by bit.
    first_bundle: usize,
    bundles: Vec<Vec<u32>>,
    /// For each driver of a net standing for joined ones, a range of
    /// `claims`: the joined net it was a driver of, or those its part's
    /// pins were, each with its bits of the driver. Contention is reported
    /// under them.
    joined_from: Vec<(u32, u32)>,
    claims: Vec<(u32, u64)>,
    /// Room for [`Simulator::group_contention`] to list the nets whose
    /// drivers disagree.
    fighting: Vec<u32>,
    stats: SimStats,
    /// Compiled gates, if the circuit has them.
    block: Option<BlockSlot>,
}

impl Simulator {
    /// Builds a simulator and initializes every part at time 0.
    pub fn new(circuit: Circuit) -> Simulator {
        Simulator::with_config(circuit, SimConfig::default())
    }

    pub fn with_config(circuit: Circuit, config: SimConfig) -> Simulator {
        Simulator::build(circuit, config, None)
    }

    /// Builds a simulator whose plain gates are compiled into `block`, laid
    /// out as `layout`; `circuit` holds the other parts. See
    /// [`gates`].
    pub fn with_block(
        circuit: Circuit,
        config: SimConfig,
        block: Box<dyn gates::Block>,
        layout: BlockLayout,
    ) -> Simulator {
        Simulator::build(circuit, config, Some((block, layout)))
    }

    fn build(
        circuit: Circuit,
        config: SimConfig,
        block: Option<(Box<dyn gates::Block>, BlockLayout)>,
    ) -> Simulator {
        let Circuit { name, nets: net_defs, parts: part_defs, net_index, part_index } = circuit;

        let mut net_names: Vec<String> = Vec::with_capacity(net_defs.len());
        let mut net_widths: Vec<u32> = Vec::with_capacity(net_defs.len());
        for n in net_defs {
            net_names.push(n.name);
            net_widths.push(n.width);
        }
        let mut net_private = vec![false; net_names.len()];

        let mut drivers: Vec<Driver> = Vec::new();
        // (net, part) pairs; grouped by net below.
        let mut reader_pairs: Vec<(u32, u32)> = Vec::new();
        // Those that leave their part idle when the net falls, or rises.
        let mut fall_idlers: Vec<(u32, u32)> = Vec::new();
        let mut rise_idlers: Vec<(u32, u32)> = Vec::new();
        let mut pin_nets = Vec::new();
        let mut pin_drivers = Vec::new();
        // The pins through which a part sees their net.
        let mut pin_reads = Vec::new();
        let mut parts = Vec::with_capacity(part_defs.len());
        let mut components = Vec::with_capacity(part_defs.len());
        let mut part_names = Vec::with_capacity(part_defs.len());
        let mut wiring_parts: Vec<(u32, Vec<Vec<Wire>>)> = Vec::new();
        let mut pass_pairs: Vec<(u32, u32)> = Vec::new();
        // The nets and drivers of the pins of each double-throw contact.
        let mut poles: Vec<[(u32, u32); 3]> = Vec::new();
        let mut word_parts: Vec<WordPart> = Vec::new();

        for (pi, def) in part_defs.into_iter().enumerate() {
            let start = pin_nets.len() as u32;
            if def.delay.rise == 0
                && def.delay.fall == 0
                && let Some(wiring) = def.component.wiring()
            {
                wiring_parts.push((pi as u32, wiring));
            }
            let word = (config.word_pins && block.is_none())
                .then(|| words::word_part(pi as u32, &*def.component, &def.pins, &def.delay))
                .flatten();
            let mut idle = if word.is_some() { IdleEdges::default() } else { def.component.idle_edges() };
            for (k, (pin, conn)) in def.pins.iter().zip(&def.connections).enumerate() {
                // Only a pin that wakes its part, and has a level, is a clock.
                if k < 64 && (!pin.is_input() || pin.sampled || pin.width != 1) {
                    idle.falls &= !(1 << k);
                    idle.rises &= !(1 << k);
                }
                let net = match conn {
                    Some(n) => n.0,
                    None => {
                        // Give every unconnected pin a private net so parts
                        // never have to handle "no net".
                        let id = net_names.len() as u32;
                        net_names.push(format!("{}.{}", def.name, pin.name));
                        net_widths.push(pin.width);
                        net_private.push(true);
                        id
                    }
                };
                pin_nets.push(net);
                pin_reads.push(pin.is_input() || pin.dir == PinDir::Pass);
                if pin.is_input() && !pin.sampled && word.is_none() {
                    let on = |edges: u64| k < 64 && edges >> k & 1 == 1;
                    let list = match (on(idle.falls), on(idle.rises)) {
                        (true, false) => &mut fall_idlers,
                        (false, true) => &mut rise_idlers,
                        _ => &mut reader_pairs,
                    };
                    list.push((net, pi as u32));
                }
                if pin.dir == PinDir::Pass {
                    pass_pairs.push((net, pi as u32));
                    // A strong driver, then its weak twin right after it.
                    pin_drivers.push(drivers.len() as u32);
                    for (strength, pass) in [(Strength::Strong, false), (Strength::Weak, true)] {
                        let z = Value::z(pin.width);
                        drivers.push(Driver {
                            net,
                            lo: 0,
                            strength,
                            value: z.clone(),
                            scheduled: z,
                            generation: 0,
                            pass,
                            tally: NONE,
                        });
                    }
                } else if pin.is_output() {
                    let initial = match pin.strength {
                        Strength::Strong => Value::x(pin.width),
                        Strength::Weak => Value::z(pin.width),
                    };
                    pin_drivers.push(drivers.len() as u32);
                    drivers.push(Driver {
                        net,
                        lo: 0,
                        strength: pin.strength,
                        value: initial.clone(),
                        scheduled: initial,
                        generation: 0,
                        pass: false,
                        tally: NONE,
                    });
                } else {
                    pin_drivers.push(NONE);
                }
            }
            let at = |pin: usize| (pin_nets[start as usize + pin], pin_drivers[start as usize + pin]);
            poles.extend(def.component.contacts().into_iter().map(|pole| pole.map(at)));
            parts.push(PartState {
                pins: (start, pin_nets.len() as u32),
                delay: def.delay,
                queued_stamp: 0,
                held: [NONE; 2],
                settled: 0,
                rose: 0,
                wake: false,
                wired: false,
                block_item: NONE,
                idle,
                evaluated: 0,
            });
            components.push(def.component);
            part_names.push(def.name);
            word_parts.extend(word);
        }

        // The block's drivers come after the parts'.
        let first_block_driver = drivers.len() as u32;
        if let Some((_, layout)) = &block {
            for net in &layout.drivers {
                let x = Value::x(net_widths[net.0 as usize]);
                drivers.push(Driver {
                    net: net.0,
                    lo: 0,
                    strength: Strength::Strong,
                    value: x.clone(),
                    scheduled: x,
                    generation: 0,
                    pass: false,
                    tally: NONE,
                });
            }
        }

        // Parts computed in the block.
        if let Some((_, layout)) = &block {
            for (i, item) in layout.items.iter().enumerate() {
                if let gates::BlockItem::Part(part) = item {
                    parts[part.index()].block_item = i as u32;
                }
            }
        }

        // Nets joined by parts that only join wires (two-way bus taps) are
        // kept as one: the parts are left out, and their drivers with them.
        let first_group = net_names.len();
        let mut joined = if config.join_taps {
            join_nets(
                &components,
                &mut parts,
                (&pin_nets, &pin_drivers),
                &pass_pairs,
                (&mut net_names, &mut net_widths, &mut net_private),
                &mut drivers,
            )
        } else {
            JoinedNets { nets: Vec::new(), idle: Vec::new(), runs: Vec::new(), from: Vec::new() }
        };
        // Then the nets that parts taking words drive together, and one
        // driver for each run of such a part's outputs.
        let first_bundle = net_names.len();
        let bundles = words::bundle_nets(
            &word_parts,
            &parts,
            (&pin_nets, &pin_drivers),
            &pass_pairs,
            &mut joined,
            (&mut net_names, &mut net_widths, &mut net_private),
            &mut drivers,
        );
        if !word_parts.is_empty() {
            joined.idle.resize(drivers.len(), false);
        }
        let mut claimed: BTreeMap<u32, Vec<(u32, u64)>> = BTreeMap::new();
        let mut words = Words::new(
            &word_parts,
            &parts,
            (&pin_nets, &pin_drivers),
            &mut drivers,
            &mut joined.idle,
            |driver, claims| {
                claimed.insert(driver, claims);
            },
        );
        let mut joined_from = Vec::with_capacity(joined.from.len());
        let mut claims = Vec::new();
        for (d, &from) in joined.from.iter().enumerate() {
            let start = claims.len() as u32;
            if from != NONE {
                match claimed.remove(&(d as u32)) {
                    Some(nets) => claims.extend(nets),
                    None => claims.push((from, !0)),
                }
            }
            joined_from.push((start, claims.len() as u32));
        }

        // Group drivers and readers by net (counting sort, so no
        // per-net allocations).
        let net_count = net_names.len();
        let driver_pairs: Vec<(u32, u32)> = drivers
            .iter()
            .enumerate()
            .filter(|&(i, _)| !joined.idle.get(i).copied().unwrap_or(false))
            .map(|(i, d)| (d.net, i as u32))
            .collect();
        let (driver_ranges, net_drivers) = group_by_net(net_count, &driver_pairs);
        let rings = Rings::new(
            &poles,
            |net| net_widths[net as usize],
            |net| {
                let (s, e) = driver_ranges[net as usize];
                net_drivers[s as usize..e as usize].to_vec()
            },
        );
        let mut derived_nets = wire_up(&mut parts, &pin_nets, &pin_drivers, &driver_ranges, wiring_parts);
        // A joined net comes before the nets wired from it.
        derived_nets.nets.splice(0..0, joined.nets.into_iter().map(|(net, pieces)| (net, JOINED, pieces)));
        // A net's readers that every change wakes come first, then those
        // idle when it falls, then those idle when it rises.
        let mut idlers = vec![[0u32; 2]; net_count];
        for (k, pairs) in [&fall_idlers, &rise_idlers].into_iter().enumerate() {
            for &(net, _) in pairs {
                idlers[net as usize][k] += 1;
            }
        }
        reader_pairs.append(&mut fall_idlers);
        reader_pairs.append(&mut rise_idlers);
        reader_pairs.retain(|&(_, part)| !parts[part as usize].wired);
        let (reader_ranges, net_readers) = group_by_net(net_count, &reader_pairs);
        pass_pairs.retain(|&(_, part)| !parts[part as usize].wired);
        pass_pairs.dedup();
        let (pass_ranges, net_passes) = group_by_net(net_count, &pass_pairs);
        drop(reader_pairs);
        // Each derived net is computed straight from the nets that are
        // not derived: a piece of a derived net becomes the pieces it is
        // made of, and pieces that follow on in the same net become one.
        // A bus split into its bits and merged again is one slice of it.
        let mut source_ranges = vec![(0, 0); net_count];
        let mut wired_by = vec![NONE; net_count];
        let mut pieces: Vec<Piece> = Vec::new();
        let mut derived_pairs = Vec::new();
        let mut wire_pairs = Vec::new();
        for (net, part, net_pieces) in &derived_nets.nets {
            let start = pieces.len();
            let add = |pieces: &mut Vec<Piece>, p: Piece| match pieces[start..].last_mut() {
                Some(last) if last.net == p.net && last.lo + last.width == p.lo => last.width += p.width,
                _ => pieces.push(p),
            };
            for p in net_pieces {
                if *part != JOINED {
                    wire_pairs.push((p.net, *part));
                }
                let (s, e) = source_ranges[p.net as usize];
                if s == e {
                    add(&mut pieces, *p);
                    continue;
                }
                // Bits `p.lo .. p.lo + p.width` of a derived net.
                let (mut skip, mut left) = (p.lo, p.width);
                for i in s as usize..e as usize {
                    let of = pieces[i];
                    if left == 0 {
                        break;
                    }
                    if skip >= of.width {
                        skip -= of.width;
                        continue;
                    }
                    let take = (of.width - skip).min(left);
                    add(&mut pieces, Piece { net: of.net, lo: of.lo + skip, width: take });
                    left -= take;
                    skip = 0;
                }
            }
            let mut sources: Vec<u32> = pieces[start..].iter().map(|p| p.net).collect();
            sources.sort_unstable();
            sources.dedup();
            derived_pairs.extend(sources.into_iter().map(|source| (source, *net)));
            source_ranges[*net as usize] = (start as u32, pieces.len() as u32);
            wired_by[*net as usize] = *part;
        }
        debug_assert!(pieces.iter().all(|p| wired_by[p.net as usize] == NONE), "derived nets come in order");
        let (derived_ranges, mut net_derived) = group_by_net(net_count, &derived_pairs);
        let mut net_derived_bits = vec![!0u64; net_derived.len()];
        for (source, &(d0, d1)) in derived_ranges.iter().enumerate() {
            if net_widths[source] > 64 {
                continue;
            }
            for j in d0 as usize..d1 as usize {
                let (s, e) = source_ranges[net_derived[j] as usize];
                net_derived_bits[j] = pieces[s as usize..e as usize]
                    .iter()
                    .filter(|p| p.net as usize == source)
                    .fold(0, |bits, p| bits | (!0u64 >> (64 - p.width)) << p.lo);
            }
        }
        let (wire_ranges, wire_readers) = group_by_net(net_count, &wire_pairs);
        // Nets that a part that is simulated reads there. (One that only
        // drives them, such as a pull-up on a bit of a bus, does not.)
        let mut pinned = vec![false; net_count];
        for (p, part) in parts.iter().enumerate().filter(|(_, p)| !p.wired) {
            if words.port(p as u32).is_none() {
                for pin in (part.pins.0 as usize..part.pins.1 as usize).filter(|&pin| pin_reads[pin]) {
                    pinned[pin_nets[pin] as usize] = true;
                }
            }
        }
        // A part that takes words has each bit from the net it comes from.
        let mut word_pairs = Vec::new();
        for word in &word_parts {
            let first = parts[word.part as usize].pins.0 as usize;
            let mut inputs = Vec::with_capacity(word.pins.inputs.len());
            for &(pin, bit) in &word.pins.inputs {
                let own = pin_nets[first + pin];
                let (s, e) = source_ranges[own as usize];
                let (mut net, mut at) = (own, 0);
                if s != e {
                    (net, at) = (pieces[s as usize].net, pieces[s as usize].lo);
                }
                if net_widths[net as usize] > 64 {
                    (net, at) = (own, 0);
                    pinned[own as usize] = true;
                }
                let wakes = word.sampled >> pin & 1 == 0;
                inputs.push((bit, net, at, wakes));
                if wakes {
                    word_pairs.push((own, word.part));
                }
            }
            words.connect(word, &inputs);
        }
        let has_words = words.sort_inputs(net_count);
        let (word_ranges, word_readers) = group_by_net(net_count, &word_pairs);
        words.find_alone(|driver| {
            let d = &drivers[driver as usize];
            let (d0, d1) = driver_ranges[d.net as usize];
            d1 - d0 == 1 && d.lo == 0 && d.value.width() == net_widths[d.net as usize]
        });
        // Lazy nets, and each net's list of those computed from it with the
        // lazy ones last.
        let lazy: Vec<bool> =
            (0..net_count).map(|i| wired_by[i] != NONE && !pinned[i] && block.is_none()).collect();
        let mut lazy_derived = Vec::with_capacity(net_count);
        for &(d0, d1) in &derived_ranges {
            let mut list: Vec<(u32, u64)> =
                (d0 as usize..d1 as usize).map(|j| (net_derived[j], net_derived_bits[j])).collect();
            list.sort_by_key(|&(net, _)| lazy[net as usize]);
            lazy_derived.push(d0 + list.iter().filter(|&&(net, _)| !lazy[net as usize]).count() as u32);
            for (j, (net, bits)) in (d0 as usize..).zip(list) {
                (net_derived[j], net_derived_bits[j]) = (net, bits);
            }
        }
        let no_sources = vec![(0, 0); net_count];
        let sources = if !word_parts.is_empty() { &source_ranges } else { &no_sources };
        let assembled =
            Box::new(Assembled::new(&net_widths, sources, &pieces, &derived_ranges, &net_derived));
        // Nets with many strong drivers keep count of what they drive.
        let mut tallies = Vec::new();
        let mut net_tally = vec![NONE; net_count];
        for i in 0..net_count {
            let (d0, d1) = driver_ranges[i];
            let strong = || {
                net_drivers[d0 as usize..d1 as usize]
                    .iter()
                    .copied()
                    .filter(|&d| drivers[d as usize].strength == Strength::Strong)
            };
            let width = net_widths[i];
            if !config.tally_drivers || width > 64 || strong().count() < TALLY_MIN {
                continue;
            }
            let mut tally =
                Tally { width, planes: [0; 3], counts: vec![[0; 3]; width as usize].into_boxed_slice() };
            for d in strong() {
                let d = &drivers[d as usize];
                tally.update([0; 3], driver_planes(&joined.runs, d, &d.value, width));
            }
            net_tally[i] = tallies.len() as u32;
            for d in strong().collect::<Vec<_>>() {
                drivers[d as usize].tally = tallies.len() as u32;
            }
            tallies.push(tally);
        }
        let mut nets = Vec::with_capacity(net_count);
        for i in 0..net_count {
            let (d0, d1) = driver_ranges[i];
            let has_weak = net_drivers[d0 as usize..d1 as usize]
                .iter()
                .any(|&d| drivers[d as usize].strength == Strength::Weak);
            nets.push(NetState {
                value: Value::z(net_widths[i]),
                drivers: driver_ranges[i],
                tally: net_tally[i],
                readers: reader_ranges[i],
                clock: idlers[i] != [0, 0],
                words: has_words[i],
                passes: pass_ranges[i],
                source: source_ranges[i],
                derived: derived_ranges[i],
                lazy_derived: lazy_derived[i],
                wired_by: wired_by[i],
                has_weak,
                dirty: false,
                lazy: lazy[i],
                stale: false,
                watched: false,
                in_contention: false,
                contention: NONE,
                epoch: 0,
                changes: 0,
            });
        }

        let mut sim = Simulator {
            name,
            net_names,
            net_private,
            part_names,
            net_index,
            part_index,
            nets,
            net_drivers,
            net_readers,
            word_ranges,
            word_readers,
            net_passes,
            pieces,
            assembled,
            net_derived,
            net_derived_bits,
            wire_ranges,
            wire_readers,
            parts,
            pin_nets,
            pin_drivers,
            components,
            devices: Vec::new(),
            sched: Scheduler {
                now: 0,
                queue: TimeQueue::default(),
                drivers,
                runs: joined.runs,
                touched: vec![0; net_count],
                clocks: idlers
                    .into_iter()
                    .map(|idlers| ClockNet { idlers, level: Logic::X, idled: [0; 2] })
                    .collect(),
                tallies,
                words,
                rings: Box::new(rings),
            },
            config,
            epoch: 1,
            stamp: 0,
            dirty: Vec::new(),
            dirty_derived: Vec::new(),
            stale: Vec::new(),
            eval_queue: Vec::new(),
            contention: Vec::new(),
            first_group,
            first_bundle,
            bundles,
            joined_from,
            claims,
            fighting: Vec::new(),
            stats: SimStats::default(),
            block: block.map(|(code, layout)| BlockSlot {
                code,
                data: BlockData::new(&layout, first_block_driver, net_count),
            }),
        };

        sim.devices = (0..sim.components.len())
            .filter(|&p| sim.components[p].device().is_some())
            .map(|p| PartId(p as u32))
            .collect();

        // Initial net values from the initial driver values.
        for n in 0..sim.nets.len() {
            let (value, _) = sim.resolve(n);
            sim.nets[n].value = value;
        }
        for &(net, _, _) in &derived_nets.nets {
            let value = sim.derive(net as usize);
            sim.assembled.set(net as usize, &value);
            sim.nets[net as usize].value = value;
        }
        // Initialize parts. Parts in the block drive their initial values
        // at once.
        let mut out = Vec::new();
        for p in 0..sim.parts.len() {
            if sim.parts[p].block_item != NONE {
                sim.call_part_into(p as u32, &mut out, true);
            } else if !sim.parts[p].wired && sim.sched.words.port(p as u32).is_none() {
                sim.call_part(p as u32, false, true);
            }
        }
        sim.pass_rings();
        sim.init_words();
        if !out.is_empty() {
            for (driver, value) in out {
                sim.sched.drivers[driver as usize].scheduled = value.clone();
                sim.sched.set_value(driver as usize, value);
            }
            for n in 0..sim.nets.len() {
                if sim.nets[n].wired_by == NONE {
                    sim.nets[n].value = sim.resolve(n).0;
                }
            }
            for &(net, _, _) in &derived_nets.nets {
                sim.nets[net as usize].value = sim.derive(net as usize);
            }
        }
        sim.run_block(0, &mut NullObserver);
        sim
    }

    /// Runs the compiled gates, if any are waiting.
    fn run_block<O: Observer + ?Sized>(&mut self, t: Time, obs: &mut O) {
        if !self.block.as_ref().is_some_and(|b| b.data.pending) {
            return;
        }
        let Some(mut slot) = self.block.take() else { return };
        let mut passes = 0;
        loop {
            slot.data.cursor = 0;
            slot.data.rerun = false;
            slot.code.settle(&mut gates::Gates { sim: self, data: &mut slot.data });
            // Run again if an item the block had passed was marked: one
            // computed out of order.
            passes += 1;
            self.stats.block_passes += 1;
            if !slot.data.rerun || passes > self.config.max_deltas {
                break;
            }
        }
        slot.data.pending = false;
        for n in slot.data.changed.drain(..) {
            obs.net_changed(t, NetId(n), &self.nets[n as usize].value);
        }
        self.block = Some(slot);
    }

    // ---- Queries -------------------------------------------------------

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Current simulation time.
    pub fn now(&self) -> Time {
        self.sched.now
    }

    /// Time of the next pending event, if any.
    pub fn next_event_time(&self) -> Option<Time> {
        self.sched.queue.peek_time()
    }

    /// True when no part's output is on its way to a net, so that every
    /// net holds what the circuit has settled to. Pending wake-ups, such as
    /// a clock's next edge, and inputs set for later do not count: they
    /// are changes still to come, not ones in progress.
    pub fn is_settled(&self) -> bool {
        !self.block.as_ref().is_some_and(|b| b.data.pending)
            && self.sched.queue.iter().all(|e| match *e {
                EventKind::Drive { driver, generation, .. } => {
                    self.sched.drivers[driver as usize].generation != generation
                }
                EventKind::Word { port } => !self.sched.word_pending(port),
                _ => true,
            })
    }

    pub fn net(&self, name: &str) -> Option<NetId> {
        self.net_index.get(name).copied()
    }

    pub fn part(&self, name: &str) -> Option<PartId> {
        self.part_index.get(name).copied()
    }

    pub fn net_name(&self, net: NetId) -> &str {
        &self.net_names[net.index()]
    }

    pub fn part_name(&self, part: PartId) -> &str {
        &self.part_names[part.index()]
    }

    pub fn net_width(&self, net: NetId) -> u32 {
        self.nets[net.index()].value.width()
    }

    /// The current value of a net.
    pub fn value(&self, net: NetId) -> &Value {
        &self.nets[net.index()].value
    }

    /// Named nets from the circuit, excluding the private nets created for
    /// unconnected pins.
    pub fn nets(&self) -> impl Iterator<Item = NetId> + '_ {
        (0..self.nets.len()).filter(|&i| !self.net_private[i]).map(|i| NetId(i as u32))
    }

    pub fn part_count(&self) -> usize {
        self.parts.len()
    }

    /// Every part, in the circuit's order.
    pub fn parts(&self) -> impl Iterator<Item = PartId> + '_ {
        (0..self.parts.len() as u32).map(PartId)
    }

    /// The value of the net on a part's pin, by the pin's place among its
    /// [`Component::pins`].
    pub fn pin_value(&self, part: PartId, pin: usize) -> &Value {
        let (start, end) = self.parts[part.index()].pins;
        self.value(NetId(self.pin_nets[start as usize..end as usize][pin]))
    }

    /// The type name of a part, for example `"and"`.
    pub fn part_type(&self, part: PartId) -> &'static str {
        self.components[part.index()].type_name()
    }

    /// A part, for parts that offer themselves through
    /// [`Component::as_any`]: `sim.component(id)?.downcast_ref::<Screen>()`.
    pub fn component(&self, part: PartId) -> Option<&dyn std::any::Any> {
        self.components[part.index()].as_any()
    }

    /// Mutable form of [`Simulator::component`]. Call [`Simulator::wake`]
    /// after changing a part.
    pub fn component_mut(&mut self, part: PartId) -> Option<&mut dyn std::any::Any> {
        self.components[part.index()].as_any_mut()
    }

    /// The parts with something for the user to see or work, in part
    /// order: see [`Component::device`].
    pub fn devices(&self) -> &[PartId] {
        &self.devices
    }

    /// What a part shows its user or takes from them, if anything. Call
    /// [`Simulator::wake`] after giving a part something.
    pub fn device(&mut self, part: PartId) -> Option<&mut dyn Device> {
        self.components[part.index()].device()
    }

    /// Every part of the given type name (see [`Component::type_name`]).
    pub fn parts_of_type(&self, type_name: &str) -> Vec<PartId> {
        (0..self.components.len())
            .filter(|&i| self.components[i].type_name() == type_name)
            .map(|i| PartId(i as u32))
            .collect()
    }

    /// Evaluates `part` at the current time, as a wake-up, on the next
    /// call to a run method.
    pub fn wake(&mut self, part: PartId) {
        self.sched.push(self.sched.now, EventKind::Wake { part: part.0 });
    }

    /// For input parts: the width of the value they take. See
    /// [`Simulator::set_input`].
    pub fn input_width(&self, part: PartId) -> Option<u32> {
        self.components[part.index()].external_width()
    }

    /// Non-fatal problems found so far, in the order they first came up.
    pub fn diagnostics(&self) -> Vec<Diagnostic> {
        let mut records: Vec<&ContentionRecord> = self.contention.iter().collect();
        records.sort_by_key(|c| (c.first, c.net));
        records
            .into_iter()
            .map(|c| {
                let net = &self.nets[c.net as usize];
                let ongoing = net.in_contention;
                let current = if ongoing { self.sched.now - c.began } else { 0 };
                Diagnostic::Contention {
                    net: self.net_names[c.net as usize].clone(),
                    first: c.first,
                    count: c.count,
                    longest: c.longest.max(current),
                    ongoing,
                }
            })
            .collect()
    }

    /// Notes whether the strong drivers of net `n` disagree at time `t`,
    /// as [`Simulator::resolve`] found.
    #[inline]
    fn note_contention(&mut self, n: usize, contention: bool, t: Time) {
        if n >= self.first_group {
            if contention || self.nets[n].in_contention {
                self.group_contention(n, contention, t);
            }
        } else if contention != self.nets[n].in_contention {
            self.contention_changed(n, contention, t);
        }
    }

    /// [`Simulator::note_contention`] for a net standing for joined nets.
    /// The contention is theirs: it is recorded under each joined net with
    /// a strong driver on `0` or `1` where another drives the other. It is
    /// worked out again each time the net is resolved while drivers
    /// disagree, as they may change without a pause.
    #[cold]
    #[inline(never)]
    fn group_contention(&mut self, n: usize, contention: bool, t: Time) {
        self.nets[n].in_contention = contention;
        if n >= self.first_bundle {
            return self.bundle_contention(n, contention, t);
        }
        let (d0, d1) = self.nets[n].drivers;
        let mut fighting = std::mem::take(&mut self.fighting);
        fighting.clear();
        if contention {
            let width = self.nets[n].value.width();
            let mut all = Resolver::new(width);
            for &d in &self.net_drivers[d0 as usize..d1 as usize] {
                let driver = &self.sched.drivers[d as usize];
                if driver.strength == Strength::Strong {
                    self.sched.add_driver(driver, &mut all, 0);
                }
            }
            let clashes = all.clashes();
            for &d in &self.net_drivers[d0 as usize..d1 as usize] {
                // Of a bus's many drivers, most have let go.
                let driver = &self.sched.drivers[d as usize];
                if driver.strength != Strength::Strong || !driver.value.has_known() {
                    continue;
                }
                let (c0, c1) = self.joined_from[d as usize];
                let claims = &self.claims[c0 as usize..c1 as usize];
                if claims.len() > 1 {
                    // Of a part that takes words: its bits are in a row.
                    let clash = clashes.slice(driver.lo, driver.value.width()).val_words()[0];
                    let clash = clash & !driver.value.mask_words()[0];
                    fighting.extend(claims.iter().filter(|(_, bits)| bits & clash != 0).map(|&(net, _)| net));
                    continue;
                }
                let mut own = Resolver::new(width);
                self.sched.add_driver(driver, &mut own, 0);
                // The driver's `0`s and `1`s are its known bits.
                let (value, _) = own.finish();
                if value.mask_words().iter().zip(clashes.val_words()).any(|(&m, &c)| c & !m != 0) {
                    fighting.push(claims[0].0);
                }
            }
        }
        // Only a net with a strong driver can be in contention.
        for k in d0..d1 {
            let d = self.net_drivers[k as usize] as usize;
            if self.sched.drivers[d].strength == Strength::Strong {
                let (c0, c1) = self.joined_from[d];
                for c in c0..c1 {
                    let m = self.claims[c as usize].0;
                    let now = fighting.contains(&m);
                    if now != self.nets[m as usize].in_contention {
                        self.contention_changed(m as usize, now, t);
                    }
                }
            }
        }
        self.fighting = fighting;
    }

    /// [`Simulator::note_contention`] for a bundle, each of whose bits is a
    /// net.
    fn bundle_contention(&mut self, n: usize, contention: bool, t: Time) {
        let mut clashes = 0;
        if contention {
            let (d0, d1) = self.nets[n].drivers;
            let mut all = Resolver::new(self.nets[n].value.width());
            for &d in &self.net_drivers[d0 as usize..d1 as usize] {
                let driver = &self.sched.drivers[d as usize];
                if driver.strength == Strength::Strong {
                    self.sched.add_driver(driver, &mut all, 0);
                }
            }
            clashes = all.clashes().val_words()[0];
        }
        let bundle = n - self.first_bundle;
        for bit in 0..self.bundles[bundle].len() {
            let net = self.bundles[bundle][bit] as usize;
            let now = clashes >> bit & 1 == 1;
            if now != self.nets[net].in_contention {
                self.contention_changed(net, now, t);
            }
        }
    }

    /// Records contention starting or ending on net `n` at time `t`.
    fn contention_changed(&mut self, n: usize, contention: bool, t: Time) {
        let state = &mut self.nets[n];
        state.in_contention = contention;
        if contention {
            if state.contention == NONE {
                state.contention = self.contention.len() as u32;
                self.contention.push(ContentionRecord {
                    net: n as u32,
                    first: t,
                    count: 1,
                    longest: 0,
                    began: t,
                });
            } else {
                let record = &mut self.contention[state.contention as usize];
                (record.count, record.began) = (record.count + 1, t);
            }
        } else {
            let record = &mut self.contention[state.contention as usize];
            record.longest = record.longest.max(t - record.began);
        }
    }

    pub fn stats(&self) -> SimStats {
        self.stats
    }

    pub fn config_mut(&mut self) -> &mut SimConfig {
        &mut self.config
    }

    /// Reports changes on `net` to the observer passed to
    /// [`Simulator::run_until`].
    pub fn watch(&mut self, net: NetId) {
        let state = &mut self.nets[net.index()];
        state.watched = true;
        if !std::mem::take(&mut state.lazy) {
            return;
        }
        // It moves in front of the lazy ones in the lists it is in.
        let (s, e) = state.source;
        for i in s as usize..e as usize {
            let source = &mut self.nets[self.pieces[i].net as usize];
            let (lazy, end) = (source.lazy_derived as usize, source.derived.1 as usize);
            if let Some(j) = (lazy..end).find(|&j| self.net_derived[j] == net.0) {
                self.net_derived.swap(lazy, j);
                self.net_derived_bits.swap(lazy, j);
                self.assembled.swap(lazy, j);
                source.lazy_derived += 1;
            }
        }
        // Its sources have not kept it up to date so far.
        self.assembled.set(net.index(), &self.nets[net.index()].value);
    }

    /// Computes the lazy nets that may have changed, for a run method that
    /// is about to return: outside one, every net has its value.
    fn refresh(&mut self) {
        while let Some(net) = self.stale.pop() {
            let source = &mut self.nets[net as usize];
            source.stale = false;
            for j in source.lazy_derived..source.derived.1 {
                let lazy = self.net_derived[j as usize] as usize;
                self.nets[lazy].value = self.derive(lazy);
            }
        }
    }

    // ---- Snapshots -----------------------------------------------------

    /// The simulation's state now, to go back to with
    /// [`Simulator::restore`]: net values, pending events and every
    /// part's state. Fails with the type of the first part that cannot be
    /// copied ([`Component::snapshot`]).
    pub fn snapshot(&self) -> Result<Snapshot, &'static str> {
        let components = self
            .components
            .iter()
            .map(|c| c.snapshot().ok_or_else(|| c.type_name()))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Snapshot {
            nets: self.nets.clone(),
            parts: self.parts.clone(),
            components,
            sched: self.sched.clone(),
            epoch: self.epoch,
            stamp: self.stamp,
            contention: self.contention.clone(),
            stats: self.stats,
            block: self.block.as_ref().map(|b| b.data.state()),
        })
    }

    /// Goes back (or forward) to `snapshot`, which must have been taken
    /// from this simulator. Nets watched since stay watched. The snapshot
    /// is kept, to restore again.
    pub fn restore(&mut self, snapshot: &Snapshot) {
        assert_eq!(snapshot.nets.len(), self.nets.len(), "a snapshot of another simulator");
        assert_eq!(snapshot.components.len(), self.components.len(), "a snapshot of another simulator");
        for (net, saved) in self.nets.iter_mut().zip(&snapshot.nets) {
            let (watched, lazy, lazy_derived) = (net.watched, net.lazy, net.lazy_derived);
            *net = saved.clone();
            (net.watched, net.lazy, net.lazy_derived) = (watched, lazy, lazy_derived);
        }
        for (n, net) in self.nets.iter().enumerate() {
            self.assembled.set(n, &net.value);
        }
        self.parts.clone_from(&snapshot.parts);
        for (part, saved) in self.components.iter_mut().zip(&snapshot.components) {
            *part = saved.snapshot().expect("a part that was copied copies again");
        }
        self.sched = snapshot.sched.clone();
        self.epoch = snapshot.epoch;
        self.stamp = snapshot.stamp;
        self.contention.clone_from(&snapshot.contention);
        self.stats = snapshot.stats;
        if let (Some(block), Some(state)) = (&mut self.block, &snapshot.block) {
            block.data.set_state(state);
        }
        self.dirty.clear();
        self.dirty_derived.clear();
        self.stale.clear();
        self.eval_queue.clear();
    }

    /// How every part stands now, for another engine to go on from: see
    /// [`Standing`]. For a circuit that has settled
    /// ([`Simulator::is_settled`]), with no compiled block, and no parts that
    /// take their pins as words ([`SimConfig::word_pins`]).
    pub fn into_standing(mut self) -> Standing {
        assert!(self.block.is_none() && self.sched.words.is_empty(), "every pin has a driver of its own");
        for part in 0..self.parts.len() {
            if self.parts[part].idle != IdleEdges::default() {
                self.note_idle_edges(part as u32);
            }
        }
        let wakes = self.sched.queue.timed().filter_map(|(time, event)| match event {
            EventKind::Wake { part } => Some((time, PartId(*part))),
            _ => None,
        });
        let wakes = wakes.collect();
        let drives = |part: &PartState| {
            let pin = |at: usize| {
                let (driver, net) = (self.pin_drivers[at], &self.nets[self.pin_nets[at] as usize]);
                if driver == NONE {
                    return None;
                }
                let value = |d: u32| self.sched.drivers[d as usize].value.clone();
                match (part.wired, self.is_pass(driver)) {
                    // What it routes there; but what joins wires drives
                    // nothing.
                    (true, false) => Some((net.value.clone(), None)),
                    (true, true) => None,
                    (false, pass) => Some((value(driver), pass.then(|| value(driver + 1)))),
                }
            };
            (part.pins.0 as usize..part.pins.1 as usize).map(pin).collect()
        };
        let drives: Vec<Vec<_>> = self.parts.iter().map(drives).collect();
        let unsure = |p: usize| {
            let (start, end) = self.parts[p].pins;
            let nets = &self.pin_nets[start as usize..end as usize];
            let unknown = |net: u32| {
                let planes = self.nets[net as usize].value.to_planes_u64();
                planes.is_none_or(|(ones, unknown)| ones & unknown != 0)
            };
            let mut pins = self.components[p].pins().into_iter().zip(nets);
            pins.any(|(pin, &net)| pin.is_input() && !pin.sampled && unknown(net))
        };
        let unsure: Vec<bool> = (0..self.parts.len()).map(unsure).collect();
        let parts = self.components.into_iter().zip(drives).zip(unsure);
        Standing {
            now: self.sched.now,
            parts: parts
                .map(|((component, drives), unsure)| PartStanding { component, drives, unsure })
                .collect(),
            wakes,
        }
    }

    /// True if driver `d` is the strong driver of a pass pin.
    fn is_pass(&self, d: u32) -> bool {
        let next = self.sched.drivers.get(d as usize + 1);
        next.is_some_and(|weak| weak.pass) && !self.sched.drivers[d as usize].pass
    }

    // ---- Stimulus ------------------------------------------------------

    /// Sets the external value of an input part at the current time. It
    /// takes effect on the next call to a run method.
    pub fn set_input(&mut self, part: PartId, value: Value) -> Result<(), SimError> {
        self.schedule_input(part, value, self.sched.now)
    }

    /// Sets the external value of an input part at time `at`.
    pub fn schedule_input(&mut self, part: PartId, value: Value, at: Time) -> Result<(), SimError> {
        let name = || self.part_names[part.index()].clone();
        let Some(expected) = self.components[part.index()].external_width() else {
            return Err(SimError::NotAnInput { part: name() });
        };
        if expected != value.width() {
            return Err(SimError::InputWidth { part: name(), expected, got: value.width() });
        }
        if at < self.sched.now {
            return Err(SimError::InPast { at, now: self.sched.now });
        }
        self.sched.push(at, EventKind::External { part: part.0, value });
        Ok(())
    }

    // ---- Running -------------------------------------------------------

    /// Processes every event up to and including time `end`, then sets the
    /// current time to `end`.
    pub fn run_until<O: Observer + ?Sized>(&mut self, end: Time, obs: &mut O) -> Result<(), SimError> {
        let result = if self.sched.words.is_empty() {
            self.run_to::<false, O>(end, obs)
        } else {
            self.run_to::<true, O>(end, obs)
        };
        self.refresh();
        result
    }

    /// [`Simulator::run_until`], leaving lazy nets for later. `WORDS`: with
    /// parts that take words ([`words`]). Most circuits have none; as code
    /// of its own, theirs pays nothing for them.
    #[inline(never)]
    fn run_to<const WORDS: bool, O: Observer + ?Sized>(
        &mut self,
        end: Time,
        obs: &mut O,
    ) -> Result<(), SimError> {
        while let Some(t) = self.next_event_time() {
            if t > end {
                break;
            }
            self.step_by::<WORDS, O>(obs)?;
        }
        self.sched.now = self.sched.now.max(end);
        Ok(())
    }

    /// [`Simulator::run_until`], asking `go_on` after each time step whether
    /// to run on. Returns false if it was stopped; the time is then that of
    /// the last step. For a run that may have to stop, this is much faster
    /// than calling [`Simulator::step`], which leaves every net up to date
    /// each time.
    // Its loop is hot, and runs 4% slower where it is made part of a caller.
    #[inline(never)]
    pub fn run_while<O: Observer + ?Sized>(
        &mut self,
        end: Time,
        obs: &mut O,
        mut go_on: impl FnMut(&mut O) -> bool,
    ) -> Result<bool, SimError> {
        let result = if self.sched.words.is_empty() {
            self.run_to_while::<false, O>(end, obs, &mut go_on)
        } else {
            self.run_to_while::<true, O>(end, obs, &mut go_on)
        };
        self.refresh();
        result
    }

    /// [`Simulator::run_while`], leaving lazy nets for later.
    fn run_to_while<const WORDS: bool, O: Observer + ?Sized>(
        &mut self,
        end: Time,
        obs: &mut O,
        go_on: &mut impl FnMut(&mut O) -> bool,
    ) -> Result<bool, SimError> {
        while self.next_event_time().is_some_and(|t| t <= end) {
            self.step_by::<WORDS, O>(obs)?;
            if !go_on(obs) {
                return Ok(false);
            }
        }
        self.sched.now = self.sched.now.max(end);
        Ok(true)
    }

    /// Runs for `duration` from the current time.
    pub fn run_for<O: Observer + ?Sized>(&mut self, duration: Time, obs: &mut O) -> Result<(), SimError> {
        self.run_until(self.sched.now + duration, obs)
    }

    /// Lets the circuit settle after power-on or a change of inputs: runs
    /// events until none are pending, only clock edges are pending, or the
    /// next one is more than `limit` from now. A clock edge that comes
    /// while the circuit is still changing is processed in its turn, like
    /// any other event. Time only advances as far as the last event
    /// processed. Returns true if the circuit is quiet apart from its
    /// clocks.
    pub fn settle<O: Observer + ?Sized>(&mut self, limit: Time, obs: &mut O) -> Result<bool, SimError> {
        let result = self.settle_on(limit, obs);
        self.refresh();
        result
    }

    fn settle_on<O: Observer + ?Sized>(&mut self, limit: Time, obs: &mut O) -> Result<bool, SimError> {
        let end = self.now().saturating_add(limit);
        loop {
            let Some(next) = self.sched.queue.peek_time() else { return Ok(true) };
            if self.sched.queue.iter().all(|e| self.is_clock_wake(e)) {
                return Ok(true);
            }
            if next > end {
                return Ok(false);
            }
            self.step_on(obs)?;
        }
    }

    fn is_clock_wake(&self, kind: &EventKind) -> bool {
        matches!(*kind, EventKind::Wake { part } if self.components[part as usize].is_clock_source())
    }

    /// The output nets of clock sources, including those inside
    /// subcircuits.
    pub fn clock_nets(&self) -> Vec<NetId> {
        let mut nets: Vec<NetId> = (0..self.components.len())
            .filter(|&i| self.components[i].is_clock_source())
            .flat_map(|i| {
                let (a, b) = self.parts[i].pins;
                self.pin_nets[a as usize..b as usize].iter().map(|&n| NetId(n))
            })
            .collect();
        nets.sort();
        nets.dedup();
        nets
    }

    /// Runs to the next rising edge of any clock, then lets the circuit
    /// settle. Returns false, having run at most `limit`, if no edge came.
    pub fn step_clock<O: Observer + ?Sized>(&mut self, limit: Time, obs: &mut O) -> Result<bool, SimError> {
        let result = self.step_clock_on(limit, obs);
        self.refresh();
        result
    }

    fn step_clock_on<O: Observer + ?Sized>(&mut self, limit: Time, obs: &mut O) -> Result<bool, SimError> {
        // A clock's net is its part's, never a lazy one.
        let clocks = self.clock_nets();
        let end = self.now().saturating_add(limit);
        let high = |sim: &Simulator, n: &NetId| sim.value(*n).to_u64() == Some(1);
        loop {
            let before: Vec<bool> = clocks.iter().map(|n| high(self, n)).collect();
            match self.next_event_time() {
                Some(t) if t <= end => {
                    self.step_on(obs)?;
                }
                _ => return Ok(false),
            }
            if clocks.iter().zip(&before).any(|(n, &was)| !was && high(self, n)) {
                break;
            }
        }
        self.settle_on(end.saturating_sub(self.now()), obs)?;
        Ok(true)
    }

    /// Processes every event at the next pending time (all its delta
    /// cycles). Returns false if no events were pending.
    pub fn step<O: Observer + ?Sized>(&mut self, obs: &mut O) -> Result<bool, SimError> {
        let result = self.step_on(obs);
        self.refresh();
        result
    }

    /// [`Simulator::step`], leaving lazy nets for later.
    fn step_on<O: Observer + ?Sized>(&mut self, obs: &mut O) -> Result<bool, SimError> {
        if self.sched.words.is_empty() { self.step_by::<false, O>(obs) } else { self.step_by::<true, O>(obs) }
    }

    fn step_by<const WORDS: bool, O: Observer + ?Sized>(&mut self, obs: &mut O) -> Result<bool, SimError> {
        let Some(t) = self.next_event_time() else { return Ok(false) };
        self.sched.now = t;
        self.stats.timesteps += 1;
        let mut deltas = 0;
        while self.next_event_time() == Some(t) {
            deltas += 1;
            if deltas > self.config.max_deltas {
                return Err(self.delta_limit_error(t, deltas - 1));
            }
            self.delta::<WORDS, O>(t, obs)?;
        }
        Ok(true)
    }

    /// One delta cycle.
    fn delta<const WORDS: bool, O: Observer + ?Sized>(
        &mut self,
        t: Time,
        obs: &mut O,
    ) -> Result<(), SimError> {
        self.stamp += 1;

        // 1. Apply every event at this time.
        let (time, slot) = self.sched.queue.pop_slot().expect("step checked for an event");
        debug_assert_eq!(time, t);
        let count = self.sched.queue.slot(slot).len();
        self.stats.events += count as u64;
        for i in 0..count {
            match self.sched.queue.slot(slot)[i] {
                EventKind::Drive { driver, generation, ref value } => {
                    let d = &mut self.sched.drivers[driver as usize];
                    if d.generation != generation {
                        continue; // cancelled by a later inertial change
                    }
                    let net = d.net;
                    if d.tally == NONE {
                        d.value.copy_from(value);
                    } else {
                        let value = value.clone();
                        self.sched.retally(driver as usize, value);
                    }
                    let n = &mut self.nets[net as usize];
                    if !n.dirty {
                        n.dirty = true;
                        self.dirty.push(net);
                    }
                }
                EventKind::Word { port } if WORDS => self.apply_word(port, t, obs)?,
                EventKind::Word { .. } => unreachable!("no part takes words"),
                EventKind::Wake { part } => {
                    if self.components[part as usize].is_clock_source() {
                        self.epoch += 1;
                    }
                    if WORDS && let Some(port) = self.sched.words.port(part) {
                        self.sched.words.wake(port);
                        continue;
                    }
                    self.parts[part as usize].wake = true;
                    self.queue_eval(part);
                }
                EventKind::External { part, ref value } => {
                    self.epoch += 1;
                    self.components[part as usize].set_external(value);
                    self.queue_eval(part);
                }
            }
        }
        self.sched.queue.free_slot(slot);

        // 2. Re-resolve changed nets and queue their readers. Nets derived
        // from a changed net are added to the list as it is walked, after
        // those of the nets that words have changed already.
        let mut dirty = std::mem::take(&mut self.dirty);
        if WORDS {
            dirty.append(&mut self.dirty_derived);
        }
        let mut i = 0;
        while i < dirty.len() {
            let n = dirty[i] as usize;
            i += 1;
            self.nets[n].dirty = false;
            // The bits that changed, once the net has its new value, and
            // those that are not 0 any more, for `WORDS`; `None` if it
            // is as it was.
            let changed = if let Some(d) = self.only_driver(n) {
                // The net has its only driver's value, compared and copied
                // where they are.
                if self.nets[n].in_contention {
                    self.note_contention(n, false, t);
                }
                let value = &self.sched.drivers[d as usize].value;
                let net = &mut self.nets[n];
                if *value == net.value {
                    None
                } else {
                    let changed = net.value.changed_bits(value);
                    let rises = if WORDS { net.value.risen_bits(value) } else { 0 };
                    net.value.copy_from(value);
                    Some((changed, rises))
                }
            } else {
                let value = if self.nets[n].wired_by != NONE {
                    let width = self.nets[n].value.width();
                    let kept = if WORDS { self.assembled.value(n, width) } else { None };
                    kept.unwrap_or_else(|| self.derive(n))
                } else {
                    let (value, contention) = self.resolve(n);
                    self.note_contention(n, contention, t);
                    value
                };
                let net = &mut self.nets[n];
                if value == net.value {
                    None
                } else {
                    let changed = net.value.changed_bits(&value);
                    let rises = if WORDS { net.value.risen_bits(&value) } else { 0 };
                    net.value.copy_from(&value);
                    Some((changed, rises))
                }
            };
            let Some((changed, rises)) = changed else {
                // A driver changed but the net did not: a pass part on it
                // still sees different "others", so it runs again.
                self.sched.touched[n] = self.stamp;
                let (p0, p1) = self.nets[n].passes;
                for i in p0..p1 {
                    self.queue_eval(self.net_passes[i as usize]);
                }
                continue;
            };
            self.net_changed::<WORDS, O>(n, changed, rises, t, obs, &mut dirty)?;
        }
        dirty.clear();
        self.dirty = dirty;

        // 3. Evaluate.
        self.evaluate_queued();
        if WORDS {
            self.evaluate_words();
        }

        // 4. Compiled items, then the parts they woke.
        if self.block.as_ref().is_some_and(|b| b.data.pending) {
            self.stamp += 1;
            self.run_block(t, obs);
            self.evaluate_queued();
            if WORDS {
                self.evaluate_words();
            }
        }
        Ok(())
    }

    /// Net `n` has a new value, which differs in the bits `changed`, those
    /// in `rises` having been 0 (told for `WORDS`): queues
    /// its readers, and adds the nets derived from it to `dirty`.
    #[inline(always)]
    fn net_changed<const WORDS: bool, O: Observer + ?Sized>(
        &mut self,
        n: usize,
        changed: u64,
        rises: u64,
        t: Time,
        obs: &mut O,
        dirty: &mut Vec<u32>,
    ) -> Result<(), SimError> {
        self.stats.net_changes += 1;
        self.sched.touched[n] = self.stamp;
        let state = &mut self.nets[n];
        if state.epoch != self.epoch {
            state.epoch = self.epoch;
            state.changes = 0;
        }
        state.changes += 1;
        // A bundle counts the changes of all its nets.
        let counted = if WORDS && n >= self.first_bundle { state.value.width() } else { 1 };
        if let Some(limit) = self.config.oscillation_limit
            && state.changes > limit.saturating_mul(counted)
        {
            let changes = state.changes.div_ceil(counted);
            return Err(self.oscillation(n, changed, changes, t));
        }
        if state.watched {
            obs.net_changed(t, NetId(n as u32), &state.value);
        }
        let (r0, r1) = state.readers;
        let (d0, d1) = (state.derived.0, state.lazy_derived);
        if d1 != state.derived.1 && !state.stale {
            state.stale = true;
            self.stale.push(n as u32);
        }
        let words = WORDS && state.words;
        if state.clock {
            self.wake_by_edge(n);
        } else {
            for i in r0..r1 {
                let reader = self.net_readers[i as usize];
                self.queue_reader(reader, n as u32);
            }
        }
        if words {
            self.change_inputs(n, changed, rises);
        }
        for j in d0..d1 {
            // A net made of bits that did not change is as it was.
            if self.net_derived_bits[j as usize] & changed == 0 {
                continue;
            }
            if WORDS {
                self.assembled.put(j as usize, &self.nets[n].value);
            }
            let d = self.net_derived[j as usize];
            let dn = &mut self.nets[d as usize];
            if !dn.dirty {
                dn.dirty = true;
                dirty.push(d);
            }
        }
        if let Some(block) = &mut self.block {
            block.data.touch(n);
        }
        Ok(())
    }

    fn evaluate_queued(&mut self) {
        let mut queue = std::mem::take(&mut self.eval_queue);
        for &part in &queue {
            let p = &mut self.parts[part as usize];
            let wake = std::mem::take(&mut p.wake);
            if p.settled != 0 && !wake && self.stays_settled(part) {
                self.parts[part as usize].rose = self.stamp;
                continue;
            }
            self.call_part(part, wake, false);
        }
        queue.clear();
        self.eval_queue = queue;
        self.pass_rings();
    }

    /// Whether `part`, which is settled ([`EvalContext::settle`]) and
    /// queued, was queued for a rise of its clock alone.
    #[inline(always)]
    fn stays_settled(&self, part: u32) -> bool {
        let p = &self.parts[part as usize];
        let net = |pin: u32| self.pin_nets[(p.pins.0 + pin) as usize] as usize;
        let mut rest = p.settled;
        while rest != 0 {
            if self.sched.touched[net(rest.trailing_zeros())] > p.evaluated {
                return false;
            }
            rest &= rest - 1;
        }
        self.sched.clocks[net(p.idle.falls.trailing_zeros())].level == Logic::One
    }

    /// Queues the readers of net `n`, which has changed and is a clock to
    /// some of them, but for those that are idle on such an edge.
    #[inline(never)]
    fn wake_by_edge(&mut self, n: usize) {
        let (r0, r1) = self.nets[n].readers;
        let level = self.nets[n].value.get(0);
        let clock = &mut self.sched.clocks[n];
        let [falls, rises] = clock.idlers;
        let (mut from, mut to) = (r1, r1);
        if self.config.skip_falls {
            match (clock.level, level) {
                (Logic::One, Logic::Zero) => {
                    (from, to) = (r1 - rises - falls, r1 - rises);
                    clock.idled[0] = self.stamp;
                }
                (Logic::Zero, Logic::One) => {
                    from = r1 - rises;
                    clock.idled[1] = self.stamp;
                }
                _ => {}
            }
        }
        clock.level = level;
        self.stats.falls_skipped += (to - from) as u64;
        for i in r0..from {
            self.queue_reader(self.net_readers[i as usize], n as u32);
        }
        for i in to..r1 {
            self.queue_reader(self.net_readers[i as usize], n as u32);
        }
    }

    /// Queues `part`, a reader of net `n`, which has changed, unless
    /// another net holds the part as it is.
    #[inline(always)]
    fn queue_reader(&mut self, part: u32, n: u32) {
        let [a, b] = self.parts[part as usize].held;
        if a == NONE || a == n || b == n {
            self.queue_eval(part);
        }
    }

    /// Queues `part` for evaluation in this delta. Run for every reader of
    /// every net that changes, and left as a call without the hint.
    #[inline(always)]
    fn queue_eval(&mut self, part: u32) {
        let p = &mut self.parts[part as usize];
        if p.block_item != NONE {
            if let Some(block) = &mut self.block {
                block.data.mark(p.block_item as usize);
            }
            return;
        }
        if p.queued_stamp != self.stamp {
            p.queued_stamp = self.stamp;
            self.eval_queue.push(part);
        }
    }

    fn call_part(&mut self, part: u32, wake: bool, init: bool) {
        let p = &self.parts[part as usize];
        let (s, e) = (p.pins.0 as usize, p.pins.1 as usize);
        let delay = p.delay;
        if p.idle.falls | p.idle.rises != 0 {
            self.note_idle_edges(part);
        }
        // Initializing is the part's first look at its nets, so nothing it
        // works out then may rest on what it saw before; with no history of
        // the nets kept, nothing ever may.
        let stamp = if init || !self.config.net_history { 0 } else { self.stamp };
        let mut ctx = EvalContext {
            sched: &mut self.sched,
            nets: &self.nets,
            net_drivers: &self.net_drivers,
            pin_nets: &self.pin_nets[s..e],
            pin_drivers: &self.pin_drivers[s..e],
            stamp,
            delay,
            part,
            wake,
            held: [NONE; 2],
            settled: 0,
            capture: None,
            capture_delays: None,
            hosted: false,
        };
        let component = &mut self.components[part as usize];
        if init {
            component.init(&mut ctx);
        } else {
            self.stats.evaluations += 1;
            component.evaluate(&mut ctx);
            let (held, settled) = (ctx.held, ctx.settled);
            if self.config.skip_falls {
                let p = &mut self.parts[part as usize];
                (p.held, p.settled) = (held, settled);
            }
        }
    }

    /// Has `part`, about to be evaluated, note the idle edges its clocks
    /// have had since it last was.
    #[inline]
    fn note_idle_edges(&mut self, part: u32) {
        let p = &mut self.parts[part as usize];
        let last = std::mem::replace(&mut p.evaluated, self.stamp);
        let first = p.pins.0 as usize;
        let mut moved = [0u64; 2];
        for (k, pins) in [p.idle.falls, p.idle.rises].into_iter().enumerate() {
            let mut rest = pins;
            while rest != 0 {
                let pin = rest.trailing_zeros();
                rest &= rest - 1;
                let net = self.pin_nets[first + pin as usize] as usize;
                moved[k] |= ((self.sched.clocks[net].idled[k] > last) as u64) << pin;
            }
        }
        if p.rose > last {
            // It was settled for a rise. If that was the last edge, it is
            // the one to tell of.
            let pin = p.idle.falls.trailing_zeros();
            let net = self.pin_nets[first + pin as usize] as usize;
            if p.rose > self.sched.clocks[net].idled[0] {
                moved[0] &= !(1 << pin);
                moved[1] |= 1 << pin;
            }
        }
        if moved != [0, 0] {
            self.components[part as usize].clocks_moved(moved[0], moved[1]);
        }
    }

    /// Evaluates (or with `init`, initializes) `part`, adding its drives
    /// to `out` instead of scheduling them.
    pub(crate) fn call_part_into(&mut self, part: u32, out: &mut Vec<(u32, Value)>, init: bool) {
        let p = &mut self.parts[part as usize];
        let wake = std::mem::take(&mut p.wake);
        let (s, e) = (p.pins.0 as usize, p.pins.1 as usize);
        let delay = p.delay;
        let mut ctx = EvalContext {
            sched: &mut self.sched,
            nets: &self.nets,
            net_drivers: &self.net_drivers,
            pin_nets: &self.pin_nets[s..e],
            pin_drivers: &self.pin_drivers[s..e],
            // This path hands the drives to a caller that works out the
            // whole part again, so the part may not lean on last time.
            stamp: 0,
            delay,
            part,
            wake,
            held: [NONE; 2],
            settled: 0,
            capture: Some(out),
            capture_delays: None,
            hosted: false,
        };
        let component = &mut self.components[part as usize];
        if init {
            component.init(&mut ctx);
        } else {
            self.stats.evaluations += 1;
            component.evaluate(&mut ctx);
        }
    }

    /// Computes derived net `n` from the nets it is wired from.
    fn derive(&self, n: usize) -> Value {
        let (s, e) = self.nets[n].source;
        let pieces = &self.pieces[s as usize..e as usize];
        if let [p] = pieces {
            return self.nets[p.net as usize].value.slice(p.lo, p.width);
        }
        let width = self.nets[n].value.width();
        if width <= 64 {
            // Narrow: gather the planes word by word.
            let (mut val, mut mask, mut pos) = (0u64, 0u64, 0);
            for p in pieces {
                let src = &self.nets[p.net as usize].value;
                if src.width() > 64 {
                    return self.derive_wide(pieces, width);
                }
                let field = if p.width == 64 { !0 } else { (1u64 << p.width) - 1 };
                val |= (src.val_words()[0] >> p.lo & field) << pos;
                mask |= (src.mask_words()[0] >> p.lo & field) << pos;
                pos += p.width;
            }
            return Value::from_planes_u64(width, val, mask);
        }
        self.derive_wide(pieces, width)
    }

    fn derive_wide(&self, pieces: &[Piece], width: u32) -> Value {
        let mut out = Value::zero(width);
        let mut pos = 0;
        for p in pieces {
            out.splice(pos, &self.nets[p.net as usize].value.slice(p.lo, p.width));
            pos += p.width;
        }
        out
    }

    /// The driver that alone drives all of net `n`, strongly and from its
    /// first bit, if there is one.
    #[inline(always)]
    fn only_driver(&self, n: usize) -> Option<u32> {
        let net = &self.nets[n];
        if net.drivers.1 - net.drivers.0 != 1 || net.wired_by != NONE {
            return None;
        }
        let i = self.net_drivers[net.drivers.0 as usize];
        let d = &self.sched.drivers[i as usize];
        (d.strength == Strength::Strong && d.lo == 0 && d.value.width() == net.value.width()).then_some(i)
    }

    /// Resolves all drivers of net `n`. Returns the value and whether
    /// strong drivers disagreed.
    fn resolve(&self, n: usize) -> (Value, bool) {
        let net = &self.nets[n];
        let drivers = &self.net_drivers[net.drivers.0 as usize..net.drivers.1 as usize];
        let all = &self.sched.drivers;
        let width = net.value.width();
        // Fast path: a single strong driver of all of the net, from its
        // first bit.
        if let [d] = drivers
            && all[*d as usize].strength == Strength::Strong
            && all[*d as usize].value.width() == width
            && all[*d as usize].lo == 0
        {
            return (all[*d as usize].value.clone(), false);
        }
        let strong = if net.tally != NONE {
            let [ones, zeros, xs] = self.sched.tallies[net.tally as usize].planes;
            Resolver::from_planes(width, ones, zeros, xs)
        } else {
            let mut strong = Resolver::new(width);
            for &d in drivers {
                let d = &all[d as usize];
                if d.strength == Strength::Strong {
                    self.sched.add_driver(d, &mut strong, 0);
                }
            }
            strong
        };
        let (mut value, contention) = strong.finish();
        if net.has_weak && value.has_z() {
            let mut weak = Resolver::new(width);
            for &d in drivers {
                let d = &all[d as usize];
                if d.strength == Strength::Weak {
                    self.sched.add_driver(d, &mut weak, 0);
                }
            }
            value.fill_z_from(&weak.finish().0);
        }
        (value, contention)
    }

    /// The error for net `n`, which changed `changes` times, just now in
    /// the bits `changed`. For a bundle it names one of its nets.
    #[cold]
    #[inline(never)]
    fn oscillation(&self, n: usize, changed: u64, changes: u32, time: Time) -> SimError {
        let bundle = n.checked_sub(self.first_bundle).map(|bundle| &self.bundles[bundle]);
        let net = bundle.map_or(n, |nets| nets[changed.trailing_zeros() as usize] as usize);
        SimError::Oscillation { time, net: self.net_names[net].clone(), changes }
    }

    fn delta_limit_error(&self, time: Time, deltas: u32) -> SimError {
        // Nets with changes waiting in the queue are the ones still moving.
        let mut nets: Vec<String> = self
            .sched
            .queue
            .at(time)
            .iter()
            .flat_map(|e| match e {
                EventKind::Drive { driver, .. } => vec![self.sched.drivers[*driver as usize].net],
                EventKind::Word { port } => self.moving_nets(*port),
                _ => Vec::new(),
            })
            .map(|net| self.net_names[net as usize].clone())
            .collect();
        nets.sort();
        nets.dedup();
        nets.truncate(10);
        SimError::DeltaLimit { time, deltas, nets }
    }

    // ---- Topology access for analysis ----------------------------------

    pub(crate) fn part_component(&self, part: usize) -> &dyn Component {
        self.components[part].as_ref()
    }

    /// The nets on `part`'s pins.
    pub(crate) fn part_pin_nets(&self, part: usize) -> impl Iterator<Item = u32> + '_ {
        let (s, e) = self.parts[part].pins;
        self.pin_nets[s as usize..e as usize].iter().copied()
    }

    /// Nets driven by `part`.
    pub(crate) fn part_output_nets(&self, part: usize) -> impl Iterator<Item = u32> + '_ {
        let (s, e) = self.parts[part].pins;
        (s..e).filter(|&i| self.pin_drivers[i as usize] != NONE).map(|i| self.pin_nets[i as usize])
    }

    /// Parts that read `net`, including wiring parts computing nets from
    /// it. A net joined with others is read by the readers of every one
    /// of them that shares bits with it.
    pub(crate) fn net_readers(&self, net: u32) -> impl Iterator<Item = u32> + '_ {
        let state = &self.nets[net as usize];
        let nets: Vec<u32> = if state.wired_by == JOINED {
            let pieces = |net: &NetState| &self.pieces[net.source.0 as usize..net.source.1 as usize];
            let own = pieces(state);
            let overlap = |p: &Piece, q: &Piece| p.lo < q.lo + q.width && q.lo < p.lo + p.width;
            let (d0, d1) = self.nets[own[0].net as usize].derived;
            self.net_derived[d0 as usize..d1 as usize]
                .iter()
                .copied()
                .filter(|&other| {
                    let other = &self.nets[other as usize];
                    other.wired_by == JOINED
                        && pieces(other).iter().any(|q| own.iter().any(|p| overlap(p, q)))
                })
                .collect()
        } else {
            vec![net]
        };
        nets.into_iter().flat_map(move |net| {
            let (r0, r1) = self.nets[net as usize].readers;
            let (w0, w1) = self.wire_ranges[net as usize];
            let (p0, p1) = self.word_ranges[net as usize];
            self.net_readers[r0 as usize..r1 as usize]
                .iter()
                .chain(&self.wire_readers[w0 as usize..w1 as usize])
                .chain(&self.word_readers[p0 as usize..p1 as usize])
                .copied()
        })
    }
}

/// Nets kept as one by [`join_nets`]: each joined net with its runs of
/// the net that stands for its group, the drivers of the parts left out,
/// the runs of drivers whose bits are not in a row
/// ([`Scheduler::runs`]), and the joined net each driver of a group was a
/// driver of (`NONE` for other drivers).
struct JoinedNets {
    nets: Vec<(u32, Vec<Piece>)>,
    idle: Vec<bool>,
    runs: Vec<Box<[Run]>>,
    from: Vec<u32>,
}

/// Joins the nets on pins that parts say are the same wires
/// ([`Component::joins`]): adds a net for each group of them, which every
/// driver of theirs then drives at its bits, and marks the joining parts
/// `wired`. The wires may be in any order (see [`WireGroups`]): a net whose
/// bits are not in a row in its group is the runs of the group's bits it
/// is, and its drivers drive each run at its place. The parts of a group
/// with any other pass pin on it (a switch contact) are left to be
/// simulated: a part with a pass pin works out what everything else
/// drives on its own net.
fn join_nets(
    components: &[Box<dyn Component>],
    parts: &mut [PartState],
    (pin_nets, pin_drivers): (&[u32], &[u32]),
    pass_pairs: &[(u32, u32)],
    (net_names, net_widths, net_private): (&mut Vec<String>, &mut Vec<u32>, &mut Vec<bool>),
    drivers: &mut [Driver],
) -> JoinedNets {
    let n = net_widths.len();
    let mut groups = WireGroups::new(net_widths, None);
    // The joining parts, each with one of its nets.
    let mut joiners: Vec<(usize, usize)> = Vec::new();
    for (pi, component) in components.iter().enumerate() {
        let Some(joins) = component.joins().filter(|j| !j.is_empty()) else { continue };
        let first = parts[pi].pins.0 as usize;
        let net = |pin: usize| pin_nets[first + pin] as usize;
        if groups.join_all(joins.iter().map(|j| (net(j.bus), net(j.field), j.lo))) {
            joiners.push((pi, net(joins[0].bus)));
        }
    }
    let mut idle = Vec::new();
    if joiners.is_empty() {
        return JoinedNets { nets: Vec::new(), idle, runs: Vec::new(), from: Vec::new() };
    }
    let layout = groups.layout();
    let group = |net: usize| layout.group(net).expect("a joining part's nets are in a group");
    let mut joiner = vec![false; parts.len()];
    for &(pi, _) in &joiners {
        joiner[pi] = true;
    }
    // Groups with another pass pin on them stay as they are.
    let mut kept = vec![false; layout.groups()];
    for &(net, part) in pass_pairs {
        if !joiner[part as usize]
            && let Some(g) = layout.group(net as usize)
        {
            kept[g] = true;
        }
    }
    joiners.retain(|&(_, net)| !kept[group(net)]);
    let mut grouped = vec![false; layout.groups()];
    idle = vec![false; drivers.len()];
    for &(pi, net) in &joiners {
        grouped[group(net)] = true;
        parts[pi].wired = true;
        let (s, e) = parts[pi].pins;
        for &d in pin_drivers[s as usize..e as usize].iter().filter(|&&d| d != NONE) {
            idle[d as usize] = true;
            if drivers.get(d as usize + 1).is_some_and(|twin| twin.pass) {
                idle[d as usize + 1] = true;
            }
        }
    }
    // A net for each group, named for its first net, and each of the
    // group's nets as its runs of it.
    let mut group_net = vec![NONE; layout.groups()];
    let mut joined_to = vec![NONE; n];
    let mut nets = Vec::new();
    for net in 0..n {
        let Some(g) = layout.group(net).filter(|&g| grouped[g]) else { continue };
        if group_net[g] == NONE {
            net_names.push(net_names[net].clone());
            net_widths.push(layout.width(g));
            net_private.push(true);
            group_net[g] = net_names.len() as u32 - 1;
        }
        joined_to[net] = group_net[g];
        let pieces = layout.runs(net).iter().map(|r| Piece { net: group_net[g], lo: r.to, width: r.width });
        nets.push((net as u32, pieces.collect()));
    }
    let mut runs = Vec::new();
    let mut from = vec![NONE; drivers.len()];
    for (d, driver) in drivers.iter_mut().enumerate() {
        let group = joined_to[driver.net as usize];
        if idle[d] || group == NONE {
            continue;
        }
        from[d] = driver.net;
        driver.lo = match layout.runs(driver.net as usize) {
            [run] => run.to,
            many => {
                runs.push(many.into());
                IN_RUNS | (runs.len() as u32 - 1)
            }
        };
        driver.net = group;
    }
    JoinedNets { nets, idle, runs, from }
}

/// Derived nets chosen by [`wire_up`]: `(net, wiring part, pieces)`, in an
/// order where every net comes after the derived nets it is computed from.
struct DerivedNets {
    nets: Vec<(u32, u32, Vec<Piece>)>,
}

/// Picks the wiring parts whose outputs can be derived nets: each output
/// has no other driver, and no derived net depends on itself. Marks them
/// `wired` and returns their output nets.
fn wire_up(
    parts: &mut [PartState],
    pin_nets: &[u32],
    pin_drivers: &[u32],
    driver_ranges: &[(u32, u32)],
    candidates: Vec<(u32, Vec<Vec<Wire>>)>,
) -> DerivedNets {
    // net -> (part, pieces) for every candidate output. Kept sorted: what
    // is made of it below decides the order nets are updated in within a
    // timestamp, which must not change from run to run.
    let mut chosen: BTreeMap<u32, (u32, Vec<Piece>)> = BTreeMap::new();
    'parts: for (part, wiring) in candidates {
        let (s, e) = parts[part as usize].pins;
        let pins = s as usize..e as usize;
        let outputs: Vec<usize> = pins.clone().filter(|&i| pin_drivers[i] != NONE).collect();
        if outputs.len() != wiring.len() {
            continue;
        }
        let mut nets = Vec::new();
        for (&pin, wires) in outputs.iter().zip(&wiring) {
            let net = pin_nets[pin];
            let (d0, d1) = driver_ranges[net as usize];
            let mut pieces = Vec::new();
            for w in wires {
                let Some(&src) =
                    pin_nets.get(s as usize + w.input).filter(|_| s as usize + w.input < e as usize)
                else {
                    continue 'parts;
                };
                if pin_drivers[s as usize + w.input] != NONE || src == net {
                    continue 'parts;
                }
                pieces.push(Piece { net: src, lo: w.lo, width: w.width });
            }
            if d1 - d0 != 1 || chosen.contains_key(&net) {
                continue 'parts;
            }
            nets.push((net, pieces));
        }
        for (net, pieces) in nets {
            chosen.insert(net, (part, pieces));
        }
    }

    // Order the derived nets so sources come first (Kahn's algorithm).
    // Whatever is left over is in or behind a loop of wiring parts; those
    // parts go back to being simulated.
    let mut waiting: HashMap<u32, usize> = HashMap::new();
    let mut dependents: HashMap<u32, Vec<u32>> = HashMap::new();
    for (&net, (_, pieces)) in &chosen {
        let count = pieces.iter().filter(|p| chosen.contains_key(&p.net)).count();
        waiting.insert(net, count);
        for p in pieces.iter().filter(|p| chosen.contains_key(&p.net)) {
            dependents.entry(p.net).or_default().push(net);
        }
    }
    let mut ready: Vec<u32> = waiting.iter().filter(|&(_, &c)| c == 0).map(|(&n, _)| n).collect();
    ready.sort_unstable();
    let mut order = Vec::with_capacity(chosen.len());
    while let Some(net) = ready.pop() {
        order.push(net);
        for &d in dependents.get(&net).map_or(&[][..], |v| v) {
            let c = waiting.get_mut(&d).expect("dependents are chosen");
            *c -= 1;
            if *c == 0 {
                ready.push(d);
            }
        }
    }
    if order.len() < chosen.len() {
        let ordered: std::collections::HashSet<u32> = order.iter().copied().collect();
        let looped: std::collections::HashSet<u32> =
            chosen.iter().filter(|(n, _)| !ordered.contains(n)).map(|(_, (p, _))| *p).collect();
        order.retain(|n| !looped.contains(&chosen[n].0));
    }
    let mut result = DerivedNets { nets: Vec::with_capacity(order.len()) };
    for net in order {
        let (part, pieces) = chosen.remove(&net).expect("ordered nets are chosen");
        parts[part as usize].wired = true;
        result.nets.push((net, part, pieces));
    }
    result
}
