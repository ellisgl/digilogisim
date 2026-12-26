//! The buttons of a cassette deck, in the editor and in a compiled
//! program's window, and its keys on a front panel.

use dls_core::{SEC, Time};
use dls_parts::io::Deck;
use dls_parts::io::cassette::{Button, Press};
use eframe::egui;

use crate::saves::{BLANK_TAPE, SlotAction, SlotStatus};
use crate::slots::BLANK_HINT;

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
    /// was asked of it. `slot` is the deck's.
    pub fn show(&self, ui: &mut egui::Ui, slot: Option<&SlotStatus>) -> Option<Asked> {
        let mut asked = None;
        if let Some(slot) = slot {
            ui.horizontal(|ui| {
                match &slot.holds {
                    Some(tape) => ui.label("Tape:").union(ui.strong(&**tape)),
                    None => ui.weak("No tape in the deck"),
                };
                if ui.button("Insert tape…").on_hover_text("A WAV file, which is not changed").clicked() {
                    asked = Some(Asked::Pick);
                }
                if !slot.is_own
                    && slot.own != BLANK_TAPE
                    && ui.button(format!("Insert {}", slot.own)).clicked()
                {
                    asked = Some(Asked::Slot(SlotAction::InsertOwn));
                }
                if self.length != Some(0) {
                    let blank = ui.button("Insert blank tape").on_hover_text(BLANK_HINT);
                    if blank.clicked() {
                        asked = Some(Asked::Slot(SlotAction::InsertBlank));
                    }
                }
                if self.length > Some(0) {
                    let save =
                        ui.add_enabled(self.button != Button::Record, egui::Button::new("Save tape as…"));
                    let save =
                        save.on_hover_text("Writes the whole tape to a WAV file with a name you choose");
                    if save.on_disabled_hover_text("Press Stop first").clicked() {
                        asked = Some(Asked::Save);
                    }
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
        if let Some(file) = slot.and_then(|s| s.kept_in.as_ref()) {
            ui.weak(if cfg!(target_arch = "wasm32") {
                "What you record is kept in this browser".to_string()
            } else {
                format!("What you record is kept in {file}, beside the circuit")
            });
        }
        asked
    }

    /// The same in a word or two, for a front panel.
    pub fn doing_shortly(&self) -> &'static str {
        match (self.button, self.turns) {
            (Button::Record, true) => "RECORDING",
            (Button::Play, true) => "PLAYING",
            (Button::Stop, _) => "",
            (_, false) => "WAITING FOR MOTOR",
        }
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
#[derive(Debug)]
pub enum Asked {
    Press(Press),
    /// To pick another tape for it.
    Pick,
    /// To write its tape to a file with a name.
    Save,
    /// To change its tape.
    Slot(SlotAction),
}

/// The size of a deck on a front panel, in grid units: bigger than on the
/// schematic, for its tape and its keys.
pub const PANEL_SIZE: (i32, i32) = (20, 9);

/// Where the tape is on a front panel, and where the keys are below it.
pub const TAPE: (f32, f32, f32, f32) = (0.6, 0.6, 19.4, 6.0);
const KEYS: (f32, f32, f32, f32) = (0.6, 6.5, 19.4, 8.5);

/// A key of a deck on a front panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Record,
    Play,
    Rewind,
    Stop,
    /// Takes the tape out, or asks for one to put in.
    Eject,
}

impl Key {
    pub const ALL: [Key; 5] = [Key::Record, Key::Play, Key::Rewind, Key::Stop, Key::Eject];

    /// Where key `i` of [`Key::ALL`] is, as `(x0, y0, x1, y1)`.
    pub fn place(i: usize) -> (f32, f32, f32, f32) {
        let (x0, y0, x1, y1) = KEYS;
        let pitch = (x1 - x0) / Key::ALL.len() as f32;
        (x0 + i as f32 * pitch, y0, x0 + (i + 1) as f32 * pitch, y1)
    }

    /// The key at a point of the deck. The space for the tape is one to
    /// put a tape in while it is empty.
    pub fn at(x: f32, y: f32, status: &DeckStatus) -> Option<Key> {
        let within = |(x0, y0, x1, y1): (f32, f32, f32, f32)| x >= x0 && x < x1 && y >= y0 && y < y1;
        if status.length.is_none() && within(TAPE) {
            return Some(Key::Eject);
        }
        (0..Key::ALL.len()).find(|&i| within(Key::place(i))).map(|i| Key::ALL[i])
    }

    /// What is written on it.
    pub fn label(self, status: &DeckStatus) -> &'static str {
        match self {
            Key::Record => "REC",
            Key::Play => "PLAY",
            Key::Rewind => "REW",
            Key::Stop => "STOP",
            Key::Eject if status.length.is_none() => "INSERT",
            Key::Eject => "EJECT",
        }
    }

    /// Whether it stays down.
    pub fn is_down(self, status: &DeckStatus) -> bool {
        matches!((self, status.button), (Key::Record, Button::Record) | (Key::Play, Button::Play))
    }

    /// What pressing it does, if anything.
    pub fn asks(self, status: &DeckStatus) -> Option<Asked> {
        let Some(length) = status.length else { return (self == Key::Eject).then_some(Asked::Pick) };
        Some(match self {
            Key::Record if status.write_protected => return None,
            Key::Play if length == 0 => return None,
            Key::Record => Asked::Press(Press::Button(Button::Record)),
            Key::Play => Asked::Press(Press::Button(Button::Play)),
            Key::Rewind => Asked::Press(Press::Wind(0)),
            Key::Stop => Asked::Press(Press::Button(Button::Stop)),
            Key::Eject => Asked::Slot(SlotAction::Eject),
        })
    }
}

/// Seconds as a tape counter shows them.
pub fn clock(seconds: f64) -> String {
    let s = seconds as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keys_on_a_panel_do_what_they_say() {
        let empty = DeckStatus {
            button: Button::Stop,
            turns: false,
            position: 0,
            length: None,
            write_protected: false,
        };
        let press = |status: &DeckStatus, i: usize| {
            let (x0, y0, x1, y1) = Key::place(i);
            Key::at((x0 + x1) / 2.0, (y0 + y1) / 2.0, status).unwrap().asks(status)
        };
        assert!(matches!(press(&empty, 4), Some(Asked::Pick)));
        assert!(press(&empty, 0).is_none(), "nothing to record on");
        assert_eq!(Key::at(10.0, 3.0, &empty), Some(Key::Eject), "where the tape goes");
        let blank = DeckStatus { length: Some(0), ..empty };
        assert!(matches!(press(&blank, 0), Some(Asked::Press(Press::Button(Button::Record)))));
        assert!(press(&blank, 1).is_none(), "nothing to play");
        assert!(matches!(press(&blank, 4), Some(Asked::Slot(SlotAction::Eject))));
        assert_eq!(Key::at(10.0, 3.0, &blank), None);
        let protected = DeckStatus { length: Some(SEC), write_protected: true, ..empty };
        assert!(press(&protected, 0).is_none());
        assert!(matches!(press(&protected, 1), Some(Asked::Press(Press::Button(Button::Play)))));
        assert!(matches!(press(&protected, 2), Some(Asked::Press(Press::Wind(0)))));
    }
}
