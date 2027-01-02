//! Running the circuit in the editor: run / pause / step / reset, speed,
//! live values, and poking switches and buttons.

use std::collections::BTreeMap;

use dls_core::{PartId, Simulator, Time, Value};
use dls_format::{CircuitFile, ImageFile, PartKind, PortDir};
use eframe::egui::{self, Key};
use web_time::{Duration, Instant};

use super::EditorApp;
use super::cycles::{CycleRun, Slice, StepClock};
use super::run::{BreakWatch, Goal, Recorder, Run};
use super::worker::Worker;
use crate::canvas::WireLook;
use crate::panel::{initial_input, input_width};
use crate::saves::{Place, Saves, SlotAction};
use crate::waves::Waves;

/// Simulated time per real second.
pub(super) const SPEEDS: &[(Time, &str)] = &[
    (dls_core::US, "1 us/s"),
    (10 * dls_core::US, "10us/s"),
    (100 * dls_core::US, "100 us/s"),
    (dls_core::MS, "1 ms/s"),
    (10 * dls_core::MS, "10 ms/s"),
    (100 * dls_core::MS, "100 ms/s"),
    (250 * dls_core::MS, "250 ms/s"),
    (500 * dls_core::MS, "500 ms/s"),
    (dls_core::SEC, "1 s/s (real time)"),
];

/// How far settling may run ahead (for circuits that never go quiet).
pub(super) const SETTLE_LIMIT: Time = dls_core::US;

/// Wall-clock time the simulation may use per frame, before
/// [`Session::fit_frame`] has fitted it to the screen.
const FRAME_BUDGET: Duration = Duration::from_millis(12);

/// The least it is fitted to.
const LEAST_BUDGET: Duration = Duration::from_millis(9);

/// The least and the most that [`Session::fit_frame`] leaves of a frame for
/// what it cannot know, such as the graphics card's and the desktop's work,
/// and by how much more after a frame for which it was too little. Frames
/// that are late for another reason should not take much of the budget.
const LEAST_SPARE: Duration = Duration::from_millis(1);
const MOST_SPARE: Duration = Duration::from_millis(4);
const MORE_SPARE: Duration = Duration::from_micros(500);

/// The most real time, in seconds, one frame simulates, including time
/// owed by earlier slow frames.
const MAX_BEHIND: f64 = 0.1;

/// How often the measured speed is updated.
const RATE_WINDOW: Duration = Duration::from_millis(500);

/// Which mouse tool the canvas uses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tool {
    /// Select, move and wire parts.
    #[default]
    Edit,
    /// Flip switches and press buttons.
    Interact,
}

/// Pauses a run when a net changes, or changes to a value.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Breakpoint {
    pub net: String,
    /// The value to wait for; empty for any change.
    pub value: String,
    pub enabled: bool,
}

/// What [`Session::fit_frame`] knows of the last frames.
#[derive(Default)]
struct Fit {
    /// What each took besides the simulation, such as drawing.
    rests: [Duration; 15],
    /// How long the last should have taken, with waiting for the screen.
    planned: Duration,
    /// What to leave of a frame.
    spare: Duration,
}

/// The live simulation of the open document.
pub(super) struct Session {
    /// None while it is lent ([`Session::lend`]), or the circuit cannot be
    /// simulated.
    sim: Option<Box<Simulator>>,
    /// Who it is lent to.
    worker: Option<Worker>,
    /// Document revision the simulator was built from.
    built: Option<u64>,
    /// How many times a simulator was built, each starting at time 0.
    pub starts: u64,
    /// Values set by the user on switches and buttons, by part name.
    inputs: BTreeMap<String, Value>,
    pub running: bool,
    pub speed: Time,
    /// Set when the circuit cannot keep up with the speed.
    pub lagging: bool,
    /// Simulated time owed from earlier frames that ran out of budget.
    behind: Time,
    /// Wall-clock time the simulation may use per frame.
    budget: Duration,
    /// What it used in the last frame.
    spent: Duration,
    /// How the frames so far fitted the screen's refreshes.
    fit: Fit,
    /// Wall-clock time of the last frame that ran the simulation.
    last_frame: Option<Instant>,
    /// Start of the current speed measurement: wall clock and sim time.
    rate_mark: Option<(Instant, Time)>,
    /// Measured speed, in simulated seconds per real second.
    pub rate: Option<f64>,
    /// Why the circuit cannot be simulated, if it cannot.
    pub build_error: Option<String>,
    pub tool: Tool,
    /// A button held down with the mouse.
    held: Option<String>,
    pub breakpoints: Vec<Breakpoint>,
    /// What Step clock does.
    pub step_clock: StepClock,
    /// While running: the cycles to stop after.
    cycles: Option<CycleRun>,
    pub waves: Waves,
    /// Play the circuit's speakers.
    pub sound: bool,
    /// Snapshots to go back to.
    pub history: super::rewind::History,
    /// The memories kept from one run to the next.
    pub saves: Saves,
    /// The last of its errors that was shown.
    save_error: Option<String>,
    /// Images memories start with in place of the circuit's own, each with
    /// the part as it was then: once that is edited, its own counts.
    images: BTreeMap<String, (ImageFile, PartKind)>,
}

/// Closing a circuit is turning it off: what its memories hold is kept.
impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.take_back();
        self.keep();
    }
}

impl Default for Session {
    fn default() -> Session {
        Session {
            sim: None,
            worker: None,
            built: None,
            starts: 0,
            inputs: BTreeMap::new(),
            running: false,
            speed: 10 * dls_core::US,
            lagging: false,
            behind: 0,
            budget: FRAME_BUDGET,
            spent: Duration::ZERO,
            fit: Fit::default(),
            last_frame: None,
            rate_mark: None,
            rate: None,
            build_error: None,
            tool: Tool::Edit,
            held: None,
            breakpoints: Vec::new(),
            step_clock: StepClock::default(),
            cycles: None,
            waves: Waves::default(),
            sound: true,
            history: Default::default(),
            saves: Saves::default(),
            save_error: None,
            images: BTreeMap::new(),
        }
    }
}

impl Session {
    /// Rebuilds the simulator if the document changed since it was built.
    /// Edits restart the simulation at time 0, keeping switch settings;
    /// push buttons start at rest.
    pub fn sync(&mut self, file: &CircuitFile, revision: u64) {
        if self.built == Some(revision) {
            return;
        }
        self.keep();
        self.built = Some(revision);
        if self.is_cycling() {
            self.running = false;
        }
        self.cycles = None;
        self.starts += 1;
        self.inputs.retain(|name, v| {
            file.parts
                .get(name)
                .is_some_and(|e| input_width(&e.kind) == Some(v.width()) && !crate::panel::momentary(&e.kind))
        });
        self.images.retain(|name, (_, kind)| file.parts.get(name).is_some_and(|e| e.kind == *kind));
        let with_images;
        let file = if self.images.is_empty() {
            file
        } else {
            with_images = self.with_images(file);
            &with_images
        };
        let circuit = file.netlist().and_then(|mut netlist| {
            self.saves = self.saves.reopen(&mut netlist);
            netlist.build()
        });
        match circuit {
            Ok(circuit) => {
                let mut sim = Box::new(Simulator::new(circuit));
                for (name, value) in &self.inputs {
                    if let Some(id) = sim.part(name) {
                        let _ = sim.set_input(id, value.clone());
                    }
                }
                self.waves.rebind(&mut sim);
                // Show settled values, not the X every output starts with.
                let settled =
                    sim.settle(SETTLE_LIMIT, &mut Recorder { waves: &mut self.waves, breaks: None });
                self.build_error = settled.err().map(|e| e.to_string());
                self.history.clear();
                self.history.record(&sim, &self.inputs);
                self.sim = Some(sim);
            }
            Err(e) => {
                self.build_error = Some(e.to_string());
                self.sim = None;
                self.running = false;
            }
        }
    }

    /// Keeps what the saved memories hold now. After going back that is
    /// not the latest they held, which was kept before.
    pub fn keep(&mut self) {
        let Some(sim) = &self.sim else { return };
        if self.saves.is_empty() || self.history.is_back() {
            return;
        }
        let held = self.saves.contents(|name| dls_format::storage::held(sim.component(sim.part(name)?)?));
        self.saves.keep(&held);
    }

    /// Starts again with saved memory `name` as the circuit's file has it.
    pub fn forget(&mut self, name: &str) -> Result<(), String> {
        self.keep();
        self.saves.forget(name)?;
        self.sim = None; // So that it is not kept again.
        self.built = None;
        self.running = false;
        Ok(())
    }

    /// `file` with the images put in its memories.
    fn with_images(&self, file: &CircuitFile) -> CircuitFile {
        let mut file = file.clone();
        file.images.extend(self.images.iter().map(|(name, (image, _))| (name.clone(), image.clone())));
        file
    }

    /// The image memory `name` starts with in place of the circuit's own.
    pub fn image(&self, name: &str) -> Option<&ImageFile> {
        self.images.get(name).map(|(image, _)| image)
    }

    /// Starts memory `name` of the circuit in `file` with `image`, or its
    /// own, and the circuit again with it.
    pub fn set_image(
        &mut self,
        file: &CircuitFile,
        name: &str,
        image: Option<ImageFile>,
    ) -> Result<(), String> {
        let kind = file.parts.get(name).ok_or("there is no such memory")?.kind.clone();
        self.with_images(file).set_image(name, image.clone())?;
        self.keep();
        match image {
            Some(image) => self.images.insert(name.to_string(), (image, kind)),
            None => self.images.remove(name),
        };
        self.built = None;
        Ok(())
    }

    /// Whether memory `name` is write-protected; `None` if it cannot be.
    pub fn write_protected(&self, name: &str) -> Option<bool> {
        let sim = self.sim.as_ref()?;
        dls_format::storage::write_protected(sim.component(sim.part(name)?)?)
    }

    /// Write-protects memory `name`, or lets it be written.
    pub fn protect(&mut self, name: &str, on: bool) {
        let Some(part) = self.sim.as_ref().and_then(|sim| sim.part(name)) else { return };
        self.saves.set_protected(name, on);
        self.operate_any(part, move |memory| {
            dls_format::storage::set_write_protected(memory, on);
        });
    }

    /// Does `action` to the slot `name`.
    pub fn change_slot(&mut self, name: &str, action: SlotAction) -> Result<(), String> {
        self.keep();
        let part = self.sim.as_ref().and_then(|sim| sim.part(name)).ok_or("there is no such slot")?;
        let change = self.saves.change(name, action)?;
        self.operate_any(part, move |slot| change.apply(slot));
        Ok(())
    }

    /// If why a memory could not be kept or read back changed: what was
    /// wrong before, and what is now.
    fn save_error_change(&mut self) -> Option<(Option<String>, Option<String>)> {
        if self.save_error == self.saves.error {
            return None;
        }
        let before = std::mem::replace(&mut self.save_error, self.saves.error.clone());
        Some((before, self.save_error.clone()))
    }

    /// Back to time 0 with switches at their initial values.
    pub fn reset(&mut self) {
        self.inputs.clear();
        self.built = None;
        self.running = false;
    }

    /// The running simulator, if the circuit builds.
    pub fn sim(&self) -> Option<&Simulator> {
        self.sim.as_deref()
    }

    pub fn sim_mut(&mut self) -> Option<&mut Simulator> {
        self.sim.as_deref_mut()
    }

    pub fn now(&self) -> Option<Time> {
        self.sim().map(Simulator::now)
    }

    /// Why a breakpoint cannot be used, if it cannot: an unknown net or a
    /// bad value.
    pub fn breakpoint_problem(&self, bp: &Breakpoint) -> Option<String> {
        let sim = self.sim.as_ref()?;
        let Some(net) = sim.net(bp.net.trim()) else {
            return Some(format!("no net named {:?}", bp.net.trim()));
        };
        if bp.value.trim().is_empty() {
            return None;
        }
        Value::parse(&bp.value, sim.net_width(net)).err().map(|e| e.to_string())
    }

    /// Watches the enabled, usable breakpoints' nets.
    fn break_watch(&mut self) -> BreakWatch {
        let mut targets = Vec::new();
        if let Some(sim) = &mut self.sim {
            for (i, bp) in self.breakpoints.iter().enumerate().filter(|(_, bp)| bp.enabled) {
                let Some(net) = sim.net(bp.net.trim()) else { continue };
                let value = match bp.value.trim() {
                    "" => None,
                    text => match Value::parse(text, sim.net_width(net)) {
                        Ok(v) => Some(v),
                        Err(_) => continue,
                    },
                };
                sim.watch(net);
                targets.push((net, value, i));
            }
        }
        BreakWatch { targets, hit: None }
    }

    /// Fits the time the simulation may use to the screen, which refreshes
    /// every `refresh`: a frame should be ready just before a refresh, not
    /// long before it, which wastes time, and not just after it, when it
    /// would wait for the next. `work` is what the last frame took without
    /// waiting, the simulation included, and `took` the time from its start
    /// to that of this one.
    // A browser does not say how often the screen refreshes.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub fn fit_frame(&mut self, work: Duration, took: Duration, refresh: Duration) {
        let fit = &mut self.fit;
        let ran = !self.spent.is_zero();
        if ran && work < fit.planned && took > fit.planned + refresh / 2 {
            // Ready in time, and still shown late. (While paused, frames
            // are only drawn when there is something new.)
            fit.spare = (fit.spare + MORE_SPARE).min(MOST_SPARE);
        } else {
            fit.spare = fit.spare.saturating_sub(MORE_SPARE / 100).max(LEAST_SPARE);
        }
        let rest = work.saturating_sub(self.spent);
        if fit.planned.is_zero() {
            fit.rests.fill(rest);
        }
        fit.rests.rotate_right(1);
        fit.rests[0] = rest;
        // The middle one: a slow frame now and then is late anyway.
        let mut rests = fit.rests;
        rests.sort_unstable();
        let rest = rests[rests.len() / 2];
        let refreshes = (FRAME_BUDGET + rest).as_secs_f64() / refresh.as_secs_f64().max(1e-3);
        fit.planned = refresh.mul_f64(refreshes.ceil());
        self.budget = fit.planned.saturating_sub(rest + fit.spare).max(LEAST_BUDGET);
    }

    /// Advances by `dt` seconds of real time at the current speed, within
    /// the frame budget. Returns a message if a breakpoint stopped the run.
    pub fn advance(&mut self, dt: f32) -> Result<Option<String>, String> {
        let start = Instant::now();
        let owed = self.behind > 0;
        let goal = match self.cycles.take().filter(|_| self.running) {
            Some(run) => Goal::Cycles(run),
            None => Goal::Time(self.due(dt)),
        };
        let Some(mut run) = self.start(goal) else { return Ok(None) };
        self.history.branch(run.sim.now());
        let budget = self.budget;
        let ended = run.go_on(&|| start.elapsed() > budget);
        let said = self.ran(run, ended);
        self.spent = start.elapsed();
        // Once is nothing: the rest may be done before the next frame.
        self.lagging = owed && self.behind > 0;
        said
    }

    /// Lends the simulator to another thread, which runs it on until
    /// [`Session::take_back`], if there is more to do than there was time
    /// for. To be called when a frame is laid out.
    pub fn lend(&mut self) {
        if !self.running || (self.behind == 0 && self.cycles.is_none()) {
            return;
        }
        if self.worker.is_none() {
            // Without a thread it waits for the next frame.
            let Ok(worker) = Worker::new() else { return };
            self.worker = Some(worker);
        }
        let goal = match self.cycles.take() {
            Some(run) => Goal::Cycles(run),
            None => Goal::Time(self.now().unwrap_or(0).saturating_add(self.behind)),
        };
        let run = self.start(goal);
        if let (Some(worker), Some(run)) = (&mut self.worker, run) {
            worker.start(run);
        }
    }

    /// Has the simulator back if it is lent, which is to come before
    /// anything else. Returns what to say, as [`Session::advance`] does.
    pub fn take_back(&mut self) -> Result<Option<String>, String> {
        match self.worker.as_mut().and_then(Worker::take_back) {
            Some((run, ended)) => self.ran(run, ended),
            None => Ok(None),
        }
    }

    /// When to get to, `dt` more seconds of real time having passed.
    fn due(&self, dt: f32) -> Time {
        let span = (self.speed as f64 * (dt as f64).clamp(0.0, MAX_BEHIND)).round() as Time;
        // Catch up on time owed by slow frames, but never by more than
        // MAX_BEHIND seconds' worth: past that, the run falls behind the
        // wall clock instead of trying to catch up forever.
        let cap = (self.speed as f64 * MAX_BEHIND).round() as Time;
        let due = span.saturating_add(self.behind).min(cap.max(1));
        self.now().unwrap_or(0).saturating_add(due.max(1))
    }

    /// Takes the simulator out for a run to `goal`, if there is one.
    fn start(&mut self, goal: Goal) -> Option<Run> {
        let watch = self.break_watch();
        let sim = self.sim.take()?;
        Some(Run { sim, waves: std::mem::take(&mut self.waves), watch, goal })
    }

    /// Puts the simulator back after a run, and sees how that `ended`.
    /// Returns what to say.
    fn ran(&mut self, run: Run, ended: Result<Slice, String>) -> Result<Option<String>, String> {
        let Run { sim, waves, watch, goal } = run;
        let now = sim.now();
        (self.sim, self.waves, self.behind) = (Some(sim), waves, 0);
        let going = ended == Ok(Slice::Going);
        match goal {
            Goal::Time(goal) if going && watch.hit.is_none() => self.behind = goal - now,
            Goal::Time(_) => {}
            Goal::Cycles(run) if going => self.cycles = Some(run),
            Goal::Cycles(_) => {
                self.running = false;
                self.remember();
            }
        }
        let said = match ended? {
            Slice::Going => None,
            Slice::Done(said) => said,
        };
        let Some((i, time, value)) = watch.hit else { return Ok(said) };
        self.running = false;
        let net = self.breakpoints[i].net.trim();
        Ok(Some(format!("Stopped at {}: {net} changed to {value}", dls_core::format_time(time))))
    }

    /// Readies a run of the cycles that Step clock is set to.
    pub fn start_cycles(&mut self) -> Result<(), String> {
        self.running = false;
        let Some(sim) = &mut self.sim else { return Ok(()) };
        self.cycles = Some(CycleRun::new(sim, &self.step_clock)?);
        self.running = true;
        Ok(())
    }

    /// True while it runs until some cycles are done.
    pub fn is_cycling(&self) -> bool {
        self.running && self.cycles.is_some()
    }

    /// Updates [`Session::rate`] about twice a second while running.
    fn measure_rate(&mut self, now: Instant) {
        let Some(sim_now) = self.now() else { return };
        match self.rate_mark {
            Some((wall, sim_then)) if now.duration_since(wall) >= RATE_WINDOW => {
                let secs = now.duration_since(wall).as_secs_f64();
                self.rate = Some(sim_now.saturating_sub(sim_then) as f64 / dls_core::SEC as f64 / secs);
                self.rate_mark = Some((now, sim_now));
            }
            Some(_) => {}
            None => self.rate_mark = Some((now, sim_now)),
        }
    }

    /// Takes a snapshot to go back to, after a step or a switch flip.
    fn remember(&mut self) {
        if let Some(sim) = &self.sim {
            self.history.record(sim, &self.inputs);
        }
    }

    /// While running: takes a snapshot if it is time for one.
    fn remember_due(&mut self, wall: Instant) {
        if let Some(sim) = &self.sim {
            self.history.record_due(sim, &self.inputs, wall);
        }
    }

    /// Goes back (or forward) to `time`, paused. Returns the time reached:
    /// no later than the latest reached before going back.
    pub fn go_to(&mut self, time: Time) -> Result<Time, String> {
        self.keep();
        let Some(sim) = self.sim.as_mut() else { return Ok(0) };
        self.held = None;
        self.running = false;
        if let Some(restored) = self.history.start(sim, time, &mut self.inputs) {
            self.waves.rewind(restored);
        }
        let mut rec = Recorder { waves: &mut self.waves, breaks: None };
        self.history.replay(sim, time, &mut self.inputs, &mut rec).map_err(|e| e.to_string())?;
        Ok(sim.now())
    }

    /// Types `codes` on a part that takes keys, then wakes it; kept to do
    /// again when going back.
    pub fn type_keys(&mut self, part: PartId, codes: Vec<u8>) {
        let Some(sim) = &mut self.sim else { return };
        let action = super::rewind::Action::Keys { part, codes };
        // Done here exactly as it will be when replayed.
        let _ = action.apply(sim, &mut dls_core::NullObserver);
        self.history.push(sim.now(), action);
    }

    /// Changes a device part (the mouse, a serial port) as the user did,
    /// then wakes it; kept to do again when going back.
    pub fn operate<T: 'static>(&mut self, part: PartId, change: impl Fn(&mut T) + 'static) {
        self.operate_any(part, move |c| {
            if let Some(c) = c.downcast_mut::<T>() {
                change(c);
            }
        });
    }

    /// [`Session::operate`] for a part of any type.
    fn operate_any(&mut self, part: PartId, change: impl Fn(&mut dyn std::any::Any) + 'static) {
        let Some(sim) = &mut self.sim else { return };
        let action = super::rewind::Action::Device { part, change: Box::new(change) };
        // Done here exactly as it will be when replayed.
        let _ = action.apply(sim, &mut dls_core::NullObserver);
        self.history.push(sim.now(), action);
    }

    /// Runs for `time` of simulated time, however long that takes.
    pub fn run_for(&mut self, time: Time) -> Result<(), String> {
        let Some(sim) = &mut self.sim else { return Ok(()) };
        sim.run_for(time, &mut Recorder { waves: &mut self.waves, breaks: None }).map_err(|e| e.to_string())
    }

    /// Processes the next pending time step.
    pub fn step(&mut self) -> Result<(), String> {
        let Some(sim) = &mut self.sim else { return Ok(()) };
        sim.step(&mut Recorder { waves: &mut self.waves, breaks: None }).map_err(|e| e.to_string())?;
        self.remember();
        Ok(())
    }

    /// Sets a switch or button and settles the circuit.
    pub fn set_input(&mut self, name: &str, value: Value) -> Result<(), String> {
        self.inputs.insert(name.to_string(), value.clone());
        let Some(sim) = &mut self.sim else { return Ok(()) };
        let Some(part) = sim.part(name) else { return Ok(()) };
        // While running, the next frame carries the change through.
        let settled = !self.running;
        let action = super::rewind::Action::Input { part, name: name.to_string(), value, settled };
        let time = sim.now();
        let mut rec = Recorder { waves: &mut self.waves, breaks: None };
        action.apply(sim, &mut rec).map_err(|e| e.to_string())?;
        self.history.push(time, action);
        if settled {
            self.remember();
        }
        Ok(())
    }

    /// Starts showing a net in the waveform panel.
    pub fn add_wave(&mut self, name: &str) {
        self.waves.add(name, self.sim.as_deref_mut());
    }

    /// The width of a named net, if the circuit has one.
    pub fn net_width(&self, net: &str) -> Option<u32> {
        let sim = self.sim.as_ref()?;
        Some(sim.net_width(sim.net(net)?))
    }

    /// The value of a named net.
    pub fn net_value(&self, net: &str) -> Option<&Value> {
        let sim = self.sim.as_ref()?;
        Some(sim.value(sim.net(net)?))
    }

    /// The value shown on a part: a switch's setting, an LED's or probe's
    /// input.
    pub fn part_value(&self, file: &CircuitFile, name: &str) -> Option<Value> {
        self.sim.as_ref()?;
        let entry = file.parts.get(name)?;
        match &entry.kind {
            PartKind::Input { .. }
            | PartKind::Port { dir: PortDir::In, .. }
            | PartKind::Button { .. }
            | PartKind::Throw { .. } => {
                Some(self.inputs.get(name).cloned().unwrap_or_else(|| initial_input(&entry.kind)))
            }
            PartKind::Led | PartKind::Probe { .. } | PartKind::Port { dir: PortDir::Out, .. } => {
                self.net_value(entry.pins.get("in")?).cloned()
            }
            _ => None,
        }
    }

    /// The same for a part inside a subcircuit: `file` is its circuit, and
    /// `prefix` what the names in it start with (`cpu/alu/`).
    pub fn inner_value(&self, file: &CircuitFile, prefix: &str, name: &str) -> Option<Value> {
        self.sim.as_ref()?;
        let entry = file.parts.get(name)?;
        let net = |pin: &str| self.net_value(&format!("{prefix}{}", entry.pins.get(pin)?)).cloned();
        match &entry.kind {
            // What comes in from outside, and switches nobody can flip.
            PartKind::Port { dir: PortDir::In, .. } => net("out"),
            PartKind::Input { .. } | PartKind::Button { .. } | PartKind::Throw { .. } => {
                net("out").or_else(|| Some(initial_input(&entry.kind)))
            }
            PartKind::Led | PartKind::Probe { .. } | PartKind::Port { dir: PortDir::Out, .. } => net("in"),
            _ => None,
        }
    }

    /// What a display part shows now. One inside a subcircuit has its
    /// `name` in `file`, its circuit, after the `prefix` of the names there.
    pub fn part_face(&self, file: &CircuitFile, prefix: &str, name: &str) -> Option<crate::canvas::Face> {
        let kind = &file.parts.get(name)?.kind;
        let name = &format!("{prefix}{name}");
        if crate::sockets::Socket::of(kind).is_some() {
            let images = self.images.iter().map(|(n, (image, _))| (n.clone(), image.clone())).collect();
            return Some(crate::canvas::Face::Socket {
                holds: crate::sockets::holds(kind, name, &self.saves, &images),
            });
        }
        let sim = self.sim.as_ref()?;
        let part = sim.component(sim.part(name)?)?;
        // The eye blends about 1/25 s of light: that much simulated time
        // at the running speed, up to the real-time persistence.
        let window = if self.running { (self.speed / 25).min(dls_parts::io::lamps::PERSISTENCE) } else { 0 };
        Some(crate::devices::face(part, sim.now(), window)?.with_tape(name, &self.saves))
    }

    pub fn look(&self, net: &str) -> WireLook {
        self.net_value(net).map_or(WireLook::Plain, WireLook::of)
    }
}

/// The width of the value a switch or button takes.
/// The measured speed, as simulated time per second, and as a multiple
/// of real time when near or above it.
fn rate_text(rate: f64) -> String {
    // Three significant digits: the measurement is not more exact.
    let ps = rate * dls_core::SEC as f64;
    let step = if ps >= 100.0 { 10f64.powi(ps.log10().floor() as i32 - 2) } else { 1.0 };
    let per_sec = dls_core::format_time(((ps / step).round() * step) as Time);
    if rate >= 0.01 { format!("{per_sec}/s ({rate:.2}x real time)") } else { format!("{per_sec}/s") }
}

/// Begins a new row of a wrapped layout if less than `width` is left in this
/// one. A single widget does so itself, but not what is in an `Ui` of its
/// own.
pub(super) fn keep_together(ui: &mut egui::Ui, width: f32) {
    if ui.available_size_before_wrap().x < width {
        ui.end_row();
    }
}

impl EditorApp {
    /// Brings the simulation up to date and runs it for this frame.
    pub(super) fn simulate(&mut self, ctx: &egui::Context) {
        self.session.saves.set_place(self.save_place());
        self.session.sync(self.doc.file(), self.doc.revision());
        self.take_images();
        if self.session.saves.is_due() {
            self.session.keep();
        }
        match self.session.save_error_change() {
            Some((_, Some(e))) => self.set_error(e),
            // It works again, so do not go on saying that it does not.
            Some((Some(before), None)) if self.status.as_ref().is_some_and(|(s, _)| *s == before) => {
                self.status = None;
            }
            _ => {}
        }
        if self.session.running {
            let now = Instant::now();
            let dt = match self.session.last_frame {
                Some(last) => now.duration_since(last).as_secs_f32(),
                None => ctx.input(|i| i.stable_dt),
            };
            self.session.last_frame = Some(now);
            let result = self.session.advance(dt);
            self.advanced(result);
            self.session.measure_rate(now);
            if self.session.running {
                self.session.remember_due(now);
            }
            self.play_sound();
            ctx.request_repaint();
        } else {
            self.session.spent = Duration::ZERO;
            self.session.last_frame = None;
            self.session.rate_mark = None;
            self.session.rate = None;
            self.session.behind = 0;
        }
    }

    /// Says what came of [`Session::advance`].
    pub(super) fn advanced(&mut self, result: Result<Option<String>, String>) {
        match result {
            Ok(None) => {}
            Ok(Some(msg)) => self.set_status(msg),
            Err(e) => {
                self.session.running = false;
                self.set_error(e);
            }
        }
    }

    /// Queues the sound the circuit's speakers made since the last frame.
    fn play_sound(&mut self) {
        let has_speakers = self.session.sim().is_some_and(|s| {
            !s.parts_of_type("speaker").is_empty() || !s.parts_of_type("midi_out").is_empty()
        });
        if !self.session.sound || !has_speakers {
            return;
        }
        if self.audio.is_none() && !self.audio_failed {
            match crate::audio::AudioOut::open() {
                Ok(audio) => self.audio = Some(audio),
                Err(e) => {
                    self.audio_failed = true;
                    self.set_error(format!("No sound: {e}"));
                }
            }
        }
        let (Some(audio), Some(sim)) = (&self.audio, self.session.sim_mut()) else { return };
        let now = sim.now();
        let mut mixed = Vec::new();
        let mut samples = Vec::new();
        for id in sim.parts_of_type("speaker") {
            if let Some(speaker) =
                sim.component_mut(id).and_then(|c| c.downcast_mut::<dls_parts::io::Speaker>())
            {
                samples.clear();
                speaker.render(now, audio.rate(), &mut samples);
                crate::audio::mix(&mut mixed, &samples);
            }
        }
        for id in sim.parts_of_type("midi_out") {
            if let Some(synth) =
                sim.component_mut(id).and_then(|c| c.downcast_mut::<dls_parts::io::MidiOut>())
            {
                samples.clear();
                synth.render(now, audio.rate(), &mut samples);
                crate::audio::mix(&mut mixed, &samples);
            }
        }
        audio.push(&mixed);
    }

    pub(super) fn toggle_running(&mut self) {
        if let Some(e) = &self.session.build_error {
            self.set_error(format!("Cannot run: {e}"));
            return;
        }
        self.session.running = !self.session.running;
        self.session.cycles = None;
        if self.session.running {
            // A running circuit cannot be edited.
            self.edit.placing = None;
            self.edit.drag = Default::default();
            // The circuit's devices are used while it runs: bring back
            // the windows of any the user closed.
            self.show_device_windows();
        }
    }

    /// Opens the closed windows of the circuit's devices: monitors,
    /// terminals, MIDI windows, mice and joysticks.
    pub(super) fn show_device_windows(&mut self) {
        self.show_screens();
        self.show_terminals();
        self.show_midi();
        self.show_controls();
    }

    /// The tool the canvas uses: the Interact tool while the simulation
    /// runs, as a running circuit cannot be edited.
    pub(super) fn tool(&self) -> Tool {
        if self.session.running { Tool::Interact } else { self.session.tool }
    }

    /// True if the circuit may be edited; false, saying why, while the
    /// simulation runs.
    pub(super) fn can_edit(&mut self) -> bool {
        if !self.is_editable() {
            self.set_status(self.why_not_editable());
        }
        self.is_editable()
    }

    /// True if the circuit may be edited.
    pub(super) fn is_editable(&self) -> bool {
        !self.session.running && self.inside.is_empty()
    }

    /// Why it may not be.
    pub(super) fn why_not_editable(&self) -> &'static str {
        match self.inside.is_empty() {
            true => "Pause the simulation (Space) to edit the circuit",
            false => "The inside of a subcircuit is only to look at: open it to edit it",
        }
    }

    pub(super) fn step_simulation(&mut self) {
        self.session.running = false;
        if let Err(e) = self.session.step() {
            self.set_error(format!("Simulation stopped: {e}"));
        }
    }

    /// Goes back to the newest snapshot before now.
    pub(super) fn back_simulation(&mut self) {
        if let Some(part) = self.session.history.unavailable {
            self.set_error(format!("Cannot go back: a {part} part cannot be copied"));
            return;
        }
        let Some(i) = self.session.now().and_then(|now| self.session.history.before(now)) else {
            self.set_status("Nothing earlier to go back to");
            return;
        };
        let time = self.session.history.points()[i].time();
        self.go_to(time, "Back at");
    }

    /// Goes back or forward to `time`, saying where it got to after
    /// `label`.
    fn go_to(&mut self, time: Time, label: &str) {
        match self.session.go_to(time) {
            Ok(t) => self.set_status(format!("{label} {}", dls_core::format_time(t))),
            Err(e) => self.set_error(format!("Simulation stopped: {e}")),
        }
    }

    /// Where the memories that are kept go: beside the circuit's file, or
    /// nowhere until it has one. Those of an example go to the user's data
    /// folder.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn save_place(&self) -> Option<Place> {
        self.examples.place().cloned()
    }

    /// Where the memories that are kept go: a browser has no files.
    #[cfg(target_arch = "wasm32")]
    pub(super) fn save_place(&self) -> Option<Place> {
        Some(Place::in_browser(&self.doc.file().name))
    }

    /// Does `action` to the slot `name`, or says why it cannot be done.
    pub(super) fn change_slot(&mut self, name: &str, action: Result<SlotAction, String>) {
        let noun = self.session.saves.slots().find(|s| s.name == name).map_or("card", |s| s.noun);
        let done = match action {
            Ok(SlotAction::Insert(_) | SlotAction::InsertOwn) => format!("a {noun} was put in"),
            Ok(SlotAction::InsertBlank) => format!("a blank {noun} was put in"),
            Ok(SlotAction::Eject) => format!("the {noun} was taken out"),
            Ok(SlotAction::Protect(true)) => format!("the {noun} is write-protected"),
            Ok(SlotAction::Protect(false)) => format!("the {noun} can be written"),
            Ok(SlotAction::Forget) => format!("the {noun} is as it was at first"),
            Err(_) => String::new(),
        };
        match action.and_then(|action| self.session.change_slot(name, action)) {
            Ok(()) => self.set_status(format!("{name}: {done}")),
            Err(e) => self.set_error(e),
        }
    }

    /// The slots, and the memories that are kept, to go back to
    /// what the circuit's file starts them with. Nothing if there are none.
    fn kept_menu(&mut self, ui: &mut egui::Ui) {
        if let Some((slot, action)) = self.slot_menus.show(ui, &self.session.saves) {
            self.change_slot(&slot, Ok(action));
        }
        if self.session.saves.memories().next().is_none() {
            return;
        }
        let mut forget = None;
        ui.menu_button("Forget kept memory", |ui| {
            for (name, saved) in self.session.saves.memories() {
                let button = ui.add_enabled(saved, egui::Button::new(name));
                let button = button
                    .on_hover_text("Starts it with its own contents again, and sets its save file aside")
                    .on_disabled_hover_text("Nothing was written to it, or not for long enough to be kept");
                if button.clicked() {
                    forget = Some(name.to_string());
                }
            }
        });
        if let Some(name) = forget {
            self.forget_memory(&name);
        }
    }

    /// Starts again with kept memory `name` as the circuit's file has it.
    pub(super) fn forget_memory(&mut self, name: &str) {
        match self.session.forget(name) {
            Ok(()) => self.set_status(format!("{name} is back to its own contents")),
            Err(e) => self.set_error(e),
        }
    }

    pub(super) fn reset_simulation(&mut self) {
        self.session.reset();
        self.set_status("Simulation reset");
    }

    /// Flips a switch (a multi-bit switch counts up) or reports why not.
    pub(super) fn poke(&mut self, name: &str) {
        let Some(entry) = self.doc.part(name) else { return };
        let current =
            self.session.part_value(self.doc.file(), name).unwrap_or_else(|| initial_input(&entry.kind));
        let Some(next) = crate::panel::poked(&entry.kind, &current) else { return };
        if let Err(e) = self.session.set_input(name, next) {
            self.set_error(format!("Simulation stopped: {e}"));
        }
    }

    /// The bit of a styled row of switches under the pointer at `at`, if
    /// the part is one.
    fn switch_clicked(&self, canvas: egui::Rect, at: egui::Pos2, name: &str) -> Option<u32> {
        crate::panel::switch_bit_at(&self.doc, &self.view, canvas, at, name, self.panel)
    }

    /// Flips one bit of a multi-bit switch.
    pub(super) fn flip_bit(&mut self, name: &str, bit: u32) {
        let Some(entry) = self.doc.part(name) else { return };
        let current =
            self.session.part_value(self.doc.file(), name).unwrap_or_else(|| initial_input(&entry.kind));
        if let Err(e) = self.session.set_input(name, crate::panel::flipped(&current, bit)) {
            self.set_error(format!("Simulation stopped: {e}"));
        }
    }

    /// Holds a push button down, or lets it go.
    pub(super) fn press_button(&mut self, name: &str, down: bool) {
        let Some(kind) = self.doc.part(name).map(|e| e.kind.clone()) else { return };
        if !crate::panel::momentary(&kind) {
            return;
        }
        self.session.held = down.then(|| name.to_string());
        let value = if down { crate::panel::held_input(&kind) } else { initial_input(&kind) };
        if let Err(e) = self.session.set_input(name, value) {
            self.set_error(format!("Simulation stopped: {e}"));
        }
    }

    /// Holds key `key` of keypad `name` down, or lets go with `None`.
    pub(super) fn hold_key(&mut self, name: &str, key: Option<usize>) {
        self.session.held = key.map(|_| name.to_string());
        self.press_key(name, key);
    }

    /// [`EditorApp::hold_key`], but not until the pointer lets go.
    pub(super) fn press_key(&mut self, name: &str, key: Option<usize>) {
        let Some(id) = self.session.sim().and_then(|sim| sim.part(name)) else { return };
        self.session.operate(id, move |pad: &mut dls_parts::io::Keypad| pad.hold(key));
    }

    /// Canvas pointer handling for the Interact tool.
    pub(super) fn interact_input(&mut self, ui: &egui::Ui, response: &egui::Response, canvas: egui::Rect) {
        if self.inside_double_click(response, canvas, true) {
            return;
        }
        let pressed = ui.input(|i| i.pointer.primary_pressed());
        let released = ui.input(|i| i.pointer.primary_released());
        if pressed
            && response.hovered()
            && let Some(p) = response.hover_pos()
            && let super::edit::Hit::Part(name) = self.hit_test(canvas, p)
        {
            match self.doc.part(&name).map(|e| &e.kind) {
                Some(kind) if crate::panel::momentary(kind) => self.press_button(&name, true),
                Some(kind) if crate::panel::is_keypad(kind) => {
                    let key =
                        crate::panel::keypad_key_at(&self.doc, &self.view, canvas, p, &name, self.panel);
                    if key.is_some() {
                        self.hold_key(&name, key);
                    }
                }
                Some(kind) if crate::panel::is_deck(kind) => self.deck_clicked(ui.ctx(), canvas, p, &name),
                Some(kind) if crate::sockets::Socket::of(kind).is_some() => self.show_socket(&name),
                Some(
                    PartKind::Input { .. } | PartKind::Port { dir: PortDir::In, .. } | PartKind::Throw { .. },
                ) => match self.switch_clicked(canvas, p, &name) {
                    Some(bit) => self.flip_bit(&name, bit),
                    None => self.poke(&name),
                },
                _ => {}
            }
        }
        // A wire or a pin does nothing here but show its net.
        if response.clicked()
            && let Some(p) = response.interact_pointer_pos()
        {
            use super::edit::Hit;
            let net = match self.hit_test(canvas, p) {
                Hit::Wire(pin) | Hit::Corner(pin, _) | Hit::Pin(pin, _) => self.doc.net_of(&pin),
                Hit::Part(name) => match self.doc.part(&name) {
                    Some(e) if matches!(e.kind, PartKind::Tunnel { .. }) => {
                        e.pins.get("p").map(String::as_str)
                    }
                    // A switch on the way leaves the net highlighted.
                    _ => self.edit.net.as_deref(),
                },
                _ => None,
            };
            self.edit.net = net.map(str::to_string);
            self.edit.selected_wire = None;
        }
        if released && let Some(name) = self.session.held.clone() {
            if self.doc.part(&name).is_some_and(|e| crate::panel::is_keypad(&e.kind)) {
                self.hold_key(&name, None);
            } else {
                self.press_button(&name, false);
            }
        }
    }

    /// Simulation keys: Space runs / pauses, period steps, T flips the
    /// selected switches, E / I pick the tool.
    pub(super) fn simulation_keys(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let (run, step, step_clock, toggle, edit, interact, waves, back) = ctx.input(|i| {
            let plain = |k| i.modifiers.is_none() && i.key_pressed(k);
            (
                plain(Key::Space),
                plain(Key::Period),
                plain(Key::Comma),
                plain(Key::T),
                plain(Key::E),
                plain(Key::I),
                plain(Key::W),
                plain(Key::B),
            )
        });
        if back {
            self.back_simulation();
        }
        if waves {
            self.toggle_waves();
        }
        if step_clock {
            self.step_clock_simulation();
        }
        if run {
            self.toggle_running();
        }
        if step {
            self.step_simulation();
        }
        if toggle && self.inside.is_empty() {
            for name in self.edit.selection.clone() {
                self.poke(&name);
            }
        }
        if edit {
            self.session.tool = Tool::Edit;
            self.can_edit();
        }
        if interact {
            self.session.tool = Tool::Interact;
        }
    }

    /// Back, and a slider through the snapshots to go back (or forward)
    /// to. Both are always there, so that nothing beside them moves when a
    /// run begins.
    fn history_controls(&mut self, ui: &mut egui::Ui) {
        let unavailable = self.session.history.unavailable;
        let why_not = match unavailable {
            Some(part) => format!("Cannot go back: a {part} part cannot be copied"),
            None => "Nothing earlier to go back to".to_string(),
        };
        let earlier = self.session.now().and_then(|now| self.session.history.before(now)).is_some();
        let back = ui
            .add_enabled(unavailable.is_none() && earlier, egui::Button::new("Back"))
            .on_hover_text("Go back to an earlier moment (B)")
            .on_disabled_hover_text(&why_not);
        if back.clicked() {
            self.back_simulation();
        }
        let now = self.session.now().unwrap_or(0);
        let start = self.session.history.points().first().map_or(now, |p| p.time());
        let end = self.session.history.end(now);
        // In hundredths of the run, for the arrow keys and the pointer.
        let span = end.saturating_sub(start);
        let at = |step: u32| start + (span as f64 * f64::from(step) / 100.0).round() as Time;
        let mut step = match span {
            0 => 100,
            _ => ((now - start) as f64 / span as f64 * 100.0).round() as u32,
        };
        let shown = step;
        let slider = egui::Slider::new(&mut step, 0..=100)
            .show_value(false)
            .custom_formatter(|v, _| dls_core::format_time(at(v as u32)));
        let width = 90.0;
        keep_together(ui, width);
        let slider = ui
            .add_enabled_ui(span > 0, |ui| {
                ui.spacing_mut().slider_width = width;
                ui.add(slider)
            })
            .inner
            .on_hover_text(format!(
                "Go back or forward through the run, {} to {}",
                dls_core::format_time(start),
                dls_core::format_time(end)
            ))
            .on_disabled_hover_text(&why_not);
        ui.ctx().accesskit_node_builder(slider.id, |node| node.set_label("Moment of the run"));
        if slider.changed() && step != shown {
            self.go_to(at(step), "At");
        }
    }

    /// Run controls under the menu bar.
    pub(super) fn toolbar(&mut self, ui: &mut egui::Ui) {
        // In large print, or in a narrow window, it takes more than a row.
        ui.horizontal_wrapped(|ui| {
            let (tool, running) = (self.tool(), self.session.running);
            if ui
                .add_enabled(!running, egui::Button::selectable(tool == Tool::Edit, "Edit"))
                .on_hover_text("Select, move and wire parts (E)")
                .on_disabled_hover_text("Pause the simulation (Space) to edit the circuit")
                .clicked()
            {
                self.session.tool = Tool::Edit;
            }
            if ui
                .add(egui::Button::selectable(tool == Tool::Interact, "Interact"))
                .on_hover_text("Flip switches and press buttons (I)")
                .clicked()
            {
                self.session.tool = Tool::Interact;
            }
            ui.separator();
            if ui.selectable_label(!self.panel, "Schematic").on_hover_text("Show the circuit (P)").clicked()
                && self.panel
            {
                self.toggle_panel();
            }
            if ui
                .selectable_label(self.panel, "Front panel")
                .on_hover_text("Show only the parts on the front panel (P)")
                .clicked()
                && !self.panel
            {
                self.toggle_panel();
            }
            ui.separator();
            // As wide with either.
            let run =
                egui::Button::new(if running { "Pause" } else { "Run" }).min_size(egui::vec2(52.0, 0.0));
            if ui.add(run).on_hover_text("Run or pause the simulation (Space)").clicked() {
                self.toggle_running();
            }
            if ui.button("Step").on_hover_text("Advance to the next event (.)").clicked() {
                self.step_simulation();
            }
            if ui.button("Step clock").on_hover_text("Run to the next rising clock edge (,)").clicked() {
                self.step_clock_simulation();
            }
            self.cycles_menu(ui);
            self.history_controls(ui);
            if ui.button("Reset").on_hover_text("Restart at time 0 with switches off").clicked() {
                self.reset_simulation();
            }
            ui.separator();
            let current = SPEEDS.iter().find(|s| s.0 == self.session.speed).map_or("custom", |s| s.1);
            let speed = egui::ComboBox::from_id_salt("speed")
                .selected_text(current)
                // Tall enough for every speed, real time (the last) too.
                .height(f32::INFINITY)
                .show_ui(ui, |ui| {
                    for &(speed, label) in SPEEDS {
                        ui.selectable_value(&mut self.session.speed, speed, label);
                    }
                })
                .response
                .on_hover_text("Simulated time per real second");
            // Named for screen readers; the speed it shows says what it is.
            ui.ctx().accesskit_node_builder(speed.id, |node| node.set_label("Speed"));
            ui.separator();
            // How long these are changes all the time in a run. So they are
            // cut off at the end of a row, or the circuit would go up and
            // down with them. There is room for the time at least.
            keep_together(ui, 130.0);
            ui.horizontal(|ui| {
                ui.set_min_height(ui.spacing().interact_size.y);
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                self.progress(ui);
            });
        });
    }

    /// How far the run is and how fast it goes, or what is wrong.
    fn progress(&self, ui: &mut egui::Ui) {
        match (&self.session.build_error, self.session.now()) {
            (Some(e), _) => {
                ui.colored_label(ui.visuals().error_fg_color, format!("Cannot simulate: {e}"));
            }
            (None, Some(t)) => {
                ui.monospace(format!("t = {}", dls_core::format_time(t)));
                // Room for some letters at least.
                let fits = |ui: &egui::Ui| ui.available_width() > 30.0;
                if let Some(rate) = self.session.rate.filter(|_| self.session.running && fits(ui)) {
                    ui.monospace(rate_text(rate)).on_hover_text("Simulated time per real second");
                }
                if self.session.running && self.session.lagging && fits(ui) {
                    ui.weak("(slower than set: circuit too busy)");
                }
            }
            (None, None) => {}
        }
    }

    /// The Simulation menu.
    pub(super) fn simulation_menu(&mut self, ui: &mut egui::Ui) {
        let label = if self.session.running { "Pause" } else { "Run" };
        if ui.add(egui::Button::new(label).shortcut_text("Space")).clicked() {
            self.toggle_running();
        }
        if ui.add(egui::Button::new("Step").shortcut_text(".")).clicked() {
            self.step_simulation();
        }
        if ui.add(egui::Button::new("Step clock").shortcut_text(",")).clicked() {
            self.step_clock_simulation();
        }
        if ui.add(egui::Button::new("Back").shortcut_text("B")).clicked() {
            self.back_simulation();
        }
        if ui.button("Reset").clicked() {
            self.reset_simulation();
        }
        self.kept_menu(ui);
        ui.separator();
        if ui.add(egui::Button::new("Flip selected switches").shortcut_text("T")).clicked() {
            for name in self.edit.selection.clone() {
                self.poke(&name);
            }
        }
        ui.separator();
        if ui.add(egui::Button::new("Tests...").shortcut_text("Ctrl+T")).clicked() {
            self.toggle_tests();
        }
        if ui
            .button("Truth table...")
            .on_hover_text("What the outputs are for every combination of the inputs")
            .clicked()
        {
            self.show_truth_table(false);
        }
        let picked = !self.edit.selection.is_empty();
        if ui
            .add_enabled(picked, egui::Button::new("Truth table of the selection..."))
            .on_hover_text("The same for the selected parts alone")
            .clicked()
        {
            self.show_truth_table(true);
        }
        if ui.add(egui::Button::new("Breakpoints...").shortcut_text("Ctrl+B")).clicked() {
            self.toggle_breakpoints();
        }
        ui.checkbox(&mut self.session.sound, "Sound")
            .on_hover_text("Play the circuit's speakers and MIDI instruments");
        ui.separator();
        let (tool, running) = (self.tool(), self.session.running);
        if ui.add_enabled(!running, egui::RadioButton::new(tool == Tool::Edit, "Edit tool (E)")).clicked() {
            self.session.tool = Tool::Edit;
        }
        if ui.radio(tool == Tool::Interact, "Interact tool (I)").clicked() {
            self.session.tool = Tool::Interact;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counter() -> CircuitFile {
        let text =
            std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/counter.ron"))
                .unwrap();
        CircuitFile::from_ron(&text).unwrap()
    }

    /// Each frame's view of the circuit: the time, the sum of the switch
    /// settings and the last key typed.
    fn look(s: &Session) -> (Time, Option<Value>, Option<Value>) {
        (s.now().unwrap(), s.net_value("acc").cloned(), s.net_value("key").cloned())
    }

    #[test]
    fn going_back_lands_between_snapshots_doing_again_what_was_done() {
        // Adds the switch to `acc` each clock; latches each key typed.
        let file = CircuitFile::from_ron(
            r#"Circuit(format_version: 1, name: "c", nets: { "clk": 1, "acc": 8, "next": 8, "sw": 8,
                "data": 8, "strobe": 1, "key": 8 }, parts: {
                "clock": (kind: Clock(frequency: "1MHz"), pins: { "out": "clk" }),
                "sw": (kind: Input(width: 8), pins: { "out": "sw" }),
                "add": (kind: Adder(width: 8), pins: { "a": "acc", "b": "sw", "sum": "next" }),
                "reg": (kind: Register(width: 8, initial: "0"), pins: { "d": "next", "clk": "clk", "q": "acc" }),
                "keyboard": (kind: Chip(name: "keyboard", params: {}),
                    pins: { "data": "data", "strobe": "strobe", "ack": "clk" }),
                "latch": (kind: Register(width: 8, initial: "0"), pins: { "d": "data", "clk": "strobe", "q": "key" }),
            })"#,
        )
        .unwrap();
        let mut s = Session::default();
        s.sync(&file, 1);
        let kb = s.sim().unwrap().part("keyboard").unwrap();
        s.speed = dls_core::MS;
        s.running = true;
        let mut seen = Vec::new();
        for frame in 0..40u8 {
            if frame % 7 == 3 {
                s.set_input("sw", Value::from_u64(8, frame.into())).unwrap();
            }
            if frame % 5 == 1 {
                s.type_keys(kb, vec![b'a' + frame]);
            }
            // 1.3 us a frame: inputs between clock edges.
            s.advance(0.0013).unwrap();
            seen.push(look(&s));
        }
        assert_eq!(s.history.points().len(), 1, "no snapshot but the start: replay does it all");
        assert_ne!(seen[12].1, seen[30].1);
        assert_ne!(seen[12].2, seen[30].2);
        for i in [20, 5, 33, 0, 39, 12, 13] {
            assert_eq!(s.go_to(seen[i].0), Ok(seen[i].0));
            assert_eq!(look(&s), seen[i], "frame {i}");
        }
        assert_ne!(s.history.end(1), 1, "in the past");
        s.go_to(seen[39].0).unwrap();
        assert_eq!(s.history.end(1), 1, "back at the present");

        // Something new from the past starts a new history.
        s.go_to(seen[10].0).unwrap();
        s.set_input("sw", Value::from_u64(8, 99)).unwrap();
        let now = s.now().unwrap();
        assert_eq!(s.go_to(seen[30].0), Ok(now), "the old future is gone");
        s.go_to(seen[9].0).unwrap();
        assert_eq!(look(&s), seen[9]);
        s.go_to(now).unwrap();
        assert_eq!(s.part_value(&file, "sw"), Some(Value::from_u64(8, 99)));
    }

    #[test]
    fn runs_at_the_set_speed() {
        let file = counter();
        let mut s = Session::default();
        s.sync(&file, 1);
        let start = s.now().unwrap();
        assert!(start < dls_core::US / 2, "settled before the first clock edge");
        assert!(s.net_value("next").is_some_and(|v| v.is_known()), "settled values shown");
        s.speed = dls_core::MS;
        s.advance(0.01).unwrap();
        assert_eq!(s.now(), Some(start + 10 * dls_core::US));
        let q = s.net_value("count").cloned();
        assert!(q.is_some_and(|v| v.is_known()), "counter is counting");
    }

    #[test]
    fn a_frame_simulates_until_just_before_the_screen_refreshes() {
        let ms = |ms: f64| Duration::from_secs_f64(ms / 1e3);
        let near = |a: Duration, b: f64| a.abs_diff(ms(b)) < ms(0.01);
        // The rest of a frame, the time between refreshes, and the budget
        // to expect, in milliseconds.
        for (rest, refresh, budget) in [
            (2.0, 20.0, 17.0),
            // Drawing takes most of a refresh, so a frame takes two.
            (12.0, 20.0, 27.0),
            // A fast screen: three refreshes, as with the least budget.
            (2.0, 6.0, 15.0),
            // No time to spare: less than before, to be ready in time.
            (7.5, 20.0, 11.5),
            (3.5, 13.0, 21.5),
            (3.5, 15.6, 11.1),
        ] {
            let mut s = Session::default();
            s.spent = ms(5.0);
            s.fit_frame(ms(5.0 + rest), ms(refresh), ms(refresh));
            assert!(near(s.budget, budget), "from the start: {:?}", s.budget);
            for i in 0..30 {
                // A slow frame now and then changes nothing.
                let rest = if i % 5 == 0 { 30.0 } else { rest };
                s.spent = ms(5.0);
                s.fit_frame(ms(5.0 + rest), s.fit.planned, ms(refresh));
            }
            assert!(near(s.budget, budget), "{rest} {refresh}: {:?}", s.budget);
            // Frames that are ready but shown late leave more.
            s.fit_frame(ms(rest + 5.0), s.fit.planned + ms(refresh), ms(refresh));
            assert!(near(s.budget, budget - 0.5), "{rest} {refresh}: {:?}", s.budget);
            for _ in 0..200 {
                s.fit_frame(ms(rest + 5.0), s.fit.planned, ms(refresh));
            }
            assert!(near(s.budget, budget), "{rest} {refresh}: {:?}", s.budget);
            // If they always are, there is an end to it.
            for _ in 0..30 {
                s.fit_frame(ms(rest + 5.0), s.fit.planned + ms(refresh), ms(refresh));
            }
            assert!(near(s.budget, (budget - 3.0).max(9.0)), "{rest} {refresh}: {:?}", s.budget);
            for _ in 0..700 {
                s.fit_frame(ms(rest + 5.0), s.fit.planned, ms(refresh));
            }
            // While paused, frames are far apart, which says nothing.
            s.spent = Duration::ZERO;
            for _ in 0..30 {
                s.fit_frame(ms(rest), ms(500.0), ms(refresh));
            }
            assert!(near(s.budget, budget), "{rest} {refresh}: {:?}", s.budget);
        }
    }

    #[test]
    fn measures_the_speed_it_reaches() {
        let mut s = Session::default();
        s.sync(&counter(), 1);
        let t0 = Instant::now();
        s.measure_rate(t0);
        assert_eq!(s.rate, None, "needs a window first");
        s.run_for(250 * dls_core::MS).unwrap();
        s.measure_rate(t0 + Duration::from_millis(500));
        let rate = s.rate.unwrap();
        assert!((rate - 0.5).abs() < 0.01, "{rate}");
        assert_eq!(rate_text(0.5), "500ms/s (0.50x real time)");
        assert_eq!(rate_text(0.000_01), "10us/s");
        assert_eq!(rate_text(0.430_840_735_26), "431ms/s (0.43x real time)");
    }

    #[test]
    fn owed_time_is_caught_up_but_capped() {
        let mut s = Session::default();
        s.sync(&counter(), 1);
        s.speed = dls_core::MS;
        let start = s.now().unwrap();
        s.behind = 20 * dls_core::US;
        s.advance(0.01).unwrap();
        assert_eq!(s.now(), Some(start + 30 * dls_core::US), "10 us for the frame plus 20 owed");
        let mid = s.now().unwrap();
        s.behind = dls_core::SEC;
        s.advance(0.01).unwrap();
        assert_eq!(s.now(), Some(mid + 100 * dls_core::US), "at most 0.1 s of real time");
    }

    /// Runs on in frames with no time for it and, if `lent`, in between,
    /// until there is something to say.
    fn until_it_stops(s: &mut Session, lent: bool) -> Option<String> {
        s.budget = Duration::ZERO;
        let mut was_lent = false;
        for _ in 0..100_000 {
            if let Some(said) = s.advance(0.002).unwrap() {
                return Some(said);
            }
            if lent {
                s.lend();
                was_lent |= s.sim().is_none();
                std::thread::sleep(Duration::from_millis(2));
                if let Some(said) = s.take_back().unwrap() {
                    return Some(said);
                }
                assert!(was_lent && s.sim().is_some());
            }
        }
        None
    }

    #[test]
    fn what_runs_between_frames_comes_to_the_same() {
        let file = CircuitFile::from_ron(
            r#"Circuit(format_version: 1, name: "c", nets: { "clk": 1, "count": 12, "next": 12, "one": 12 }, parts: {
                "clock": (kind: Clock(frequency: "1MHz"), pins: { "out": "clk" }),
                "one": (kind: Constant(width: 12, value: "1"), pins: { "out": "one" }),
                "add": (kind: Adder(width: 12), pins: { "a": "count", "b": "one", "sum": "next" }),
                "reg": (kind: Register(width: 12, initial: "0"),
                    pins: { "d": "next", "clk": "clk", "q": "count" }),
            })"#,
        )
        .unwrap();
        let mut both = [Session::default(), Session::default()];
        let mut stops = |cycles: u64, count: &str| {
            let said = [0, 1].map(|i| {
                let s = &mut both[i];
                s.sync(&file, 1);
                s.add_wave("count");
                s.speed = dls_core::SEC;
                s.breakpoints = vec![Breakpoint { net: "count".into(), value: count.into(), enabled: true }];
                s.running = true;
                if cycles > 0 {
                    s.step_clock.cycles = cycles;
                    s.start_cycles().unwrap();
                }
                until_it_stops(s, i == 1)
            });
            let [a, b] = &both;
            assert!(!a.running && !b.running);
            assert_eq!((&said[0], a.now()), (&said[1], b.now()));
            let (sim, other) = (a.sim().unwrap(), b.sim().unwrap());
            for name in file.nets.keys() {
                let [a, b] = [sim, other].map(|s| s.value(s.net(name).unwrap()));
                assert_eq!(a, b, "{name}");
            }
            assert_eq!(a.waves.tracks()[0].changes, b.waves.tracks()[0].changes);
            said[0].clone().unwrap()
        };
        assert_eq!(stops(0, "3000"), "Stopped at 2.99951ms: count changed to 0xBB8");
        assert_eq!(stops(0, "2999"), "Stopped at 7.09451ms: count changed to 0xBB7");
        assert_eq!(stops(5000, "0"), "Stopped at 8.19151ms: count changed to 0x000");
        assert_eq!(stops(5000, "no number"), "Ran 5000 clock cycles, to 13.19153ms");
        // It goes back as from any run.
        for s in &mut both {
            s.go_to(5 * dls_core::MS).unwrap();
        }
        assert_eq!(both[0].net_value("count"), both[1].net_value("count"));
    }

    #[test]
    fn a_circuit_is_slow_if_it_is_behind_from_frame_to_frame() {
        let mut s = Session::default();
        s.sync(&counter(), 1);
        (s.speed, s.running, s.budget) = (dls_core::SEC, true, Duration::ZERO);
        s.advance(0.001).unwrap();
        assert!(s.behind > 0 && !s.lagging, "once is nothing");
        // Until what is owed is done.
        while s.behind > 0 {
            s.lend();
            std::thread::sleep(Duration::from_millis(1));
            s.take_back().unwrap();
        }
        s.advance(0.001).unwrap();
        assert!(s.behind > 0 && !s.lagging, "it was done in between");
        s.advance(0.001).unwrap();
        assert!(s.behind > 0 && s.lagging);
        s.budget = Duration::from_secs(60);
        s.advance(0.001).unwrap();
        assert!(!s.lagging);
    }

    /// The circuit below the toolbar would jump if what is in it in a run,
    /// or its texts, which change all the while, made it take another row.
    #[test]
    fn the_toolbar_fits_any_window_and_keeps_its_height() {
        use eframe::egui::accesskit::Role;
        use egui_kittest::kittest::Queryable;

        let show = |ui: &mut egui::Ui, (app, size): &mut (EditorApp, egui::Vec2)| {
            app.toolbar(ui);
            *size = ui.min_rect().max.to_vec2();
        };
        let mut app = EditorApp::for_tests();
        app.doc = crate::model::Document::from_file(counter());
        // The longest button.
        app.set_step_clock("", 1_000_000_000);
        let mut h = egui_kittest::Harness::builder().build_ui_state(show, (app, egui::Vec2::ZERO));
        let widths =
            || (240..=1300).step_by(7).flat_map(|w| [(w as f32, SPEEDS[0].0), (w as f32, dls_core::SEC)]);
        // At each width, in each of the states that `set` makes.
        let mut look = |set: &dyn Fn(&mut EditorApp)| {
            set(&mut h.state_mut().0);
            let mut heights = Vec::new();
            for (width, speed) in widths() {
                h.state_mut().0.session.speed = speed;
                h.set_size(egui::vec2(width, 300.0));
                h.run();
                let size = h.state().1;
                assert!(size.x <= width, "{size} at {width}");
                let mut controls: Vec<_> = [Role::Button, Role::Slider, Role::ComboBox]
                    .into_iter()
                    .flat_map(|role| h.query_all_by_role(role).map(|n| n.rect()).collect::<Vec<_>>())
                    .collect();
                assert_eq!(controls.len(), 12, "at {width}");
                while let Some(one) = controls.pop() {
                    assert!(one.left() >= 0.0 && one.right() <= width, "{one:?} at {width}");
                    let over = controls.iter().find(|other| other.shrink(0.5).intersects(one));
                    assert!(over.is_none(), "{one:?} over {over:?} at {width}");
                }
                heights.push((width, size.y));
            }
            heights
        };
        let differ =
            |a: &[(f32, f32)], b: &[(f32, f32)]| a.iter().zip(b).find(|(a, b)| a != b).map(|(a, b)| (*a, *b));
        let at_first = look(&|_| {});
        let (narrowest, widest) = (at_first[0].1, at_first.last().unwrap().1);
        assert!(narrowest > 3.0 * widest, "{narrowest} and {widest}");
        let begun = look(&|app| {
            app.run_for(20 * dls_core::MS).unwrap();
            app.session.running = true;
        });
        assert_eq!(differ(&at_first, &begun), None, "once there is something to go back to");
        let busy = look(&|app| (app.session.rate, app.session.lagging) = (Some(0.123_456), true));
        assert_eq!(differ(&at_first, &busy), None, "with much to say");
        let wrong = look(&|app| app.session.build_error = Some("no such part, ".repeat(20)));
        assert_eq!(differ(&at_first, &wrong), None, "with an error");
    }

    #[test]
    fn rebuild_keeps_switch_settings() {
        let mut file = CircuitFile::new("t");
        file.parts
            .insert("sw".into(), dls_format::PartEntry::new(PartKind::Input { width: 1, initial: None }));
        let mut s = Session::default();
        s.sync(&file, 1);
        s.set_input("sw", Value::from_u64(1, 1)).unwrap();
        s.sync(&file, 2);
        assert_eq!(s.part_value(&file, "sw"), Some(Value::from_u64(1, 1)));
        s.reset();
        s.sync(&file, 2);
        assert_eq!(s.part_value(&file, "sw"), Some(Value::from_u64(1, 0)));
    }
}
