//! Highlighting a whole net: every wire, pin and tunnel on it, whichever
//! of them was picked.

use std::collections::{BTreeMap, BTreeSet};

use dls_format::PartKind;
use eframe::egui;

use super::EditorApp;
use crate::canvas::Highlight;
use crate::model::PinRef;
use crate::symbol::{GridPos, Placed};

impl EditorApp {
    /// What to highlight: the net picked, or that of the selected wire or
    /// tunnel.
    pub(super) fn highlight(&self) -> Highlight {
        let mut lit = Highlight::default();
        if self.panel {
            return lit;
        }
        let Some(net) = self.picked_net() else { return lit };
        lit.nets = self.shown().joined_nets(net);
        for (name, entry) in &self.shown().file().parts {
            if !entry.pins.values().any(|net| lit.nets.contains(net)) {
                continue;
            }
            if matches!(entry.kind, PartKind::Tunnel { .. }) {
                lit.tunnels.insert(name.clone());
            }
            let placed = Placed::of(entry);
            let on = |pin: &str| entry.pins.get(pin).is_some_and(|net| lit.nets.contains(net));
            let pins = placed.symbol.pins.iter().filter(|p| on(&p.name)).map(|p| placed.pos + p.offset);
            lit.pins.extend(pins);
        }
        lit
    }

    fn picked_net(&self) -> Option<&str> {
        let wire = || self.shown().net_of(self.edit.selected_wire.as_ref()?);
        let tunnel = || {
            let mut names = self.edit.selection.iter();
            let (name, None) = (names.next()?, names.next()) else { return None };
            let entry = self.shown().part(name)?;
            matches!(entry.kind, PartKind::Tunnel { .. }).then(|| entry.pins.get("p").map(String::as_str))?
        };
        // A net can go while it is highlighted: by an undo, say.
        let picked = self.edit.net.as_deref().filter(|net| self.shown().file().nets.contains_key(*net));
        picked.or_else(wire).or_else(tunnel)
    }

    /// Every pin on `nets`, those of tunnels aside.
    fn pins_and_tunnels(&self, nets: &BTreeSet<String>) -> (Vec<PinRef>, BTreeSet<String>) {
        let (mut pins, mut labels) = (Vec::new(), BTreeSet::new());
        for (name, entry) in &self.shown().file().parts {
            for (pin, _) in entry.pins.iter().filter(|(_, net)| nets.contains(*net)) {
                match &entry.kind {
                    PartKind::Tunnel { label, .. } => _ = labels.insert(label.clone()),
                    _ => pins.push(PinRef::new(name, pin)),
                }
            }
        }
        (pins, labels)
    }

    /// The highlighted net in words, for the status bar and screen
    /// readers.
    pub(super) fn net_words(&self, net: &str) -> String {
        let (pins, labels) = self.pins_and_tunnels(&self.shown().joined_nets(net));
        let list = |names: Vec<String>| names.join(", ");
        let mut out = format!(
            "Net {net}{}, on {}",
            self.value_words(net),
            list(pins.iter().map(PinRef::to_string).collect())
        );
        if !labels.is_empty() {
            let s = if labels.len() == 1 { "" } else { "s" };
            out.push_str(&format!(", joined by tunnel{s} {}", list(labels.into_iter().collect())));
        }
        out
    }

    /// Highlights the net of the selected part's first connected pin, or
    /// of the one after the net highlighted now.
    pub(super) fn next_net(&mut self) {
        let mut names = self.edit.selection.iter();
        let (Some(name), None) = (names.next(), names.next()) else {
            self.set_status("Select one part to highlight its nets");
            return;
        };
        let Some(entry) = self.shown().part(name) else { return };
        // In the order its pins are drawn, each net once.
        let mut nets: Vec<String> = Vec::new();
        for pin in &Placed::of(entry).symbol.pins {
            if let Some(net) = entry.pins.get(&pin.name).filter(|net| !nets.contains(net)) {
                nets.push(net.clone());
            }
        }
        let at = self.edit.net.as_ref().and_then(|net| nets.iter().position(|n| n == net));
        match nets.get(at.map_or(0, |i| i + 1)).or(nets.first()).cloned() {
            Some(net) => {
                self.set_status(self.net_words(&net));
                self.edit.net = Some(net);
            }
            None => self.set_status(format!("{name} is not connected")),
        }
    }

    /// Selects the part `name`, and moves the view if it is out of sight.
    pub(super) fn go_to_part(&mut self, name: &str) {
        self.edit.selection = BTreeSet::from([name.to_string()]);
        self.edit.drawings.clear();
        self.edit.selected_wire = None;
        if let Some((x0, y0, x1, y1)) = self.shown().shown_box(name, self.panel) {
            self.show_area(egui::Rect::from_min_max(egui::pos2(x0, y0), egui::pos2(x1, y1)));
        }
    }

    /// Moves the view so that `area`, in grid units, is in the middle,
    /// unless all of it shows already. What does not fit is made to.
    pub(super) fn show_area(&mut self, area: egui::Rect) {
        let canvas = self.canvas_rect;
        let shown = egui::Rect::from_min_max(
            self.view.to_screen(canvas, area.min.x, area.min.y),
            self.view.to_screen(canvas, area.max.x, area.max.y),
        );
        if shown.width() > canvas.width() - 20.0 || shown.height() > canvas.height() - 20.0 {
            let grid = |p: egui::Pos2| GridPos::new(p.x.round() as i32, p.y.round() as i32);
            self.view.fit(canvas, grid(area.min), grid(area.max));
        } else if !canvas.shrink(10.0).contains_rect(shown)
            || self.find.covers.is_some_and(|window| window.contains(shown.center()))
        {
            self.view.offset += canvas.center() - shown.center();
        }
    }

    /// The color of a net's wires, on both sides of its tunnels.
    fn wire_color(&mut self, ui: &mut egui::Ui, net: &str) {
        let nets = self.doc.joined_nets(net);
        let was = nets.iter().find_map(|net| self.doc.file().wire_colors.get(net)).cloned();
        let mut color = was.clone();
        ui.add_enabled_ui(self.is_editable(), |ui| {
            ui.horizontal(|ui| {
                let label = ui.label("Wire color");
                egui::ComboBox::from_id_salt("wire color")
                    .selected_text(color.as_deref().unwrap_or("None"))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut color, None, "None");
                        for &c in super::drawings::COLORS {
                            ui.selectable_value(&mut color, Some(c.to_string()), c);
                        }
                    })
                    .response
                    .labelled_by(label.id)
                    .on_hover_text(
                        "A band of this color around the net's wires; the middle still shows the value. In the \
                         file, any name or #rrggbb",
                    );
            });
        });
        if color != was {
            self.doc.set_wire_color(&nets, color.as_deref());
        }
    }

    /// What is on the highlighted net, under Properties. Also while the
    /// circuit runs.
    pub(super) fn net_section(&mut self, ui: &mut egui::Ui) {
        if self.panel {
            return;
        }
        let Some(net) = self.picked_net().map(str::to_string) else { return };
        let (pins, labels) = self.pins_and_tunnels(&self.shown().joined_nets(&net));
        ui.separator();
        ui.strong(format!("Net {net}"));
        if self.session.sim().is_some()
            && let Some(value) = self.session.net_value(&self.full_name(&net))
        {
            ui.label(format!("Now {value}"));
        }
        if self.inside.is_empty() {
            self.wire_color(ui, &net);
        }
        for label in &labels {
            ui.label(format!("Tunnel {label}"));
        }
        let mut by_part: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for pin in &pins {
            by_part.entry(&pin.part).or_default().push(&pin.pin);
        }
        let mut go = None;
        for (part, pins) in &by_part {
            let link = ui.link(format!("{part}: {}", pins.join(", ")));
            if link.on_hover_text("Go to this part").clicked() {
                go = Some(part.to_string());
            }
        }
        if let Some(part) = go {
            self.go_to_part(&part);
            self.edit.net = Some(net);
        }
    }
}
