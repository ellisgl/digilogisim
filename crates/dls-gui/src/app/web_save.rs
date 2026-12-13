//! File > Save in the browser: a page has no files of its own, so a
//! circuit saves as a download, under a name the user gives each time.
//! Save and Save As are then the same thing, and the menu has only Save.

use eframe::egui::{self, Key};

use super::{EditorApp, Pending};

/// The window that asks for the file's name.
#[derive(Default)]
pub(super) struct SaveDialog {
    open: bool,
    name: String,
    /// What to do once the circuit is saved (from "Save changes first?").
    then: Option<Pending>,
    /// Set when the window opens, to put the cursor in the name.
    focus: bool,
}

/// The file name for `typed`: without folders, ending in `.ron`; `None`
/// if nothing is left.
fn file_name(typed: &str) -> Option<String> {
    let name = typed.trim().rsplit(['/', '\\']).next().unwrap_or("").trim();
    match name.trim_end_matches(".ron") {
        "" => None,
        stem => Some(format!("{stem}.ron")),
    }
}

impl EditorApp {
    /// Opens the window, then runs `then` once the circuit is saved.
    pub(super) fn ask_save(&mut self, then: Option<Pending>) {
        let name = self
            .download_name
            .clone()
            .or_else(|| {
                self.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned())
            })
            .unwrap_or_else(|| format!("{}.ron", self.doc.file().name));
        self.save_dialog = SaveDialog { open: true, name, then, focus: true };
    }

    pub(super) fn save_dialog(&mut self, ctx: &egui::Context) {
        if !self.save_dialog.open {
            return;
        }
        let mut save = false;
        let mut cancel = false;
        egui::Modal::new(egui::Id::unique("save-download")).show(ctx, |ui| {
            let d = &mut self.save_dialog;
            ui.heading("Save");
            ui.label("Saved as a download: the browser puts it in its downloads folder, or asks where.");
            ui.add_space(4.0);
            let field = ui.horizontal(|ui| {
                let label = ui.label("File name:");
                ui.add(egui::TextEdit::singleline(&mut d.name).desired_width(240.0)).labelled_by(label.id)
            });
            let field = field.inner;
            if std::mem::take(&mut d.focus) {
                field.request_focus();
            }
            let valid = file_name(&d.name).is_some();
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                save = ui.add_enabled(valid, egui::Button::new("Save")).clicked()
                    || (valid && field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)));
                cancel = ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(Key::Escape));
            });
        });
        if cancel {
            self.save_dialog = SaveDialog::default();
        } else if save {
            let name = file_name(&self.save_dialog.name).expect("checked before saving");
            let then = self.save_dialog.then.take();
            self.save_dialog = SaveDialog::default();
            if self.download(&name)
                && let Some(action) = then
            {
                self.perform(action);
            }
        }
    }

    /// Downloads the circuit as `name`.
    fn download(&mut self, name: &str) -> bool {
        self.doc.name_after(name);
        match super::browser_files::save(name, self.doc.file().to_ron().as_bytes(), "text/plain") {
            Ok(()) => {
                self.doc.mark_saved();
                self.download_name = Some(name.to_string());
                self.set_status(format!("Saved {name} as a download"));
                true
            }
            Err(e) => {
                self.set_error(e);
                false
            }
        }
    }
}
