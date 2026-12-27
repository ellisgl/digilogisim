//! Reads circuits made with other logic simulators, as Digilogisim
//! circuit files: [`digital`] those of Digital (`.dig`) and [`logisim`]
//! those of Logisim and Logisim-evolution (`.circ`).
//!
//! An imported circuit keeps its parts where they were, on a grid of the
//! size of ours. A part that Digilogisim has under another name becomes
//! that part. One that it can build from its own, such as a subtractor,
//! becomes a small circuit in a file of its own, used as a subcircuit
//! ([`recipe`]). For one it cannot, the subcircuit is empty but has the
//! part's pins, so that its place is kept. What was changed on the way is
//! listed in [`Imported::notes`].

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use dls_format::CircuitFile;

mod build;
pub mod digital;
mod find;
pub mod logisim;
pub mod place;
pub mod recipe;

/// The directory, beside the circuit, of the circuits made for parts.
pub const PARTS_DIR: &str = "parts";

/// What came of importing a circuit.
#[derive(Debug, Default)]
pub struct Imported {
    /// The file of the circuit that was asked for.
    pub main: String,
    /// The files to write, by their path from the directory they go in,
    /// with `/` between its parts.
    pub files: BTreeMap<String, CircuitFile>,
    pub notes: Vec<Note>,
}

/// Something that is not as it was.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Note {
    /// True if the circuit does not work until something is done about it.
    pub broken: bool,
    /// The file it is in.
    pub file: String,
    pub text: String,
}

impl Imported {
    /// The files to write in `dir`, and what goes in each.
    pub fn files_in(&self, dir: &Path) -> impl Iterator<Item = (PathBuf, &CircuitFile)> {
        self.files.iter().map(move |(name, file)| (dir.join(name), file))
    }

    /// Those of its files that are in `dir` already.
    pub fn already_in(&self, dir: &Path) -> Vec<PathBuf> {
        self.files_in(dir).map(|(path, _)| path).filter(|path| path.exists()).collect()
    }

    /// Writes its files in `dir`, over any that are there.
    pub fn write(&self, dir: &Path) -> Result<(), ImportError> {
        for (path, file) in self.files_in(dir) {
            path.parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(&path, file.to_ron()))
                .map_err(|source| ImportError::Write { path: path.display().to_string(), source })?;
        }
        Ok(())
    }

    /// Its main circuit in `dir`, and how many more there are, in words.
    pub fn summary(&self, dir: &Path) -> String {
        let main = dir.join(&self.main).display().to_string();
        match self.files.len().saturating_sub(1) {
            0 => main,
            1 => format!("{main} and 1 more circuit"),
            n => format!("{main} and {n} more circuits"),
        }
    }
}

/// Where the circuits from the file at `path` go unless told otherwise:
/// beside it, or for a file of several circuits, in a directory of its
/// name.
pub fn default_dir(path: &Path) -> PathBuf {
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("circ")) {
        return path.with_extension("");
    }
    match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir.to_path_buf(),
        _ => PathBuf::from("."),
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error("cannot read {path}: {source}")]
    Io { path: String, source: std::io::Error },
    #[error("cannot write {path}: {source}")]
    Write { path: String, source: std::io::Error },
    #[error("{path} is not a circuit that can be read: {message}")]
    Format { path: String, message: String },
    #[error("{0}: only circuits of Digital (.dig) and Logisim (.circ) can be imported")]
    Unknown(String),
}

/// Reads the circuit at `path`, and those it uses. `libraries` are more
/// directories to look for them in.
pub fn import(path: &Path, libraries: &[PathBuf]) -> Result<Imported, ImportError> {
    match path.extension().and_then(|e| e.to_str()) {
        Some(e) if e.eq_ignore_ascii_case("dig") => digital::import(path, libraries),
        Some(e) if e.eq_ignore_ascii_case("circ") => logisim::import(path, libraries),
        _ => Err(ImportError::Unknown(path.display().to_string())),
    }
}

/// `text` as a name for a part or a file: letters, digits and `_`, and a
/// `~` in front if it had one.
pub fn clean_name(text: &str) -> String {
    let text = text.trim();
    let negated = text.starts_with(['~', '!', '/']);
    let mut name = String::new();
    for c in text.chars() {
        if c.is_alphanumeric() {
            name.push(c);
        } else if matches!(c, '+' | '-') && !name.is_empty() && text.ends_with(c) {
            // A supply or a signal's polarity: `D+` and `D-` are two pins.
            name.push(if c == '+' { 'p' } else { 'n' });
        } else if !name.is_empty() && !name.ends_with('_') && !matches!(c, '{' | '}' | '$' | '\\') {
            name.push('_');
        }
    }
    let name = name.trim_end_matches('_');
    if name.is_empty() {
        String::new()
    } else if negated {
        format!("~{name}")
    } else {
        name.to_string()
    }
}

/// `name`, or with a number after it, so that `taken` is false for it.
pub fn free_name(name: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(name) {
        return name.to_string();
    }
    (2..).map(|n| format!("{name}_{n}")).find(|n| !taken(n)).expect("there are enough numbers")
}

/// The order of a circuit's pins, as its file has it: nothing if they are
/// in the order of their names anyway.
fn port_order(names: Vec<String>) -> Vec<String> {
    if names.is_sorted() { Vec::new() } else { names }
}
