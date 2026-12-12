//! Running the circuit in the editor: run / pause / step / reset, speed,
//! live values, and poking switches and buttons.

use std::collections::BTreeMap;

use dls_core::{Logic, NetId, Observer, Simulator, Time, Value};
use dls_format::{CircuitFile, PartKind, PortDir};
use eframe::egui::{self, Key};
use web_time::{Duration, Instant};

use super::EditorApp;
use crate::canvas::WireLook;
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
const SETTLE_LIMIT: Time = dls_core::US;

/// How far Step clock may run looking for an edge.
const STEP_CLOCK_LIMIT: Time = 10 * dls_core::SEC;

/// Wall-clock time the simulation may use per frame.
const FRAME_BUDGET: Duration = Duration::from_millis(12);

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

/// Watches the nets of the enabled breakpoints during a run.
struct BreakWatch {
    targets: Vec<(NetId, Option<Value>, usize)>,
    /// The first breakpoint hit, and when.
    hit: Option<(usize, Time, Value)>,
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
struct Recorder<'a> {
    waves: &'a mut Waves,
    breaks: Option<&'a mut BreakWatch>,
}

impl Observer for Recorder<'_> {
    fn net_changed(&mut self, time: Time, net: NetId, value: &Value) {
        self.waves.record(time, net, value);
        if let Some(b) = &mut self.breaks {
            b.net_changed(time, net, value);
        }
    }
}

/// The live simulation of the open document.
pub(super) struct Session {
    sim: Option<Simulator>,
    /// Document revision the simulator was built from.
    built: Option<u64>,
    /// Values set by the user on switches and buttons, by part name.
    inputs: BTreeMap<String, Value>,
    pub running: bool,
    pub speed: Time,
    /// Set when the last frame could not keep up with the speed.
    pub lagging: bool,
    /// Simulated time owed from earlier frames that ran out of budget.
    behind: Time,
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
    pub waves: Waves,
    /// Play the circuit's speakers.
    pub sound: bool,
}

impl Default for Session {
    fn default() -> Session {
        Session {
            sim: None,
            built: None,
            inputs: BTreeMap::new(),
            running: false,
            speed: 10 * dls_core::US,
            lagging: false,
            behind: 0,
            last_frame: None,
            rate_mark: None,
            rate: None,
            build_error: None,
            tool: Tool::Edit,
            held: None,
            breakpoints: Vec::new(),
            waves: Waves::default(),
            sound: true,
        }
    }
}

impl Session {
    /// Rebuilds the simulator if the document changed since it was built.
    /// Edits restart the simulation at time 0, keeping switch settings.
    pub fn sync(&mut self, file: &CircuitFile, revision: u64) {
        if self.built == Some(revision) {
            return;
        }
        self.built = Some(revision);
        self.inputs
            .retain(|name, v| file.parts.get(name).is_some_and(|e| input_width(&e.kind) == Some(v.width())));
        match file.build() {
            Ok(circuit) => {
                let mut sim = Simulator::new(circuit);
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
                self.sim = Some(sim);
            }
            Err(e) => {
                self.build_error = Some(e.to_string());
                self.sim = None;
                self.running = false;
            }
        }
    }

    /// Back to time 0 with switches at their initial values.
    pub fn reset(&mut self) {
        self.inputs.clear();
        self.built = None;
        self.running = false;
    }

    /// The running simulator, if the circuit builds.
    pub fn sim(&self) -> Option<&Simulator> {
        self.sim.as_ref()
    }

    pub fn sim_mut(&mut self) -> Option<&mut Simulator> {
        self.sim.as_mut()
    }

    pub fn now(&self) -> Option<Time> {
        self.sim.as_ref().map(Simulator::now)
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

    /// Advances by `dt` seconds of real time at the current speed, within
    /// the frame budget. Returns a message if a breakpoint stopped the run.
    pub fn advance(&mut self, dt: f32) -> Result<Option<String>, String> {
        let mut watch = self.break_watch();
        self.advance_watched(dt, &mut watch)?;
        let Some((i, time, value)) = watch.hit else { return Ok(None) };
        self.running = false;
        let net = self.breakpoints[i].net.trim();
        Ok(Some(format!("Stopped at {}: {net} changed to {value}", dls_core::format_time(time))))
    }

    fn advance_watched(&mut self, dt: f32, watch: &mut BreakWatch) -> Result<(), String> {
        let Some(sim) = &mut self.sim else { return Ok(()) };
        let span = (self.speed as f64 * (dt as f64).clamp(0.0, MAX_BEHIND)).round() as Time;
        // Catch up on time owed by slow frames, but never by more than
        // MAX_BEHIND seconds' worth: past that, the run falls behind the
        // wall clock instead of trying to catch up forever.
        let cap = (self.speed as f64 * MAX_BEHIND).round() as Time;
        let due = span.saturating_add(self.behind).min(cap.max(1));
        let target = sim.now().saturating_add(due.max(1));
        self.behind = 0;
        let start = Instant::now();
        let mut steps = 0u32;
        self.lagging = false;
        loop {
            match sim.next_event_time() {
                Some(t) if t <= target => {
                    sim.step(&mut Recorder { waves: &mut self.waves, breaks: Some(watch) })
                        .map_err(|e| e.to_string())?;
                    if watch.hit.is_some() {
                        return Ok(());
                    }
                    steps += 1;
                    if steps.is_multiple_of(64) && start.elapsed() > FRAME_BUDGET {
                        self.lagging = true;
                        self.behind = target - sim.now();
                        return Ok(());
                    }
                }
                _ => {
                    let mut rec = Recorder { waves: &mut self.waves, breaks: Some(watch) };
                    return sim.run_until(target, &mut rec).map_err(|e| e.to_string());
                }
            }
        }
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

    /// Runs for `time` of simulated time, however long that takes.
    pub fn run_for(&mut self, time: Time) -> Result<(), String> {
        let Some(sim) = &mut self.sim else { return Ok(()) };
        sim.run_for(time, &mut Recorder { waves: &mut self.waves, breaks: None }).map_err(|e| e.to_string())
    }

    /// Processes the next pending time step.
    pub fn step(&mut self) -> Result<(), String> {
        let Some(sim) = &mut self.sim else { return Ok(()) };
        sim.step(&mut Recorder { waves: &mut self.waves, breaks: None })
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// Runs to the next rising clock edge and lets the circuit settle.
    /// Returns false if there was no edge to run to.
    pub fn step_clock(&mut self) -> Result<bool, String> {
        let Some(sim) = &mut self.sim else { return Ok(false) };
        sim.step_clock(STEP_CLOCK_LIMIT, &mut Recorder { waves: &mut self.waves, breaks: None })
            .map_err(|e| e.to_string())
    }

    /// Sets a switch or button and settles the circuit.
    pub fn set_input(&mut self, name: &str, value: Value) -> Result<(), String> {
        self.inputs.insert(name.to_string(), value.clone());
        let Some(sim) = &mut self.sim else { return Ok(()) };
        let Some(id) = sim.part(name) else { return Ok(()) };
        sim.set_input(id, value).map_err(|e| e.to_string())?;
        let mut rec = Recorder { waves: &mut self.waves, breaks: None };
        if self.running {
            // The next frame carries the change through.
            let now = sim.now();
            sim.run_until(now, &mut rec).map_err(|e| e.to_string())
        } else {
            sim.settle(SETTLE_LIMIT, &mut rec).map(|_| ()).map_err(|e| e.to_string())
        }
    }

    /// Starts showing a net in the waveform panel.
    pub fn add_wave(&mut self, name: &str) {
        self.waves.add(name, self.sim.as_mut());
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
            | PartKind::Button
            | PartKind::Throw { .. } => {
                Some(self.inputs.get(name).cloned().unwrap_or_else(|| initial_input(&entry.kind)))
            }
            PartKind::Led | PartKind::Probe { .. } | PartKind::Port { dir: PortDir::Out, .. } => {
                self.net_value(entry.pins.get("in")?).cloned()
            }
            _ => None,
        }
    }

    /// What a display part shows now.
    pub fn part_face(&self, name: &str) -> Option<crate::canvas::Face> {
        use crate::canvas::Face;
        use dls_parts::io::{LedMatrix, SevenSegment};
        let sim = self.sim.as_ref()?;
        let any = sim.component(sim.part(name)?)?;
        let now = sim.now();
        // The eye blends about 1/25 s of light: that much simulated time
        // at the running speed, up to the real-time persistence.
        let window = if self.running { (self.speed / 25).min(dls_parts::io::lamps::PERSISTENCE) } else { 0 };
        if let Some(d) = any.downcast_ref::<SevenSegment>() {
            return Some(Face::Segments {
                lit: d.digits_lit(now, window),
                colon: d.colon_lit(now, window),
                color: d.color(),
            });
        }
        if let Some(led) = any.downcast_ref::<dls_parts::io::RgbLed>() {
            return Some(Face::Rgb { lit: led.lit(now, window) });
        }
        if let Some(lcd) = any.downcast_ref::<dls_parts::io::CharLcd>() {
            let (ink, paper) = lcd.colors();
            return Some(Face::Lcd { dots: lcd.dots(now), ink, paper, backlight: lcd.backlight() });
        }
        if let Some(oled) = any.downcast_ref::<dls_parts::io::Oled>() {
            let (_, height) = oled.size();
            // Lower contrast dims the panel, never to black.
            let level = 0.35 + 0.65 * oled.controller().contrast() as f32 / 255.0;
            let dim = |c: u32| {
                let ch = |s: u32| ((c >> s & 0xff) as f32 * level) as u32;
                ch(16) << 16 | ch(8) << 8 | ch(0)
            };
            let colors = (0..height).map(|y| dim(oled.color().at(y))).collect();
            return Some(Face::Pixels { lit: oled.pixels(), colors, back: 0x08080a });
        }
        if let Some(lcd) = any.downcast_ref::<dls_parts::io::NokiaLcd>() {
            // More contrast, darker dots; the usual setting (0x3F) and up
            // look black.
            let level = (lcd.controller().contrast() as f32 / 63.0).min(1.0);
            let mix = |from: u32, to: u32| (from as f32 + (to as f32 - from as f32) * level) as u32;
            let ink = mix(0x9a, 0x18) << 16 | mix(0xa8, 0x20) << 8 | mix(0x90, 0x18);
            let colors = vec![ink; dls_parts::io::nokia_lcd::HEIGHT];
            return Some(Face::Pixels { lit: lcd.controller().pixels(), colors, back: 0x9aa890 });
        }
        if let Some(m) = any.downcast_ref::<LedMatrix>() {
            let (cols, rows) = m.size();
            return Some(Face::Leds { cols, rows, lit: m.lit(now, window), color: m.color() });
        }
        None
    }

    pub fn look(&self, net: &str) -> WireLook {
        self.net_value(net).map_or(WireLook::Plain, WireLook::of)
    }
}

/// The width of the value a switch or button takes.
fn input_width(kind: &PartKind) -> Option<u32> {
    match kind {
        PartKind::Input { width, .. } | PartKind::Port { dir: PortDir::In, width } => Some(*width),
        PartKind::Button | PartKind::Throw { .. } => Some(1),
        _ => None,
    }
}

/// The measured speed, as simulated time per second, and as a multiple
/// of real time when near or above it.
fn rate_text(rate: f64) -> String {
    // Three significant digits: the measurement is not more exact.
    let ps = rate * dls_core::SEC as f64;
    let step = if ps >= 100.0 { 10f64.powi(ps.log10().floor() as i32 - 2) } else { 1.0 };
    let per_sec = dls_core::format_time(((ps / step).round() * step) as Time);
    if rate >= 0.01 { format!("{per_sec}/s ({rate:.2}x real time)") } else { format!("{per_sec}/s") }
}

/// A switch's or button's value before the user touches it.
fn initial_input(kind: &PartKind) -> Value {
    match kind {
        PartKind::Input { width, initial: Some(text) } => {
            Value::parse(text, *width).unwrap_or_else(|_| Value::from_u64(*width, 0))
        }
        PartKind::Throw { to_b, .. } => Value::from_u64(1, *to_b as u64),
        _ => Value::from_u64(input_width(kind).unwrap_or(1), 0),
    }
}

impl EditorApp {
    /// Brings the simulation up to date and runs it for this frame.
    pub(super) fn simulate(&mut self, ctx: &egui::Context) {
        self.session.sync(self.doc.file(), self.doc.revision());
        if self.session.running {
            let now = Instant::now();
            let dt = match self.session.last_frame {
                Some(last) => now.duration_since(last).as_secs_f32(),
                None => ctx.input(|i| i.stable_dt),
            };
            self.session.last_frame = Some(now);
            match self.session.advance(dt) {
                Ok(None) => {}
                Ok(Some(msg)) => self.set_status(msg),
                Err(e) => {
                    self.session.running = false;
                    self.set_error(format!("Simulation stopped: {e}"));
                }
            }
            self.session.measure_rate(now);
            self.play_sound();
            ctx.request_repaint();
        } else {
            self.session.last_frame = None;
            self.session.rate_mark = None;
            self.session.rate = None;
            self.session.behind = 0;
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
    }

    pub(super) fn step_simulation(&mut self) {
        self.session.running = false;
        if let Err(e) = self.session.step() {
            self.set_error(format!("Simulation stopped: {e}"));
        }
    }

    pub(super) fn step_clock_simulation(&mut self) {
        self.session.running = false;
        match self.session.step_clock() {
            Ok(true) => {}
            Ok(false) => self.set_error("No clock edge to step to: the circuit has no running clock"),
            Err(e) => self.set_error(format!("Simulation stopped: {e}")),
        }
    }

    pub(super) fn reset_simulation(&mut self) {
        self.session.reset();
        self.set_status("Simulation reset");
    }

    /// Flips a switch (a multi-bit switch counts up) or reports why not.
    pub(super) fn poke(&mut self, name: &str) {
        let Some(entry) = self.doc.part(name) else { return };
        let width = match entry.kind {
            PartKind::Input { width, .. } | PartKind::Port { dir: PortDir::In, width } => width,
            PartKind::Throw { .. } => 1,
            _ => return,
        };
        let current =
            self.session.part_value(self.doc.file(), name).unwrap_or_else(|| initial_input(&entry.kind));
        let next = if width == 1 {
            Value::from_u64(1, (current.get(0) != Logic::One) as u64)
        } else {
            let n = current.to_u64().map_or(0, |v| v.wrapping_add(1));
            Value::from_u64(width, n & mask(width))
        };
        if let Err(e) = self.session.set_input(name, next) {
            self.set_error(format!("Simulation stopped: {e}"));
        }
    }

    /// The bit of a styled row of switches under the pointer at `at`, if
    /// the part is one.
    fn switch_clicked(&self, canvas: egui::Rect, at: egui::Pos2, name: &str) -> Option<u32> {
        let entry = self.doc.part(name)?;
        let (_, bits) = crate::symbol::styled_switch(entry)?;
        if bits < 2 {
            return None;
        }
        let (x, y) = self.view.to_grid(canvas, at);
        let (lx, _) = self.doc.placed_in(name, self.panel)?.local(x, y);
        Some(crate::symbol::switch_at(bits, lx))
    }

    /// Flips one bit of a multi-bit switch.
    pub(super) fn flip_bit(&mut self, name: &str, bit: u32) {
        let Some(entry) = self.doc.part(name) else { return };
        let current =
            self.session.part_value(self.doc.file(), name).unwrap_or_else(|| initial_input(&entry.kind));
        let mut next = current.clone();
        // An unknown bit becomes 1, like a switch that was off.
        next.set(bit, if current.get(bit) == Logic::One { Logic::Zero } else { Logic::One });
        // Other unknown bits start at 0.
        for b in 0..next.width() {
            if !next.get(b).is_known() {
                next.set(b, Logic::Zero);
            }
        }
        if let Err(e) = self.session.set_input(name, next) {
            self.set_error(format!("Simulation stopped: {e}"));
        }
    }

    pub(super) fn press_button(&mut self, name: &str, down: bool) {
        if !matches!(self.doc.part(name).map(|e| &e.kind), Some(PartKind::Button)) {
            return;
        }
        self.session.held = down.then(|| name.to_string());
        if let Err(e) = self.session.set_input(name, Value::from_u64(1, down as u64)) {
            self.set_error(format!("Simulation stopped: {e}"));
        }
    }

    /// Canvas pointer handling for the Interact tool.
    pub(super) fn interact_input(&mut self, ui: &egui::Ui, response: &egui::Response, canvas: egui::Rect) {
        let pressed = ui.input(|i| i.pointer.primary_pressed());
        let released = ui.input(|i| i.pointer.primary_released());
        if pressed
            && response.hovered()
            && let Some(p) = response.hover_pos()
            && let super::edit::Hit::Part(name) = self.hit_test(canvas, p)
        {
            match self.doc.part(&name).map(|e| &e.kind) {
                Some(PartKind::Button) => self.press_button(&name, true),
                Some(
                    PartKind::Input { .. } | PartKind::Port { dir: PortDir::In, .. } | PartKind::Throw { .. },
                ) => match self.switch_clicked(canvas, p, &name) {
                    Some(bit) => self.flip_bit(&name, bit),
                    None => self.poke(&name),
                },
                _ => {}
            }
        }
        if released && let Some(name) = self.session.held.clone() {
            self.press_button(&name, false);
        }
    }

    /// Simulation keys: Space runs / pauses, period steps, T flips the
    /// selected switches, E / I pick the tool.
    pub(super) fn simulation_keys(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let (run, step, step_clock, toggle, edit, interact, waves) = ctx.input(|i| {
            let plain = |k| i.modifiers.is_none() && i.key_pressed(k);
            (
                plain(Key::Space),
                plain(Key::Period),
                plain(Key::Comma),
                plain(Key::T),
                plain(Key::E),
                plain(Key::I),
                plain(Key::W),
            )
        });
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
        if toggle {
            for name in self.edit.selection.clone() {
                self.poke(&name);
            }
        }
        if edit {
            self.session.tool = Tool::Edit;
        }
        if interact {
            self.session.tool = Tool::Interact;
        }
    }

    /// Run controls under the menu bar.
    pub(super) fn toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let tool = &mut self.session.tool;
            ui.selectable_value(tool, Tool::Edit, "Edit").on_hover_text("Select, move and wire parts (E)");
            ui.selectable_value(tool, Tool::Interact, "Interact")
                .on_hover_text("Flip switches and press buttons (I)");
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
            let label = if self.session.running { "Pause" } else { "Run" };
            if ui.button(label).on_hover_text("Run or pause the simulation (Space)").clicked() {
                self.toggle_running();
            }
            if ui.button("Step").on_hover_text("Advance to the next event (.)").clicked() {
                self.step_simulation();
            }
            if ui.button("Step clock").on_hover_text("Run to the next rising clock edge (,)").clicked() {
                self.step_clock_simulation();
            }
            if ui.button("Reset").on_hover_text("Restart at time 0 with switches off").clicked() {
                self.reset_simulation();
            }
            ui.separator();
            let current = SPEEDS.iter().find(|s| s.0 == self.session.speed).map_or("custom", |s| s.1);
            egui::ComboBox::from_id_salt("speed")
                .selected_text(current)
                .show_ui(ui, |ui| {
                    for &(speed, label) in SPEEDS {
                        ui.selectable_value(&mut self.session.speed, speed, label);
                    }
                })
                .response
                .on_hover_text("Simulated time per real second");
            ui.separator();
            match (&self.session.build_error, self.session.now()) {
                (Some(e), _) => {
                    ui.colored_label(ui.visuals().error_fg_color, format!("Cannot simulate: {e}"));
                }
                (None, Some(t)) => {
                    ui.monospace(format!("t = {}", dls_core::format_time(t)));
                    if self.session.running {
                        if let Some(rate) = self.session.rate {
                            ui.monospace(rate_text(rate)).on_hover_text("Simulated time per real second");
                        }
                        if self.session.lagging {
                            ui.weak("(slower than set: circuit too busy)");
                        }
                    }
                }
                (None, None) => {}
            }
        });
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
        if ui.button("Reset").clicked() {
            self.reset_simulation();
        }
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
        if ui.add(egui::Button::new("Breakpoints...").shortcut_text("Ctrl+B")).clicked() {
            self.toggle_breakpoints();
        }
        ui.checkbox(&mut self.session.sound, "Sound")
            .on_hover_text("Play the circuit's speakers and MIDI instruments");
        ui.separator();
        ui.radio_value(&mut self.session.tool, Tool::Edit, "Edit tool (E)");
        ui.radio_value(&mut self.session.tool, Tool::Interact, "Interact tool (I)");
    }
}

fn mask(width: u32) -> u64 {
    if width >= 64 { u64::MAX } else { (1u64 << width) - 1 }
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
