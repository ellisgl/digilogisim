//! File > Import: circuits made with Digital or Logisim, which `dls
//! import` brings over from the command line.
//!
//! The window first shows what would come of a file: how many circuits, and
//! what is not as it was. Nothing is written until the user says where to.
//! The list then stays, to go through what is left to do.
//!
//! In the browser, which has no folders, the user picks the file and those
//! it uses together. What comes of them is kept in memory, and can be
//! downloaded as one archive.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use dls_import::{Imported, Note};
use eframe::egui;

use super::{EditorApp, Pending};

/// Where the browser keeps the files the user picked to import.
#[cfg(target_arch = "wasm32")]
pub(super) const PICKED: &str = "/import";

/// The import window.
#[derive(Default)]
pub(super) struct ImportDialog {
    open: bool,
    /// The file to import.
    path: PathBuf,
    /// The files the browser's user picked, of which `path` is one.
    picked: Vec<PathBuf>,
    /// More folders to look in for the circuits it uses, kept for the next
    /// file.
    libraries: Vec<PathBuf>,
    /// What came of it, or why nothing did.
    result: Option<Result<Imported, String>>,
    /// The folder to write to, as typed.
    out: String,
    /// How many of the files are there already.
    there: usize,
    /// Write over them.
    over: bool,
    /// Why the files could not be written.
    failed: Option<String>,
    /// The files are written, in this folder.
    done: Option<PathBuf>,
}

/// What the user chose in the window.
enum Choice {
    /// Read the file again: it is another, or there are more folders.
    Again,
    PickFile,
    #[cfg(not(target_arch = "wasm32"))]
    PickOut,
    #[cfg(not(target_arch = "wasm32"))]
    PickLibrary,
    Import,
    Open(PathBuf),
    #[cfg(target_arch = "wasm32")]
    Download,
}

/// True if `path` is a file that can be imported, by its name.
pub(super) fn can_import(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("dig") || e.eq_ignore_ascii_case("circ"))
}

fn count(n: usize, one: &str, more: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {more}") }
}

impl ImportDialog {
    /// Reads the file again, keeping where to write it.
    fn read(&mut self) {
        self.failed = None;
        self.result = Some(dls_import::import(&self.path, &self.libraries).map_err(|e| e.to_string()));
        self.look();
    }

    /// Counts the files that would be written over.
    fn look(&mut self) {
        self.over = false;
        self.there = match &self.result {
            Some(Ok(imported)) => imported.already_in(Path::new(self.out.trim())).len(),
            _ => 0,
        };
    }

    /// The notes as text, for the clipboard.
    fn notes_text(notes: &[Note]) -> String {
        let line =
            |n: &Note| format!("{}: {}: {}\n", if n.broken { "problem" } else { "note" }, n.file, n.text);
        notes.iter().map(line).collect()
    }

    fn contents(&mut self, ui: &mut egui::Ui) -> Option<Choice> {
        let mut choice = None;
        self.file_row(ui, &mut choice);
        let imported = match &self.result {
            Some(Ok(imported)) => imported,
            Some(Err(e)) => {
                ui.colored_label(ui.visuals().error_fg_color, e);
                return choice;
            }
            None => return choice,
        };
        let Some(dir) = &self.done else {
            #[cfg(not(target_arch = "wasm32"))]
            if self.places(ui, &mut choice) {
                self.look();
            }
            ui.separator();
            let Some(Ok(imported)) = &self.result else { return choice };
            report(ui, imported, None, &mut choice);
            ui.separator();
            if self.there > 0 {
                let files = count(self.there, "file is", "files are");
                ui.checkbox(&mut self.over, format!("{files} there already: write over them"));
            }
            if let Some(e) = &self.failed {
                ui.colored_label(ui.visuals().error_fg_color, e);
            }
            let ready = (self.there == 0 || self.over) && !self.out.trim().is_empty();
            if ui.add_enabled(ready, egui::Button::new("Import")).clicked() {
                choice = Some(Choice::Import);
            }
            return choice;
        };
        ui.label(format!("Written: {}", imported.summary(dir)));
        #[cfg(target_arch = "wasm32")]
        {
            ui.label("They are kept only until this page is closed.");
            if ui.button("Download all").on_hover_text("As one zip archive").clicked() {
                choice = Some(Choice::Download);
            }
        }
        ui.separator();
        report(ui, imported, Some(dir), &mut choice);
        choice
    }

    /// The file, and the way to another.
    fn file_row(&mut self, ui: &mut egui::Ui, choice: &mut Option<Choice>) {
        let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        ui.horizontal(|ui| {
            let label = ui.label("File");
            if self.picked.len() > 1 && self.done.is_none() {
                egui::ComboBox::from_id_salt("import_file")
                    .selected_text(name(&self.path))
                    .show_ui(ui, |ui| {
                        for path in &self.picked {
                            if ui.selectable_value(&mut self.path, path.clone(), name(path)).clicked() {
                                *choice = Some(Choice::Again);
                            }
                        }
                    })
                    .response
                    .labelled_by(label.id);
            } else {
                ui.strong(name(&self.path)).on_hover_text(self.path.display().to_string());
            }
            // The browser's files are all in one place: more join them.
            let (another, why) = if cfg!(target_arch = "wasm32") && self.done.is_none() {
                ("More files...", "Add files with circuits that it uses")
            } else {
                ("Another...", "Import another file")
            };
            if ui.button(another).on_hover_text(why).clicked() {
                *choice = Some(Choice::PickFile);
            }
        });
    }

    /// Where the files go, and where to look for those that are used.
    /// True if they are to go elsewhere than before.
    #[cfg(not(target_arch = "wasm32"))]
    fn places(&mut self, ui: &mut egui::Ui, choice: &mut Option<Choice>) -> bool {
        let mut elsewhere = false;
        ui.horizontal(|ui| {
            let label = ui.label("To folder");
            if ui.button("Choose...").clicked() {
                *choice = Some(Choice::PickOut);
            }
            let field = egui::TextEdit::singleline(&mut self.out).desired_width(f32::INFINITY);
            elsewhere = ui.add(field).labelled_by(label.id).changed();
        });
        ui.horizontal(|ui| {
            ui.label("Circuits it uses");
            if ui
                .button("Look in a folder...")
                .on_hover_text(
                    "They are looked for beside the file and in the folders below it. If any are \
                     elsewhere, such as in Digital's own library, choose the folder they are in.",
                )
                .clicked()
            {
                *choice = Some(Choice::PickLibrary);
            }
        });
        let mut gone = None;
        for (i, dir) in self.libraries.iter().enumerate() {
            ui.horizontal(|ui| {
                if ui.small_button("Remove").clicked() {
                    gone = Some(i);
                }
                ui.label(dir.display().to_string());
            });
        }
        if let Some(i) = gone {
            self.libraries.remove(i);
            *choice = Some(Choice::Again);
        }
        elsewhere
    }
}

/// Lists what is not as it was, what stops a circuit working first. The
/// names of files open them once they are written, in `dir`.
fn report(ui: &mut egui::Ui, imported: &Imported, dir: Option<&Path>, choice: &mut Option<Choice>) {
    let circuits = count(imported.files.len(), "circuit", "circuits");
    if imported.notes.is_empty() {
        ui.label(format!("{circuits}, all as before."));
        return;
    }
    let broken = imported.notes.iter().filter(|n| n.broken).count();
    let others = imported.notes.len() - broken;
    ui.horizontal(|ui| {
        ui.label(format!(
            "{circuits}, {}, {}",
            count(broken, "problem", "problems"),
            count(others, "note", "notes")
        ));
        if ui.button("Copy the list").clicked() {
            ui.ctx().copy_text(ImportDialog::notes_text(&imported.notes));
        }
    });
    let mut list = |ui: &mut egui::Ui, broken: bool| {
        let mut by_file: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for note in imported.notes.iter().filter(|n| n.broken == broken) {
            by_file.entry(&note.file).or_default().push(&note.text);
        }
        for (file, texts) in by_file {
            match dir.filter(|_| imported.files.contains_key(file)) {
                Some(dir) => {
                    if ui.link(file).on_hover_text("Open it").clicked() {
                        *choice = Some(Choice::Open(dir.join(file)));
                    }
                }
                None => {
                    ui.strong(file);
                }
            }
            for text in texts {
                ui.indent((file, text), |ui| ui.add(egui::Label::new(text).wrap()));
            }
        }
    };
    egui::ScrollArea::vertical().max_height(320.0).auto_shrink([false, true]).show(ui, |ui| {
        if broken > 0 {
            egui::CollapsingHeader::new("Problems: to mend before it works")
                .default_open(true)
                .show(ui, |ui| list(ui, true));
        }
        if others > 0 {
            egui::CollapsingHeader::new("Notes: made differently, or left out")
                .default_open(broken == 0)
                .show(ui, |ui| list(ui, false));
        }
    });
}

impl EditorApp {
    /// Asks for a file to import; the dialog answers later, in
    /// [`EditorApp::take_picked_imports`].
    pub(super) fn pick_import(&mut self) {
        if let Some(ctx) = self.ctx.clone() {
            #[cfg(target_arch = "wasm32")]
            super::browser_files::pick_imports(ctx);
            #[cfg(not(target_arch = "wasm32"))]
            super::desktop_files::pick_import(ctx);
        }
    }

    /// Shows what would come of importing the file at `path`.
    pub fn import_path(&mut self, path: &Path) {
        let libraries = std::mem::take(&mut self.import.libraries);
        #[cfg(not(target_arch = "wasm32"))]
        let out = dls_import::default_dir(path);
        #[cfg(target_arch = "wasm32")]
        let out = Path::new(super::browser_files::FOLDER).join(path.file_stem().unwrap_or_default());
        self.import = ImportDialog {
            open: true,
            path: path.to_path_buf(),
            picked: std::mem::take(&mut self.import.picked),
            libraries,
            out: out.display().to_string(),
            ..Default::default()
        };
        self.import.read();
    }

    /// Takes what the user has picked since the last frame.
    #[cfg(not(target_arch = "wasm32"))]
    fn take_picked_imports(&mut self) {
        if let Some(path) = super::desktop_files::take_import() {
            self.import_path(&path);
        }
        if let Some(dir) = super::desktop_files::take_import_out() {
            self.import.out = dir.display().to_string();
            self.import.look();
        }
        if let Some(dir) = super::desktop_files::take_import_library() {
            if !self.import.libraries.contains(&dir) {
                self.import.libraries.push(dir);
            }
            self.import.read();
        }
    }

    /// Takes the files the user has picked since the last frame. The one
    /// to import is that which uses the most others.
    #[cfg(target_arch = "wasm32")]
    fn take_picked_imports(&mut self) {
        let Some(mut picked) = super::browser_files::take_imports() else { return };
        if self.import.open && self.import.done.is_none() {
            picked.extend(std::mem::take(&mut self.import.picked));
        }
        picked.sort();
        picked.dedup();
        let circuits = |p: &PathBuf| dls_import::import(p, &[]).map_or(0, |i| i.files.len());
        // The first of those with as many.
        let Some(main) = picked.iter().rev().max_by_key(|p| circuits(p)).cloned() else { return };
        self.import_path(&main);
        self.import.picked = picked;
    }

    /// The import window, while open.
    pub(super) fn import_window(&mut self, ctx: &egui::Context) {
        self.take_picked_imports();
        if !self.import.open {
            return;
        }
        let mut open = true;
        let choice = egui::Window::new("Import a circuit")
            .open(&mut open)
            .default_width(480.0)
            .default_pos([170.0, 70.0])
            .show(ctx, |ui| self.import.contents(ui))
            .and_then(|shown| shown.inner.flatten());
        self.import.open = open;
        match choice {
            // The one chosen of several goes to a folder of its own name.
            Some(Choice::Again) if self.import.picked.len() > 1 => {
                let path = self.import.path.clone();
                self.import_path(&path);
            }
            Some(Choice::Again) => self.import.read(),
            Some(Choice::PickFile) => self.pick_import(),
            #[cfg(not(target_arch = "wasm32"))]
            Some(Choice::PickOut) => super::desktop_files::pick_import_out(ctx.clone()),
            #[cfg(not(target_arch = "wasm32"))]
            Some(Choice::PickLibrary) => super::desktop_files::pick_import_library(ctx.clone()),
            Some(Choice::Import) => {
                self.import.failed = self.write_import().err();
                if self.import.failed.is_some() {
                    self.import.look();
                }
            }
            Some(Choice::Open(path)) => self.request(Pending::Open(Some(path))),
            #[cfg(target_arch = "wasm32")]
            Some(Choice::Download) => self.download_import(),
            None => {}
        }
    }

    /// Writes what came of the import, and opens its main circuit, asking
    /// first if that would discard unsaved changes.
    fn write_import(&mut self) -> Result<(), String> {
        let Some(Ok(imported)) = &self.import.result else { return Ok(()) };
        let dir = PathBuf::from(self.import.out.trim());
        // Saving it, when asked about its changes, would undo the import.
        if self.doc.is_dirty()
            && let Some(path) = &self.path
            && imported.files_in(&dir).any(|(p, _)| same_file(&p, path))
        {
            return Err(format!(
                "{} is open and has changes: save it elsewhere, or import to another folder",
                path.display()
            ));
        }
        // One may have come since they were counted.
        if !self.import.over
            && let Some(path) = imported.already_in(&dir).first()
        {
            return Err(format!("{} is there already", path.display()));
        }
        #[cfg(not(target_arch = "wasm32"))]
        imported.write(&dir).map_err(|e| e.to_string())?;
        #[cfg(target_arch = "wasm32")]
        for (path, file) in imported.files_in(&dir) {
            dls_format::files::add(path, file.to_ron().into_bytes());
        }
        let main = dir.join(&imported.main);
        self.import.done = Some(dir);
        self.request(Pending::Open(Some(main)));
        Ok(())
    }

    /// Downloads the files as they were imported.
    #[cfg(target_arch = "wasm32")]
    fn download_import(&mut self) {
        let Some(Ok(imported)) = &self.import.result else { return };
        let files: Vec<(&str, String)> =
            imported.files.iter().map(|(name, file)| (&name[..], file.to_ron())).collect();
        let zip = crate::zip::archive(files.iter().map(|(name, text)| (*name, text.as_bytes())));
        let name = format!("{}.zip", self.import.path.file_stem().unwrap_or_default().to_string_lossy());
        match super::browser_files::save(&name, &zip, "application/zip") {
            Ok(()) => self.set_status(format!("Saved {name} as a download")),
            Err(e) => self.set_error(e),
        }
    }
}

/// True if both paths are of one file.
fn same_file(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}
