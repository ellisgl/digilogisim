//! Looking inside a subcircuit while the circuit runs: its schematic in
//! place of the circuit's, with the values of the instance picked. It is
//! only for looking; the simulation, the front panel and saving stay with
//! the circuit that is open.

use std::collections::BTreeSet;
use std::path::PathBuf;

use dls_core::Value;
use dls_format::PartKind;
use eframe::egui;

use super::EditorApp;
use super::edit::{EditState, Hit};
use crate::canvas::{View, document_bounds};
use crate::model::Document;
use crate::symbol::Placed;

/// One subcircuit looked into.
pub(super) struct Level {
    /// The part's name in the circuit around it.
    instance: String,
    /// Its circuit, with the instance's parameters.
    doc: Document,
    /// The file it is read from.
    path: PathBuf,
    /// The view of the circuit around it, to go back to.
    around: View,
}

impl EditorApp {
    /// The circuit on the schematic: the one open, or the subcircuit
    /// looked into.
    pub(super) fn shown(&self) -> &Document {
        self.inside.last().map_or(&self.doc, |level| &level.doc)
    }

    /// What the simulation calls the part or net `name` of the circuit
    /// shown: `cpu/alu/carry`.
    pub(super) fn full_name(&self, name: &str) -> String {
        let mut full = String::new();
        for level in &self.inside {
            full.push_str(&level.instance);
            full.push('/');
        }
        full + name
    }

    /// The names of the subcircuits looked into, from the outside in.
    pub fn inside(&self) -> impl Iterator<Item = &str> {
        self.inside.iter().map(|level| level.instance.as_str())
    }

    /// The value the part `name` of the circuit shown has.
    pub(super) fn shown_value(&self, name: &str) -> Option<Value> {
        match self.inside.is_empty() {
            true => self.session.part_value(self.doc.file(), name),
            false => self.session.inner_value(self.shown().file(), &self.full_name(""), name),
        }
    }

    /// True if the part `name` is a subcircuit.
    fn is_subcircuit(&self, name: &str) -> bool {
        self.shown().part(name).is_some_and(|e| matches!(e.kind, PartKind::Subcircuit { .. }))
    }

    /// The selected part, if it is one subcircuit.
    fn selected_subcircuit(&self) -> Option<String> {
        let mut names = self.edit.selection.iter();
        let (name, None) = (names.next()?, names.next()) else { return None };
        (!self.panel && self.is_subcircuit(name)).then(|| name.clone())
    }

    /// Shows the inside of the subcircuit `name` of the circuit shown.
    /// Returns false, saying why, if that cannot be.
    pub fn look_inside(&mut self, name: &str) -> bool {
        if self.panel || !self.is_subcircuit(name) {
            return false;
        }
        let file = match self.shown().file().inside(name) {
            Ok(file) => file,
            Err(e) => {
                self.set_error(format!("{name}: {e}"));
                return false;
            }
        };
        let around = self.shown().file();
        let Some(PartKind::Subcircuit { path, .. }) = around.parts.get(name).map(|e| &e.kind) else {
            return false;
        };
        let path = around.base_dir.clone().unwrap_or_else(|| ".".into()).join(path);
        self.inside.push(Level {
            instance: name.to_string(),
            doc: Document::from_file(file),
            path,
            around: self.view,
        });
        self.clear_edit_state();
        if let Some((min, max)) = document_bounds(self.shown()) {
            self.view.fit(self.canvas_rect, min, max);
        }
        self.set_status(format!("Inside {}", self.inside().collect::<Vec<_>>().join(" > ")));
        true
    }

    /// Goes back out, until `depth` subcircuits are looked into; the last
    /// one left is selected.
    pub(super) fn go_out_to(&mut self, depth: usize) {
        let mut left = None;
        while self.inside.len() > depth {
            left = self.inside.pop();
        }
        if let Some(level) = left {
            self.clear_edit_state();
            self.view = level.around;
            self.edit.selection = BTreeSet::from([level.instance]);
            self.set_status("Back outside");
        }
    }

    /// Nothing selected, as the names are those of another circuit now.
    /// What was copied stays.
    fn clear_edit_state(&mut self) {
        let clipboard = self.edit.clipboard.take();
        self.edit = EditState { clipboard, ..Default::default() };
        // What the fields hold is the other circuit's too.
        self.props = Default::default();
    }

    /// Enter goes into the selected subcircuit or memory, and Backspace out
    /// again.
    /// Returns true if that is what the keys did.
    pub(super) fn inside_keys(&mut self, ctx: &egui::Context) -> bool {
        let (enter, back) =
            ctx.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Backspace)));
        if enter
            && self.edit.placing.is_none()
            && self.edit.placing_drawing.is_none()
            && let Some(name) = self.selected_subcircuit()
        {
            return self.look_inside(&name);
        }
        if enter
            && self.edit.placing.is_none()
            && self.edit.placing_drawing.is_none()
            && let Some(name) = self.selected_memory()
        {
            self.show_memory(&name);
            return true;
        }
        if back && !self.inside.is_empty() {
            self.go_out_to(self.inside.len() - 1);
            return true;
        }
        false
    }

    /// The pointer in a subcircuit: a click selects, a double click goes
    /// deeper.
    pub(super) fn inside_input(&mut self, response: &egui::Response, canvas: egui::Rect) {
        let pointer = response.hover_pos().or(response.interact_pointer_pos());
        let hit = pointer.map(|p| self.hit_test(canvas, p));
        self.edit.hovered_pin = match &hit {
            Some(Hit::Pin(pin, _)) => Some(pin.clone()),
            _ => None,
        };
        let Some(hit) = hit else { return };
        if response.double_clicked()
            && let Hit::Part(name) = &hit
            && self.is_subcircuit(name)
        {
            self.look_inside(name);
        } else if response.double_clicked()
            && let Hit::Part(name) = &hit
            && self.is_memory(name)
        {
            self.show_memory(name);
        } else if response.clicked() {
            self.edit.selection.clear();
            self.edit.drawings.clear();
            self.edit.selected_wire = None;
            self.edit.net = None;
            match hit {
                Hit::Part(name) => _ = self.edit.selection.insert(name),
                // The wire's whole net: there are no corners to move here.
                Hit::Wire(pin) | Hit::Corner(pin, _) | Hit::Pin(pin, _) => {
                    self.edit.net = self.shown().net_of(&pin).map(str::to_string);
                }
                Hit::Drawing(_) | Hit::Nothing => {}
            }
        }
    }

    /// A double click on a subcircuit or memory of the open circuit, with either
    /// tool. Returns true if it was one. With `sockets`, a click on a memory
    /// in a socket already opens the socket's window, and that is all it does.
    pub(super) fn inside_double_click(
        &mut self,
        response: &egui::Response,
        canvas: egui::Rect,
        sockets: bool,
    ) -> bool {
        if !response.double_clicked() || self.panel {
            return false;
        }
        let Some(p) = response.interact_pointer_pos() else { return false };
        match self.hit_test(canvas, p) {
            Hit::Part(name) if self.is_subcircuit(&name) => self.look_inside(&name),
            Hit::Part(name) if self.is_memory(&name) && !(sockets && self.is_socket(&name)) => {
                self.show_memory(&name);
                true
            }
            _ => false,
        }
    }

    /// Where the circuit shown is in the one open, each step a button that
    /// goes back there.
    pub(super) fn inside_bar(&mut self, ui: &mut egui::Ui) {
        let mut go = None;
        ui.horizontal_wrapped(|ui| {
            if ui.button("Back outside").on_hover_text("One step out (Backspace)").clicked() {
                go = Some(self.inside.len() - 1);
            }
            ui.separator();
            if ui.link(self.doc.file().name.clone()).clicked() {
                go = Some(0);
            }
            for (i, level) in self.inside.iter().enumerate() {
                ui.label(">");
                if i + 1 == self.inside.len() {
                    ui.strong(&level.instance);
                } else if ui.link(&level.instance).clicked() {
                    go = Some(i + 1);
                }
            }
            ui.separator();
            ui.weak("Only to look at. The circuit runs as it does outside.");
        });
        if let Some(depth) = go {
            self.go_out_to(depth);
        }
    }

    /// Properties of the subcircuit looked into: its file, and the selected
    /// part with the values on its pins.
    pub(super) fn inside_properties(&mut self, ui: &mut egui::Ui) {
        let Some(level) = self.inside.last() else { return };
        ui.label(format!("Inside {}, the circuit {}", level.instance, level.doc.file().name));
        let path = level.path.clone();
        if ui
            .button("Open subcircuit")
            .on_hover_text("Close the circuit that is open, and edit this one")
            .clicked()
        {
            self.request(super::Pending::Open(Some(path)));
            return;
        }
        let mut names = self.edit.selection.iter();
        let (Some(name), None) = (names.next(), names.next()) else { return };
        let Some(entry) = self.shown().part(name) else { return };
        ui.separator();
        ui.strong(name);
        ui.label(format!("Type: {}", super::props::type_label(&entry.kind)));
        if let PartKind::Chip { name, .. } = &entry.kind {
            ui.label(name);
        }
        if let Some(value) = self.shown_value(name) {
            ui.label(format!("Shows {value}"));
        }
        egui::Grid::new("inside pins").num_columns(3).show(ui, |ui| {
            for pin in &Placed::of(entry).symbol.pins {
                ui.label(&pin.name);
                let net = entry.pins.get(&pin.name);
                ui.label(net.map_or("-", |n| n.as_str()));
                let value = net.and_then(|n| self.session.net_value(&self.full_name(n)));
                ui.label(value.map(|v| v.to_string()).unwrap_or_default());
                ui.end_row();
            }
        });
    }

    /// The button that looks inside the selected subcircuit, also while the
    /// circuit runs.
    pub(super) fn inside_button(&mut self, ui: &mut egui::Ui) {
        let Some(name) = self.selected_subcircuit() else { return };
        if ui
            .button("Look inside")
            .on_hover_text("See its circuit at work, without opening it (double click, or Enter)")
            .clicked()
        {
            self.look_inside(&name);
        }
    }
}
