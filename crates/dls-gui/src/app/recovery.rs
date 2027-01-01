//! Unsaved changes, kept in case the program does not get to close: they
//! are written to the user's data folder every so often, never to the
//! circuit's own file, and offered when the editor next starts.
//!
//! Each window has a copy of its own, `NAME.ron`, and holds `NAME.lock`
//! locked while it runs. The system lets go of a lock when a program ends,
//! however it ends, so a copy whose lock is free was left behind.

use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use dls_format::CircuitFile;
use eframe::egui;

use super::EditorApp;

/// How often changes are kept, at most.
const EVERY: Duration = Duration::from_secs(20);

/// Starts the copy's first line, which has the path of the circuit's file.
const OF: &str = "// Unsaved changes to: ";
/// The same, for a circuit that has no file yet.
const OF_NEW: &str = "// Unsaved new circuit, in the folder: ";

/// A window's copy of its unsaved changes.
struct Copy {
    file: PathBuf,
    /// Locked as long as this is open.
    _lock: File,
}

impl Copy {
    /// A new one in `folder`.
    fn create(folder: &Path) -> std::io::Result<Copy> {
        std::fs::create_dir_all(folder)?;
        let time = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default();
        for n in 0..100 {
            let name = format!("{}-{}-{n}", time.as_secs(), std::process::id());
            let lock = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(folder.join(&name).with_extension("lock"));
            match lock {
                Ok(lock) => {
                    lock.try_lock()?;
                    return Ok(Copy { file: folder.join(name).with_extension("ron"), _lock: lock });
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        }
        Err(std::io::ErrorKind::AlreadyExists.into())
    }

    /// The copy `file`, if no window holds it.
    fn left_behind(file: PathBuf) -> Option<Copy> {
        let lock = file.with_extension("lock");
        let lock = OpenOptions::new().write(true).create(true).truncate(false).open(lock).ok()?;
        lock.try_lock().ok()?;
        // (Its window may have closed since the folder was read.)
        file.is_file().then_some(Copy { file, _lock: lock })
    }

    /// Writes `text`, so that there is always a whole copy.
    fn write(&self, text: &str) -> std::io::Result<()> {
        let new = self.file.with_extension("new");
        std::fs::write(&new, text)?;
        std::fs::rename(&new, &self.file)
    }

    fn remove(self) {
        let lock = self.file.with_extension("lock");
        let _ = std::fs::remove_file(&self.file);
        // (Windows removes no open file.)
        drop(self);
        let _ = std::fs::remove_file(lock);
    }
}

/// Changes that were left behind.
struct Found {
    copy: Copy,
    circuit: CircuitFile,
    /// The circuit's own file, if it had one.
    path: Option<PathBuf>,
    /// When they were last kept.
    kept: Option<SystemTime>,
}

impl Found {
    fn read(copy: Copy) -> Option<Found> {
        let text = std::fs::read_to_string(&copy.file).ok()?;
        let mut circuit = CircuitFile::from_ron(&text).ok()?;
        let first = text.lines().next().unwrap_or_default();
        let given = |start| first.strip_prefix(start).filter(|p: &&str| !p.is_empty()).map(PathBuf::from);
        let path = given(OF);
        circuit.base_dir = match &path {
            Some(path) => path.parent().map(Path::to_path_buf),
            None => given(OF_NEW),
        };
        // (What cannot be found is reported when the circuit is built.)
        circuit.resolve_subcircuits();
        let kept = copy.file.metadata().and_then(|m| m.modified()).ok();
        Some(Found { copy, circuit, path, kept })
    }

    /// What it is called, for the user.
    fn name(&self) -> String {
        match &self.path {
            Some(path) => path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned(),
            None => format!("{} (never saved)", self.circuit.name),
        }
    }

    /// True if the circuit's own file was written after these changes.
    fn is_older(&self) -> bool {
        let saved = self.path.as_ref().and_then(|p| p.metadata().ok()?.modified().ok());
        saved.zip(self.kept).is_some_and(|(saved, kept)| saved > kept)
    }
}

/// The unsaved changes of this window, and those found at the start.
#[derive(Default)]
pub(super) struct Recovery {
    /// Where copies go; without it, none are kept.
    folder: Option<PathBuf>,
    copy: Option<Copy>,
    /// The document's revision in the copy, and when it was written.
    written: Option<(u64, Instant)>,
    found: Vec<Found>,
    /// Keeping failed, and the user was told.
    failed: bool,
}

impl Recovery {
    /// Keeps copies in `folder`, and looks there for any left behind.
    pub fn in_folder(folder: PathBuf) -> Recovery {
        let files = folder.read_dir().into_iter().flatten().flatten().map(|e| e.path());
        let mut files: Vec<PathBuf> = files.filter(|p| p.extension().is_some_and(|e| e == "ron")).collect();
        files.sort();
        let found = files.into_iter().filter_map(Copy::left_behind).filter_map(Found::read).collect();
        Recovery { folder: Some(folder), found, ..Recovery::default() }
    }

    /// The circuit has no unsaved changes, or they are not wanted.
    pub fn clear(&mut self) {
        self.written = None;
        if let Some(copy) = self.copy.take() {
            copy.remove();
        }
    }
}

/// The copy of `circuit`, whose own file is `path`.
fn copy_of(circuit: &CircuitFile, path: Option<&Path>) -> String {
    let absolute = |p: &Path| {
        let p = if p.as_os_str().is_empty() { Path::new(".") } else { p };
        std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf()).to_string_lossy().into_owned()
    };
    let (start, place) = match path {
        Some(path) => (OF, absolute(path)),
        None => (OF_NEW, circuit.base_dir.as_deref().map(absolute).unwrap_or_default()),
    };
    // (No line of its own for what comes after an odd name's line break.)
    let place = if place.contains(['\n', '\r']) { String::new() } else { place };
    format!("{start}{place}\n{}", circuit.to_ron())
}

impl EditorApp {
    /// Keeps unsaved changes in `folder` from now on (for tests; the
    /// program does so in the user's data folder).
    pub fn keep_changes_in(&mut self, folder: PathBuf) {
        self.recovery = Recovery::in_folder(folder);
    }

    /// Keeps unsaved changes, if it is time to.
    pub(super) fn keep_changes(&mut self, ctx: &egui::Context) {
        let Some(folder) = &self.recovery.folder else { return };
        if !self.doc.is_dirty() {
            self.recovery.clear();
            return;
        }
        let revision = self.doc.revision();
        if let Some((written, at)) = self.recovery.written {
            if written == revision {
                return;
            }
            let since = at.elapsed();
            if since < EVERY {
                ctx.request_repaint_after(EVERY - since);
                return;
            }
        }
        // (A first change is kept at once: there may be no next frame soon.)
        let kept = match &self.recovery.copy {
            Some(_) => Ok(()),
            None => Copy::create(folder).map(|copy| self.recovery.copy = Some(copy)),
        };
        let text = copy_of(self.doc.file(), self.path.as_deref());
        let kept = kept.and_then(|()| self.recovery.copy.as_ref().expect("made above").write(&text));
        self.recovery.written = Some((revision, Instant::now()));
        if let Err(e) = kept
            && !std::mem::replace(&mut self.recovery.failed, true)
        {
            self.set_error(format!("Unsaved changes cannot be kept in case of a crash: {e}"));
        }
    }

    /// Opens changes that were left behind, unsaved as they were.
    fn recover(&mut self, found: Found) {
        let name = found.name();
        self.opened(found.circuit, found.path, &name);
        self.doc.mark_unsaved();
        self.recovery.clear();
        self.recovery.copy = Some(found.copy);
        self.recovery.written = Some((self.doc.revision(), Instant::now()));
        self.set_status(format!("Recovered {name}: save it to keep the changes"));
    }

    /// Offers the changes that were left behind.
    pub(super) fn recovery_dialog(&mut self, ctx: &egui::Context) {
        if self.recovery.found.is_empty() {
            return;
        }
        let (mut open, mut discard, mut later) = (None, None, false);
        egui::Modal::new(egui::Id::unique("recovery")).show(ctx, |ui| {
            ui.heading("Unsaved changes were found");
            ui.label(
                "Digilogisim did not get to close the last time. It kept the changes that were not saved:",
            );
            ui.add_space(8.0);
            egui::Grid::new("recovery").num_columns(4).show(ui, |ui| {
                for (i, found) in self.recovery.found.iter().enumerate() {
                    let name = ui.label(found.name());
                    if let Some(path) = &found.path {
                        name.on_hover_text(path.display().to_string());
                    }
                    let age = found.kept.and_then(|t| t.elapsed().ok()).map(ago).unwrap_or_default();
                    ui.weak(if found.is_older() { format!("{age}; its file is newer") } else { age });
                    if ui
                        .button("Recover")
                        .on_hover_text("Opens it; its file changes only when you save")
                        .clicked()
                    {
                        open = Some(i);
                    }
                    if ui.button("Delete").clicked() {
                        discard = Some(i);
                    }
                    ui.end_row();
                }
            });
            ui.add_space(8.0);
            later = ui.button("Ask again next time").clicked();
        });
        if let Some(i) = discard {
            self.recovery.found.remove(i).copy.remove();
        } else if let Some(i) = open {
            let found = self.recovery.found.remove(i);
            // The others are offered the next time.
            self.recovery.found.clear();
            self.recover(found);
        } else if later {
            self.recovery.found.clear();
        }
    }
}

/// "5 minutes ago".
fn ago(time: Duration) -> String {
    let minutes = time.as_secs() / 60;
    let (n, unit) = match minutes {
        0 => return "just now".into(),
        1..60 => (minutes, "minute"),
        60..1440 => (minutes / 60, "hour"),
        _ => (minutes / 1440, "day"),
    };
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_is_left_behind_only_once_its_window_is_gone() {
        let folder = std::env::temp_dir().join(format!("dls-recovery-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let copy = Copy::create(&folder).unwrap();
        let other = Copy::create(&folder).unwrap();
        let mut circuit = CircuitFile::new("mine");
        copy.write(&copy_of(&circuit, Some(Path::new("/circuits/mine.ron")))).unwrap();
        circuit.base_dir = Some("/circuits".into());
        other.write(&copy_of(&circuit, None)).unwrap();
        assert!(Recovery::in_folder(folder.clone()).found.is_empty(), "both windows are there");

        drop((copy, other));
        let recovery = Recovery::in_folder(folder.clone());
        let [saved, new] = &recovery.found[..] else { panic!("{} found", recovery.found.len()) };
        let path = std::path::absolute("/circuits/mine.ron").unwrap();
        assert_eq!((saved.path.as_ref(), saved.name().as_str()), (Some(&path), "mine.ron"));
        assert_eq!((new.path.as_ref(), new.name().as_str()), (None, "mine (never saved)"));
        for found in [saved, new] {
            assert_eq!(found.circuit.base_dir.as_deref(), path.parent());
        }
        // One window offers them at a time.
        assert!(Recovery::in_folder(folder.clone()).found.is_empty());
        for found in recovery.found {
            found.copy.remove();
        }
        assert_eq!(folder.read_dir().unwrap().count(), 0, "nothing stays behind");
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn ages_in_words() {
        let of = |s| ago(Duration::from_secs(s));
        assert_eq!(
            [of(5), of(60), of(3600), of(7300), of(200_000)],
            ["just now", "1 minute ago", "1 hour ago", "2 hours ago", "2 days ago"]
        );
    }
}
