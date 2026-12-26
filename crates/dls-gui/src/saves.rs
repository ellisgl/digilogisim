//! Keeps what memories hold from one run to the next: those whose part is
//! `saved` (see [`dls_format::PartEntry::saved`]).
//!
//! What a memory holds goes to a save file of its own, as raw bytes, and
//! never to the image it started with. The save file is beside the circuit
//! or, for a compiled one, beside the program, and named after it and the
//! memory: `computer.ram.save.bin`. If the memory starts with an image or
//! contents of its own, a checksum of those is part of the name
//! (`computer.eeprom.1a2b3c4d.save.bin`): what was written over one image
//! is not put over another, and is there again when that image is.
//!
//! In a browser, which has no files, the browser's storage for the site
//! holds the same under the same names.

use std::collections::BTreeMap;
#[cfg(not(target_arch = "wasm32"))]
use std::path::Path;
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;

use dls_format::{Netlist, image, storage};
use web_time::{Duration, Instant};

/// How often a running circuit's memories are kept, at most.
const EVERY: Duration = Duration::from_secs(2);

/// The words of the memories to keep, by name, as read from the circuit.
pub type Contents = BTreeMap<String, Vec<Option<u64>>>;

/// Where save files go: a folder, or in a browser its storage; and what
/// their names start with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    #[cfg(not(target_arch = "wasm32"))]
    folder: PathBuf,
    name: String,
}

#[cfg(not(target_arch = "wasm32"))]
impl Place {
    /// Beside the circuit or program at `path`, and named after it.
    pub fn beside(path: &Path) -> Place {
        let folder = path.parent().map(Path::to_path_buf).unwrap_or_default();
        Place { folder, name: path.file_stem().unwrap_or_default().to_string_lossy().into_owned() }
    }

    /// Where the file is, to show the user.
    fn shown(&self, file: &str) -> String {
        self.folder.join(file).display().to_string()
    }

    /// Reads `file`, if there is one.
    fn read(&self, file: &str) -> Result<Option<Vec<u8>>, String> {
        match std::fs::read(self.folder.join(file)) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    /// Writes `file` whole: if that fails half way, the old one is still
    /// there.
    fn write(&self, file: &str, bytes: &[u8]) -> Result<(), String> {
        let (path, new) = (self.folder.join(file), self.folder.join(format!("{file}.new")));
        let written = std::fs::write(&new, bytes).and_then(|()| std::fs::rename(&new, &path));
        written.map_err(|e| {
            let _ = std::fs::remove_file(&new);
            e.to_string()
        })
    }

    fn rename(&self, file: &str, to: &str) -> Result<(), String> {
        std::fs::rename(self.folder.join(file), self.folder.join(to)).map_err(|e| e.to_string())
    }
}

#[cfg(target_arch = "wasm32")]
impl Place {
    /// In the browser's storage, for the circuit called `name`.
    pub fn in_browser(name: &str) -> Place {
        Place { name: name.to_string() }
    }

    fn shown(&self, file: &str) -> String {
        format!("{file} in the browser's storage")
    }

    fn storage() -> Result<web_sys::Storage, String> {
        let storage = web_sys::window().and_then(|w| w.local_storage().ok().flatten());
        storage.ok_or_else(|| "the browser does not let this page store anything".into())
    }

    fn key(file: &str) -> String {
        format!("digilogisim/{file}")
    }

    fn read(&self, file: &str) -> Result<Option<Vec<u8>>, String> {
        let text = Self::storage()?.get_item(&Self::key(file)).map_err(|_| "it cannot be read")?;
        let Some(text) = text else { return Ok(None) };
        let digits: Option<Vec<u8>> = text.chars().map(|c| Some(c.to_digit(16)? as u8)).collect();
        let digits = digits.ok_or("it is damaged")?;
        Ok(Some(digits.chunks(2).map(|d| d.iter().fold(0, |byte, digit| byte << 4 | digit)).collect()))
    }

    fn write(&self, file: &str, bytes: &[u8]) -> Result<(), String> {
        let text: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let full = "the browser's storage for this page is full";
        Self::storage()?.set_item(&Self::key(file), &text).map_err(|_| full.into())
    }

    fn rename(&self, file: &str, to: &str) -> Result<(), String> {
        let bytes = self.read(file)?.ok_or("it is gone")?;
        self.write(to, &bytes)?;
        Self::storage()?.remove_item(&Self::key(file)).map_err(|_| "it cannot be removed".into())
    }
}

/// A memory that is kept.
struct Kept {
    name: String,
    width: u32,
    /// Its save file's name, after the circuit's.
    file: String,
    /// What it starts with if there is no save file.
    own: Vec<u64>,
    /// What the save file holds, if there is one.
    saved: Option<Vec<u64>>,
    /// The save file is there but could not be used, so it is left alone.
    left: bool,
}

/// The memories of a circuit that are kept, and where.
#[derive(Default)]
pub struct Saves {
    place: Option<Place>,
    kept: Vec<Kept>,
    /// When to look at the memories again.
    due: Option<Instant>,
    /// Why a save file could not be read or written.
    pub error: Option<String>,
}

impl Saves {
    /// Starts the memories of `netlist` that are to be kept with what
    /// their save files at `place` hold. With no place (a circuit that was
    /// never saved), they start as they are, and are kept once there is
    /// one: see [`Saves::set_place`].
    pub fn open(netlist: &mut Netlist, place: Option<Place>) -> Saves {
        let mut saves = Saves::at(place);
        for part in netlist.parts.iter_mut().filter(|p| p.saved) {
            let Some(memory) = part.component.as_any_mut() else { continue };
            let (Some(own), Some(width)) = (storage::contents(memory), storage::word_width(memory)) else {
                continue;
            };
            let own: Vec<u64> = own.into_iter().map(|w| w.unwrap_or(0)).collect();
            let mut file = file_name(&part.name, &image::to_binary(&own, width));
            // On some disks `RAM` and `ram` are one file.
            while saves.kept.iter().any(|k| k.file.eq_ignore_ascii_case(&file)) {
                file.insert(0, '_');
            }
            let mut kept = Kept { name: part.name.clone(), width, file, own, saved: None, left: false };
            if let Some(place) = &saves.place {
                match kept.read(place) {
                    Ok(Some(words)) => match storage::set_contents(memory, &words) {
                        Ok(()) => kept.saved = Some(words),
                        Err(e) => saves.error = Some(format!("{}: {e}", kept.name)),
                    },
                    Ok(None) => {}
                    Err(e) => {
                        kept.left = true;
                        saves.error = Some(e);
                    }
                }
            }
            saves.kept.push(kept);
        }
        saves
    }

    /// No memories yet, to go to `place`.
    pub fn at(place: Option<Place>) -> Saves {
        Saves { place, ..Saves::default() }
    }

    pub fn place(&self) -> Option<&Place> {
        self.place.as_ref()
    }

    /// True if there is no memory to keep.
    pub fn is_empty(&self) -> bool {
        self.kept.is_empty()
    }

    /// The names of the memories to keep, and whether each has a save
    /// file.
    pub fn memories(&self) -> impl Iterator<Item = (&str, bool)> {
        self.kept.iter().map(|k| (k.name.as_str(), k.saved.is_some()))
    }

    /// True if it is time to [`Saves::keep`] what a running circuit's
    /// memories hold.
    pub fn is_due(&self) -> bool {
        !self.is_empty() && self.due.is_none_or(|due| Instant::now() >= due)
    }

    /// Reads what the memories hold with `read`, given each one's name.
    pub fn contents(&self, mut read: impl FnMut(&str) -> Option<Vec<Option<u64>>>) -> Contents {
        self.kept.iter().filter_map(|k| Some((k.name.clone(), read(&k.name)?))).collect()
    }

    /// Writes what the memories hold to their save files, if it changed. A
    /// word that is not known leaves the one kept as it is.
    pub fn keep(&mut self, contents: &Contents) {
        let start = Instant::now();
        let Some(place) = &self.place else { return };
        let mut error = None;
        for kept in self.kept.iter_mut().filter(|k| !k.left) {
            let Some(words) = contents.get(&kept.name) else { continue };
            let before = kept.saved.as_ref().unwrap_or(&kept.own);
            if words.iter().zip(before).all(|(word, old)| word.is_none_or(|w| w == *old)) {
                continue;
            }
            let words: Vec<u64> = words.iter().zip(before).map(|(word, old)| word.unwrap_or(*old)).collect();
            let file = format!("{}.{}", place.name, kept.file);
            match place.write(&file, &image::to_binary(&words, kept.width)) {
                Ok(()) => kept.saved = Some(words),
                Err(e) => error = Some(format!("cannot write {}: {e}", place.shown(&file))),
            }
        }
        if error.is_some() || !self.kept.iter().any(|k| k.left) {
            self.error = error;
        }
        // Not so often that a big memory takes much of the time.
        self.due = Some(Instant::now() + EVERY.max(start.elapsed() * 50));
    }

    /// Moves to `place`, as when the circuit is saved under another name:
    /// what the memories hold is written there the next time. Save files
    /// already there are set aside.
    pub fn set_place(&mut self, place: Option<Place>) {
        if self.place == place {
            return;
        }
        self.place = place;
        self.due = None;
        let Some(place) = &self.place else { return };
        self.error = None;
        for kept in &mut self.kept {
            kept.left = false;
            kept.saved = None;
            if let Err(e) = kept.set_aside(place) {
                kept.left = true;
                self.error = Some(e);
            }
        }
    }

    /// Forgets what was written to memory `name`, so that it starts with
    /// its own contents the next time. Its save file is not deleted but
    /// set aside, as `….save.old.bin`, in place of one set aside before.
    pub fn forget(&mut self, name: &str) -> Result<(), String> {
        let (Some(place), Some(kept)) = (&self.place, self.kept.iter_mut().find(|k| k.name == name)) else {
            return Ok(());
        };
        kept.set_aside(place)?;
        kept.saved = None;
        Ok(())
    }
}

impl Kept {
    /// The words its save file at `place` holds, if there is one.
    fn read(&self, place: &Place) -> Result<Option<Vec<u64>>, String> {
        let file = format!("{}.{}", place.name, self.file);
        let bytes = place.read(&file).map_err(|e| format!("cannot read {}: {e}", place.shown(&file)))?;
        let Some(bytes) = bytes else { return Ok(None) };
        let words = image::parse_binary(&bytes, self.width);
        if image::to_binary(&words, self.width) != bytes || words.len() != self.own.len() {
            let what = "is not what this memory held, so it is not used, or written over";
            return Err(format!("{} {what}", place.shown(&file)));
        }
        Ok(Some(words))
    }

    /// Renames its save file at `place`, if there is one.
    fn set_aside(&self, place: &Place) -> Result<(), String> {
        let file = format!("{}.{}", place.name, self.file);
        let old = format!("{}.old.bin", file.strip_suffix(".bin").unwrap_or(&file));
        let aside = match place.read(&file) {
            Ok(None) => Ok(()),
            Ok(Some(_)) => place.rename(&file, &old),
            Err(e) => Err(e),
        };
        aside.map_err(|e| format!("cannot set {} aside: {e}", place.shown(&file)))
    }
}

/// The name of the save file of memory `name`, which starts with `own`,
/// without the circuit's.
fn file_name(name: &str, own: &[u8]) -> String {
    let mut file = String::new();
    for c in name.chars() {
        match c {
            '/' => file.push('.'),
            c if c.is_alphanumeric() || c == '-' || c == '_' => file.push(c),
            _ => file.push('_'),
        }
    }
    if own.iter().any(|&b| b != 0) {
        // FNV-1a.
        let sum = own.iter().fold(0x811c_9dc5u32, |h, &b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193));
        file.push_str(&format!(".{sum:08x}"));
    }
    file + ".save.bin"
}

#[cfg(test)]
mod tests {
    use super::*;
    use dls_format::CircuitFile;

    /// An empty folder of its own, and the circuit in it.
    fn place(test: &str) -> (PathBuf, Place) {
        let folder = std::env::temp_dir().join(format!("dls-saves-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let place = Place::beside(&folder.join("computer.ron"));
        (folder, place)
    }

    fn netlist(contents: &str) -> Netlist {
        let text = format!(
            r#"Circuit(format_version: 5, name: "c", nets: {{}}, parts: {{
                "ram": (kind: Ram(addr_width: 1, data_width: 12), saved: true),
                "eeprom": (kind: Rom(addr_width: 1, data_width: 8, contents: "{contents}", interface: Bus,
                    write_time: "0s"), saved: true),
                "other": (kind: Ram(addr_width: 1, data_width: 8)),
            }})"#
        );
        CircuitFile::from_ron(&text).unwrap().netlist().unwrap()
    }

    fn held(netlist: &Netlist, name: &str) -> Vec<Option<u64>> {
        let part = netlist.parts.iter().find(|p| p.name == name).unwrap();
        storage::contents(part.component.as_any().unwrap()).unwrap()
    }

    fn files(folder: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(folder)
            .unwrap()
            .map(|f| f.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn contents(ram: [Option<u64>; 2], eeprom: [u64; 2]) -> Contents {
        BTreeMap::from([("ram".into(), ram.to_vec()), ("eeprom".into(), eeprom.map(Some).to_vec())])
    }

    #[test]
    fn a_memory_starts_with_what_it_held() {
        let (folder, place) = place("held");
        let mut first = netlist("11 22");
        let mut saves = Saves::open(&mut first, Some(place.clone()));
        assert!(saves.is_due());
        let read = saves.contents(|name| Some(held(&first, name)));
        assert_eq!(read.len(), 2, "not the one that is not saved");
        saves.keep(&read);
        assert!(files(&folder).is_empty(), "nothing was written to them");
        assert!(!saves.is_due());

        saves.keep(&contents([Some(0xabc), None], [0x11, 0x33]));
        assert_eq!(files(&folder).len(), 2);
        assert_eq!(std::fs::read(folder.join("computer.ram.save.bin")).unwrap(), [0xbc, 0x0a, 0, 0]);

        let mut second = netlist("11 22");
        let mut saves = Saves::open(&mut second, Some(place));
        assert_eq!(saves.error, None);
        assert_eq!(held(&second, "ram"), [Some(0xabc), Some(0)]);
        assert_eq!(held(&second, "eeprom"), [Some(0x11), Some(0x33)]);
        // Words that are not known do not take the place of those kept.
        saves.keep(&contents([None, Some(1)], [0x11, 0x33]));
        assert_eq!(std::fs::read(folder.join("computer.ram.save.bin")).unwrap(), [0xbc, 0x0a, 1, 0]);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn each_image_has_a_save_file_of_its_own() {
        let (folder, place) = place("images");
        Saves::open(&mut netlist("11 22"), Some(place.clone())).keep(&contents([None; 2], [0x55, 0x22]));
        let mut other = netlist("44 22");
        let mut saves = Saves::open(&mut other, Some(place.clone()));
        assert_eq!(held(&other, "eeprom"), [Some(0x44), Some(0x22)], "not what another image became");
        saves.keep(&contents([None; 2], [0x66, 0x22]));
        let mut again = netlist("11 22");
        Saves::open(&mut again, Some(place));
        assert_eq!(held(&again, "eeprom"), [Some(0x55), Some(0x22)]);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn forgetting_goes_back_to_the_original_and_sets_the_save_file_aside() {
        let (folder, place) = place("forget");
        let mut saves = Saves::open(&mut netlist("11 22"), Some(place.clone()));
        saves.keep(&contents([Some(1), Some(2)], [0x11, 0x22]));
        assert_eq!(saves.memories().collect::<Vec<_>>(), [("eeprom", false), ("ram", true)]);
        saves.forget("ram").unwrap();
        saves.forget("eeprom").unwrap();
        assert_eq!(files(&folder), ["computer.ram.save.old.bin"]);
        let mut again = netlist("11 22");
        Saves::open(&mut again, Some(place));
        assert_eq!(held(&again, "ram"), [None, None]);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_save_file_that_does_not_fit_is_left_alone() {
        let (folder, place) = place("bad");
        let path = folder.join("computer.ram.save.bin");
        std::fs::write(&path, [1, 2, 3]).unwrap();
        let mut first = netlist("11 22");
        let mut saves = Saves::open(&mut first, Some(place));
        assert!(saves.error.as_ref().unwrap().contains("computer.ram.save.bin"), "{:?}", saves.error);
        assert_eq!(held(&first, "ram"), [None, None]);
        saves.keep(&contents([Some(1), Some(2)], [0x11, 0x22]));
        assert!(saves.error.is_some(), "it goes on being said");
        assert_eq!(std::fs::read(&path).unwrap(), [1, 2, 3]);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_circuit_saved_under_another_name_takes_its_memories_with_it() {
        let (folder, place) = place("moved");
        let held = contents([Some(1), Some(2)], [0x11, 0x22]);
        let mut saves = Saves::open(&mut netlist("11 22"), None);
        saves.keep(&held);
        assert!(files(&folder).is_empty(), "there is nowhere to keep them yet");
        std::fs::write(folder.join("computer.ram.save.bin"), [9; 4]).unwrap();
        saves.set_place(Some(place));
        saves.keep(&held);
        assert_eq!(files(&folder), ["computer.ram.save.bin", "computer.ram.save.old.bin"]);
        assert_eq!(std::fs::read(folder.join("computer.ram.save.bin")).unwrap(), [1, 0, 2, 0]);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn file_names_are_plain() {
        assert_eq!(file_name("cpu/work ram", &[0, 0]), "cpu.work_ram.save.bin");
        assert_eq!(file_name("rom", b"a"), "rom.e40c292c.save.bin");
    }
}
