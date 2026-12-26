//! The buttons of a cassette deck, in the editor and in a compiled
//! program's window.

use dls_core::{SEC, Time};
use dls_parts::io::Deck;
use dls_parts::io::cassette::{Button, Press};
use eframe::egui;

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

    /// Shows the buttons and where the tape is; gives what was pressed.
    pub fn show(&self, ui: &mut egui::Ui) -> Option<Press> {
        let mut pressed = None;
        ui.horizontal(|ui| {
            let Some(length) = self.length else {
                ui.weak("There is no tape in the deck.");
                return;
            };
            if ui.button("Rewind").on_hover_text("To the start of the tape").clicked() {
                pressed = Some(Press::Wind(0));
            }
            for (button, name, hint) in [
                (Button::Record, "Record", "Records over what is on the tape from here on"),
                (Button::Play, "Play", "Stops where the sound on the tape ends"),
                (Button::Stop, "Stop", "Leaves the tape where it is"),
            ] {
                let can = button != Button::Record || !self.write_protected;
                let label = egui::Button::selectable(self.button == button, name);
                let shown = ui.add_enabled(can, label).on_hover_text(hint);
                if shown.on_disabled_hover_text("The tape is write-protected").clicked() {
                    pressed = Some(Press::Button(button));
                }
            }
            let length = length.max(self.position) as f64 / SEC as f64;
            let mut at = self.position as f64 / SEC as f64;
            let slider = egui::Slider::new(&mut at, 0.0..=length).show_value(false);
            if ui.add_enabled(length > 0.0, slider).on_hover_text("Winds the tape").changed() {
                pressed = Some(Press::Wind((at * SEC as f64) as Time));
            }
            ui.monospace(format!("{} / {}", clock(at), clock(length)));
            if self.button != Button::Stop && !self.turns {
                ui.weak("waiting for the motor");
            }
        });
        pressed
    }
}

/// Seconds as a tape counter shows them.
fn clock(seconds: f64) -> String {
    let s = seconds as u64;
    format!("{}:{:02}", s / 60, s % 60)
}
