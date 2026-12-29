//! Windows that play the circuit's mice and joysticks, each with its pad
//! ([`crate::controls`]).

use std::collections::{BTreeMap, BTreeSet};

use dls_parts::io::Joystick;
use dls_parts::io::Mouse;
use dls_parts::io::joystick::PadState;
use eframe::egui::{self, vec2};

use super::EditorApp;
use crate::controls::{MousePad, Played, joystick_pad};
use crate::gamepads::GamePads;

#[derive(Default)]
pub(super) struct Controls {
    mice: BTreeMap<String, MousePad>,
    /// What was last pressed on each joystick.
    pads: BTreeMap<String, PadState>,
    closed: BTreeSet<String>,
    pub(super) gamepads: GamePads,
    /// The keyboard plays a joystick.
    pub(super) focused: bool,
    /// The joystick last clicked, which the first game pad plays.
    chosen: Option<String>,
}

impl Controls {
    pub(super) fn new(gamepads: GamePads) -> Controls {
        Controls { gamepads, ..Controls::default() }
    }
}

impl EditorApp {
    pub(super) fn control_windows(&mut self, ctx: &egui::Context) {
        self.controls.focused = false;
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
        if !sticks.is_empty() {
            self.controls.gamepads.read(ctx);
        }
        let chosen = sticks.iter().position(|(name, _)| Some(name) == self.controls.chosen.as_ref());
        for (i, (name, id)) in sticks.into_iter().enumerate() {
            let Some(sim) = self.session.sim() else { return };
            let Some(kind) = sim.component(id).and_then(|c| c.downcast_ref::<Joystick>()).map(Joystick::kind)
            else {
                continue;
            };
            let gamepad = self.controls.gamepads.playing(i, chosen.unwrap_or(0));
            let mut open = !self.controls.closed.contains(&name);
            // The game pad plays it with its window closed too.
            let mut played = Played { state: gamepad.unwrap_or_default(), ..Played::default() };
            let at = self.canvas_rect.left_bottom() + vec2(16.0 + 330.0 * order, -230.0);
            order += open as u8 as f32;
            egui::Window::new(format!("Joystick: {name}"))
                .id(egui::Id::unique(("joystick", &name)))
                .open(&mut open)
                .default_pos(at)
                .resizable(false)
                .show(ctx, |ui| played = joystick_pad(ui, kind, None, gamepad));
            if !open {
                self.controls.closed.insert(name.clone());
            }
            let Played { state, pressed, focused } = played;
            self.controls.focused |= focused;
            if pressed {
                self.controls.chosen = Some(name.clone());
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
