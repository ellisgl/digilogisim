//! Keeps the example circuits that come with the program as they are.
//!
//! An example can be opened, run and changed like any circuit, but is
//! saved as a circuit of the user's own, along with the files it uses, and
//! what its memories, tapes and disks hold is kept in the user's data
//! folder. So nothing of theirs is in the folder that the next version
//! replaces. In development mode ([`Examples::development`]) an example is
//! saved in place, as any other circuit.

use std::ffi::OsStr;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use dls_format::{CircuitFile, files};

use crate::saves::Place;

/// How the examples are treated, and which one is open.
#[derive(Default)]
pub(super) struct Examples {
    /// Examples are saved in place.
    pub development: bool,
    /// The user's data folder, for what the memories of examples hold.
    /// Nothing is kept without one.
    pub data: Option<PathBuf>,
    /// The folder of the examples that came with the program, for File >
    /// Examples.
    pub folder: Option<PathBuf>,
    /// The circuits in `folder`, once asked for.
    circuits: Option<Vec<PathBuf>>,
    /// The open circuit, if it is an example.
    open: Option<Example>,
    /// Where what the memories of the open circuit hold is kept. Chosen
    /// when it is opened: to change it then would set aside what is there.
    place: Option<Place>,
}

impl Examples {
    /// The circuit at `path` was opened or saved there, or with `None` a
    /// new one was begun. An error if what was kept beside an example
    /// could not be taken over.
    pub fn opened(&mut self, path: Option<&Path>) -> Result<(), String> {
        // In development mode there may be a new one.
        self.circuits = None;
        self.open = path.and_then(Example::at);
        self.place = path.map(Place::beside);
        let Some(example) = self.open.as_ref().filter(|_| !self.development) else { return Ok(()) };
        self.place = None;
        let Some(data) = &self.data else { return Ok(()) };
        let folder = data.join("examples").join(example.path.with_extension(""));
        let taken = take_over(&example.folder.join(&example.path), &folder);
        self.place = Some(Place::in_folder(folder, &stem(&example.path)));
        taken
    }

    /// The example circuits that came with the program, in order, but
    /// those of plugins, which need their plugin loaded.
    pub fn circuits(&mut self) -> &[PathBuf] {
        self.circuits.get_or_insert_with(|| {
            let mut found = Vec::new();
            if let Some(folder) = &self.folder {
                find_circuits(folder, &mut found);
                found.retain(|path| !path.starts_with(folder.join("plugins")));
            }
            found.sort();
            found
        })
    }

    pub fn place(&self) -> Option<&Place> {
        self.place.as_ref()
    }

    /// True if the open circuit is an example that cannot be saved in
    /// place.
    pub fn is_protected(&self) -> bool {
        self.open.is_some() && !self.development
    }

    /// Readies `path` to have the open circuit, `file`, saved to it: an
    /// example is not written over, and one saved elsewhere takes the
    /// files it uses along.
    pub fn prepare(&self, file: &CircuitFile, path: &Path) -> Result<(), String> {
        if !self.development && Example::at(path).is_some() {
            return Err("the examples are protected. Save it in a folder of your own, or turn on File > \
                        Development mode"
                .into());
        }
        match &self.open {
            Some(example) => copy_files(example, file, path),
            None => Ok(()),
        }
    }
}

/// An example circuit that came with the program.
struct Example {
    /// The folder of all examples, absolute.
    folder: PathBuf,
    /// The circuit in it.
    path: PathBuf,
}

impl Example {
    /// The example at `path`, if that is in an examples folder: one called
    /// so, beside the program or its source.
    fn at(path: &Path) -> Option<Example> {
        let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let parent = parent.canonicalize().ok()?;
        let folder = parent.ancestors().find(|folder| is_examples(folder))?.to_path_buf();
        let path = parent.strip_prefix(&folder).ok()?.join(path.file_name()?);
        Some(Example { folder, path })
    }
}

/// The folder of the examples that came with `program`: beside it, or for
/// one built from source, in a folder above it. Cargo has a folder of that
/// name too, without circuits.
pub(super) fn folder_of(program: &Path) -> Option<PathBuf> {
    let above = |program: &Path| {
        program.ancestors().skip(1).map(|above| above.join("examples")).find(|folder| {
            let mut found = Vec::new();
            if is_examples(folder) {
                find_circuits(folder, &mut found);
            }
            !found.is_empty()
        })
    };
    // Where a link to it leads only if need be: on Windows, paths get an
    // unusual form by that.
    above(program).or_else(|| above(&program.canonicalize().ok()?))
}

/// Adds the circuit files in `folder` and the folders in it to `found`.
fn find_circuits(folder: &Path, found: &mut Vec<PathBuf>) {
    for entry in folder.read_dir().into_iter().flatten().flatten() {
        let path = entry.path();
        // (Links to folders are not followed: they could go in circles.)
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            find_circuits(&path, found);
        } else if path.extension().is_some_and(|e| e == "ron") {
            found.push(path);
        }
    }
}

fn is_examples(folder: &Path) -> bool {
    let Some(beside) = folder.parent().filter(|_| folder.file_name() == Some(OsStr::new("examples"))) else {
        return false;
    };
    ["crates/dls-format", "source/crates/dls-format"].iter().any(|source| beside.join(source).is_dir())
        || beside.join(format!("dls{}", std::env::consts::EXE_SUFFIX)).is_file()
}

fn stem(path: &Path) -> String {
    path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

/// Copies the save files beside `circuit` to `folder`, unless there is
/// such a folder: they are taken over once. They stay where they are.
fn take_over(circuit: &Path, folder: &Path) -> Result<(), String> {
    if folder.exists() {
        return Ok(());
    }
    let start = format!("{}.", stem(circuit));
    let beside = circuit.parent().and_then(|p| p.read_dir().ok()).into_iter().flatten().flatten();
    let saved: Vec<_> = beside
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            name.strip_prefix(&start).is_some_and(|rest| rest.contains(".save."))
        })
        .collect();
    if saved.is_empty() {
        return Ok(());
    }
    // All of them or none: the folder gets its name when it is complete.
    let mut new = folder.as_os_str().to_owned();
    new.push(".new");
    let new = PathBuf::from(new);
    let copy = || {
        std::fs::create_dir_all(&new)?;
        for entry in &saved {
            std::fs::copy(entry.path(), new.join(entry.file_name()))?;
        }
        std::fs::rename(&new, folder)
    };
    copy().map_err(|e| {
        format!("What was saved with this example could not be copied to {}: {e}", folder.display())
    })
}

/// Copies the files that `file`, the open `example`, uses to where it is
/// saved, `path`, by the same names. Writes nothing if a file there is in
/// the way.
fn copy_files(example: &Example, file: &CircuitFile, path: &Path) -> Result<(), String> {
    let original = example.folder.join(&example.path);
    let from = original.parent().unwrap_or(Path::new("")).to_path_buf();
    let to = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    if to.canonicalize().is_ok_and(|to| to == from) {
        return Ok(());
    }
    // What the circuit on disk uses too: as it is being edited, it may
    // not build, and then not all of its files are read.
    let ((), read) = files::record(|| {
        let _ = file.build();
        let _ = CircuitFile::load(&original).map(|f| f.build().map(|_| ()));
    });
    let mut copies = Vec::new();
    for source in read.files {
        let source = source.canonicalize().map_err(|e| format!("{}: {e}", source.display()))?;
        if source == original {
            continue;
        }
        let name = source
            .strip_prefix(&from)
            .map_err(|_| format!("it uses {}, which is not in its folder", source.display()))?;
        let bytes = std::fs::read(&source).map_err(|e| format!("{}: {e}", source.display()))?;
        let copy = to.join(name);
        let in_the_way = match std::fs::read(&copy) {
            Ok(there) if there == bytes && copy != path => continue,
            Ok(_) => true,
            Err(e) => copy == path || e.kind() != ErrorKind::NotFound,
        };
        if in_the_way {
            return Err(format!(
                "it uses a file called {}, and there is another one there. Choose an empty folder",
                name.display()
            ));
        }
        copies.push((copy, bytes));
    }
    for (copy, bytes) in copies {
        let folder = copy.parent().unwrap_or(to);
        std::fs::create_dir_all(folder)
            .and_then(|()| std::fs::write(&copy, bytes))
            .map_err(|e| format!("{}: {e}", copy.display()))?;
    }
    Ok(())
}

/// Where to suggest saving the user's own copy of an example.
pub(super) fn own_folder() -> Option<PathBuf> {
    let home = std::env::home_dir()?;
    Some(home.join("Documents")).filter(|d| d.is_dir()).or(Some(home))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::EditorApp;

    /// A download in a folder of its own, with one example that uses a
    /// ROM image and a subcircuit.
    struct Download(PathBuf);

    impl Download {
        fn new(name: &str) -> Download {
            let folder = std::env::temp_dir().join(format!("dls-examples-{name}-{}", std::process::id()));
            std::fs::remove_dir_all(&folder).ok();
            let here = Download(folder.clone());
            std::fs::create_dir_all(folder.join("source/crates/dls-format")).unwrap();
            std::fs::create_dir_all(folder.join("examples/computer/parts")).unwrap();
            std::fs::create_dir_all(folder.join("mine")).unwrap();
            let write = |name: &str, text: &str| {
                std::fs::write(folder.join("examples/computer").join(name), text).unwrap();
            };
            write("rom.bin", "0123456789abcdef");
            write(
                "parts/inverter.ron",
                r#"Circuit(format_version: 5, name: "inverter", nets: { "a": 1, "b": 1 }, parts: {
                    "in": (kind: Port(dir: In), pins: { "out": "a" }),
                    "not": (kind: Not(), pins: { "in": "a", "out": "b" }),
                    "out": (kind: Port(dir: Out), pins: { "in": "b" }),
                })"#,
            );
            write(
                "computer.ron",
                r#"Circuit(format_version: 5, name: "computer", nets: { "addr": 4, "data": 8 }, parts: {
                    "sw": (kind: Input(width: 4), pins: { "out": "addr" }),
                    "rom": (kind: Rom(addr_width: 4, data_width: 8, image: "rom.bin"),
                            pins: { "addr": "addr", "data": "data" }),
                    "sub": (kind: Subcircuit(path: "parts/inverter.ron")),
                })"#,
            );
            here
        }

        fn example(&self) -> PathBuf {
            self.0.join("examples/computer/computer.ron")
        }

        fn open(&self) -> EditorApp {
            let mut app = EditorApp::for_tests();
            app.examples.data = Some(self.0.join("data"));
            app.open_path(&self.example());
            assert!(app.path.is_some(), "{:?}", app.status);
            app
        }
    }

    impl Drop for Download {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }

    fn error(app: &EditorApp) -> &str {
        app.status.as_ref().filter(|(_, error)| *error).map_or("", |(text, _)| text)
    }

    #[test]
    fn examples_are_those_beside_the_program_or_its_source() {
        let here = Download::new("found");
        let example = Example::at(&here.example()).unwrap();
        assert_eq!(example.path, Path::new("computer/computer.ron"));
        assert!(Example::at(&here.0.join("examples/new.ron")).is_some());
        assert!(Example::at(&here.0.join("mine/computer.ron")).is_none());
        // A folder of the user's that only has the same name.
        std::fs::create_dir_all(here.0.join("mine/examples")).unwrap();
        assert!(Example::at(&here.0.join("mine/examples/own.ron")).is_none());
        let source = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/counter.ron"));
        assert_eq!(Example::at(source).unwrap().path, Path::new("counter.ron"));
    }

    #[test]
    fn the_examples_that_came_with_a_program_are_found() {
        let here = Download::new("came-with");
        let examples = here.0.join("examples");
        // As in a download, and as built from source, where Cargo has an
        // examples folder beside the programs.
        let dls = format!("dls{}", std::env::consts::EXE_SUFFIX);
        std::fs::create_dir_all(here.0.join("target/release/examples")).unwrap();
        for folder in ["", "target/release"] {
            let folder = here.0.join(folder);
            std::fs::write(folder.join(&dls), "").unwrap();
            std::fs::write(folder.join("digilogisim"), "").unwrap();
            assert_eq!(folder_of(&folder.join("digilogisim")), Some(examples.clone()));
        }
        // As the package for Debian has it: started by a link.
        #[cfg(unix)]
        {
            let bin = Download::new("came-with-bin").0.join("bin");
            std::fs::create_dir_all(&bin).unwrap();
            std::os::unix::fs::symlink(here.0.join("digilogisim"), bin.join("digilogisim")).unwrap();
            let found = folder_of(&bin.join("digilogisim"));
            std::fs::remove_dir_all(bin.parent().unwrap()).unwrap();
            assert_eq!(found, Some(examples.canonicalize().unwrap()));
        }
        assert_eq!(folder_of(&std::env::temp_dir().join("digilogisim")), None);
    }

    #[test]
    fn the_examples_menu_opens_an_example() {
        use egui_kittest::kittest::Queryable;
        let here = Download::new("menu");
        std::fs::create_dir_all(here.0.join("examples/plugins")).unwrap();
        std::fs::write(here.0.join("examples/plugins/noise.ron"), "").unwrap();
        let mut app = EditorApp::for_tests();
        app.examples.folder = Some(here.0.join("examples"));
        let mut h = egui_kittest::Harness::builder()
            .with_size([1000.0, 700.0])
            .build_ui_state(|ui, app: &mut EditorApp| app.frame(ui), app);
        h.run();
        h.get_by_label("File").click();
        h.run();
        h.get_by_label("Examples").click();
        h.run();
        h.get_by_label("computer/parts/inverter.ron");
        assert!(h.query_by_label("plugins/noise.ron").is_none(), "it needs its plugin");
        h.get_by_label("computer/computer.ron").click();
        h.run();
        assert_eq!(h.state().path, Some(here.example()));
        assert!(h.state().examples.is_protected());
    }

    #[test]
    fn an_example_is_not_written_over_but_in_development_mode() {
        let here = Download::new("protected");
        let mut app = here.open();
        assert!(app.examples.is_protected());
        let before = std::fs::read(here.example()).unwrap();
        for name in ["computer/computer.ron", "computer/rom.bin", "new.ron"] {
            assert!(!app.save_to(&here.0.join("examples").join(name)));
            assert!(error(&app).contains("protected"), "{}", error(&app));
        }
        assert!(!here.0.join("examples/new.ron").exists());
        assert_eq!(std::fs::read(here.example()).unwrap(), before);

        app.examples.development = true;
        assert!(app.save_to(&here.example()), "{}", error(&app));
        assert_ne!(std::fs::read(here.example()).unwrap(), before, "written as the editor writes it");
    }

    #[test]
    fn a_copy_of_an_example_takes_its_files_along() {
        let here = Download::new("copied");
        let mut app = here.open();
        let mine = here.0.join("mine/my_computer.ron");
        assert!(app.save_to(&mine), "{}", error(&app));
        for name in ["rom.bin", "parts/inverter.ron"] {
            assert!(here.0.join("mine").join(name).is_file(), "{name}");
        }
        assert!(!here.0.join("mine/computer.ron").exists());
        CircuitFile::load(&mine).unwrap().build().unwrap();
        // From now on it is a circuit like any other.
        assert!(!app.examples.is_protected());
        assert!(app.save_to(&mine), "{}", error(&app));
        assert_eq!(app.examples.place(), Some(&Place::beside(&mine)));
    }

    /// Every example can be saved elsewhere, and works there.
    #[test]
    fn every_example_can_be_copied() {
        let here = Download::new("all");
        let mut found = Vec::new();
        find_circuits(Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples")), &mut found);
        let mut copied = 0;
        for (i, example) in found.iter().enumerate() {
            let mut app = EditorApp::for_tests();
            app.open_path(example);
            // (One needs a plugin.)
            if app.path.is_none() || app.document().file().build().is_err() {
                continue;
            }
            let folder = here.0.join(format!("mine/{i}"));
            std::fs::create_dir_all(&folder).unwrap();
            let copy = folder.join(example.file_name().unwrap());
            assert!(app.save_to(&copy), "{}: {}", example.display(), error(&app));
            let built = CircuitFile::load(&copy).unwrap().build();
            assert!(built.is_ok(), "{}: {}", example.display(), built.err().unwrap());
            copied += 1;
        }
        assert!(copied >= 50, "only {copied}");
    }

    #[test]
    fn a_copy_of_an_example_writes_over_nothing_else() {
        let here = Download::new("in-the-way");
        std::fs::write(here.0.join("mine/rom.bin"), "another").unwrap();
        let mut app = here.open();
        assert!(!app.save_to(&here.0.join("mine/computer.ron")));
        assert!(error(&app).contains("rom.bin"), "{}", error(&app));
        assert_eq!(std::fs::read(here.0.join("mine/rom.bin")).unwrap(), b"another");
        for name in ["computer.ron", "parts"] {
            assert!(!here.0.join("mine").join(name).exists(), "{name}");
        }
        // Nor may the circuit take the name of a file it uses.
        assert!(!app.save_to(&here.0.join("data/rom.bin")));
    }

    #[test]
    fn what_an_example_keeps_is_taken_over_once() {
        let here = Download::new("saves");
        let old = here.0.join("examples/computer/computer.ram.save.bin");
        std::fs::write(&old, "first").unwrap();
        let app = here.open();
        let folder = here.0.join("data/examples/computer/computer");
        assert_eq!(app.examples.place(), Some(&Place::in_folder(folder.clone(), "computer")));
        let new = folder.join("computer.ram.save.bin");
        assert_eq!(std::fs::read(&new).unwrap(), b"first");
        assert!(old.is_file(), "it stays where it was");

        // Forgotten, it does not come back.
        std::fs::remove_file(&new).unwrap();
        here.open();
        assert!(!new.exists());

        let mut app = here.open();
        app.examples.development = true;
        assert_eq!(
            app.examples.place().unwrap(),
            &Place::in_folder(folder, "computer"),
            "until it is opened"
        );
        app.open_path(&here.example());
        assert_eq!(app.examples.place(), Some(&Place::beside(&here.example())));
    }
}
