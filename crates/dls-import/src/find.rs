//! The files that a circuit is spread over.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::free_name;

/// How many files and directories to look at for the circuits used.
const MOST_ENTRIES: usize = 20_000;

/// Finds circuits by the names of their files.
#[derive(Default)]
pub struct Finder {
    /// Where to look: the first is that of the main circuit.
    dirs: Vec<PathBuf>,
    /// What the names of the files end with.
    ending: &'static str,
    /// The files there, by name; made when it is first needed.
    index: Option<HashMap<String, PathBuf>>,
}

impl Finder {
    /// For the circuits that the one at `path` uses.
    pub fn new(path: &Path, libraries: &[PathBuf], ending: &'static str) -> Finder {
        let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let mut dirs = vec![dir.to_path_buf()];
        dirs.extend_from_slice(libraries);
        Finder { dirs, ending, index: None }
    }

    /// The file called `name`, beside the main one or in a directory below
    /// it or a library.
    pub fn locate(&mut self, name: &str) -> Option<PathBuf> {
        let name = name.rsplit(['/', '\\']).next()?;
        let beside = self.dirs.first()?.join(name);
        if dls_format::files::is_file(&beside) {
            return Some(beside);
        }
        let index = self.index.get_or_insert_with(|| {
            let mut index = HashMap::new();
            let mut left = MOST_ENTRIES;
            for dir in &self.dirs {
                look_in(dir, self.ending, 0, &mut left, &mut index);
            }
            index
        });
        index.get(name).cloned()
    }
}

/// Adds the circuits in `dir` and below it to `index`.
fn look_in(dir: &Path, ending: &str, depth: usize, left: &mut usize, index: &mut HashMap<String, PathBuf>) {
    let Ok(list) = std::fs::read_dir(dir) else { return };
    let mut list: Vec<_> = list.flatten().take(*left).collect();
    *left -= list.len();
    list.sort_by_key(|e| e.file_name());
    for entry in list {
        let Ok(kind) = entry.file_type() else { continue };
        let name = entry.file_name().to_string_lossy().into_owned();
        if kind.is_dir() && depth < 12 && !name.starts_with('.') {
            look_in(&entry.path(), ending, depth + 1, left, index);
        } else if name.ends_with(ending) {
            index.entry(name).or_insert_with(|| entry.path());
        }
    }
}

/// The file for a circuit called `name`, other than those `taken`.
pub fn circuit_file_name<'a>(name: &str, taken: impl Iterator<Item = &'a String> + Clone) -> String {
    let keep = |c: char| if c.is_alphanumeric() || "-_ .".contains(c) { c } else { '_' };
    let name: String = name.chars().map(keep).collect();
    let is_taken = |n: &str| taken.clone().any(|v| v.eq_ignore_ascii_case(&format!("{n}.ron")));
    format!("{}.ron", free_name(&name, is_taken))
}
