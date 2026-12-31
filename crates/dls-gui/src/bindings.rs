//! Keys and game pad buttons that work the buttons and switches of a front
//! panel, whatever runs the circuit.
//!
//! Which they are is in the circuit's file, with the part's place on the
//! panel ([`PanelPart::key`] and [`PanelPart::pad`]). A push button is held
//! down with its key; a switch flips when its key goes down. The switches of
//! a row and the keys of a keypad each have their own ([`PanelPart::keys`]).

use dls_format::symbol::{SwitchRow, keypad_labels};
use dls_format::{PadButton, PanelPart, PartEntry, PartKind};
use dls_parts::io::joystick::PadState;
use eframe::egui::{self, Key};

use crate::model::Document;
use crate::panel::{input_width, is_keypad};

/// True for a part one key can work: a button, or a switch that a click
/// flips or counts up.
pub fn bindable(entry: &PartEntry) -> bool {
    input_width(&entry.kind).is_some() && places(entry).is_empty()
}

/// The switches of a row, or the keys of a keypad, that can each have a key,
/// from the left and the top: the number [`PanelPart::keys`] has for each,
/// and its name. None for any other part.
pub fn places(entry: &PartEntry) -> Vec<(u32, String)> {
    if let PartKind::Chip { params, .. } = &entry.kind
        && is_keypad(&entry.kind)
    {
        return (0..).zip(keypad_labels(params)).collect();
    }
    let bits = SwitchRow::of(entry).filter(|_| input_width(&entry.kind).is_some()).map_or(1, |row| row.bits);
    match bits {
        0 | 1 => Vec::new(),
        _ => (0..bits).rev().map(|bit| (bit, format!("Bit {bit}"))).collect(),
    }
}

/// What to show beside the label of `entry`, which is `part` on the panel:
/// its key, or its game pad button if it has none; for a row of switches the
/// key of each, from the left. A keypad's are on its keys.
pub fn shown(entry: &PartEntry, part: &PanelPart) -> Option<String> {
    let places = places(entry);
    if !places.is_empty() {
        let keys = places.iter().map(|(place, _)| part.keys.get(place).map_or("-", |key| key));
        let any = !is_keypad(&entry.kind) && places.iter().any(|(place, _)| part.keys.contains_key(place));
        return any.then(|| keys.collect::<Vec<_>>().join(" "));
    }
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

/// What a key works: a part, and which of its switches or keys if it has
/// several.
pub type Worked = (String, Option<u32>);

/// What works something on a panel.
struct Bound {
    what: Worked,
    key: Option<Key>,
    pad: Option<PadButton>,
}

/// What on the panel of `doc` a key or pad button can work.
fn bound(doc: &Document) -> Vec<Bound> {
    let mut out = Vec::new();
    for (name, part) in doc.file().panel.iter().flat_map(|panel| &panel.parts) {
        if part.key.is_none() && part.pad.is_none() && part.keys.is_empty() {
            continue;
        }
        let Some(entry) = doc.part(name) else { continue };
        if bindable(entry) {
            let key = part.key.as_deref().and_then(Key::from_name);
            out.push(Bound { what: (name.clone(), None), key, pad: part.pad });
        }
        for (place, _) in places(entry) {
            if let Some(key) = part.keys.get(&place).and_then(|key| Key::from_name(key)) {
                out.push(Bound { what: (name.clone(), Some(place)), key: Some(key), pad: None });
            }
        }
    }
    out
}

/// True if a part on the panel has a key.
pub fn has_keys(doc: &Document) -> bool {
    bound(doc).iter().any(|b| b.key.is_some())
}

/// True if a part on the panel has a game pad button.
pub fn has_pads(doc: &Document) -> bool {
    bound(doc).iter().any(|b| b.pad.is_some())
}

/// What has its key or pad button down, in the order they went down.
#[derive(Default)]
pub struct Bindings {
    down: Vec<Worked>,
}

impl Bindings {
    /// What had its key or pad button go down (true) or up since the last
    /// call. `keys` if the keyboard is theirs now; `pad` is what is held on
    /// the game pads. A key that works something does nothing else: its
    /// press is taken out of the input.
    pub fn changes(
        &mut self,
        doc: &Document,
        ctx: &egui::Context,
        keys: bool,
        pad: PadState,
    ) -> Vec<(Worked, bool)> {
        let mut taken = Vec::new();
        let mut went_down: Vec<Worked> = ctx.input(|i| {
            // With Ctrl or the like held it is a shortcut.
            let keys = keys && !(i.modifiers.ctrl || i.modifiers.alt || i.modifiers.command);
            let down = bound(doc).into_iter().filter(|b| {
                let key = b.key.filter(|_| keys);
                taken.extend(key);
                // One that went down and up since the last picture counts.
                key.is_some_and(|key| i.key_down(key) || i.key_pressed(key))
                    || b.pad.is_some_and(|button| holds(&pad, button))
            });
            down.map(|b| b.what).collect()
        });
        if !taken.is_empty() {
            ctx.input_mut(|i| {
                i.events.retain(|e| !matches!(e, egui::Event::Key { key, .. } if taken.contains(key)));
            });
        }
        let (still, went_up): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.down).into_iter().partition(|what| went_down.contains(what));
        went_down.retain(|what| !still.contains(what));
        let up = went_up.into_iter().map(|what| (what, false));
        let changes = up.chain(went_down.iter().map(|what| (what.clone(), true))).collect();
        self.down = still;
        self.down.extend(went_down);
        changes
    }

    /// The key of keypad `name` held down: only one can be, the last
    /// pressed of those whose keys are down.
    pub fn held(&self, name: &str) -> Option<usize> {
        self.down.iter().rev().find(|(n, _)| n == name).and_then(|(_, place)| place.map(|p| p as usize))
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
    fn a_row_of_switches_and_a_keypad_have_a_key_for_each() {
        let entry = |text: &str| -> PartEntry {
            let file = format!(
                r#"Circuit(format_version: 5, name: "t", nets: {{ "n": 4 }}, parts: {{ "p": ({text}, pins: {{ "out": "n" }}) }})"#
            );
            dls_format::CircuitFile::from_ron(&file).unwrap().parts["p"].clone()
        };
        assert!(bindable(&entry("kind: Input(width: 4)")));
        let row = entry("kind: Input(width: 4), style: Toggle");
        assert!(!bindable(&row));
        assert_eq!(places(&row)[0], (3, "Bit 3".into()), "the leftmost first");
        assert_eq!(places(&row).len(), 4);
        assert!(places(&entry("kind: Input(width: 1), style: Toggle")).is_empty());
        let pad = entry(r#"kind: Chip(name: "keypad")"#);
        assert!(!bindable(&pad));
        assert_eq!(places(&pad)[3], (3, "4".into()));
        assert_eq!(places(&pad).len(), 12);
        let part = |keys: &[(u32, &str)]| PanelPart {
            keys: keys.iter().map(|(at, key)| (*at, key.to_string())).collect(),
            ..Default::default()
        };
        assert_eq!(shown(&row, &part(&[(3, "Q"), (0, "R")])).as_deref(), Some("Q - - R"));
        assert_eq!(shown(&row, &part(&[(9, "Q")])), None, "no such switch");
        assert!(!bindable(&entry("kind: Constant(width: 4, value: \"0\")")));
    }
}
