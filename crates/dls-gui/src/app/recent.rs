//! File > Recent: the circuits opened or saved last.

use std::path::{Path, PathBuf};

use eframe::egui;

use super::{EditorApp, Pending};

/// How many are listed.
const MOST: usize = 12;

/// The circuits opened or saved last, the latest first.
#[derive(Default)]
pub(super) struct Recent(Vec<PathBuf>);

impl Recent {
    /// Those that the settings remember.
    pub fn from_settings(mut paths: Vec<PathBuf>) -> Recent {
        paths.truncate(MOST);
        Recent(paths)
    }

    pub fn paths(&self) -> &[PathBuf] {
        &self.0
    }

    /// The circuit at `path` was opened or saved.
    pub fn add(&mut self, path: &Path) {
        // (The program may start in another folder the next time.)
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        self.0.retain(|p| *p != path);
        self.0.insert(0, path);
        self.0.truncate(MOST);
    }
}

impl EditorApp {
    /// The circuits opened or saved last, the latest first.
    pub fn recent(&self) -> &[PathBuf] {
        self.recent.paths()
    }

    pub(super) fn recent_menu(&mut self, ui: &mut egui::Ui) {
        ui.add_enabled_ui(!self.recent.0.is_empty(), |ui| {
            ui.menu_button("Recent", |ui| {
                let mut chosen = None;
                for path in self.recent.paths() {
                    let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
                    // Two of one name are told apart by their folders.
                    let same = self.recent.0.iter().filter(|p| p.file_name() == path.file_name()).count();
                    let folder = path.parent().and_then(Path::file_name).filter(|_| same > 1);
                    let label = match folder {
                        Some(folder) => format!("{name} ({})", folder.to_string_lossy()),
                        None => name.into_owned(),
                    };
                    if ui.button(label).on_hover_text(path.display().to_string()).clicked() {
                        chosen = Some(path.clone());
                    }
                }
                ui.separator();
                if ui.button("Clear the list").clicked() {
                    self.recent.0.clear();
                }
                if let Some(path) = chosen {
                    self.open_recent(path);
                }
            });
        });
    }

    /// Opens a circuit of the list, or takes it off if it is gone.
    fn open_recent(&mut self, path: PathBuf) {
        if path.is_file() {
            self.request(Pending::Open(Some(path)));
        } else {
            self.recent.0.retain(|p| *p != path);
            self.set_error(format!("{} is gone, and taken off the list", path.display()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_latest_is_first_and_listed_once() {
        let root = std::path::absolute("circuits").unwrap();
        let mut recent = Recent::default();
        for name in ["a", "b", "a"] {
            recent.add(&root.join(name));
        }
        // By whatever path it was opened.
        recent.add(Path::new("circuits/b"));
        assert_eq!(recent.paths(), [root.join("b"), root.join("a")]);
        for i in 0..20 {
            recent.add(&root.join(i.to_string()));
        }
        assert_eq!(recent.paths().len(), MOST);
        assert_eq!(recent.paths()[0], root.join("19"));
    }
}
