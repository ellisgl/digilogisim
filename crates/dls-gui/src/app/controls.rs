//! Windows that play the circuit's mice and joysticks.
//!
//! A mouse moves with the pointer over its pad, and its buttons are the
//! pointer's buttons there. A joystick shows its controls; click them, or
//! click the window and use the keyboard: the arrow keys for the stick,
//! Z, X, A, S for A, B, Y, X, Q and W for L and R, Enter for Start and
//! Space for Select. An analog stick also follows a drag in its square.

use std::collections::{BTreeMap, BTreeSet};

use dls_parts::io::Joystick;
use dls_parts::io::Mouse;
use dls_parts::io::joystick::{Kind, PadState};
use eframe::egui::{self, Color32, Key, Pos2, Rect, Sense, Stroke, vec2};

use super::EditorApp;

#[derive(Default)]
pub(super) struct Controls {
    /// The pointer's last position over each mouse pad.
    last: BTreeMap<String, Pos2>,
    /// Buttons last sent to each mouse.
    buttons: BTreeMap<String, [bool; 3]>,
    pads: BTreeMap<String, PadState>,
    closed: BTreeSet<String>,
}

/// The keyboard's part of a controller.
fn keys_held(input: &egui::InputState) -> PadState {
    let k = |key| input.key_down(key);
    PadState {
        up: k(Key::ArrowUp),
        down: k(Key::ArrowDown),
        left: k(Key::ArrowLeft),
        right: k(Key::ArrowRight),
        a: k(Key::Z),
        b: k(Key::X),
        y: k(Key::A),
        x: k(Key::S),
        l: k(Key::Q),
        r: k(Key::W),
        start: k(Key::Enter),
        select: k(Key::Space),
        stick: None,
    }
}

/// On-screen controls of a pad: name, place (relative to a 300 x 120
/// area), and which field they press.
type Field = fn(&mut PadState) -> &mut bool;
const CONTROLS: [(&str, (f32, f32), Field); 12] = [
    ("Up", (50.0, 25.0), |s| &mut s.up),
    ("Down", (50.0, 95.0), |s| &mut s.down),
    ("Left", (15.0, 60.0), |s| &mut s.left),
    ("Right", (85.0, 60.0), |s| &mut s.right),
    ("Select", (125.0, 95.0), |s| &mut s.select),
    ("Start", (175.0, 95.0), |s| &mut s.start),
    ("Y", (215.0, 60.0), |s| &mut s.y),
    ("X", (250.0, 25.0), |s| &mut s.x),
    ("B", (250.0, 95.0), |s| &mut s.b),
    ("A", (285.0, 60.0), |s| &mut s.a),
    ("L", (125.0, 20.0), |s| &mut s.l),
    ("R", (175.0, 20.0), |s| &mut s.r),
];

/// The controls a kind has.
fn has_control(kind: Kind, name: &str) -> bool {
    match kind {
        Kind::Digital { .. } => matches!(name, "Up" | "Down" | "Left" | "Right" | "A"),
        Kind::Analog => matches!(name, "Up" | "Down" | "Left" | "Right" | "A" | "B"),
        Kind::Nes => !matches!(name, "X" | "Y" | "L" | "R"),
        Kind::Snes => true,
    }
}

/// What a control is called on a kind of controller.
fn control_label(kind: Kind, name: &str) -> &str {
    match (kind, name) {
        (Kind::Digital { .. } | Kind::Analog, "A") => "Fire",
        (Kind::Analog, "B") => "Fire 2",
        _ => name,
    }
}

impl EditorApp {
    pub(super) fn control_windows(&mut self, ctx: &egui::Context) {
        let Some(sim) = self.session.sim() else { return };
        let mice: Vec<_> =
            sim.parts_of_type("mouse").into_iter().map(|id| (sim.part_name(id).to_string(), id)).collect();
        let sticks: Vec<_> =
            sim.parts_of_type("joystick").into_iter().map(|id| (sim.part_name(id).to_string(), id)).collect();
        let mut order = 0.0;
        for (name, id) in mice {
            if self.controls.closed.contains(&name) {
                continue;
            }
            let mut open = true;
            let mut moved = (0.0f32, 0.0f32);
            let mut buttons = [false; 3];
            let at = self.canvas_rect.left_bottom() + vec2(16.0 + 330.0 * order, -230.0);
            order += 1.0;
            egui::Window::new(format!("Mouse: {name}"))
                .id(egui::Id::unique(("mouse", &name)))
                .open(&mut open)
                .default_pos(at)
                .resizable(false)
                .show(ctx, |ui| {
                    let (rect, response) =
                        ui.allocate_exact_size(vec2(300.0, 160.0), Sense::click_and_drag());
                    let visuals = ui.visuals();
                    ui.painter().rect(
                        rect,
                        6.0,
                        visuals.extreme_bg_color,
                        visuals.widgets.inactive.bg_stroke,
                        egui::StrokeKind::Inside,
                    );
                    let hover = response.hover_pos();
                    if let (Some(p), Some(last)) = (hover, self.controls.last.get(&name)) {
                        moved = (p.x - last.x, p.y - last.y);
                    }
                    match hover {
                        Some(p) => {
                            self.controls.last.insert(name.clone(), p);
                        }
                        None => {
                            self.controls.last.remove(&name);
                        }
                    }
                    if response.hovered() || response.is_pointer_button_down_on() {
                        ui.input(|i| {
                            buttons = [
                                i.pointer.primary_down(),
                                i.pointer.secondary_down(),
                                i.pointer.middle_down(),
                            ];
                        });
                    }
                    ui.painter().text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "Move and click here",
                        egui::FontId::proportional(14.0),
                        visuals.weak_text_color(),
                    );
                });
            if !open {
                self.controls.closed.insert(name.clone());
            }
            let changed = self.controls.buttons.get(&name) != Some(&buttons);
            let steps = (moved.0.round() as i32, moved.1.round() as i32);
            if (steps != (0, 0) || changed)
                && let Some(sim) = self.session.sim_mut()
                && let Some(mouse) = sim.component_mut(id).and_then(|c| c.downcast_mut::<Mouse>())
            {
                mouse.moved(steps.0, steps.1);
                mouse.buttons(buttons);
                self.controls.buttons.insert(name.clone(), buttons);
                sim.wake(id);
            }
        }
        for (name, id) in sticks {
            if self.controls.closed.contains(&name) {
                continue;
            }
            let Some(sim) = self.session.sim() else { return };
            let Some(kind) = sim.component(id).and_then(|c| c.downcast_ref::<Joystick>()).map(Joystick::kind)
            else {
                continue;
            };
            let mut open = true;
            let mut state = PadState::default();
            let at = self.canvas_rect.left_bottom() + vec2(16.0 + 330.0 * order, -230.0);
            order += 1.0;
            egui::Window::new(format!("Joystick: {name}"))
                .id(egui::Id::unique(("joystick", &name)))
                .open(&mut open)
                .default_pos(at)
                .resizable(false)
                .show(ctx, |ui| {
                    let (rect, response) =
                        ui.allocate_exact_size(vec2(300.0, 120.0), Sense::click_and_drag());
                    if response.is_pointer_button_down_on() && !response.has_focus() {
                        response.request_focus();
                    }
                    let focused = response.has_focus();
                    if focused {
                        let filter = egui::EventFilter {
                            tab: false,
                            horizontal_arrows: true,
                            vertical_arrows: true,
                            escape: false,
                        };
                        ui.memory_mut(|m| m.set_focus_lock_filter(response.id, filter));
                        state = ui.input(keys_held);
                    }
                    let pointer =
                        response.interact_pointer_pos().filter(|_| response.is_pointer_button_down_on());
                    let painter = ui.painter();
                    let visuals = ui.visuals();
                    let on = visuals.selection.bg_fill;
                    let off = visuals.widgets.inactive.bg_fill;
                    let stroke = Stroke::new(1.0, visuals.widgets.inactive.fg_stroke.color);
                    for (control, (x, y), field) in CONTROLS {
                        if !has_control(kind, control) {
                            continue;
                        }
                        let r = Rect::from_center_size(rect.min + vec2(x, y), vec2(30.0, 24.0));
                        if pointer.is_some_and(|p| r.contains(p)) {
                            *field(&mut state) = true;
                        }
                        let fill = if *field(&mut state) { on } else { off };
                        painter.rect(r, 5.0, fill, stroke, egui::StrokeKind::Inside);
                        painter.text(
                            r.center(),
                            egui::Align2::CENTER_CENTER,
                            control_label(kind, control),
                            egui::FontId::proportional(10.0),
                            visuals.text_color(),
                        );
                    }
                    if kind == Kind::Analog {
                        // A drag in the stick's square sets its position.
                        let square = Rect::from_center_size(rect.min + vec2(160.0, 55.0), vec2(70.0, 70.0));
                        painter.rect(square, 4.0, Color32::TRANSPARENT, stroke, egui::StrokeKind::Inside);
                        if let Some(p) = pointer.filter(|p| square.contains(*p)) {
                            let rel = (p - square.center()) / (square.width() / 2.0);
                            state.stick = Some((rel.x, rel.y));
                        }
                        let (sx, sy) = match state.stick {
                            Some(s) => s,
                            None => (
                                state.right as i32 as f32 - state.left as i32 as f32,
                                state.down as i32 as f32 - state.up as i32 as f32,
                            ),
                        };
                        let knob = square.center() + vec2(sx, sy) * square.width() / 2.0;
                        painter.circle(knob, 7.0, on, stroke);
                    }
                    if focused {
                        painter.rect_stroke(rect, 0.0, visuals.selection.stroke, egui::StrokeKind::Outside);
                        ui.weak("Arrows; Z X A S for A B Y X; Q W for L R; Enter Start; Space Select.");
                    } else {
                        ui.weak("Click the controls, or click here to play from the keyboard.");
                    }
                });
            if !open {
                self.controls.closed.insert(name.clone());
            }
            if self.controls.pads.get(&name) != Some(&state)
                && let Some(sim) = self.session.sim_mut()
                && let Some(stick) = sim.component_mut(id).and_then(|c| c.downcast_mut::<Joystick>())
            {
                stick.set(state);
                self.controls.pads.insert(name.clone(), state);
                sim.wake(id);
            }
        }
    }

    /// Opens the mouse and joystick windows that were closed.
    pub(super) fn show_controls(&mut self) {
        self.controls.closed.clear();
    }

    /// Opens the window of the mouse or joystick `name` if it was closed.
    pub(super) fn show_control(&mut self, name: &str) {
        self.controls.closed.remove(name);
    }
}
