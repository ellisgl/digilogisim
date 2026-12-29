//! The keys and game pad buttons of the front panel's buttons and
//! switches: setting them, and working the parts with them.

use dls_format::PadButton;
use dls_parts::io::joystick::PadState;
use eframe::egui::{self, Key};

use super::EditorApp;
use crate::bindings::{self, Bindings, holds};
use crate::panel::{held_input, initial_input, momentary};

#[derive(Default)]
pub(super) struct PanelKeys {
    bindings: Bindings,
    /// The part whose key is being set: the next one pressed.
    pub(super) setting: Option<String>,
    /// What was held on the game pads already.
    held: PadState,
}

impl EditorApp {
    /// Works the panel's parts with their keys, while the circuit runs. The
    /// editor's own shortcuts come after it: a key that works a part does
    /// not do anything else.
    pub(super) fn panel_keys(&mut self, ctx: &egui::Context) {
        if self.keys.setting.is_some() {
            self.take_key(ctx);
            return;
        }
        let running = self.session.running;
        let pad = match running && bindings::has_pads(&self.doc) {
            true => {
                self.controls.gamepads.read(ctx);
                self.controls.gamepads.any()
            }
            false => PadState::default(),
        };
        // A joystick's window takes the keyboard too, but not typing.
        let typing = ctx.egui_wants_keyboard_input() && !self.controls.focused;
        for (name, down) in self.keys.bindings.changes(&self.doc, ctx, running && !typing, pad) {
            let Some(kind) = self.doc.part(&name).map(|e| e.kind.clone()) else { continue };
            if momentary(&kind) {
                let value = if down { held_input(&kind) } else { initial_input(&kind) };
                if let Err(e) = self.session.set_input(&name, value) {
                    self.set_error(format!("Simulation stopped: {e}"));
                }
            } else if down {
                self.poke(&name);
            }
        }
    }

    /// Starts setting the key of part `name`.
    pub(super) fn set_key(&mut self, ctx: &egui::Context, name: String) {
        self.controls.gamepads.read(ctx);
        self.keys.held = self.controls.gamepads.any();
        self.keys.setting = Some(name);
    }

    /// Gives the part whose key is being set the key, or the pad button,
    /// that was pressed. Escape gives up.
    fn take_key(&mut self, ctx: &egui::Context) {
        let Some(name) = self.keys.setting.clone() else { return };
        if self.session.running || !self.edit.selection.contains(&name) {
            self.keys.setting = None;
            return;
        }
        let mut pressed = None;
        ctx.input_mut(|i| {
            i.events.retain(|e| {
                if let egui::Event::Key { key, pressed: true, .. } = e {
                    pressed.get_or_insert(*key);
                }
                !matches!(e, egui::Event::Key { .. })
            });
        });
        self.controls.gamepads.read(ctx);
        let before = std::mem::replace(&mut self.keys.held, self.controls.gamepads.any());
        let button = PadButton::ALL.into_iter().find(|&b| holds(&self.keys.held, b) && !holds(&before, b));
        match (pressed, button) {
            (Some(Key::Escape), _) => {}
            (Some(key), _) => self.doc.set_panel_key(&name, Some(key.name().to_string())),
            (None, Some(button)) => self.doc.set_panel_pad(&name, Some(button)),
            (None, None) => {
                // To see a game pad's button go down.
                ctx.request_repaint_after(std::time::Duration::from_millis(20));
                return;
            }
        }
        self.keys.setting = None;
    }
}
