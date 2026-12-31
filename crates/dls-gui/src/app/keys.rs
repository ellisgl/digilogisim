//! The keys and game pad buttons of the front panel's buttons and
//! switches: setting them, and working the parts with them.

use dls_format::PadButton;
use dls_parts::io::joystick::PadState;
use eframe::egui::{self, Key};

use super::EditorApp;
use crate::bindings::{self, Bindings, holds};
use crate::panel::{held_input, initial_input, is_keypad, momentary};

#[derive(Default)]
pub(super) struct PanelKeys {
    bindings: Bindings,
    /// What gets the next key pressed.
    pub(super) setting: Option<Setting>,
    /// What was held on the game pads already.
    held: PadState,
}

/// A part whose key is being set.
#[derive(Clone, PartialEq)]
pub(super) struct Setting {
    pub(super) name: String,
    /// Which of its switches or keys, if it has several.
    pub(super) place: Option<u32>,
    /// The others after that get theirs next.
    pub(super) in_turn: bool,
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
        for ((name, place), down) in self.keys.bindings.changes(&self.doc, ctx, running && !typing, pad) {
            let Some(kind) = self.doc.part(&name).map(|e| e.kind.clone()) else { continue };
            if is_keypad(&kind) {
                self.press_key(&name, self.keys.bindings.held(&name));
            } else if let Some(bit) = place {
                if down {
                    self.flip_bit(&name, bit);
                }
            } else if momentary(&kind) {
                let value = if down { held_input(&kind) } else { initial_input(&kind) };
                if let Err(e) = self.session.set_input(&name, value) {
                    self.set_error(format!("Simulation stopped: {e}"));
                }
            } else if down {
                self.poke(&name);
            }
        }
    }

    /// Starts setting a key.
    pub(super) fn set_key(&mut self, ctx: &egui::Context, setting: Setting) {
        self.controls.gamepads.read(ctx);
        self.keys.held = self.controls.gamepads.any();
        self.keys.setting = Some(setting);
    }

    /// Gives the part whose key is being set the key, or the pad button,
    /// that was pressed; of one that has several, only a key. Escape gives
    /// up.
    fn take_key(&mut self, ctx: &egui::Context) {
        let Some(setting) = self.keys.setting.clone() else { return };
        let Setting { name, place, in_turn } = &setting;
        if self.session.running || !self.edit.selection.contains(name) {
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
        let mut buttons = PadButton::ALL.into_iter().filter(|_| place.is_none());
        let button = buttons.find(|&b| holds(&self.keys.held, b) && !holds(&before, b));
        match (pressed, button) {
            (Some(Key::Escape), _) => {}
            (Some(key), _) => {
                let key = Some(key.name().to_string());
                match *place {
                    Some(place) => self.doc.set_panel_key_at(name, place, key),
                    None => self.doc.set_panel_key(name, key),
                }
                if *in_turn {
                    let places = self.doc.part(name).map(bindings::places).unwrap_or_default();
                    let mut after = places.iter().map(|&(p, _)| Some(p)).skip_while(|p| p != place).skip(1);
                    self.keys.setting = after.next().map(|next| Setting { place: next, ..setting });
                    return;
                }
            }
            (None, Some(button)) => self.doc.set_panel_pad(name, Some(button)),
            (None, None) => {
                // To see a game pad's button go down.
                ctx.request_repaint_after(std::time::Duration::from_millis(20));
                return;
            }
        }
        self.keys.setting = None;
    }
}
