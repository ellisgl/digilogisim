//! Installs a release over the running one, for [`updates`](super::updates).
//!
//! A download has a list of its files with their checksums
//! ([`LIST`], written by `scripts/package.sh`). Only a folder with that
//! list is updated: a build from source or a Debian package is not. The
//! files of the old version, changed or not, go to the folder
//! `previous/VERSION`, from which it can still be started. Files that are
//! not on the list are the user's and stay where they are, unless the new
//! version has a file of the same name: then theirs goes there too.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};

use ring::digest;

/// A download's list of its files.
const LIST: &str = "files.sha256";
/// Where the new version is got ready.
const WORK: &str = ".update";
/// Where old versions go.
const PREVIOUS: &str = "previous";
/// No download is near this size.
const MOST: u64 = 1 << 30;

/// The target triple of the download for this system, if there is one.
pub const TARGET: Option<&str> = if cfg!(all(target_os = "linux", target_arch = "x86_64", target_env = "gnu"))
{
    Some("x86_64-unknown-linux-gnu")
} else if cfg!(all(target_os = "linux", target_arch = "aarch64", target_env = "gnu")) {
    Some("aarch64-unknown-linux-gnu")
} else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
    Some("x86_64-pc-windows-msvc")
} else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
    Some("aarch64-apple-darwin")
} else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
    Some("x86_64-apple-darwin")
} else {
    None
};

/// The name of the download of `version` for `target`.
pub fn archive_name(version: &str, target: &str) -> String {
    let extension = if target.contains("windows") { "zip" } else { "tar.gz" };
    format!("digilogisim-v{version}-{target}.{extension}")
}

fn program() -> String {
    format!("digilogisim{}", std::env::consts::EXE_SUFFIX)
}

/// A file to download.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Archive {
    pub url: String,
    pub size: u64,
    /// In hexadecimal, lower case.
    pub sha256: String,
}

/// How far an installation is, shared with the window that shows it.
#[derive(Default)]
pub struct Progress {
    /// Bytes downloaded.
    pub done: AtomicU64,
    stage: AtomicU8,
}

const GETTING_READY: u8 = 0;
const REPLACING: u8 = 1;
const CANCELLED: u8 = 2;

impl Progress {
    /// Stops the installation. False if it is too late for that, as files
    /// are being replaced.
    pub fn cancel(&self) -> bool {
        self.pass_to(CANCELLED)
    }

    fn pass_to(&self, stage: u8) -> bool {
        self.stage.compare_exchange(GETTING_READY, stage, Ordering::SeqCst, Ordering::SeqCst).is_ok()
    }

    fn check(&self) -> Result<(), String> {
        if self.stage.load(Ordering::SeqCst) == CANCELLED { Err("cancelled".into()) } else { Ok(()) }
    }
}

/// A new version in its place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    /// The program to start.
    pub program: PathBuf,
    /// Where the old version is.
    pub previous: PathBuf,
    /// The files there that the user had changed.
    pub changed: Vec<String>,
}

/// Opens a download to read it.
pub type Open = Arc<dyn Fn(&Archive) -> Result<Box<dyn Read>, String> + Send + Sync>;

/// Installs releases in a folder.
#[derive(Clone)]
pub struct Installer {
    /// The folder of the running version.
    folder: PathBuf,
    target: String,
    open: Open,
    /// Starts a program to ask its version.
    ask_version: fn(&Path) -> Result<String, String>,
}

impl Installer {
    /// One for the folder the running program is in, or why that cannot be
    /// updated.
    pub fn here(version: &str, open: Open) -> Result<Installer, String> {
        let target = TARGET.ok_or("there is no download for this system")?;
        let program = std::env::current_exe().map_err(|e| e.to_string())?;
        // The program itself, if a link to it was started. (On Windows that
        // would give a path that not all programs understand.)
        let program = if cfg!(windows) { program } else { program.canonicalize().unwrap_or(program) };
        let folder = program.parent().ok_or("the program is in no folder")?;
        Installer { folder: folder.to_path_buf(), target: target.into(), open, ask_version }.checked(version)
    }

    fn checked(self, version: &str) -> Result<Installer, String> {
        let folder = &self.folder;
        if !folder.join(LIST).is_file() {
            return Err("this copy is not from a download".into());
        }
        let list = List::read(folder)?;
        if folder.parent().and_then(Path::file_name).is_some_and(|name| name == PREVIOUS) {
            return Err("this is a previous version, kept by an update".into());
        }
        if list.version != version || list.target != self.target || !list.files.contains_key(&program()) {
            return Err("the folder has another version's files".into());
        }
        let work = folder.join(WORK);
        let may_write = fs::create_dir_all(&work).and_then(|()| File::create(work.join("lock")));
        may_write.map_err(|e| format!("{} cannot be changed: {e}", folder.display()))?;
        // If another one is at work there, this leaves it be.
        let _ = fs::remove_dir(&work);
        Ok(self)
    }

    /// Downloads `version` from `archive`, checks it and puts it in place.
    /// If that fails, the old version is as it was.
    pub fn install(
        &self,
        version: &str,
        archive: &Archive,
        progress: &Progress,
    ) -> Result<Installed, String> {
        let work = self.folder.join(WORK);
        let said = |what: &str, e: io::Error| format!("{what}: {e}");
        fs::create_dir_all(&work).map_err(|e| said("cannot write to the program's folder", e))?;
        let lock =
            File::create(work.join("lock")).map_err(|e| said("cannot write to the program's folder", e))?;
        lock.try_lock().map_err(|_| "another Digilogisim is installing an update".to_string())?;

        let result = self.install_locked(&work, version, archive, progress);
        let _ = fs::remove_dir_all(work.join("new"));
        let _ = fs::remove_file(work.join("archive"));
        drop(lock);
        let _ = fs::remove_file(work.join("lock"));
        let _ = fs::remove_dir(&work);
        result
    }

    fn install_locked(
        &self,
        work: &Path,
        version: &str,
        archive: &Archive,
        progress: &Progress,
    ) -> Result<Installed, String> {
        let (packed, new) = (work.join("archive"), work.join("new"));
        // From an update that was cut off.
        if new.exists() {
            fs::remove_dir_all(&new).map_err(|e| format!("cannot clear {}: {e}", new.display()))?;
        }
        self.download(archive, &packed, progress)?;
        unpack(&packed, &new, self.target.contains("windows"), progress)?;
        let list = List::read(&new)?;
        if list.version != version || list.target != self.target {
            return Err(format!("the download is version {} for {}", list.version, list.target));
        }
        for (name, sum) in &list.files {
            progress.check()?;
            if checksum(&new.join(name)).map_err(|e| format!("{name} in the download: {e}"))? != *sum {
                return Err(format!("{name} in the download is damaged"));
            }
        }
        // That it starts on this system, before the old one is moved.
        let program = program();
        if !list.files.contains_key(&program) {
            return Err("the download has no editor in it".into());
        }
        let says = (self.ask_version)(&new.join(&program))
            .map_err(|e| format!("the new version does not start on this system: {e}"))?;
        if says.trim() != format!("digilogisim {version}") {
            return Err(format!("the new version calls itself {:?}", says.trim()));
        }
        if !progress.pass_to(REPLACING) {
            return Err("cancelled".into());
        }
        self.replace(&new, &list)
    }

    fn download(&self, archive: &Archive, to: &Path, progress: &Progress) -> Result<(), String> {
        if archive.size > MOST {
            return Err("the download is too large to be right".into());
        }
        let mut from = (self.open)(archive)?;
        let mut to = File::create(to).map_err(|e| e.to_string())?;
        let mut sum = digest::Context::new(&digest::SHA256);
        let mut buffer = vec![0; 1 << 16];
        let mut done = 0;
        loop {
            progress.check()?;
            let n = match from.read(&mut buffer) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(format!("the download stopped: {e}")),
            };
            done += n as u64;
            if done > archive.size {
                return Err("the download is longer than it should be".into());
            }
            to.write_all(&buffer[..n]).map_err(|e| format!("cannot keep the download: {e}"))?;
            sum.update(&buffer[..n]);
            progress.done.store(done, Ordering::Relaxed);
        }
        if done != archive.size {
            return Err("the download stopped early".into());
        }
        if hex(sum.finish().as_ref()) != archive.sha256 {
            return Err("the download is damaged: its checksum is not the one GitHub gives".into());
        }
        Ok(())
    }

    /// Moves the old version out and the one in `new`, with the files of
    /// `list`, in.
    fn replace(&self, new: &Path, list: &List) -> Result<Installed, String> {
        let folder = &self.folder;
        let old = List::read(folder)?;
        let all = folder.join(PREVIOUS);
        for entry in all.read_dir().into_iter().flatten().flatten() {
            remove_version(&entry.path());
        }
        // What the user changed in a version stays, and has its name.
        let previous = (1..)
            .map(|n| all.join(if n == 1 { old.version.clone() } else { format!("{}-{n}", old.version) }))
            .find(|path| !path.exists())
            .expect("there is no end to the numbers");

        let is_there = |name: &str| folder.join(name).symlink_metadata().is_ok_and(|file| !file.is_dir());
        let changed = old.files.iter().filter(|(name, sum)| {
            is_there(name) && !checksum(&folder.join(name)).is_ok_and(|found| found == **sum)
        });
        let mut changed: Vec<String> = changed.map(|(name, _)| name.clone()).collect();
        let theirs = list.files.keys().filter(|name| !old.files.contains_key(*name) && is_there(name));
        changed.extend(theirs.cloned());

        // The programs and the list last: cut off before that, the old
        // version still starts, and can be updated again.
        let names: BTreeSet<&String> = old.files.keys().chain(list.files.keys()).collect();
        let (programs, mut names): (Vec<&str>, Vec<&str>) =
            names.into_iter().map(String::as_str).partition(|name| !name.contains('/'));
        names.extend(programs);
        names.push(LIST);

        let mut moves = Moves::default();
        let moved: Result<(), String> = names.iter().try_for_each(|name| {
            if is_there(name) {
                moves.rename(&folder.join(name), &previous.join(name))?;
            }
            if *name == LIST || list.files.contains_key(*name) {
                moves.rename(&new.join(name), &folder.join(name))?;
            }
            Ok(())
        });
        if let Err(e) = moved {
            let undone = moves.undo();
            remove_empty(&previous, old.files.keys());
            let _ = fs::remove_dir(&all);
            return Err(match undone {
                Ok(()) => format!("{e}. The old version is as it was"),
                Err(undoing) => format!(
                    "{e}. Nor could the old version be put back ({undoing}): the rest of it is in {}",
                    previous.display()
                ),
            });
        }
        remove_empty(folder, old.files.keys());
        Ok(Installed { program: folder.join(program()), previous, changed })
    }
}

/// Files that were moved, to be moved back if one cannot be.
#[derive(Default)]
struct Moves(Vec<(PathBuf, PathBuf)>);

impl Moves {
    fn rename(&mut self, from: &Path, to: &Path) -> Result<(), String> {
        let said = |e: io::Error| format!("{} cannot be replaced: {e}", from.display());
        fs::create_dir_all(to.parent().expect("it is in a folder")).map_err(said)?;
        fs::rename(from, to).map_err(said)?;
        self.0.push((from.to_path_buf(), to.to_path_buf()));
        Ok(())
    }

    /// Moves back all it can, and gives the first error.
    fn undo(self) -> Result<(), String> {
        let mut result = Ok(());
        for (from, to) in self.0.iter().rev() {
            if let Err(e) = fs::rename(to, from) {
                result = result.and(Err(format!("{}: {e}", from.display())));
            }
        }
        result
    }
}

/// The files of a version, by their checksums.
struct List {
    version: String,
    target: String,
    /// By path, with `/` between its parts.
    files: BTreeMap<String, String>,
}

impl List {
    fn read(folder: &Path) -> Result<List, String> {
        let path = folder.join(LIST);
        let text = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        List::parse(&text).ok_or_else(|| format!("{} makes no sense", path.display()))
    }

    /// Reads what `sha256sum` writes, after a line
    /// `# digilogisim VERSION TARGET`.
    fn parse(text: &str) -> Option<List> {
        let mut lines = text.lines();
        let mut about = lines.next()?.strip_prefix("# digilogisim ")?.split(' ');
        let (version, target) = (about.next()?.to_string(), about.next()?.to_string());
        // It becomes a folder's name.
        super::updates::Version::parse(&version)?;
        let files = lines.map(|line| {
            let (sum, name) = line.split_at_checked(64)?;
            // A star is for a file read as binary.
            let name = name.strip_prefix("  ").or_else(|| name.strip_prefix(" *"))?;
            let right = sum.bytes().all(|b| b.is_ascii_hexdigit()) && is_plain(name) && name != LIST;
            right.then(|| (name.to_string(), sum.to_ascii_lowercase()))
        });
        Some(List { version, target, files: files.collect::<Option<_>>()? })
    }
}

/// True if `name` is a path that stays in the folder it is in.
fn is_plain(name: &str) -> bool {
    !name.is_empty()
        && !name.contains(['\\', ':'])
        && Path::new(name).components().all(|part| matches!(part, Component::Normal(_)))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn checksum(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut sum = digest::Context::new(&digest::SHA256);
    let mut buffer = vec![0; 1 << 16];
    loop {
        match file.read(&mut buffer)? {
            0 => return Ok(hex(sum.finish().as_ref())),
            n => sum.update(&buffer[..n]),
        }
    }
}

/// Removes the version kept in `folder`, but nothing the user changed or
/// put there.
fn remove_version(folder: &Path) {
    let Ok(list) = List::read(folder) else { return };
    for (name, sum) in &list.files {
        let path = folder.join(name);
        if checksum(&path).is_ok_and(|found| found == *sum) {
            let _ = fs::remove_file(path);
        }
    }
    let _ = fs::remove_file(folder.join(LIST));
    remove_empty(folder, list.files.keys());
}

/// Removes the folders in `folder` that `names` were in, and then itself,
/// if they are empty.
fn remove_empty<'a>(folder: &Path, names: impl Iterator<Item = &'a String>) {
    let folders: BTreeSet<&Path> = names.flat_map(|name| Path::new(name).ancestors().skip(1)).collect();
    for inner in folders.into_iter().rev() {
        let _ = fs::remove_dir(folder.join(inner));
    }
}

/// Unpacks the download `packed`, without the folder everything in it is
/// in, to the folder `to`.
fn unpack(packed: &Path, to: &Path, is_zip: bool, progress: &Progress) -> Result<(), String> {
    let said = |e: &dyn std::fmt::Display| format!("the download cannot be unpacked: {e}");
    let place = |name: &str| -> Result<Option<PathBuf>, String> {
        let name = name.trim_end_matches('/');
        if !is_plain(name) {
            return Err(said(&format!("it has a file {name:?}")));
        }
        Ok(name.split_once('/').map(|(_, inner)| to.join(inner)))
    };
    let parent = |path: &Path| fs::create_dir_all(path.parent().expect("it is in a folder"));
    fs::create_dir_all(to).map_err(|e| said(&e))?;
    let file = BufReader::new(File::open(packed).map_err(|e| said(&e))?);
    let mut room = MOST;
    let mut take = |size: u64| {
        room = room.checked_sub(size).ok_or_else(|| said(&"it is too large"))?;
        progress.check()
    };
    if is_zip {
        let mut archive = zip::ZipArchive::new(file).map_err(|e| said(&e))?;
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).map_err(|e| said(&e))?;
            let name = entry.name().map_err(|e| said(&e))?.into_owned();
            let Some(path) = place(&name)? else { continue };
            if entry.is_dir() {
                continue;
            }
            take(entry.size())?;
            parent(&path).map_err(|e| said(&e))?;
            let mut out = BufWriter::new(File::create(&path).map_err(|e| said(&e))?);
            let size = entry.size();
            io::copy(&mut entry.by_ref().take(size), &mut out).map_err(|e| said(&e))?;
            out.flush().map_err(|e| said(&e))?;
        }
    } else {
        let mut archive = tar::Archive::new(flate2::bufread::GzDecoder::new(file));
        for entry in archive.entries().map_err(|e| said(&e))? {
            let mut entry = entry.map_err(|e| said(&e))?;
            let name = entry.path().map_err(|e| said(&e))?.to_string_lossy().into_owned();
            let kind = entry.header().entry_type();
            let Some(path) = place(&name)? else { continue };
            if kind.is_dir() {
                continue;
            }
            if !kind.is_file() {
                return Err(said(&format!("{name} is not a file")));
            }
            take(entry.size())?;
            parent(&path).map_err(|e| said(&e))?;
            entry.unpack(&path).map_err(|e| said(&e))?;
        }
    }
    Ok(())
}

/// What `program --version` prints.
fn ask_version(program: &Path) -> Result<String, String> {
    let output = Command::new(program).arg("--version").output().map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A folder that is removed after the test.
    pub struct Scratch(pub PathBuf);

    impl Scratch {
        pub fn new(name: &str) -> Scratch {
            let path = std::env::temp_dir().join(format!("dls-install-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Scratch(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn read(path: PathBuf) -> String {
        fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    }

    /// The files of a version: `files`, the program, and the list.
    fn version(version: &str, target: &str, files: &[(&str, &str)]) -> Vec<(String, String)> {
        let mut all: Vec<_> = files.iter().map(|(name, text)| (name.to_string(), text.to_string())).collect();
        all.push((program(), format!("digilogisim {version}")));
        let mut list = format!("# digilogisim {version} {target}\n");
        for (name, text) in &all {
            list += &format!("{}  {name}\n", hex(digest::digest(&digest::SHA256, text.as_bytes()).as_ref()));
        }
        all.push((LIST.into(), list));
        all
    }

    fn pack_tar(files: &[(String, String)]) -> Vec<u8> {
        let zipped = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        let mut tar = tar::Builder::new(zipped);
        for (name, text) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(text.len() as u64);
            header.set_mode(0o755);
            tar.append_data(&mut header, format!("download/{name}"), text.as_bytes()).unwrap();
        }
        tar.into_inner().unwrap().finish().unwrap()
    }

    fn pack_zip(files: &[(String, String)]) -> Vec<u8> {
        let names: Vec<String> = files.iter().map(|(name, _)| format!("download/{name}")).collect();
        crate::zip::archive(names.iter().zip(files).map(|(name, (_, text))| (name.as_str(), text.as_bytes())))
    }

    const LINUX: &str = "x86_64-unknown-linux-gnu";
    const WINDOWS: &str = "x86_64-pc-windows-msvc";

    /// An installer in `folder`, which has version 1.0.0, of a download
    /// of `packed`.
    pub fn installer(folder: &Path, target: &str, packed: Vec<u8>) -> (Installer, Archive) {
        for (name, text) in
            version("1.0.0", target, &[("examples/a.ron", "a1"), ("examples/old/b.ron", "b1")])
        {
            write(&folder.join(name), &text);
        }
        let archive = Archive {
            url: "https://example.com".into(),
            size: packed.len() as u64,
            sha256: hex(digest::digest(&digest::SHA256, &packed).as_ref()),
        };
        let open: Open = Arc::new(move |_| Ok(Box::new(io::Cursor::new(packed.clone()))));
        let ask_version = |program: &Path| fs::read_to_string(program).map_err(|e| e.to_string());
        (Installer { folder: folder.into(), target: target.into(), open, ask_version }, archive)
    }

    /// A download of version 2.0.0.
    pub fn second() -> Vec<u8> {
        pack_tar(&version("2.0.0", LINUX, &[("examples/a.ron", "a2"), ("examples/new/c.ron", "c2")]))
    }

    /// All files in `folder`, by name.
    fn files(folder: &Path) -> Vec<String> {
        fn walk(folder: &Path, start: &Path, out: &mut Vec<String>) {
            for entry in folder.read_dir().unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, start, out);
                } else {
                    let name = path.strip_prefix(start).unwrap().to_string_lossy().replace('\\', "/");
                    out.push(name);
                }
            }
        }
        let mut out = Vec::new();
        walk(folder, folder, &mut out);
        out.sort();
        out
    }

    #[test]
    fn a_new_version_takes_the_place_of_the_old() {
        for (target, zip) in [(LINUX, false), (WINDOWS, true)] {
            let dir = Scratch::new(if zip { "zip" } else { "tar" });
            let two = version("2.0.0", target, &[("examples/a.ron", "a2"), ("examples/new/c.ron", "c2")]);
            let packed = if zip { pack_zip(&two) } else { pack_tar(&two) };
            let (installer, archive) = installer(&dir.0, target, packed);
            write(&dir.0.join("examples/mine.ron"), "mine");
            let progress = Progress::default();
            let done =
                installer.clone().checked("1.0.0").unwrap().install("2.0.0", &archive, &progress).unwrap();
            assert_eq!(done.program, dir.0.join(program()));
            assert_eq!(done.changed, [""; 0]);
            assert_eq!(progress.done.load(Ordering::Relaxed), archive.size);
            for (name, text) in &two {
                assert_eq!(read(dir.0.join(name)), *text);
            }
            assert_eq!(read(dir.0.join("examples/mine.ron")), "mine");
            assert!(!dir.0.join("examples/old").exists() && !dir.0.join(WORK).exists());
            // The old one is complete.
            assert_eq!(done.previous, dir.0.join("previous/1.0.0"));
            assert_eq!(read(done.previous.join("examples/a.ron")), "a1");
            assert_eq!(read(done.previous.join(program())), "digilogisim 1.0.0");
            List::read(&done.previous).unwrap();
            let kept = Installer { folder: done.previous, ..installer };
            assert!(kept.checked("1.0.0").err().unwrap().contains("previous version"));
        }
    }

    #[cfg(unix)]
    #[test]
    fn programs_can_still_be_started() {
        use std::os::unix::fs::PermissionsExt;
        let dir = Scratch::new("mode");
        let (installer, archive) = installer(&dir.0, LINUX, second());
        let done = installer.install("2.0.0", &archive, &Progress::default()).unwrap();
        assert_eq!(fs::metadata(done.program).unwrap().permissions().mode() & 0o111, 0o111);
    }

    #[test]
    fn what_the_user_changed_is_kept() {
        let dir = Scratch::new("changed");
        let (installer, archive) = installer(&dir.0, LINUX, second());
        write(&dir.0.join("examples/a.ron"), "my a");
        // Not of the old version, but the new one has a file called so.
        write(&dir.0.join("examples/new/c.ron"), "my c");
        let done = installer.install("2.0.0", &archive, &Progress::default()).unwrap();
        assert_eq!(done.changed, ["examples/a.ron", "examples/new/c.ron"]);
        assert_eq!(read(dir.0.join("examples/a.ron")), "a2");
        assert_eq!(read(done.previous.join("examples/a.ron")), "my a");
        assert_eq!(read(done.previous.join("examples/new/c.ron")), "my c");

        // The next update removes that version, but not those.
        let three = pack_tar(&version("3.0.0", LINUX, &[]));
        let archive = Archive {
            size: three.len() as u64,
            sha256: hex(digest::digest(&digest::SHA256, &three).as_ref()),
            ..archive
        };
        let open: Open = Arc::new(move |_| Ok(Box::new(io::Cursor::new(three.clone()))));
        let installer = Installer { open, ..installer };
        let done = installer.install("3.0.0", &archive, &Progress::default()).unwrap();
        assert_eq!(files(&dir.0.join("previous/1.0.0")), ["examples/a.ron", "examples/new/c.ron"]);
        assert_eq!(done.previous, dir.0.join("previous/2.0.0"));
        assert!(!dir.0.join("examples").exists());
    }

    #[test]
    fn a_bad_download_changes_nothing() {
        let dir = Scratch::new("bad");
        let two = || version("2.0.0", LINUX, &[("examples/a.ron", "a2")]);
        let mut damaged = two();
        damaged[0].1 = "other".into();
        let mut renamed = two();
        renamed[1].1 = "digilogisim 9.9.9".into();
        renamed[2].1 = {
            let sum = hex(digest::digest(&digest::SHA256, b"digilogisim 9.9.9").as_ref());
            format!("# digilogisim 2.0.0 {LINUX}\n{sum}  {}\n", program())
        };
        for (packed, error) in [
            (pack_tar(&damaged), "a.ron in the download is damaged"),
            (pack_tar(&renamed), "calls itself"),
            (pack_tar(&version("2.0.1", LINUX, &[])), "is version 2.0.1"),
            (pack_tar(&version("2.0.0", WINDOWS, &[])), "for x86_64-pc-windows-msvc"),
            (pack_tar(&two()[..2]), LIST),
            (b"<html>".to_vec(), "cannot be unpacked"),
        ] {
            let (installer, archive) = installer(&dir.0, LINUX, packed);
            let before = files(&dir.0);
            let e = installer.install("2.0.0", &archive, &Progress::default()).unwrap_err();
            assert!(e.contains(error), "{e}");
            assert_eq!(files(&dir.0), before, "{error}");
        }
        let (installer, archive) = installer(&dir.0, LINUX, second());
        let before = files(&dir.0);
        for (archive, error) in [
            (Archive { sha256: "0".repeat(64), ..archive.clone() }, "checksum"),
            (Archive { size: archive.size + 1, ..archive.clone() }, "stopped early"),
            (Archive { size: archive.size - 1, ..archive.clone() }, "longer"),
        ] {
            let e = installer.install("2.0.0", &archive, &Progress::default()).unwrap_err();
            assert!(e.contains(error), "{e}");
        }
        let progress = Progress::default();
        assert!(progress.cancel());
        assert_eq!(installer.install("2.0.0", &archive, &progress).unwrap_err(), "cancelled");
        assert_eq!(files(&dir.0), before);
    }

    /// A folder where the new version has a file cannot be moved: what was
    /// moved before it goes back.
    #[test]
    fn a_move_that_fails_is_undone() {
        let dir = Scratch::new("undo");
        let (installer, archive) = installer(&dir.0, LINUX, second());
        write(&dir.0.join("examples/new/c.ron/mine.ron"), "mine");
        let before = files(&dir.0);
        let e = installer.install("2.0.0", &archive, &Progress::default()).unwrap_err();
        assert!(e.contains("c.ron cannot be replaced") && e.ends_with("as it was"), "{e}");
        assert_eq!(files(&dir.0), before);
        assert_eq!(read(dir.0.join("examples/a.ron")), "a1");
    }

    #[test]
    fn only_a_download_is_updated() {
        let dir = Scratch::new("which");
        let (installer, _) = installer(&dir.0, LINUX, Vec::new());
        assert!(installer.clone().checked("1.0.0").is_ok());
        assert!(installer.clone().checked("1.0.1").err().unwrap().contains("another version"));
        fs::remove_file(dir.0.join(LIST)).unwrap();
        assert!(installer.checked("1.0.0").err().unwrap().contains("not from a download"));
    }

    #[test]
    fn a_list_names_only_files_in_its_folder() {
        let sum = "0".repeat(64);
        let parse = |rest: &str| List::parse(&format!("# digilogisim 1.0.0 {LINUX}\n{sum}{rest}\n"));
        assert!(parse("  a b/c.ron").is_some_and(|list| list.files.contains_key("a b/c.ron")));
        assert!(parse(" *a").is_some());
        for bad in ["  ../a", "  /a", "  a/../../b", " a", "  c:a", "  a\\b", "  "] {
            assert!(parse(bad).is_none(), "{bad}");
        }
        assert!(List::parse("# digilogisim ../x y\n").is_none());
    }

    /// Two real downloads: `DLS_UPDATE_FOLDER` is an unpacked one, which is
    /// updated with the archive `DLS_UPDATE_ARCHIVE` of `DLS_UPDATE_VERSION`.
    #[test]
    #[ignore = "needs downloads"]
    fn a_real_download_is_installed() {
        let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("set {name}"));
        let path = var("DLS_UPDATE_ARCHIVE");
        let archive = Archive {
            url: String::new(),
            size: fs::metadata(&path).unwrap().len(),
            sha256: checksum(Path::new(&path)).unwrap(),
        };
        let open: Open = Arc::new(move |_| Ok(Box::new(File::open(&path).unwrap())));
        let folder = var("DLS_UPDATE_FOLDER").into();
        let installer = Installer { folder, target: TARGET.unwrap().into(), open, ask_version };
        let done = installer.install(&var("DLS_UPDATE_VERSION"), &archive, &Progress::default()).unwrap();
        println!("{done:?}");
    }
}
