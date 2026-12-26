//! The buttons of a cassette deck, in the editor and in a compiled
//! program's window.

use dls_core::{SEC, Time};
use dls_parts::io::Deck;
use dls_parts::io::cassette::{Button, Press};
use eframe::egui;

use crate::saves::{SlotAction, SlotStatus};
use crate::slots::SlotMenus;

/// A cassette deck as its buttons show it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeckStatus {
    pub button: Button,
    pub turns: bool,
    /// Where the tape is, from its start.
    pub position: Time,
    /// How long the sound on it is; `None` without a tape.
    pub length: Option<Time>,
    pub write_protected: bool,
}

impl DeckStatus {
    /// How `deck` is at `now`.
    pub fn of(deck: &Deck, now: Time) -> DeckStatus {
        DeckStatus {
            button: deck.button(),
            turns: deck.turns(),
            position: deck.position(now),
            length: deck.tape().map(|t| t.length()),
            write_protected: deck.tape().is_some_and(|t| t.write_protected),
        }
    }

    /// Shows the tape, the buttons and what the deck is doing; gives what
    /// was asked of it. `slot` is the deck's, whose tapes `menus` picks.
    pub fn show(&self, ui: &mut egui::Ui, slot: Option<&SlotStatus>, menus: &SlotMenus) -> Option<Asked> {
        let mut asked = None;
        if let Some(slot) = slot {
            ui.horizontal(|ui| {
                match slot.holds {
                    Some(tape) => ui.label("Tape:").union(ui.strong(tape)),
                    None => ui.weak("No tape in the deck"),
                };
                if ui.button("Insert tape…").on_hover_text("A WAV file, which is not changed").clicked() {
                    menus.pick(slot, ui.ctx());
                }
                if !slot.is_own && ui.button(format!("Insert {}", slot.own)).clicked() {
                    asked = Some(Asked::Slot(SlotAction::InsertOwn));
                }
                if slot.holds.is_some() && ui.button("Eject").clicked() {
                    asked = Some(Asked::Slot(SlotAction::Eject));
                }
            });
        }
        let Some(length) = self.length else { return asked };
        ui.horizontal(|ui| {
            for (button, name, hint) in [
                (Button::Record, "Record", "Records over what is on the tape from here on"),
                (Button::Play, "Play", "Stops where the sound on the tape ends"),
                (Button::Stop, "Stop", "Leaves the tape where it is"),
            ] {
                let can = match button {
                    Button::Record => !self.write_protected,
                    Button::Play => length > 0,
                    Button::Stop => true,
                };
                let why = if button == Button::Play {
                    "Nothing is recorded on the tape yet"
                } else {
                    "The tape is write-protected"
                };
                let label = egui::Button::selectable(self.button == button, name);
                let shown = ui.add_enabled(can, label).on_hover_text(hint);
                if shown.on_disabled_hover_text(why).clicked() {
                    asked = Some(Asked::Press(Press::Button(button)));
                }
            }
            let rewind = ui.add_enabled(self.position > 0, egui::Button::new("Rewind"));
            if rewind.on_hover_text("To the start of the tape").clicked() {
                asked = Some(Asked::Press(Press::Wind(0)));
            }
            let length = length.max(self.position) as f64 / SEC as f64;
            if length > 0.0 {
                let mut at = self.position as f64 / SEC as f64;
                let slider = egui::Slider::new(&mut at, 0.0..=length).show_value(false);
                if ui.add(slider).on_hover_text("Winds the tape").changed() {
                    asked = Some(Asked::Press(Press::Wind((at * SEC as f64) as Time)));
                }
                ui.monospace(format!("{} / {}", clock(at), clock(length)));
            }
        });
        ui.weak(self.doing(length));
        asked
    }

    /// What the deck does, or waits for, with a tape of `length` in it.
    fn doing(&self, length: Time) -> &'static str {
        match (self.button, self.turns) {
            (Button::Record, true) => "Recording",
            (Button::Play, true) => "Playing",
            (Button::Record, false) => "Ready to record: the tape starts when the circuit runs the motor",
            (Button::Play, false) => "Ready to play: the tape starts when the circuit runs the motor",
            (Button::Stop, _) if length == 0 => {
                "Nothing is recorded yet: press Record, then save from the circuit"
            }
            (Button::Stop, _) if self.position >= length => "At the end: rewind to play it",
            (Button::Stop, _) => "Stopped",
        }
    }
}

/// What the user asked of a deck.
pub enum Asked {
    Press(Press),
    /// To change its tape.
    Slot(SlotAction),
}

/// Seconds as a tape counter shows them.
fn clock(seconds: f64) -> String {
    let s = seconds as u64;
    format!("{}:{:02}", s / 60, s % 60)
}
