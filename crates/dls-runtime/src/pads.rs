//! The circuit's mice and joysticks, with a pad for each under its screens
//! and front panel.

use dls_compile::kernel::{Code, Kernel};
use dls_gui::controls::{MousePad, both, joystick_pad, keys_held, keys_hint};
use dls_gui::gamepads::GamePads;
use dls_parts::io::joystick::{Kind, PadState};
use dls_parts::io::{Joystick, Mouse};
use eframe::egui;

use crate::Shared;

struct Stick {
    name: String,
    kind: Kind,
    /// What is pressed now.
    state: PadState,
    /// What the part was last told.
    sent: Option<PadState>,
}

pub struct Pads {
    mice: Vec<(String, MousePad)>,
    sticks: Vec<Stick>,
    /// The user put the pads away. The keyboard still plays a joystick.
    hidden: bool,
    pub gamepads: GamePads,
    /// The joystick the keyboard plays, or last did, which the first game
    /// pad plays.
    chosen: usize,
}

impl Pads {
    pub fn new<C: Code>(kernel: &Kernel<C>) -> Pads {
        let mice = kernel.parts_of_type("mouse").into_iter().map(|name| (name, MousePad::default()));
        let sticks = kernel.parts_of_type("joystick").into_iter().filter_map(|name| {
            let part = kernel.component(&name).and_then(|c| c.as_any());
            let kind = part.and_then(|p| p.downcast_ref::<Joystick>())?.kind();
            Some(Stick { name, kind, state: PadState::default(), sent: None })
        });
        Pads {
            mice: mice.collect(),
            sticks: sticks.collect(),
            hidden: false,
            gamepads: GamePads::default(),
            chosen: 0,
        }
    }

    pub fn has_joystick(&self) -> bool {
        !self.sticks.is_empty()
    }

    /// The machine started again: its joysticks have not been told anything.
    pub fn power_on(&mut self) {
        for stick in &mut self.sticks {
            stick.sent = None;
        }
        for (_, pad) in &mut self.mice {
            *pad = MousePad::default();
        }
    }

    /// Tells the user that the keyboard plays joystick `i`, and with which
    /// keys if its pad does not say.
    pub fn hint(&self, i: usize) -> Option<String> {
        let stick = self.sticks.get(i)?;
        let mut hint = match self.sticks.len() {
            1 => "The keyboard plays the joystick.".to_string(),
            _ => format!("The keyboard plays joystick {}.", stick.name),
        };
        if self.hidden {
            hint = format!("{hint} {}", keys_hint(stick.kind));
        }
        Some(hint)
    }

    /// The button in the menu bar that puts the pads away and back.
    pub fn menu(&mut self, ui: &mut egui::Ui) {
        let label = match (self.sticks.is_empty(), self.mice.is_empty()) {
            (true, true) => return,
            (false, true) => "Joystick",
            (true, false) => "Mouse",
            (false, false) => "Joystick and mouse",
        };
        let mut shown = !self.hidden;
        ui.toggle_value(&mut shown, label).on_hover_text("Show or hide the pads at the bottom");
        self.hidden = !shown;
    }

    /// Shows the pads and does to the parts what is done on them. The
    /// keyboard plays joystick `playing`. Gives the joystick clicked, which
    /// it should play from now on.
    pub fn show<C: Code>(
        &mut self,
        ui: &mut egui::Ui,
        shared: &parking_lot::Mutex<Shared<C>>,
        playing: Option<usize>,
    ) -> Option<usize> {
        if self.mice.is_empty() && self.sticks.is_empty() {
            return None;
        }
        if !self.sticks.is_empty() {
            self.gamepads.read(ui.ctx());
        }
        self.chosen = playing.unwrap_or(self.chosen);
        let mut clicked = None;
        let mut moved = Vec::new();
        if self.hidden {
            for (i, stick) in self.sticks.iter_mut().enumerate() {
                stick.state = self.gamepads.playing(i, self.chosen).unwrap_or_default();
                if playing == Some(i) {
                    stick.state = both(stick.state, ui.input(keys_held));
                }
            }
        } else {
            egui::Panel::bottom("pads").show(ui, |ui| {
                egui::ScrollArea::horizontal().content_margin(1.0).show(ui, |ui| {
                    ui.horizontal_top(|ui| {
                        let named = self.mice.len() + self.sticks.len() > 1;
                        for (i, stick) in self.sticks.iter_mut().enumerate() {
                            ui.push_id(("joystick", i), |ui| {
                                ui.vertical(|ui| {
                                    if named {
                                        ui.strong(&stick.name);
                                    }
                                    let gamepad = self.gamepads.playing(i, self.chosen);
                                    let (state, pressed) =
                                        joystick_pad(ui, stick.kind, Some(playing == Some(i)), gamepad);
                                    stick.state = state;
                                    if pressed {
                                        clicked = Some(i);
                                    }
                                });
                            });
                        }
                        for (i, (name, pad)) in self.mice.iter_mut().enumerate() {
                            ui.push_id(("mouse", i), |ui| {
                                ui.vertical(|ui| {
                                    if named {
                                        ui.strong(&*name);
                                    }
                                    moved.extend(pad.show(ui).map(|change| (i, change)));
                                });
                            });
                        }
                    });
                });
            });
        }
        if moved.is_empty() && self.sticks.iter().all(|s| s.sent == Some(s.state)) {
            return clicked;
        }
        let mut s = shared.lock();
        for (i, change) in moved {
            operate(&mut s, &self.mice[i].0, |mouse: &mut Mouse| change.apply(mouse));
        }
        for stick in self.sticks.iter_mut().filter(|s| s.sent != Some(s.state)) {
            operate(&mut s, &stick.name, |part: &mut Joystick| part.set(stick.state));
            stick.sent = Some(stick.state);
        }
        clicked
    }
}

/// Does `action` to the part `name`, and wakes it.
fn operate<C: Code, P: 'static>(s: &mut Shared<C>, name: &str, action: impl FnOnce(&mut P)) {
    let part = s.kernel.component_mut(name).and_then(|c| c.as_any_mut());
    if let Some(part) = part.and_then(|p| p.downcast_mut::<P>()) {
        action(part);
    }
    if let Err(e) = s.kernel.wake_part(name) {
        s.error = Some(e.to_string());
    }
}
