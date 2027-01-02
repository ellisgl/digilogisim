//! Step clock: running a number of cycles of one clock, or of any.
//!
//! A long run is done over many frames, like an ordinary one but as fast as
//! it goes, and can be paused.

use dls_core::{NetId, Observer, Simulator, Time, Value};
use eframe::egui::{self, containers::menu};

use super::EditorApp;
use super::run::Recorder;
use super::session::{Session, keep_together};

/// How far it may run looking for the next edge.
const EDGE_LIMIT: Time = 10 * dls_core::SEC;

/// How far the circuit may take to settle after the last edge.
const SETTLE_LIMIT: Time = 20 * dls_core::MS;

/// The most cycles to go at once.
const MOST: u64 = 1_000_000_000;

/// What Step clock does.
pub(super) struct StepClock {
    pub cycles: u64,
    /// The net whose rising edges count; empty for every clock's.
    pub net: String,
}

impl Default for StepClock {
    fn default() -> StepClock {
        StepClock { cycles: 1, net: String::new() }
    }
}

/// A clock that is counted.
struct Counted {
    net: NetId,
    high: bool,
    /// Whether it was high after the time step before.
    before: bool,
}

/// A run of some cycles that has not reached its end.
pub(super) struct CycleRun {
    clocks: Vec<Counted>,
    pub total: u64,
    left: u64,
    /// When the last edge came, or the run began.
    edge: Time,
}

impl CycleRun {
    pub fn new(sim: &mut Simulator, step: &StepClock) -> Result<CycleRun, String> {
        let name = step.net.trim();
        let nets = if name.is_empty() {
            sim.clock_nets()
        } else {
            let net = sim.net(name).ok_or_else(|| format!("No net is named {name:?}"))?;
            if sim.net_width(net) != 1 {
                return Err(format!("{name} is a bus, and a clock has one bit"));
            }
            vec![net]
        };
        if nets.is_empty() || sim.next_event_time().is_none() {
            return Err("No clock edge to step to: the circuit has no running clock".into());
        }
        let clocks = nets
            .into_iter()
            .map(|net| {
                sim.watch(net);
                let high = sim.value(net).to_u64() == Some(1);
                Counted { net, high, before: high }
            })
            .collect();
        Ok(CycleRun { clocks, total: step.cycles, left: step.cycles, edge: sim.now() })
    }

    /// After a time step: true if a clock changed in it. Clocks that rise
    /// together are one edge, and one that is back as it was is none.
    fn count(&mut self, now: Time) -> bool {
        let rose = self.clocks.iter().any(|c| c.high && !c.before);
        let changed = self.clocks.iter().any(|c| c.high != c.before);
        for c in &mut self.clocks {
            c.before = c.high;
        }
        if rose {
            self.left = self.left.saturating_sub(1);
            self.edge = now;
        }
        changed
    }
}

/// Records as in any run, and keeps an eye on the clocks.
struct Edges<'a> {
    rec: Recorder<'a>,
    run: &'a mut CycleRun,
    now: Time,
}

impl Observer for Edges<'_> {
    fn net_changed(&mut self, time: Time, net: NetId, value: &Value) {
        self.rec.net_changed(time, net, value);
        if let Some(clock) = self.run.clocks.iter_mut().find(|c| c.net == net) {
            clock.high = value.to_u64() == Some(1);
            self.now = time;
        }
    }
}

/// How a slice of a run ended.
#[derive(Debug, PartialEq)]
pub(super) enum Slice {
    /// Out of time, or at a breakpoint.
    Going,
    /// All cycles are done, and what to say.
    Done(Option<String>),
}

impl CycleRun {
    /// Runs on until the last edge, or until `stop` says so, asked now and
    /// then. After the last edge the circuit settles: until it is quiet, or
    /// the clock changes again.
    pub fn go_on(
        &mut self,
        sim: &mut Simulator,
        rec: Recorder<'_>,
        stop: &dyn Fn() -> bool,
    ) -> Result<Slice, String> {
        let end = self.edge.saturating_add(EDGE_LIMIT);
        let mut edges = Edges { now: sim.now(), rec, run: self };
        let mut steps = 0u32;
        let ran_out = sim
            .run_while(end, &mut edges, |e| {
                e.run.count(e.now);
                steps = steps.wrapping_add(1);
                e.run.left > 0 && !e.rec.stopped() && !(steps.is_multiple_of(64) && stop())
            })
            .map_err(|e| format!("Simulation stopped: {e}"))?;
        if edges.run.left > 0 {
            if ran_out && sim.now() >= edges.run.edge.saturating_add(EDGE_LIMIT) {
                let limit = dls_core::format_time(EDGE_LIMIT);
                return Err(format!("No clock edge to step to: none came in {limit} of simulated time"));
            }
            return Ok(Slice::Going);
        }
        let end = sim.now().saturating_add(SETTLE_LIMIT);
        loop {
            if sim.settle(0, &mut edges).map_err(|e| format!("Simulation stopped: {e}"))? {
                break;
            }
            if edges.run.count(edges.now) || sim.next_event_time().is_none_or(|t| t > end) {
                break;
            }
            sim.step(&mut edges).map_err(|e| format!("Simulation stopped: {e}"))?;
            if edges.run.count(edges.now) {
                break;
            }
        }
        let said = (self.total > 1)
            .then(|| format!("Ran {} clock cycles, to {}", self.total, dls_core::format_time(sim.now())));
        Ok(Slice::Done(said))
    }
}

impl EditorApp {
    /// Step clock: runs the cycles that are set, in this frame if they are
    /// few.
    pub(super) fn step_clock_simulation(&mut self) {
        if self.session.is_cycling() {
            return;
        }
        if let Err(e) = self.session.start_cycles() {
            self.set_error(e);
            return;
        }
        let result = self.session.advance(0.0);
        self.advanced(result);
        if self.session.running {
            // A running circuit cannot be edited.
            self.edit.placing = None;
            self.edit.drag = Default::default();
        }
    }

    /// The button beside Step clock, with how many cycles and of which
    /// clock.
    pub(super) fn cycles_menu(&mut self, ui: &mut egui::Ui) {
        let going = self.session.is_cycling();
        let step = &self.session.step_clock;
        let text = format!("x{}", step.cycles);
        let config = menu::MenuConfig::new().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
        let mut go = false;
        // Wide enough for the most cycles.
        keep_together(ui, 100.0);
        ui.add_enabled_ui(!going, |ui| {
            let (button, _) =
                menu::MenuButton::new(text).config(config).ui(ui, |ui| go = self.session.cycles_ui(ui));
            ui.ctx().accesskit_node_builder(button.id, |node| node.set_label("Cycles and clock"));
            button.on_hover_text("How many cycles Step clock runs, and of which clock");
        });
        if go {
            self.step_clock_simulation();
        }
    }
}

impl Session {
    /// What is in the menu. Returns true to step now.
    fn cycles_ui(&mut self, ui: &mut egui::Ui) -> bool {
        let clocks: Vec<String> = self
            .sim()
            .map(|sim| sim.clock_nets().into_iter().map(|n| sim.net_name(n).to_string()).collect())
            .unwrap_or_default();
        let step = &mut self.step_clock;
        ui.set_min_width(180.0);
        ui.horizontal(|ui| {
            let label = ui.label("Cycles");
            ui.add(egui::DragValue::new(&mut step.cycles).range(1..=MOST)).labelled_by(label.id);
        });
        ui.separator();
        ui.label("Count the rising edges of");
        if ui.radio(step.net.is_empty(), "any clock").clicked() {
            step.net.clear();
        }
        egui::ScrollArea::vertical().max_height(160.0).show(ui, |ui| {
            for clock in clocks {
                if ui.radio(step.net == clock, &clock).clicked() {
                    step.net = clock;
                }
            }
        });
        ui.horizontal(|ui| {
            let label = ui.label("or the net");
            ui.add(
                egui::TextEdit::singleline(&mut step.net).hint_text("such as cpu/clk").desired_width(110.0),
            )
            .labelled_by(label.id);
        });
        ui.separator();
        let go = ui.button("Step now").clicked();
        if go {
            ui.close();
        }
        go
    }
}
