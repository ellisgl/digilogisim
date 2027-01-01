//! The canvas in words, for screen readers: the circuit, the selected
//! parts and wires, what each pin connects to, and the values on them
//! while the circuit simulates.

use dls_format::{Corners, PartKind};

use super::EditorApp;
use crate::model::PinRef;
use crate::symbol::Placed;

/// What kind of part `kind` is, as the palette says it.
fn kind_words(kind: &PartKind) -> String {
    if let PartKind::Chip { name, .. } = kind {
        return match dls_format::library::chips().iter().find(|c| c.name == name.as_str()) {
            Some(chip) => format!("{} chip, {}", chip.name, chip.description),
            None => format!("{name} chip"),
        };
    }
    let same = |k: &PartKind| std::mem::discriminant(k) == std::mem::discriminant(kind);
    match super::edit::palette().iter().flat_map(|(_, entries)| entries).find(|e| same(&e.kind)) {
        Some(entry) if entry.help.is_empty() => entry.label.clone(),
        Some(entry) => format!("{}, {}", entry.label, entry.help),
        None => crate::model::kind_prefix(kind).to_string(),
    }
}

impl EditorApp {
    /// The pins on the net of `pin` other than itself, as `part.pin`.
    fn others_on(&self, net: &str, pin: &PinRef) -> Vec<String> {
        self.shown().pins_on(net).into_iter().filter(|p| p != pin).map(|p| p.to_string()).collect()
    }

    /// The value on `net` while simulating, as `, now 1`.
    pub(super) fn value_words(&self, net: &str) -> String {
        match self.session.net_value(&self.full_name(net)) {
            Some(v) if self.session.sim().is_some() => format!(", now {v}"),
            _ => String::new(),
        }
    }

    /// One part: its name and kind.
    pub(super) fn part_summary(&self, name: &str) -> String {
        match self.shown().part(name) {
            Some(entry) => format!("{name}, {}", kind_words(&entry.kind)),
            None => name.to_string(),
        }
    }

    /// One part, and where each of its pins goes.
    fn part_words(&self, name: &str) -> String {
        let Some(entry) = self.shown().part(name) else { return name.to_string() };
        let mut out = format!("{}.", self.part_summary(name));
        if let Some(value) = self.shown_value(name) {
            out.push_str(&format!(" Shows {value}."));
        }
        for pin in &Placed::of(entry).symbol.pins {
            let pin_ref = PinRef::new(name, &pin.name);
            match entry.pins.get(&pin.name) {
                Some(net) => {
                    let others = self.others_on(net, &pin_ref);
                    out.push_str(&format!(
                        " Pin {} on net {net}{}, to {}.",
                        pin.name,
                        self.value_words(net),
                        others.join(", ")
                    ));
                }
                None => out.push_str(&format!(" Pin {} not connected.", pin.name)),
            }
        }
        out
    }

    /// One wire: its net, its ends, how it is drawn.
    fn wire_words(&self, sink: &PinRef) -> String {
        let Some(net) = self.shown().net_of(sink) else { return format!("Wire to {sink}") };
        // From the net's drivers (the pin it is drawn from), as routed.
        let flows = self.shown().file().tap_flows();
        let drives = |p: &PinRef| {
            let dir = self.shown().placed(&p.part).and_then(|pl| pl.symbol.pin(&p.pin).map(|g| g.dir));
            dir.is_some_and(|dir| crate::model::pin_drives(&flows, &p.part, &p.pin, dir))
        };
        let others: Vec<PinRef> = self.shown().pins_on(net).into_iter().filter(|p| p != sink).collect();
        let from: Vec<String> = match others.iter().filter(|p| drives(p)).collect::<Vec<_>>() {
            drivers if drivers.is_empty() => others.iter().take(1).map(PinRef::to_string).collect(),
            drivers => drivers.iter().map(|p| p.to_string()).collect(),
        };
        let mut out =
            format!("Wire of net {net}{}, from {} to {sink}", self.value_words(net), from.join(", "));
        let wire = self.shown().wire(sink).cloned().unwrap_or_default();
        if wire.via.is_some() {
            out.push_str(", drawn by hand");
        }
        match wire.corners {
            Corners::Square => {}
            Corners::Bevel => out.push_str(", with 45 degree corners"),
            Corners::Round => out.push_str(", with round corners"),
        }
        out.push('.');
        out
    }

    /// What the canvas shows, for a screen reader: the selection, or the
    /// whole circuit and how to move around it.
    pub fn describe(&self) -> String {
        if let Some(net) = self.edit.net.as_deref().filter(|_| self.edit.selection.is_empty()) {
            return format!("{}.", self.net_words(net));
        }
        if let Some(sink) = &self.edit.selected_wire {
            return self.wire_words(sink);
        }
        if self.edit.selection.is_empty() && !self.edit.drawings.is_empty() {
            let drawings = self.view_drawings();
            let what: Vec<String> = self
                .edit
                .drawings
                .iter()
                .filter_map(|&i| drawings.get(i))
                .map(super::drawings::words)
                .collect();
            return format!("Selected {}.", what.join(", "));
        }
        match self.edit.selection.len() {
            0 => {
                let f = self.shown().file();
                let shown = if self.panel { self.doc.layout(true).len() } else { f.parts.len() };
                let inside = if self.inside.is_empty() { "" } else { "The inside of a subcircuit, " };
                format!(
                    "{inside}{} with {shown} parts and {} nets. Press ] and [ to go from part to part, \
                     arrow keys to move the selected part, F1 for every key.",
                    f.name,
                    f.nets.len()
                )
            }
            1 => self.part_words(self.edit.selection.iter().next().unwrap()),
            n => {
                let names: Vec<&str> = self.edit.selection.iter().map(String::as_str).collect();
                format!("{n} parts selected: {}.", names.join(", "))
            }
        }
    }
}
