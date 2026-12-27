//! The files a circuit reads (its own, its subcircuits' and its memories'
//! images): from disk, or from copies built into a program, so that a
//! compiled circuit can run where its files are not, or from files added
//! while it runs, as a browser's user picks them.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};

/// Files built into the program, by the path they were read at, and the
/// canonical form of each path that was canonicalized.
struct Builtin {
    files: HashMap<PathBuf, &'static [u8]>,
    canonical: HashMap<PathBuf, PathBuf>,
}

static BUILTIN: OnceLock<Builtin> = OnceLock::new();

/// Files added while the program runs ([`add`]), by path.
static ADDED: RwLock<Option<HashMap<PathBuf, Arc<[u8]>>>> = RwLock::new(None);

/// Adds a file at `path` that is not on disk, or replaces one: it is read
/// from here before the files built in and the disk. For a browser, which
/// has no disk, with a file the user picked.
pub fn add(path: impl Into<PathBuf>, bytes: Vec<u8>) {
    let mut added = ADDED.write().unwrap_or_else(|e| e.into_inner());
    added.get_or_insert_default().insert(tidy(&path.into()), bytes.into());
}

/// The file added at `path`, if any.
fn added(path: &Path) -> Option<Arc<[u8]>> {
    let added = ADDED.read().unwrap_or_else(|e| e.into_inner());
    added.as_ref()?.get(&tidy(path)).cloned()
}

thread_local! {
    static RECORDING: RefCell<Option<Recorded>> = const { RefCell::new(None) };
}

/// What a circuit read: see [`record`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Recorded {
    /// Each file read, by the path it was read at, once.
    pub files: Vec<PathBuf>,
    /// Each path canonicalized, and what it became.
    pub canonical: Vec<(PathBuf, PathBuf)>,
}

/// Builds files into the program: from now on, a path among `files`
/// (path, contents) is read from them rather than from disk, and a path
/// among `canonical` (path, canonical path) canonicalizes to its pair. For
/// a compiled circuit, given what [`record`] listed. Only the first call
/// counts.
pub fn build_in(
    files: &'static [(&'static str, &'static [u8])],
    canonical: &'static [(&'static str, &'static str)],
) {
    let _ = BUILTIN.set(Builtin {
        files: files.iter().map(|&(path, bytes)| (PathBuf::from(path), bytes)).collect(),
        canonical: canonical.iter().map(|&(from, to)| (PathBuf::from(from), PathBuf::from(to))).collect(),
    });
}

/// The paths of the files built in ([`build_in`]), in order.
pub fn built_in() -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> =
        BUILTIN.get().map(|b| b.files.keys().cloned().collect()).unwrap_or_default();
    paths.sort();
    paths
}

/// `path` with its `.` and `..` taken out, by its text alone.
fn tidy(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// Runs `f`, and lists the files it read on this thread.
pub fn record<T>(f: impl FnOnce() -> T) -> (T, Recorded) {
    let outer = RECORDING.with(|r| r.borrow_mut().replace(Recorded::default()));
    let result = f();
    let recorded = RECORDING.with(|r| std::mem::replace(&mut *r.borrow_mut(), outer)).unwrap_or_default();
    (result, recorded)
}

/// True if there is a file at `path`, on disk or not.
pub fn is_file(path: &Path) -> bool {
    added(path).is_some() || BUILTIN.get().is_some_and(|b| b.files.contains_key(path)) || path.is_file()
}

/// Reads the file at `path`.
pub fn read(path: &Path) -> io::Result<Vec<u8>> {
    let bytes = match (added(path), BUILTIN.get().and_then(|b| b.files.get(path))) {
        (Some(bytes), _) => bytes.to_vec(),
        (None, Some(bytes)) => bytes.to_vec(),
        (None, None) => std::fs::read(path)?,
    };
    RECORDING.with(|r| {
        if let Some(r) = r.borrow_mut().as_mut()
            && !r.files.iter().any(|p| p == path)
        {
            r.files.push(path.to_path_buf());
        }
    });
    Ok(bytes)
}

/// Reads the text file at `path`.
pub fn read_to_string(path: &Path) -> io::Result<String> {
    String::from_utf8(read(path)?).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// `path`, absolute, with no `.`, `..` or links.
pub(crate) fn canonicalize(path: &Path) -> io::Result<PathBuf> {
    let canonical = match BUILTIN.get().and_then(|b| b.canonical.get(path)) {
        Some(canonical) => canonical.clone(),
        // A built-in file that is not on disk, as in a browser, where
        // there is no disk.
        None => match path.canonicalize() {
            Ok(canonical) => canonical,
            Err(e) => {
                let tidy = tidy(path);
                let built_in = BUILTIN.get().is_some_and(|b| b.files.contains_key(&tidy));
                if built_in || added(&tidy).is_some() {
                    tidy
                } else {
                    return Err(e);
                }
            }
        },
    };
    RECORDING.with(|r| {
        if let Some(r) = r.borrow_mut().as_mut()
            && !r.canonical.iter().any(|(p, _)| p == path)
        {
            r.canonical.push((path.to_path_buf(), canonical.clone()));
        }
    });
    Ok(canonical)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn added_files_are_read_before_the_disk() {
        let dir = Path::new("/no/such/folder/dls-added");
        assert!(read(&dir.join("x.ron")).is_err());
        add(dir.join("x.ron"), b"first".to_vec());
        add(dir.join(".").join("x.ron"), b"added".to_vec());
        assert_eq!(read_to_string(&dir.join("x.ron")).unwrap(), "added", "replaced, by its tidy path");
        assert_eq!(canonicalize(&dir.join("sub/../x.ron")).unwrap(), dir.join("x.ron"));
    }

    #[test]
    fn files_read_are_recorded_and_can_be_built_in() {
        let dir = std::env::temp_dir().join(format!("dls-files-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.txt");
        std::fs::write(&file, "on disk").unwrap();
        let (text, recorded) = record(|| {
            let canonical = canonicalize(&dir.join(".").join("a.txt")).unwrap();
            read_to_string(&canonical).unwrap()
        });
        assert_eq!(text, "on disk");
        let canonical = file.canonicalize().unwrap();
        assert_eq!(recorded.files, std::slice::from_ref(&canonical));
        assert_eq!(recorded.canonical, [(dir.join(".").join("a.txt"), canonical)]);
        std::fs::remove_dir_all(&dir).unwrap();

        // Built in, a file is read where it is not on disk.
        build_in(&[("/nowhere/b.txt", b"built in")], &[("/nowhere/./b.txt", "/nowhere/b.txt")]);
        let canonical = canonicalize(Path::new("/nowhere/./b.txt")).unwrap();
        assert_eq!(read_to_string(&canonical).unwrap(), "built in");
        // One that was never canonicalized is found by its text.
        assert_eq!(canonicalize(Path::new("/nowhere/c/../b.txt")).unwrap(), Path::new("/nowhere/b.txt"));
        assert!(canonicalize(Path::new("/nowhere/c.txt")).is_err());
        assert_eq!(built_in(), [Path::new("/nowhere/b.txt")]);
    }
}
