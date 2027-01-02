//! Edit > Make subcircuit: the selected parts become a circuit file of
//! their own, beside the circuit, with a subcircuit in their place. What
//! crosses the edge is worked out by [`crate::extract`].

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use dls_format::PortDir;
use eframe::egui::{self, Key};

use super::EditorApp;
use crate::extract::Plan;

/// The window that asks for the names.
pub(super) struct Making {
    plan: Plan,
    drawings: BTreeSet<usize>,
    /// The circuit it was worked out for; it goes when that changes.
    revision: u64,
    name: String,
    /// Put the cursor in the name on the next frame.
    focus: bool,
    error: Option<String>,
}

/// What is wrong with `name` as the name of a file, if anything is.
fn name_problem(name: &str) -> Option<String> {
    if name.is_empty() {
        return Some("It needs a name".into());
    }
    let bad = |c: &char| c.is_control() || "/\\:*?\"<>|.".contains(*c);
    name.chars().find(bad).map(|c| format!("The name cannot have {c:?} in it"))
}

/// Writes a new file; one that is there is left alone.
#[cfg(not(target_arch = "wasm32"))]
fn write_new(path: &Path, text: &str) -> Result<(), String> {
    use std::io::Write;
    let file = std::fs::File::options().write(true).create_new(true).open(path);
    file.and_then(|mut f| f.write_all(text.as_bytes())).map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => {
            format!("There is a file {} already: pick another name", path.display())
        }
        _ => format!("Could not write {}: {e}", path.display()),
    })
}

/// Keeps the new file for the circuit, and downloads it: a page's files go
/// when it is closed.
#[cfg(target_arch = "wasm32")]
fn write_new(path: &Path, text: &str) -> Result<(), String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    if dls_format::files::is_file(path) {
        return Err(format!("There is a file {name} already: pick another name"));
    }
    super::browser_files::save(&name, text.as_bytes(), "text/plain")?;
    dls_format::files::add(path, text.as_bytes().to_vec());
    Ok(())
}

impl EditorApp {
    /// The folder a new subcircuit goes in: the circuit's.
    #[cfg(not(target_arch = "wasm32"))]
    fn subcircuit_folder(&self) -> Result<PathBuf, String> {
        if self.examples.is_protected() {
            return Err("The examples are protected: save this one as a circuit of your own first (File > \
                        Save as)"
                .into());
        }
        let folder = self.path.as_ref().and_then(|p| p.parent()).map(Path::to_path_buf);
        folder.ok_or_else(|| "Save the circuit first: its subcircuits go in the same folder".into())
    }

    #[cfg(target_arch = "wasm32")]
    fn subcircuit_folder(&self) -> Result<PathBuf, String> {
        let folder = self.doc.file().base_dir.clone();
        Ok(folder.unwrap_or_else(|| PathBuf::from(super::browser_files::FOLDER)))
    }

    /// Opens the window that makes a subcircuit of the selected parts, or
    /// says why they cannot be one.
    pub(super) fn make_subcircuit(&mut self) {
        if self.edit.selection.is_empty() || self.panel || !self.can_edit() {
            return;
        }
        let plan = self.subcircuit_folder().and_then(|_| {
            Plan::new(self.doc.file(), &self.edit.selection).map_err(|e| format!("No subcircuit: {e}"))
        });
        match plan {
            Ok(plan) => {
                self.making = Some(Making {
                    plan,
                    drawings: self.edit.drawings.clone(),
                    revision: self.doc.revision(),
                    name: String::new(),
                    focus: true,
                    error: None,
                });
            }
            Err(e) => self.set_error(e),
        }
    }

    pub(super) fn make_subcircuit_window(&mut self, ctx: &egui::Context) {
        let Some(mut making) = self.making.take() else { return };
        if making.revision != self.doc.revision() || !self.is_editable() {
            return;
        }
        let (mut open, mut make, mut cancel) = (true, false, false);
        egui::Window::new("Make a subcircuit")
            .open(&mut open)
            .collapsible(false)
            .default_pos(self.canvas_rect.left_top() + egui::vec2(16.0, 16.0))
            .default_width(320.0)
            .show(ctx, |ui| (make, cancel) = making.ui(ui));
        if make {
            match self.make(&making) {
                Ok(()) => return,
                Err(e) => making.error = Some(e),
            }
        }
        if open && !cancel {
            self.making = Some(making);
        }
    }

    /// Writes the new circuit, then puts the subcircuit in this one.
    fn make(&mut self, making: &Making) -> Result<(), String> {
        let name = making.name.trim();
        let folder = self.subcircuit_folder()?;
        let file = format!("{name}.ron");
        let split = making.plan.split(self.doc.file(), &making.drawings, name, &file)?;
        write_new(&folder.join(&file), &split.inside.to_ron())?;
        if self.doc.file().base_dir.is_none() {
            self.doc.set_base_dir(Some(folder));
        }
        let mut outside = split.outside;
        outside.base_dir = self.doc.file().base_dir.clone();
        self.doc.replace(outside);
        self.edit.selection = BTreeSet::from([split.part.clone()]);
        self.edit.drawings.clear();
        self.edit.selected_wire = None;
        self.edit.net = None;
        self.set_status(format!("Made {file}; double-click {} to look inside", split.part));
        Ok(())
    }
}

impl Making {
    /// Returns whether to make it, and whether to give up.
    fn ui(&mut self, ui: &mut egui::Ui) -> (bool, bool) {
        let mut enter = false;
        ui.horizontal(|ui| {
            let label = ui.label("Name");
            let field = ui
                .add(
                    egui::TextEdit::singleline(&mut self.name)
                        .hint_text("such as half_adder")
                        .desired_width(180.0),
                )
                .labelled_by(label.id);
            if std::mem::take(&mut self.focus) {
                field.request_focus();
            }
            if field.changed() {
                self.error = None;
            }
            enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        });
        let name = self.name.trim();
        let count = self.plan.parts();
        let parts = if count == 1 { "1 part goes".to_string() } else { format!("{count} parts go") };
        let file = if name.is_empty() { "a new file".to_string() } else { format!("{name}.ron") };
        ui.label(format!("{parts} to {file}, beside this circuit."));
        if self.plan.tunnels > 0 {
            ui.weak(format!("With them go the tunnels on their wires ({}).", self.plan.tunnels));
        }
        ui.separator();
        if self.plan.ports.is_empty() {
            ui.label("Nothing connects them to the rest, so it has no ports.");
        } else {
            ui.strong("Ports");
            egui::ScrollArea::vertical().max_height(260.0).auto_shrink([false, true]).show(ui, |ui| {
                egui::Grid::new("new ports").num_columns(3).show(ui, |ui| {
                    for (i, port) in self.plan.ports.iter_mut().enumerate() {
                        let way = match port.dir {
                            PortDir::In => "in",
                            PortDir::Out => "out",
                        };
                        let way = ui.label(way);
                        let name = egui::TextEdit::singleline(&mut port.name).id_salt(("new port", i));
                        ui.add_sized([180.0, ui.spacing().interact_size.y], name).labelled_by(way.id);
                        ui.weak(if port.width == 1 {
                            "1 bit".into()
                        } else {
                            format!("{} bits", port.width)
                        });
                        ui.end_row();
                    }
                });
            });
        }
        if !self.plan.switches.is_empty() {
            let warn = ui.visuals().warn_fg_color;
            let names = self.plan.switches.join(", ");
            ui.colored_label(warn, format!("Inside a subcircuit, nobody can work: {names}"));
        }
        let problem = name_problem(name).or_else(|| self.plan.problem());
        // That it has no name yet is plain to see.
        let shown = self.error.as_ref().or(problem.as_ref().filter(|_| !name.is_empty()));
        if let Some(text) = shown {
            ui.colored_label(ui.visuals().error_fg_color, text);
        }
        ui.separator();
        ui.horizontal(|ui| {
            let ready = problem.is_none();
            let make =
                ui.add_enabled(ready, egui::Button::new("Make subcircuit")).clicked() || enter && ready;
            (make, ui.button("Cancel").clicked())
        })
        .inner
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_has_to_do_for_a_file() {
        assert_eq!(name_problem("half_adder"), None);
        assert_eq!(name_problem("8 bit-adder"), None);
        for bad in ["", "../up", "a\\b", "x.ron", "c:"] {
            assert!(name_problem(bad).is_some(), "{bad}");
        }
    }
}
