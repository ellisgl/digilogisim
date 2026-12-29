//! File > Compile: the circuit as a Rust program that runs it as fast as
//! it can, natively or in a browser, which `dls compile` writes from the
//! command line.
//!
//! The crate is written here and now; building it with cargo takes
//! minutes, so that runs on a thread of its own and the window says how it
//! went. A compiled program is built from Digilogisim's own source, which a
//! download has beside the editor; another source that was chosen is
//! remembered between sessions.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};

use dls_compile::kernel::Timing;
use dls_compile::{Mode, program};
use eframe::egui;

use super::EditorApp;
use super::desktop_files::{Folder, pick_folder};

/// The compile window's settings, and the build running if there is one.
#[derive(Default)]
pub(super) struct CompileDialog {
    pub open: bool,
    /// Where to write the crate.
    pub out: Option<PathBuf>,
    /// The Digilogisim source to build it against; the editor's own until
    /// another is chosen.
    pub source: Option<PathBuf>,
    pub mode: Mode,
    /// The timing of a two-state program, or none for the one that the
    /// circuit needs.
    pub timing: Option<Timing>,
    /// Build the crate with cargo once it is written.
    pub build: bool,
    /// A build running, and what it says when it ends.
    building: Option<Receiver<Result<PathBuf, String>>>,
    /// What came of the last compile.
    said: Option<Result<String, String>>,
}

impl CompileDialog {
    /// The source directory to use: the chosen one, or the editor's own.
    fn source(&self) -> Result<PathBuf, String> {
        program::source(self.source.as_deref(), "choose the source folder under \"Digilogisim source\"")
    }

    /// Chooses the source of an earlier session again, unless it is no
    /// longer of use: gone, or another version's after an update.
    pub fn remember_source(&mut self, dir: Option<PathBuf>) {
        self.source = dir.filter(|dir| program::source(Some(dir), "").is_ok());
    }
}

impl EditorApp {
    /// Compiles the circuit to a program's crate in `out`, as File >
    /// Compile does (for tests and automation). Returns what it says.
    pub fn compile_to(&mut self, out: &std::path::Path) -> Result<String, String> {
        self.compile.out = Some(out.to_path_buf());
        self.compile_now()
    }

    /// Chooses the Digilogisim source to compile against (for tests and
    /// automation).
    pub fn set_compile_source(&mut self, dir: Option<PathBuf>) {
        self.compile.source = dir;
    }

    /// The compile window, while open.
    pub(super) fn compile_window(&mut self, ctx: &egui::Context) {
        // A folder the user has just chosen, the dialog having answered
        // after the frame it was put up in (see [`super::desktop_files`]).
        if let Some((dir, which)) = super::desktop_files::take_folder() {
            match which {
                Folder::Out => self.compile.out = Some(dir),
                Folder::Source => self.compile.source = Some(dir),
            }
        }
        if let Some(building) = &self.compile.building {
            match building.try_recv() {
                Ok(result) => {
                    self.compile.building = None;
                    self.compile.said = Some(match result {
                        Ok(program) if program.extension().is_some_and(|e| e == "html") => Ok(format!(
                            "Built {}: serve its folder from a web server and open it",
                            program.display()
                        )),
                        Ok(program) => Ok(format!("Built {}", program.display())),
                        Err(e) => Err(e),
                    });
                }
                // Its thread holds the other end until it is done.
                Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint(),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.compile.building = None,
            }
        }
        if !self.compile.open {
            return;
        }
        let mut open = true;
        let mut compile = false;
        egui::Window::new("Compile").open(&mut open).resizable(false).show(ctx, |ui| {
            ui.label("The circuit as a Rust program that runs it as fast as it can.");
            let busy = self.compile.building.is_some();
            let settings = &mut self.compile;
            ui.horizontal(|ui| {
                ui.label("To");
                let shown = settings.out.as_ref().map(|p| p.display().to_string());
                ui.label(shown.unwrap_or_else(|| "no folder chosen".into()));
                if ui.button("Choose...").clicked() {
                    pick_folder("Where to write the program's crate", Folder::Out, ctx.clone());
                }
            });
            ui.horizontal(|ui| {
                let label = ui.label("How");
                egui::ComboBox::from_id_salt("compile_mode")
                    .selected_text(mode_label(settings.mode))
                    .show_ui(ui, |ui| {
                        for mode in [Mode::Kernel, Mode::FourState, Mode::Web] {
                            ui.selectable_value(&mut settings.mode, mode, mode_label(mode));
                        }
                    })
                    .response
                    .labelled_by(label.id);
            });
            // The four-state simulator has every delay as it is.
            if settings.mode != Mode::FourState {
                ui.horizontal(|ui| {
                    let label = ui.label("Timing");
                    let why = "In steps, every part takes as long as another, which is the fastest. \
                               A circuit that depends on its parts' delays goes wrong so: the program \
                               then has them, and is about half as fast.";
                    egui::ComboBox::from_id_salt("compile_timing")
                        .selected_text(timing_label(settings.timing))
                        .show_ui(ui, |ui| {
                            for timing in [None, Some(Timing::Steps), Some(Timing::Delays)] {
                                ui.selectable_value(&mut settings.timing, timing, timing_label(timing));
                            }
                        })
                        .response
                        .on_hover_text(why)
                        .labelled_by(label.id);
                });
            }
            let builder = if settings.mode == Mode::Web { "wasm-pack" } else { "cargo" };
            ui.checkbox(&mut settings.build, format!("Build it with {builder} too (minutes)"));
            // Open from the start if there is something to do in it.
            let source = settings.source();
            let section = egui::CollapsingHeader::new("Digilogisim source").default_open(source.is_err());
            section.show(ui, |ui| {
                ui.label("The program is built from Digilogisim's own source.");
                if source.is_err() {
                    ui.horizontal(|ui| {
                        ui.hyperlink_to(
                            format!("Download version {}'s", program::VERSION),
                            program::SOURCE_URL,
                        );
                        ui.label("and unpack it, then choose its folder.");
                    });
                }
                ui.horizontal(|ui| {
                    let shown = settings.source.clone().or(source.ok()).map(|p| p.display().to_string());
                    ui.label(shown.unwrap_or_else(|| "no folder chosen".into()));
                    if ui.button("Choose...").clicked() {
                        pick_folder(
                            "The Digilogisim source (the folder with crates/)",
                            Folder::Source,
                            ctx.clone(),
                        );
                    }
                });
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                compile = ui.add_enabled(!busy, egui::Button::new("Compile")).clicked();
                if busy {
                    ui.spinner();
                    ui.label("Building...");
                }
            });
            match &settings.said {
                Some(Ok(said)) => {
                    ui.label(said);
                }
                Some(Err(e)) => {
                    ui.colored_label(ui.visuals().error_fg_color, e);
                }
                None => {}
            }
        });
        self.compile.open = open;
        if compile {
            self.compile.said = Some(self.compile_now().map_err(|e| {
                self.status = Some((format!("Could not compile: {e}"), true));
                e
            }));
        }
    }

    /// Writes the crate, and starts building it if that was asked for.
    fn compile_now(&mut self) -> Result<String, String> {
        let Some(path) = self.path.clone() else {
            return Err("Save the circuit to a file first".into());
        };
        if self.doc.is_dirty() {
            return Err("Save the circuit first: a program is compiled from the file".into());
        }
        let out = self.compile.out.clone().ok_or("Choose a folder to write the program to")?;
        let source = self.compile.source()?;
        let (mode, timing) = (self.compile.mode, self.compile.timing);
        let written = program::write(&path, &out, &source, mode, timing)?;
        for warning in &written.warnings {
            self.set_status(format!("Compiled with a warning: {warning}"));
        }
        let needs = written.delays.map_or(String::new(), |how| {
            format!("\nIt has each part's own delay, which it needs: in steps it goes wrong ({how})")
        });
        let web = self.compile.mode == Mode::Web;
        if !self.compile.build {
            let how = if web { dls_compile::kernel::WEB_BUILD } else { "cargo build --release" };
            return Ok(format!("Written to {}: build it with `{how}` there{needs}", out.display()));
        }
        let (send, receive) = channel();
        std::thread::spawn(move || {
            let built = if web { program::build_web(&out) } else { program::build(&out) };
            let _ = send.send(built);
        });
        self.compile.building = Some(receive);
        Ok(format!("Written; building it with {}...{needs}", if web { "wasm-pack" } else { "cargo" }))
    }
}

fn mode_label(mode: Mode) -> &'static str {
    match mode {
        Mode::Kernel => "Fast: two-state",
        Mode::FourState => "Four-state: with X and Z, and every delay",
        Mode::Web => "Web: fast, as a page for a browser (HTML and WebAssembly)",
    }
}

fn timing_label(timing: Option<Timing>) -> &'static str {
    match timing {
        None => "Automatic: the one it needs",
        Some(Timing::Steps) => "In steps: fastest",
        Some(Timing::Delays) => "Each part's own delay, as in the editor",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// After an update, the source that was chosen for the version before
    /// is not insisted on.
    #[test]
    fn only_a_source_of_this_version_is_remembered() {
        let this = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
        let older = std::env::temp_dir().join(format!("dls-editor-source-{}", std::process::id()));
        std::fs::create_dir_all(older.join("crates/dls-compile")).unwrap();
        std::fs::write(older.join("Cargo.toml"), "[workspace.package]\nversion = \"0.1.0\"\n").unwrap();
        let mut dialog = CompileDialog::default();
        for (dir, kept) in [(this, true), (older.clone(), false), (older.join("gone"), false)] {
            dialog.remember_source(Some(dir.clone()));
            assert_eq!(dialog.source, kept.then_some(dir));
            assert!(dialog.source().is_ok(), "the editor's own is used instead");
        }
        std::fs::remove_dir_all(&older).ok();
    }
}
