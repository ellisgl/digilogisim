//! Windows that play the circuit's mice and joysticks, each with its pad
//! ([`crate::controls`]).

use std::collections::{BTreeMap, BTreeSet};

use dls_parts::io::Joystick;
use dls_parts::io::Mouse;
use dls_parts::io::joystick::PadState;
use eframe::egui::{self, vec2};

use super::EditorApp;
use crate::controls::{MousePad, joystick_pad};

#[derive(Default)]
pub(super) struct Controls {
    mice: BTreeMap<String, MousePad>,
    /// What was last pressed on each joystick.
    pads: BTreeMap<String, PadState>,
    closed: BTreeSet<String>,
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
            let mut change = None;
            let at = self.canvas_rect.left_bottom() + vec2(16.0 + 330.0 * order, -230.0);
            order += 1.0;
            egui::Window::new(format!("Mouse: {name}"))
                .id(egui::Id::unique(("mouse", &name)))
                .open(&mut open)
                .default_pos(at)
                .resizable(false)
                .show(ctx, |ui| change = self.controls.mice.entry(name.clone()).or_default().show(ui));
            if !open {
                self.controls.closed.insert(name.clone());
            }
            if let Some(change) = change {
                self.session.operate(id, move |mouse: &mut Mouse| change.apply(mouse));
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
                .show(ctx, |ui| state = joystick_pad(ui, kind, None).0);
            if !open {
                self.controls.closed.insert(name.clone());
            }
            if self.controls.pads.get(&name) != Some(&state) {
                self.session.operate(id, move |stick: &mut Joystick| stick.set(state));
                self.controls.pads.insert(name.clone(), state);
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
