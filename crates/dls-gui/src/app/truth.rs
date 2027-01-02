//! Simulation > Truth table: what the circuit, or the selected parts of it,
//! give for every combination of their inputs.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use dls_format::testbench::Column;
use dls_format::{PartKind, PortDir, TruthTable};
use eframe::egui::{self, RichText, TextStyle};

use super::EditorApp;
use crate::extract::{cut_out, is_light, is_switch};

/// A table that took longer than this to make is made again only when
/// asked for, so that editing stays smooth.
const QUICK: Duration = Duration::from_millis(50);

/// The window.
pub(super) struct Truth {
    /// The parts it is of; `None` for the whole circuit.
    parts: Option<BTreeSet<String>>,
    /// The circuit it was made from.
    revision: u64,
    took: Duration,
    table: Result<TruthTable, String>,
    /// For a selection, the net of the circuit that each port is on.
    nets: BTreeMap<String, String>,
}

fn is_port(kind: &PartKind, way: PortDir) -> bool {
    matches!(kind, PartKind::Port { dir, .. } if *dir == way)
}

/// How many characters wide each column is.
fn widths(table: &TruthTable) -> Vec<usize> {
    let digits = |c: &Column| if c.width == 1 { 1 } else { 2 + c.width.div_ceil(4) as usize };
    let mut widths: Vec<usize> =
        table.inputs.iter().chain(&table.outputs).map(|c| c.name.chars().count().max(digits(c))).collect();
    // (A bus that is not all known is written bit by bit.)
    for row in 0..table.rows.len() {
        for (i, cell) in table.cells(row).1.iter().enumerate() {
            let w = &mut widths[table.inputs.len() + i];
            *w = (*w).max(cell.chars().count());
        }
    }
    widths
}

/// A line of the table: the inputs' cells, a bar, and the outputs'.
fn line(inputs: &[String], outputs: &[String], widths: &[usize]) -> String {
    let cells = |cells: &[String], widths: &[usize]| {
        cells.iter().zip(widths).map(|(c, w)| format!("{c:>w$}")).collect::<Vec<_>>().join("  ")
    };
    let (a, b) = widths.split_at(inputs.len());
    format!("{}  |  {}", cells(inputs, a), cells(outputs, b))
}

fn names(columns: &[Column]) -> Vec<String> {
    columns.iter().map(|c| c.name.clone()).collect()
}

/// The table with tabs between its cells, as spreadsheets take it.
fn tabbed(table: &TruthTable) -> String {
    let mut text = [names(&table.inputs), names(&table.outputs)].concat().join("\t");
    for row in 0..table.rows.len() {
        let (inputs, outputs) = table.cells(row);
        text.push('\n');
        text.push_str(&[inputs, outputs].concat().join("\t"));
    }
    text
}

impl EditorApp {
    /// Opens the window, for the circuit or the `selection`.
    pub(super) fn show_truth_table(&mut self, selection: bool) {
        self.truth = Some(self.make_truth(selection.then(|| self.edit.selection.clone())));
    }

    fn make_truth(&self, parts: Option<BTreeSet<String>>) -> Truth {
        let start = Instant::now();
        let circuit = self.shown();
        let mut nets = BTreeMap::new();
        let table = match &parts {
            None => circuit.file().truth_table(),
            Some(parts) => cut_out(circuit.file(), parts).and_then(|(file, on)| {
                nets = on;
                if !file.parts.values().any(|e| is_switch(&e.kind) || is_port(&e.kind, PortDir::In)) {
                    return Err("nothing goes into the selected parts".into());
                }
                if !file.parts.values().any(|e| is_light(&e.kind) && !is_port(&e.kind, PortDir::In)) {
                    return Err("nothing comes out of the selected parts".into());
                }
                file.truth_table()
            }),
        };
        Truth { parts, revision: circuit.revision(), took: start.elapsed(), table, nets }
    }

    /// The row that the circuit is at now.
    fn truth_row(&self, truth: &Truth) -> Option<usize> {
        let table = truth.table.as_ref().ok()?;
        let values = table.inputs.iter().map(|c| match truth.nets.get(&c.name) {
            Some(net) => self.session.net_value(&self.full_name(net))?.to_u64(),
            None => self.shown_value(&c.name)?.to_u64(),
        });
        table.row_of(values).filter(|&row| row < table.rows.len())
    }

    pub(super) fn truth_window(&mut self, ctx: &egui::Context) {
        let Some(mut truth) = self.truth.take() else { return };
        // Parts that are gone: another circuit was opened, most likely.
        let circuit = self.shown();
        if truth.parts.as_ref().is_some_and(|p| !p.iter().any(|p| circuit.part(p).is_some())) {
            return;
        }
        let mut changed = truth.revision != circuit.revision();
        if changed && truth.took < QUICK {
            truth = self.make_truth(truth.parts);
            changed = false;
        }
        let now = if changed { None } else { self.truth_row(&truth) };
        let whole = truth.parts.is_none();
        let can_keep = whole && self.is_editable() && !changed;
        let (mut open, mut keep, mut again) = (true, false, false);
        let title = if whole { "Truth table" } else { "Truth table of the selection" };
        egui::Window::new(title)
            .id(egui::Id::unique("truth table"))
            .open(&mut open)
            .default_pos(self.canvas_rect.left_top() + egui::vec2(16.0, 16.0))
            .default_size([360.0, 360.0])
            .show(ctx, |ui| {
                if changed {
                    ui.horizontal(|ui| {
                        ui.label("The circuit has changed.");
                        again = ui.button("Update").clicked();
                    });
                }
                let table = match &truth.table {
                    Ok(table) => table,
                    Err(e) => {
                        ui.label(format!("No truth table: {e}."));
                        return;
                    }
                };
                ui.horizontal(|ui| {
                    let button = ui.add_enabled(can_keep, egui::Button::new("Keep as a test"));
                    keep = button
                        .on_hover_text("Add it to the circuit's tests, which check that it still does this")
                        .on_disabled_hover_text(if whole {
                            "Pause the simulation first. The inside of a subcircuit is only to look at"
                        } else {
                            "A test works the circuit's own switches. Make the parts a subcircuit to test them"
                        })
                        .clicked();
                    if ui.button("Copy").on_hover_text("As text, for a spreadsheet").clicked() {
                        ui.ctx().copy_text(tabbed(table));
                    }
                    ui.weak(format!("{} rows", table.rows.len()));
                });
                ui.separator();
                show(ui, table, now);
            });
        if again {
            truth = self.make_truth(truth.parts);
        }
        if keep
            && self.can_edit()
            && let Ok(table) = &truth.table
        {
            let name = self.unused_test_name("truth table");
            self.add_test(table.to_test(&name));
            self.set_status(format!("Kept as the test {name:?}: see Simulation > Tests"));
        }
        if open {
            self.truth = Some(truth);
        }
    }
}

/// Lists the table, with the row `now` marked.
fn show(ui: &mut egui::Ui, table: &TruthTable, now: Option<usize>) {
    let widths = widths(table);
    let height = ui.text_style_height(&TextStyle::Monospace);
    let text = |ui: &mut egui::Ui, text: RichText| {
        ui.add(egui::Label::new(text.monospace()).wrap_mode(egui::TextWrapMode::Extend))
    };
    egui::ScrollArea::horizontal().auto_shrink([false, false]).show(ui, |ui| {
        ui.vertical(|ui| {
            let heading = line(&names(&table.inputs), &names(&table.outputs), &widths);
            text(ui, RichText::new(heading).strong());
            egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(
                ui,
                height,
                table.rows.len(),
                |ui, rows| {
                    for row in rows {
                        let (inputs, outputs) = table.cells(row);
                        let mut cells = RichText::new(line(&inputs, &outputs, &widths));
                        if now == Some(row) {
                            let v = ui.visuals().selection;
                            cells = cells.background_color(v.bg_fill).color(v.stroke.color);
                        }
                        let shown = text(ui, cells);
                        if now == Some(row) {
                            shown.on_hover_text("What the inputs are now");
                        }
                    }
                },
            );
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_line_up() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/tutorial/half_adder.ron");
        let table = dls_format::CircuitFile::load(path).unwrap().truth_table().unwrap();
        let widths = widths(&table);
        let lines: Vec<String> = (0..4)
            .map(|row| {
                let (inputs, outputs) = table.cells(row);
                line(&inputs, &outputs, &widths)
            })
            .collect();
        assert!(lines.iter().all(|l| l.find('|') == lines[0].find('|') && l.len() == lines[0].len()));
        assert_eq!(tabbed(&table).lines().count(), 5);
    }
}
