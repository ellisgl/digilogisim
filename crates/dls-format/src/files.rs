//! The files a circuit reads (its own, its subcircuits' and its memories'
//! images): from disk, or from copies built into a program, so that a
//! compiled circuit can run where its files are not.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Files built into the program, by the path they were read at, and the
/// canonical form of each path that was canonicalized.
struct Builtin {
    files: HashMap<PathBuf, &'static [u8]>,
    canonical: HashMap<PathBuf, PathBuf>,
}

static BUILTIN: OnceLock<Builtin> = OnceLock::new();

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

/// Runs `f`, and lists the files it read on this thread.
pub fn record<T>(f: impl FnOnce() -> T) -> (T, Recorded) {
    let outer = RECORDING.with(|r| r.borrow_mut().replace(Recorded::default()));
    let result = f();
    let recorded = RECORDING.with(|r| std::mem::replace(&mut *r.borrow_mut(), outer)).unwrap_or_default();
    (result, recorded)
}

/// Reads the file at `path`.
pub(crate) fn read(path: &Path) -> io::Result<Vec<u8>> {
    let bytes = match BUILTIN.get().and_then(|b| b.files.get(path)) {
        Some(bytes) => bytes.to_vec(),
        None => std::fs::read(path)?,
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
pub(crate) fn read_to_string(path: &Path) -> io::Result<String> {
    String::from_utf8(read(path)?).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// `path`, absolute, with no `.`, `..` or links.
pub(crate) fn canonicalize(path: &Path) -> io::Result<PathBuf> {
    let canonical = match BUILTIN.get().and_then(|b| b.canonical.get(path)) {
        Some(canonical) => canonical.clone(),
        None => path.canonicalize()?,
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
    }
}
