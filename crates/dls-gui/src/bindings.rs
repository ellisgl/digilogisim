//! Keys and game pad buttons that work the buttons and switches of a front
//! panel, whatever runs the circuit.
//!
//! Which they are is in the circuit's file, with the part's place on the
//! panel ([`PanelPart::key`] and [`PanelPart::pad`]). A push button is held
//! down with its key; a switch flips when its key goes down.

use std::collections::BTreeSet;

use dls_format::symbol::SwitchRow;
use dls_format::{PadButton, PanelPart, PartEntry};
use dls_parts::io::joystick::PadState;
use eframe::egui::{self, Key};

use crate::model::Document;
use crate::panel::input_width;

/// True for a part a key can work: a button, or a switch that a click
/// flips or counts up. A row of switches has one for each bit to click.
pub fn bindable(entry: &PartEntry) -> bool {
    input_width(&entry.kind).is_some() && SwitchRow::of(entry).is_none_or(|row| row.bits < 2)
}

/// The key a part has, if it is one there is.
fn key_of(part: &PanelPart) -> Option<Key> {
    part.key.as_deref().and_then(Key::from_name)
}

/// What to show of a part's key, or of its game pad button if it has none.
pub fn shown(part: &PanelPart) -> Option<String> {
    match (&part.key, part.pad) {
        (Some(key), _) => Some(key.clone()),
        (None, Some(pad)) => Some(format!("pad {}", pad.name())),
        (None, None) => None,
    }
}

/// Whether `button` is held in `pad`.
pub fn holds(pad: &PadState, button: PadButton) -> bool {
    match button {
        PadButton::Up => pad.up,
        PadButton::Down => pad.down,
        PadButton::Left => pad.left,
        PadButton::Right => pad.right,
        PadButton::A => pad.a,
        PadButton::B => pad.b,
        PadButton::X => pad.x,
        PadButton::Y => pad.y,
        PadButton::L => pad.l,
        PadButton::R => pad.r,
        PadButton::Start => pad.start,
        PadButton::Select => pad.select,
    }
}

/// The parts on the panel of `doc` that a key or pad button can work.
fn bound(doc: &Document) -> impl Iterator<Item = (&String, &PanelPart)> {
    let parts = doc.file().panel.iter().flat_map(|panel| &panel.parts);
    parts.filter(|(name, part)| {
        (part.key.is_some() || part.pad.is_some()) && doc.part(name).is_some_and(bindable)
    })
}

/// True if a part on the panel has a key.
pub fn has_keys(doc: &Document) -> bool {
    bound(doc).any(|(_, part)| part.key.is_some())
}

/// True if a part on the panel has a game pad button.
pub fn has_pads(doc: &Document) -> bool {
    bound(doc).any(|(_, part)| part.pad.is_some())
}

/// The parts whose key or pad button is down.
#[derive(Default)]
pub struct Bindings {
    down: BTreeSet<String>,
}

impl Bindings {
    /// The parts whose key or pad button went down (true) or up since the
    /// last call. `keys` if the keyboard is theirs now; `pad` is what is
    /// held on the game pads. A key that works a part does nothing else:
    /// its press is taken out of the input.
    pub fn changes(
        &mut self,
        doc: &Document,
        ctx: &egui::Context,
        keys: bool,
        pad: PadState,
    ) -> Vec<(String, bool)> {
        let mut taken = Vec::new();
        let down: BTreeSet<String> = ctx.input(|i| {
            // With Ctrl or the like held it is a shortcut.
            let keys = keys && !(i.modifiers.ctrl || i.modifiers.alt || i.modifiers.command);
            let parts = bound(doc).filter(|(_, part)| {
                let key = key_of(part).filter(|_| keys);
                taken.extend(key);
                // One that went down and up since the last picture counts.
                key.is_some_and(|key| i.key_down(key) || i.key_pressed(key))
                    || part.pad.is_some_and(|button| holds(&pad, button))
            });
            parts.map(|(name, _)| name.clone()).collect()
        });
        if !taken.is_empty() {
            ctx.input_mut(|i| {
                i.events.retain(|e| !matches!(e, egui::Event::Key { key, .. } if taken.contains(key)));
            });
        }
        let up = self.down.difference(&down).map(|name| (name.clone(), false));
        let changes = up.chain(down.difference(&self.down).map(|name| (name.clone(), true))).collect();
        self.down = down;
        changes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_is_found_by_the_name_it_is_saved_under() {
        for &key in Key::ALL {
            assert_eq!(Key::from_name(key.name()), Some(key));
        }
    }

    #[test]
    fn a_row_of_switches_has_no_key() {
        let entry = |text: &str| -> PartEntry {
            let file = format!(
                r#"Circuit(format_version: 5, name: "t", nets: {{ "n": 4 }}, parts: {{ "p": ({text}, pins: {{ "out": "n" }}) }})"#
            );
            dls_format::CircuitFile::from_ron(&file).unwrap().parts["p"].clone()
        };
        assert!(bindable(&entry("kind: Input(width: 4)")));
        assert!(!bindable(&entry("kind: Input(width: 4), style: Toggle")));
        assert!(!bindable(&entry("kind: Constant(width: 4, value: \"0\")")));
    }
}
