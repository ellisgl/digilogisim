//! Keeps what memories hold from one run to the next: those whose part is
//! `saved` (see [`dls_format::PartEntry::saved`]), SD cards, tapes and
//! floppy disks.
//!
//! What a memory holds goes to a save file of its own, as raw bytes, and
//! never to the image it started with. The save file is beside the circuit
//! or, for a compiled one, beside the program, and named after it and the
//! memory: `computer.ram.save.bin`. If the memory starts with an image or
//! contents of its own, a checksum of those is part of the name
//! (`computer.eeprom.1a2b3c4d.save.bin`): what was written over one image
//! is not put over another, and is there again when that image is.
//!
//! A card's save file is an image of the card (`computer.card.….save.img`),
//! which other programs can open as they can the original. Only the blocks
//! that changed are written to it, as a card can be big. A tape's is a WAV
//! file (`computer.deck.….save.wav`), a disk's an image of the whole disk
//! (`computer.drive.….save.dsk`). Cards, tapes and disks can be changed
//! while the circuit runs ([`Saves::change`]); which one was in is only
//! remembered until the program ends.
//!
//! In a browser, which has no files, the browser's storage for the site
//! holds the same under the same names, of what is in a slot only what was
//! written.

use std::borrow::Cow;
use std::collections::BTreeMap;
#[cfg(not(target_arch = "wasm32"))]
use std::path::Path;
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;

use dls_format::storage::Held;
use dls_format::{ImageFile, Netlist, PartKind, image, storage};
use dls_parts::io::cassette::{CHUNK, Chunks, Tape};
use dls_parts::io::floppy::{Disk, Written};
#[cfg(target_arch = "wasm32")]
use dls_parts::io::floppy::{SECTOR, SECTORS, TRACKS};
use dls_parts::io::sd_card::{BLOCK, Blocks, Card};
use dls_parts::storage::Medium;
use web_time::{Duration, Instant};

/// How often a running circuit's memories are kept, at most.
const EVERY: Duration = Duration::from_secs(2);

/// What the memories to keep hold, by name, as read from the circuit.
pub type Contents = BTreeMap<String, Held>;

/// Where save files go: a folder, or in a browser its storage; and what
/// their names start with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    #[cfg(not(target_arch = "wasm32"))]
    folder: PathBuf,
    /// The folder is for this only, and is made when it is needed.
    #[cfg(not(target_arch = "wasm32"))]
    own: bool,
    name: String,
}

#[cfg(not(target_arch = "wasm32"))]
impl Place {
    /// Beside the circuit or program at `path`, and named after it.
    pub fn beside(path: &Path) -> Place {
        let folder = path.parent().map(Path::to_path_buf).unwrap_or_default();
        let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        Place { folder, own: false, name }
    }

    /// In `folder`, which need not be there yet, for a circuit called
    /// `name`.
    pub fn in_folder(folder: PathBuf, name: &str) -> Place {
        Place { folder, own: true, name: name.to_string() }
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
        let made = if self.own { std::fs::create_dir_all(&self.folder) } else { Ok(()) };
        let written =
            made.and_then(|()| std::fs::write(&new, bytes)).and_then(|()| std::fs::rename(&new, &path));
        written.map_err(|e| {
            let _ = std::fs::remove_file(&new);
            e.to_string()
        })
    }

    /// The blocks in which the card's image in `file`, if there is one,
    /// differs from what `card` held at first.
    fn read_card(&self, file: &str, card: &Card) -> Result<Option<Blocks>, String> {
        let Some(bytes) = self.read(file)? else { return Ok(None) };
        let fits = bytes.len().is_multiple_of(BLOCK) && bytes.len() <= card.blocks() as usize * BLOCK;
        if !fits || bytes.len() < card.image().len() {
            return Err(NOT_ITS_OWN.into());
        }
        let first = card.at_first();
        let blocks = (0..).zip(bytes.chunks(BLOCK));
        Ok(Some(blocks.filter(|(n, b)| first.read(*n) != **b).map(|(n, b)| (n, b.into())).collect()))
    }

    /// Writes `card` to `file`, an image that holds `saved` if there is
    /// one: only what is different.
    fn write_card(&self, file: &str, card: &Card, saved: Option<&Blocks>) -> Result<(), String> {
        use std::io::{Seek, SeekFrom, Write};
        let Some(saved) = saved else {
            let mut bytes = card.image().to_vec();
            let end = card.written().keys().next_back().map_or(0, |last| (*last as usize + 1) * BLOCK);
            bytes.resize(bytes.len().next_multiple_of(BLOCK).max(end), 0);
            for (&n, block) in card.written() {
                bytes[n as usize * BLOCK..][..BLOCK].copy_from_slice(block);
            }
            return self.write(file, &bytes);
        };
        let write = || -> std::io::Result<()> {
            let mut out = std::fs::OpenOptions::new().write(true).open(self.folder.join(file))?;
            // Blocks written, and, in the editor after going back in time,
            // blocks no longer written.
            for &n in card.written().keys().chain(saved.keys()) {
                let block = card.read(n);
                if saved.get(&n).is_none_or(|b| **b != block) {
                    out.seek(SeekFrom::Start(u64::from(n) * BLOCK as u64))?;
                    out.write_all(&block)?;
                }
            }
            Ok(())
        };
        write().map_err(|e| e.to_string())
    }

    /// The sectors in which the image in `file`, if there is one, differs
    /// from what `disk` held at first.
    fn read_disk(&self, file: &str, disk: &Disk) -> Result<Option<Written>, String> {
        let Some(bytes) = self.read(file)? else { return Ok(None) };
        disk.written_in(&bytes).map(Some).ok_or_else(|| NOT_ITS_OWN.into())
    }

    /// Writes `disk` to `file`, whole: a disk is small.
    fn write_disk(&self, file: &str, disk: &Disk) -> Result<(), String> {
        self.write(file, &disk.to_image())
    }

    /// What was recorded on `tape`, by the WAV file `file` if there is one.
    fn read_tape(&self, file: &str, tape: &Tape) -> Result<Option<(Chunks, u32)>, String> {
        let Some(bytes) = self.read(file)? else { return Ok(None) };
        tape.recorded_in(&bytes).map(Some).map_err(|_| NOT_ITS_OWN.into())
    }

    /// Writes `tape` to `file`, a WAV file of `saved` if there is one: only
    /// what is different.
    fn write_tape(&self, file: &str, tape: &Tape, saved: Option<&Tape>) -> Result<(), String> {
        use std::io::{Seek, SeekFrom, Write};
        let Some(saved) = saved else { return self.write(file, &tape.to_wav()) };
        let write = || -> std::io::Result<()> {
            let mut out = std::fs::OpenOptions::new().write(true).open(self.folder.join(file))?;
            let ((chunks, len), (before, had)) = (tape.recorded(), saved.recorded());
            let header = tape.wav_header();
            let longer = had.min(len) / CHUNK as u32..len.div_ceil(CHUNK as u32);
            let numbers: std::collections::BTreeSet<u32> =
                chunks.keys().chain(before.keys()).copied().chain(longer).collect();
            for n in numbers {
                let start = n as usize * CHUNK;
                let held = (len as usize).saturating_sub(start).min(CHUNK);
                if (n + 1) as usize * CHUNK > had as usize || chunks.get(&n) != before.get(&n) {
                    out.seek(SeekFrom::Start((header.len() + start) as u64))?;
                    out.write_all(&tape.chunk(n)[..held])?;
                }
            }
            // Parts of a WAV file have an even length.
            out.set_len(header.len() as u64 + u64::from(len.next_multiple_of(2)))?;
            out.seek(SeekFrom::Start(0))?;
            out.write_all(&header)
        };
        write().map_err(|e| e.to_string())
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

    /// The blocks kept of `card` in `file`: each its number, then what it
    /// holds.
    fn read_card(&self, file: &str, card: &Card) -> Result<Option<Blocks>, String> {
        let Some(bytes) = self.read(file)? else { return Ok(None) };
        let mut blocks = Blocks::new();
        for kept in bytes.chunks(4 + BLOCK) {
            let Some((n, block)) = kept.split_first_chunk::<4>() else { return Err(NOT_ITS_OWN.into()) };
            let n = u32::from_le_bytes(*n);
            if block.len() != BLOCK || n >= card.blocks() {
                return Err(NOT_ITS_OWN.into());
            }
            blocks.insert(n, block.into());
        }
        Ok(Some(blocks))
    }

    fn write_card(&self, file: &str, card: &Card, _: Option<&Blocks>) -> Result<(), String> {
        let mut bytes = Vec::new();
        for (n, block) in card.written() {
            bytes.extend(n.to_le_bytes());
            bytes.extend(&block[..]);
        }
        self.write(file, &bytes)
    }

    /// The sectors kept of `disk` in `file`: each its number, then what it
    /// holds.
    fn read_disk(&self, file: &str, _: &Disk) -> Result<Option<Written>, String> {
        let Some(bytes) = self.read(file)? else { return Ok(None) };
        let mut written = Written::new();
        for kept in bytes.chunks(4 + SECTOR) {
            match kept.split_first_chunk::<4>().map(|(n, sector)| (u32::from_le_bytes(*n), sector)) {
                Some((n, sector)) if n < TRACKS * SECTORS && sector.len() == SECTOR => {
                    written.insert(n, sector.into())
                }
                _ => return Err(NOT_ITS_OWN.into()),
            };
        }
        Ok(Some(written))
    }

    fn write_disk(&self, file: &str, disk: &Disk) -> Result<(), String> {
        let mut bytes = Vec::new();
        for (n, sector) in disk.written() {
            bytes.extend(n.to_le_bytes());
            bytes.extend(&sector[..]);
        }
        self.write(file, &bytes)
    }

    /// What is kept in `file` of what was recorded on `tape`: how long it
    /// is, then its chunks, each after its number.
    fn read_tape(&self, file: &str, tape: &Tape) -> Result<Option<(Chunks, u32)>, String> {
        let Some(bytes) = self.read(file)? else { return Ok(None) };
        let Some((len, bytes)) = bytes.split_first_chunk::<4>() else { return Err(NOT_ITS_OWN.into()) };
        let len = u32::from_le_bytes(*len);
        let mut chunks = Chunks::new();
        for kept in bytes.chunks(4 + CHUNK) {
            match kept.split_first_chunk::<4>() {
                Some((n, chunk)) if chunk.len() == CHUNK => {
                    chunks.insert(u32::from_le_bytes(*n), chunk.into())
                }
                _ => return Err(NOT_ITS_OWN.into()),
            };
        }
        if len < tape.image().len() as u32 {
            return Err(NOT_ITS_OWN.into());
        }
        Ok(Some((chunks, len)))
    }

    fn write_tape(&self, file: &str, tape: &Tape, _: Option<&Tape>) -> Result<(), String> {
        let (chunks, len) = tape.recorded();
        let mut bytes = len.to_le_bytes().to_vec();
        for (n, chunk) in chunks {
            bytes.extend(n.to_le_bytes());
            bytes.extend(&chunk[..]);
        }
        self.write(file, &bytes)
    }

    fn rename(&self, file: &str, to: &str) -> Result<(), String> {
        let bytes = self.read(file)?.ok_or("it is gone")?;
        self.write(to, &bytes)?;
        Self::storage()?.remove_item(&Self::key(file)).map_err(|_| "it cannot be removed".into())
    }
}

impl Place {
    /// `medium` with what `file` has of it, if there is such a file.
    fn read_medium(&self, file: &str, medium: &Medium) -> Result<Option<Medium>, String> {
        Ok(match medium {
            Medium::Card(card) => self.read_card(file, card)?.map(|blocks| {
                let mut card = card.clone();
                card.set_written(blocks);
                Medium::Card(card)
            }),
            Medium::Tape(tape) => self.read_tape(file, tape)?.map(|(chunks, len)| {
                let mut tape = tape.clone();
                tape.set_recorded(chunks, len);
                Medium::Tape(tape)
            }),
            Medium::Disk(disk) => self.read_disk(file, disk)?.map(|written| {
                let mut disk = disk.clone();
                disk.set_written(written);
                Medium::Disk(disk)
            }),
        })
    }

    /// Writes `medium` to `file`, which has `saved` if it is there.
    fn write_medium(&self, file: &str, medium: &Medium, saved: Option<&Medium>) -> Result<(), String> {
        match (medium, saved) {
            (Medium::Card(card), Some(Medium::Card(saved))) => {
                self.write_card(file, card, Some(saved.written()))
            }
            (Medium::Tape(tape), Some(Medium::Tape(saved))) => self.write_tape(file, tape, Some(saved)),
            (Medium::Card(card), _) => self.write_card(file, card, None),
            (Medium::Tape(tape), _) => self.write_tape(file, tape, None),
            (Medium::Disk(disk), _) => self.write_disk(file, disk),
        }
    }
}

/// Why a save file is not used.
const NOT_ITS_OWN: &str = "it is not what this held, so it is not used, or written over";

/// A memory, card, tape or disk that is kept.
struct Kept {
    name: String,
    /// Its save file's name, after the circuit's.
    file: String,
    what: What,
    /// The save file is there but could not be used, so it is left alone.
    left: bool,
}

enum What {
    Memory {
        width: u32,
        /// What it starts with if there is no save file.
        own: Vec<u64>,
        /// What the save file holds, if there is one.
        saved: Option<Vec<u64>>,
    },
    Medium {
        /// The card, tape or disk as it was at first, by which it is known.
        first: Medium,
        /// It with what the save file holds, if there is one.
        saved: Option<Medium>,
    },
}

/// A slot for a card, a tape or a disk, and the user's say in what is in it.
struct Slot {
    name: String,
    /// What the circuit's file puts in, and what to call it.
    own: Medium,
    own_name: String,
    /// The save file of an own one that was empty at first, while another
    /// is in: it is not empty any more.
    own_file: Option<String>,
    choice: Choice,
}

impl Slot {
    /// Whether the circuit's own is one with nothing on it, which has no
    /// name.
    fn own_is_empty(&self) -> bool {
        self.own.image().is_empty()
    }
}

#[derive(Clone, Default)]
enum Choice {
    #[default]
    Own,
    Other(ImageFile),
    /// A blank tape or disk, where the circuit's own is not.
    Blank,
    Empty,
}

/// What a tape with nothing on it is called.
pub const BLANK_TAPE: &str = "blank tape";
/// What such a card and such a disk are.
pub const EMPTY_CARD: &str = "empty card";
pub const BLANK_DISK: &str = "blank disk";

/// What one like `medium`, but with nothing on it, is called.
fn blank_name(medium: &Medium) -> &'static str {
    match medium {
        Medium::Card(_) => EMPTY_CARD,
        Medium::Tape(_) => BLANK_TAPE,
        Medium::Disk(_) => BLANK_DISK,
    }
}

/// What the user does to a slot: see [`Saves::change`].
#[derive(Clone, Debug, PartialEq)]
pub enum SlotAction {
    /// Put in the card, tape or disk that holds this image.
    Insert(ImageFile),
    /// Put the circuit's own in again.
    InsertOwn,
    /// Put in a tape or disk with nothing on it. What was written to the
    /// last such one stays, in a file with a number.
    InsertBlank,
    Eject,
    Protect(bool),
    /// Undo what was written to what is in it.
    Forget,
}

/// A change to a slot, to do to the part.
#[derive(Clone)]
pub enum SlotChange {
    Put(Option<Medium>),
    Protect(bool),
}

impl SlotChange {
    /// Does it to `slot`. Wake the part afterwards.
    pub fn apply(&self, slot: &mut dyn std::any::Any) {
        match self {
            SlotChange::Put(medium) => storage::put(slot, medium.clone()),
            SlotChange::Protect(on) => {
                storage::set_write_protected(slot, *on);
            }
        }
    }
}

/// A slot as a menu shows it.
pub struct SlotStatus<'a> {
    pub name: &'a str,
    /// What it is for: a `card`, a `tape` or a `disk`.
    pub noun: &'static str,
    /// What one with nothing on it is called.
    pub blank: &'static str,
    /// What the circuit's own is called.
    pub own: &'a str,
    /// What is in, by its name, or nothing. An empty one that was written
    /// to since goes by the name of its save file.
    pub holds: Option<Cow<'a, str>>,
    /// It is the circuit's own.
    pub is_own: bool,
    /// The save file with what was written to it, if anything was.
    pub kept_in: Option<String>,
    /// A name to suggest for a file with what is in it.
    pub save_as: String,
    pub write_protected: bool,
}

/// The memories of a circuit that are kept, and where.
#[derive(Default)]
pub struct Saves {
    place: Option<Place>,
    kept: Vec<Kept>,
    slots: Vec<Slot>,
    /// Memories and slots write-protected, or not, by the user rather than
    /// by the circuit's file.
    protected: BTreeMap<String, bool>,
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
        Saves::at(place).reopen(netlist)
    }

    /// No memories yet, to go to `place`.
    pub fn at(place: Option<Place>) -> Saves {
        Saves { place, ..Saves::default() }
    }

    /// [`Saves::open`] at the same place, for the same circuit started
    /// again: with what the user put in its slots, and what they
    /// write-protected.
    pub fn reopen(&self, netlist: &mut Netlist) -> Saves {
        let mut saves = Saves::at(self.place.clone());
        saves.protected.clone_from(&self.protected);
        for part in &mut netlist.parts {
            let Some(memory) = part.component.as_any_mut() else { continue };
            if storage::is_slot(memory) {
                let image = match &part.kind {
                    Some(PartKind::Chip { params, .. }) => params.get("image").map_or("", |i| i.trim()),
                    _ => "",
                };
                let own_name = image.rsplit(['/', '\\']).next().filter(|n| !n.is_empty());
                let Some(Held::Medium(own)) = storage::held(memory) else { continue };
                let before = self.slots.iter().find(|s| s.name == part.name);
                let own_file = before.and_then(|s| s.own_file.clone());
                let choice = before.map(|s| s.choice.clone());
                let own_name = own_name.unwrap_or(blank_name(&own));
                let own_name = own_name.to_string();
                let choice = choice.unwrap_or_default();
                saves.slots.push(Slot { name: part.name.clone(), own, own_name, own_file, choice });
                match saves.chosen(saves.slots.len() - 1) {
                    Ok(medium) => storage::put(memory, medium),
                    Err(e) => {
                        saves.error = Some(e);
                        storage::put(memory, None);
                    }
                }
            } else if part.saved {
                saves.open_memory(&part.name, memory);
            }
            if let Some(&on) = self.protected.get(&part.name) {
                storage::set_write_protected(memory, on);
            }
        }
        saves
    }

    fn open_memory(&mut self, name: &str, memory: &mut dyn std::any::Any) {
        let (Some(own), Some(width)) = (storage::contents(memory), storage::word_width(memory)) else {
            return;
        };
        let own: Vec<u64> = own.into_iter().map(|w| w.unwrap_or(0)).collect();
        let file = self.file_name(name, &image::to_binary(&own, width), "bin");
        let mut kept = Kept {
            name: name.to_string(),
            file,
            what: What::Memory { width, own, saved: None },
            left: false,
        };
        self.error = kept.load(self.place.as_ref()).err().or(self.error.take());
        if let What::Memory { saved: Some(words), .. } = &kept.what
            && let Err(e) = storage::set_contents(memory, words)
        {
            self.error = Some(format!("{name}: {e}"));
        }
        self.kept.push(kept);
    }

    /// What is chosen for slot `i`, with what is kept of it.
    fn chosen(&mut self, i: usize) -> Result<Option<Medium>, String> {
        let slot = &self.slots[i];
        let name = slot.name.clone();
        let medium = match &slot.choice {
            Choice::Own => slot.own.clone(),
            Choice::Blank => slot.own.blank(),
            Choice::Other(image) => {
                slot.own.another(image.bytes()).map_err(|e| format!("{}: {e}", image.name()))?
            }
            Choice::Empty => {
                self.kept.retain(|k| k.name != name);
                return Ok(None);
            }
        };
        self.open_medium(&name, &medium);
        let kept = self.kept.iter().find(|k| k.name == name);
        if let Some(Kept { what: What::Medium { saved: Some(saved), .. }, .. }) = kept {
            let mut saved = saved.clone();
            saved.set_write_protected(medium.write_protected());
            return Ok(Some(saved));
        }
        Ok(Some(medium))
    }

    /// From now on, `medium` is what is kept for slot `name`.
    fn open_medium(&mut self, name: &str, medium: &Medium) {
        self.kept.retain(|k| k.name != name);
        let extension = extension(medium);
        let mut kept = Kept {
            name: name.to_string(),
            file: self.file_name(name, medium.image(), extension),
            what: What::Medium { first: medium.at_first(), saved: None },
            left: false,
        };
        self.error = kept.load(self.place.as_ref()).err().or(self.error.take());
        self.kept.push(kept);
    }

    /// A save file's name that no other memory has.
    fn file_name(&self, name: &str, own: &[u8], extension: &str) -> String {
        let mut file = file_name(name, own, extension);
        // On some disks `RAM` and `ram` are one file.
        while self.kept.iter().any(|k| k.file.eq_ignore_ascii_case(&file)) {
            file.insert(0, '_');
        }
        file
    }

    pub fn place(&self) -> Option<&Place> {
        self.place.as_ref()
    }

    /// True if there is no memory to keep, and no slot.
    pub fn is_empty(&self) -> bool {
        self.kept.is_empty() && self.slots.is_empty()
    }

    /// The names of the memories to keep, slots aside, and whether each has
    /// a save file.
    pub fn memories(&self) -> impl Iterator<Item = (&str, bool)> {
        self.kept.iter().filter_map(|k| match &k.what {
            What::Memory { saved, .. } => Some((k.name.as_str(), saved.is_some())),
            What::Medium { .. } => None,
        })
    }

    /// The slots for cards, tapes and disks.
    pub fn slots(&self) -> impl Iterator<Item = SlotStatus<'_>> {
        self.slots.iter().map(|s| {
            let kept_in = self.kept_in(&s.name);
            let protected = self.protected.get(&s.name).copied();
            let circuit = self.place.as_ref().map_or("my", |p| &p.name);
            let extension = extension(&s.own);
            SlotStatus {
                name: &s.name,
                noun: s.own.noun(),
                blank: blank_name(&s.own),
                own: s.own_file.as_ref().unwrap_or(&s.own_name),
                holds: match (&s.choice, &kept_in) {
                    (Choice::Own, Some(file)) if s.own_is_empty() => Some(file.clone().into()),
                    (Choice::Own, _) => Some(s.own_name.as_str().into()),
                    (Choice::Blank, Some(file)) => Some(file.clone().into()),
                    (Choice::Blank, None) => Some(blank_name(&s.own).into()),
                    (Choice::Other(image), _) => Some(image.name().into()),
                    (Choice::Empty, _) => None,
                },
                save_as: match &s.choice {
                    Choice::Own if !s.own_is_empty() => s.own_name.clone(),
                    Choice::Other(image) => image.name().to_string(),
                    _ => format!("{circuit}-{}.{extension}", s.own.noun()),
                },
                is_own: matches!(s.choice, Choice::Own),
                kept_in,
                write_protected: protected
                    .unwrap_or(matches!(s.choice, Choice::Own) && s.own.write_protected()),
            }
        })
    }

    /// The save file with what was written to what is in slot `name`, if
    /// anything was.
    fn kept_in(&self, name: &str) -> Option<String> {
        let kept = self.kept.iter().find(|k| k.name == name)?;
        let written = matches!(kept.what, What::Medium { saved: Some(_), .. });
        if written { Some(kept.file(self.place.as_ref()?)) } else { None }
    }

    /// Whether the user write-protected memory `name`, or let it be
    /// written, if they did either.
    pub fn protected(&self, name: &str) -> Option<bool> {
        self.protected.get(name).copied()
    }

    /// Remembers that memory `name` is write-protected, or not, for when
    /// the circuit starts again.
    pub fn set_protected(&mut self, name: &str, on: bool) {
        self.protected.insert(name.to_string(), on);
    }

    /// Does `action` to slot `name`, but for the part itself: that is the
    /// change this gives. [`Saves::keep`] what it holds first.
    pub fn change(&mut self, name: &str, action: SlotAction) -> Result<SlotChange, String> {
        let i = self.slots.iter().position(|s| s.name == name).ok_or("there is no such slot")?;
        let blank = action == SlotAction::InsertBlank;
        let choice = match action {
            SlotAction::Protect(on) => {
                self.set_protected(name, on);
                return Ok(SlotChange::Protect(on));
            }
            SlotAction::Forget => {
                self.forget(name)?;
                let protected = self.slots().any(|s| s.name == name && s.write_protected);
                let mut medium = self.chosen(i)?;
                if let Some(medium) = &mut medium {
                    medium.set_write_protected(protected);
                }
                return Ok(SlotChange::Put(medium));
            }
            SlotAction::Insert(image) => Choice::Other(image),
            SlotAction::InsertOwn => Choice::Own,
            SlotAction::InsertBlank if self.slots[i].own_is_empty() => Choice::Own,
            SlotAction::InsertBlank => Choice::Blank,
            SlotAction::Eject => Choice::Empty,
        };
        let own_file = self.kept_in(name);
        let slot = &mut self.slots[i];
        if matches!(slot.choice, Choice::Own) {
            slot.own_file = own_file.filter(|_| slot.own_is_empty());
        }
        let before = std::mem::replace(&mut slot.choice, choice);
        let mut chosen = self.chosen(i);
        if blank && chosen.is_ok() {
            chosen = self.put_by(name).and_then(|()| self.chosen(i));
        }
        match chosen {
            Ok(medium) => {
                self.protected.remove(name);
                Ok(SlotChange::Put(medium))
            }
            Err(e) => {
                self.slots[i].choice = before;
                Err(e)
            }
        }
    }

    /// Gives the save file of what is in slot `name`, if there is one, a
    /// name with a number that no other file has.
    fn put_by(&mut self, name: &str) -> Result<(), String> {
        let kept = self.kept.iter_mut().find(|k| k.name == name);
        let (Some(place), Some(kept)) = (&self.place, kept) else { return Ok(()) };
        let file = kept.file(place);
        let put_by = || {
            if place.read(&file)?.is_none() {
                return Ok(());
            }
            let (stem, end) = file.rsplit_once(".save.").ok_or("it has another name")?;
            let mut n = 1;
            let to = loop {
                let to = format!("{stem}.{n}.save.{end}");
                if place.read(&to)?.is_none() {
                    break to;
                }
                n += 1;
            };
            place.rename(&file, &to)
        };
        put_by().map_err(|e: String| format!("cannot rename {}: {e}", place.shown(&file)))
    }

    /// True if it is time to [`Saves::keep`] what a running circuit's
    /// memories hold.
    pub fn is_due(&self) -> bool {
        !self.is_empty() && self.due.is_none_or(|due| Instant::now() >= due)
    }

    /// Reads what the memories and slots hold with `read`, given each one's
    /// name.
    pub fn contents(&self, mut read: impl FnMut(&str) -> Option<Held>) -> Contents {
        let memories = self.memories().map(|m| m.0);
        let slots = self.slots.iter().map(|s| s.name.as_str());
        memories.chain(slots).filter_map(|name| Some((name.to_string(), read(name)?))).collect()
    }

    /// Writes what the memories hold to their save files, if it changed. A
    /// word that is not known leaves the one kept as it is.
    pub fn keep(&mut self, contents: &Contents) {
        let start = Instant::now();
        for (name, held) in contents {
            // In the editor, going back in time can put another card back
            // in: what was written to one is never kept as the other's.
            if let Held::Medium(medium) = held
                && !self.kept.iter().any(|k| k.name == *name && k.is_of(medium))
            {
                self.open_medium(name, medium);
            }
        }
        let Some(place) = &self.place else { return };
        let mut error = None;
        for kept in self.kept.iter_mut().filter(|k| !k.left) {
            let Some(held) = contents.get(&kept.name) else { continue };
            if let Err(e) = kept.save(place, held) {
                error = Some(e);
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
        self.slots.iter_mut().for_each(|s| s.own_file = None);
        let Some(place) = &self.place else { return };
        self.error = None;
        for kept in &mut self.kept {
            kept.left = false;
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
        match (&self.place, self.kept.iter_mut().find(|k| k.name == name)) {
            (Some(place), Some(kept)) => kept.set_aside(place),
            _ => Ok(()),
        }
    }
}

impl Kept {
    /// True if it is `medium` that is kept, whatever was written to it.
    fn is_of(&self, medium: &Medium) -> bool {
        match &self.what {
            What::Medium { first, .. } => first.is(medium),
            What::Memory { .. } => false,
        }
    }

    /// The whole name of its save file at `place`.
    fn file(&self, place: &Place) -> String {
        format!("{}.{}", place.name, self.file)
    }

    /// Reads its save file at `place`, if there is one.
    fn load(&mut self, place: Option<&Place>) -> Result<(), String> {
        let Some(place) = place else { return Ok(()) };
        let file = self.file(place);
        let loaded = match &mut self.what {
            What::Memory { width, own, saved } => place.read(&file).and_then(|bytes| {
                let Some(bytes) = bytes else { return Ok(()) };
                let words = image::parse_binary(&bytes, *width);
                if image::to_binary(&words, *width) != bytes || words.len() != own.len() {
                    return Err(NOT_ITS_OWN.into());
                }
                *saved = Some(words);
                Ok(())
            }),
            What::Medium { first, saved } => place.read_medium(&file, first).map(|held| *saved = held),
        };
        self.left = loaded.is_err();
        loaded.map_err(|e| format!("cannot use {}: {e}", place.shown(&file)))
    }

    /// Writes `held` to its save file at `place`, if it changed.
    fn save(&mut self, place: &Place, held: &Held) -> Result<(), String> {
        let file = self.file(place);
        let written = match (&mut self.what, held) {
            (What::Memory { width, own, saved }, Held::Words(words)) => {
                let before = saved.as_ref().unwrap_or(own);
                if words.iter().zip(before).all(|(word, old)| word.is_none_or(|w| w == *old)) {
                    return Ok(());
                }
                let words: Vec<u64> =
                    words.iter().zip(before).map(|(word, old)| word.unwrap_or(*old)).collect();
                place.write(&file, &image::to_binary(&words, *width)).map(|()| *saved = Some(words))
            }
            (What::Medium { first, saved }, Held::Medium(medium)) => {
                if saved.as_ref().unwrap_or(first).holds_as(medium) {
                    return Ok(());
                }
                place.write_medium(&file, medium, saved.as_ref()).map(|()| *saved = Some(medium.clone()))
            }
            _ => Ok(()),
        };
        written.map_err(|e| format!("cannot write {}: {e}", place.shown(&file)))
    }

    /// Renames its save file at `place`, if there is one.
    fn set_aside(&mut self, place: &Place) -> Result<(), String> {
        let file = self.file(place);
        let (stem, extension) = file.rsplit_once('.').unwrap_or((&file, "bin"));
        let old = format!("{stem}.old.{extension}");
        let aside = match place.read(&file) {
            Ok(None) => Ok(()),
            Ok(Some(_)) => place.rename(&file, &old),
            Err(e) => Err(e),
        };
        aside.map_err(|e| format!("cannot set {} aside: {e}", place.shown(&file)))?;
        match &mut self.what {
            What::Memory { saved, .. } => *saved = None,
            What::Medium { saved, .. } => *saved = None,
        }
        Ok(())
    }
}

/// What the names of files with a medium like `medium` end in.
fn extension(medium: &Medium) -> &'static str {
    match medium {
        Medium::Card(_) => "img",
        Medium::Tape(_) => "wav",
        Medium::Disk(_) => "dsk",
    }
}

/// The name of the save file of memory `name`, which starts with `own`,
/// without the circuit's.
fn file_name(name: &str, own: &[u8], extension: &str) -> String {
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
    format!("{file}.save.{extension}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use dls_format::CircuitFile;
    use dls_parts::io::{Deck, SdCard};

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
        let words = |words: &[Option<u64>]| Held::Words(words.to_vec());
        BTreeMap::from([("ram".into(), words(&ram)), ("eeprom".into(), words(&eeprom.map(Some)))])
    }

    #[test]
    fn a_memory_starts_with_what_it_held() {
        let (folder, place) = place("held");
        let mut first = netlist("11 22");
        let mut saves = Saves::open(&mut first, Some(place.clone()));
        assert!(saves.is_due());
        let read = saves.contents(|name| Some(Held::Words(held(&first, name))));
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

    fn with_card() -> Netlist {
        let text = r#"Circuit(format_version: 5, name: "c", nets: {}, parts: {
            "card": (kind: Chip(name: "sd_card", params: { "size": "1" })),
        })"#;
        CircuitFile::from_ron(text).unwrap().netlist().unwrap()
    }

    fn slot(netlist: &mut Netlist) -> &mut SdCard {
        netlist.parts[0].component.as_any_mut().unwrap().downcast_mut().unwrap()
    }

    /// Writes a block full of `byte` to the card, as the circuit does.
    fn write(slot: &mut SdCard, block: u32, byte: u8) {
        let card = slot.card_mut().unwrap();
        let mut written = card.written().clone();
        written.insert(block, [byte; BLOCK].into());
        card.set_written(written);
    }

    #[test]
    fn a_card_is_kept_as_an_image() {
        let (folder, place) = place("card");
        let mut first = with_card();
        let mut saves = Saves::open(&mut first, Some(place.clone()));
        let keep = |saves: &mut Saves, slot: &SdCard| {
            let held = saves.contents(|_| storage::held(slot));
            saves.keep(&held);
        };
        keep(&mut saves, slot(&mut first));
        assert!(files(&folder).is_empty());
        write(slot(&mut first), 3, 7);
        keep(&mut saves, slot(&mut first));
        write(slot(&mut first), 1, 8);
        write(slot(&mut first), 5, 9);
        keep(&mut saves, slot(&mut first));
        assert_eq!(files(&folder), ["computer.card.save.img"]);
        let image = std::fs::read(folder.join("computer.card.save.img")).unwrap();
        assert_eq!(image.chunks(BLOCK).map(|b| b[9]).collect::<Vec<_>>(), [0, 8, 0, 7, 0, 9]);

        let mut second = with_card();
        let mut saves = Saves::open(&mut second, Some(place));
        assert_eq!(slot(&mut second).card(), slot(&mut first).card());
        // Forgotten, it is as it was at first.
        assert!(saves.slots().all(|s| s.kept_in.is_some() && s.holds == s.kept_in.clone().map(Cow::from)));
        let change = saves.change("card", SlotAction::Forget).unwrap();
        change.apply(slot(&mut second));
        assert!(slot(&mut second).card().unwrap().written().is_empty());
        assert_eq!(files(&folder), ["computer.card.save.old.img"]);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn each_card_put_in_is_kept_on_its_own() {
        let (folder, place) = place("cards");
        let mut c = with_card();
        let mut saves = Saves::open(&mut c, Some(place));
        let keep = |saves: &mut Saves, slot: &SdCard| {
            let held = saves.contents(|_| storage::held(slot));
            saves.keep(&held);
            assert_eq!(saves.error, None);
        };
        let other = ImageFile::new("disk.img", [1; BLOCK]);
        write(slot(&mut c), 0, 0x11);
        let before = slot(&mut c).clone();
        keep(&mut saves, slot(&mut c));
        saves.change("card", SlotAction::Insert(other)).unwrap().apply(slot(&mut c));
        assert_eq!(slot(&mut c).card().unwrap().read(0), [1; BLOCK]);
        write(slot(&mut c), 0, 0x22);
        keep(&mut saves, slot(&mut c));
        saves.change("card", SlotAction::Protect(true)).unwrap().apply(slot(&mut c));

        // Started again, the slot has the same card, protected.
        let mut again = with_card();
        let mut saves = saves.reopen(&mut again);
        let card = slot(&mut again).card().unwrap();
        assert_eq!((card.read(0), card.write_protected), ([0x22; BLOCK], true));
        assert_eq!(saves.slots().next().unwrap().holds.as_deref(), Some("disk.img"));

        // The editor went back to when the first card was in: it is kept
        // as the first card still.
        *slot(&mut again) = before;
        write(slot(&mut again), 0, 0x33);
        keep(&mut saves, slot(&mut again));
        saves.change("card", SlotAction::Eject).unwrap().apply(slot(&mut again));
        assert!(slot(&mut again).card().is_none());
        keep(&mut saves, slot(&mut again));
        saves.change("card", SlotAction::InsertOwn).unwrap().apply(slot(&mut again));
        assert_eq!(slot(&mut again).card().unwrap().read(0), [0x33; BLOCK]);
        let mut images: Vec<u8> =
            files(&folder).iter().map(|f| std::fs::read(folder.join(f)).unwrap()[0]).collect();
        images.sort();
        assert_eq!(images, [0x22, 0x33]);
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// A disk's save file is an image of it, and a new blank disk leaves
    /// the last one's.
    #[test]
    fn a_disk_is_kept_as_an_image() {
        use dls_parts::io::FloppyDrive;
        use dls_parts::io::floppy::{DISK, SECTOR};
        let (folder, place) = place("disk");
        let circuit = || {
            let text = r#"Circuit(format_version: 5, name: "c", nets: {}, parts: {
                "drive": (kind: Chip(name: "FD-400")),
            })"#;
            CircuitFile::from_ron(text).unwrap().netlist().unwrap()
        };
        fn drive(netlist: &mut Netlist) -> &mut FloppyDrive {
            netlist.parts[0].component.as_any_mut().unwrap().downcast_mut().unwrap()
        }
        let mut first = circuit();
        let mut saves = Saves::open(&mut first, Some(place.clone()));
        assert_eq!(saves.slots().next().unwrap().holds.as_deref(), Some(BLANK_DISK));
        let sector: std::sync::Arc<[u8]> = [0x85; SECTOR].into();
        drive(&mut first).disk_mut().unwrap().set_written([(40, sector.clone())].into());
        let held = saves.contents(|_| storage::held(drive(&mut first)));
        saves.keep(&held);
        assert_eq!(saves.error, None);
        let image = std::fs::read(folder.join("computer.drive.save.dsk")).unwrap();
        assert_eq!(image.len(), DISK);
        assert_eq!(image[40 * SECTOR..][..SECTOR], *sector);

        let mut again = circuit();
        let mut saves = Saves::open(&mut again, Some(place));
        assert_eq!(drive(&mut again).disk(), drive(&mut first).disk());
        saves.change("drive", SlotAction::InsertBlank).unwrap().apply(drive(&mut again));
        assert!(drive(&mut again).disk().unwrap().written().is_empty());
        assert_eq!(files(&folder), ["computer.drive.1.save.dsk"]);
        let too_long = ImageFile::new("card.img", vec![0; 1 << 20]);
        assert!(saves.change("drive", SlotAction::Insert(too_long)).is_err());
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// Puts what `record` does on the tape, as the deck does.
    fn tape_of(samples: &[u8]) -> Tape {
        let mut wav = Tape::blank(5).to_wav();
        wav.truncate(40);
        wav.extend((samples.len() as u32).to_le_bytes());
        wav.extend(samples);
        let mut tape = Tape::blank(5);
        let (chunks, len) = tape.recorded_in(&wav).unwrap();
        tape.set_recorded(chunks, len);
        tape
    }

    /// A tape's save file is a WAV file, of which only what changed is
    /// written, also if that makes it longer or shorter.
    #[test]
    fn a_tape_is_kept_as_a_wav_file() {
        let (folder, place) = place("tape");
        let circuit = || {
            let text = r#"Circuit(format_version: 5, name: "c", nets: {}, parts: {
                "deck": (kind: Chip(name: "cassette", params: { "minutes": "5" })),
            })"#;
            CircuitFile::from_ron(text).unwrap().netlist().unwrap()
        };
        let mut saves = Saves::open(&mut circuit(), Some(place.clone()));
        let mut samples = vec![100; CHUNK + 7];
        for step in 0..4 {
            match step {
                0 => {}
                1 => samples.extend([90; 2 * CHUNK]),
                2 => samples[5] = 3,
                _ => samples.truncate(CHUNK + 20),
            }
            let tape = tape_of(&samples);
            saves.keep(&BTreeMap::from([("deck".into(), Held::Medium(Medium::Tape(tape.clone())))]));
            assert_eq!(saves.error, None);
            assert_eq!(
                std::fs::read(folder.join("computer.deck.save.wav")).unwrap(),
                tape.to_wav(),
                "{step}"
            );
        }
        let mut again = circuit();
        let mut saves = Saves::open(&mut again, Some(place));
        let slot = again.parts[0].component.as_any_mut().unwrap();
        assert_eq!(slot.downcast_ref::<Deck>().unwrap().tape(), Some(&tape_of(&samples)));
        let status = saves.slots().next().unwrap();
        assert_eq!(status.holds.as_deref(), Some("computer.deck.save.wav"), "it is not blank any more");
        assert_eq!(status.save_as, "computer-tape.wav");

        let bad = ImageFile::new("noise.txt", *b"noise");
        assert!(saves.change("deck", SlotAction::Insert(bad)).is_err());
        let wav = ImageFile::new("game.wav", tape_of(&[1, 2, 3]).to_wav());
        saves.change("deck", SlotAction::Insert(wav)).unwrap().apply(slot);
        assert_eq!(slot.downcast_ref::<Deck>().unwrap().tape().unwrap().image()[..], [1, 2, 3]);
        assert_eq!(files(&folder), ["computer.deck.save.wav"]);
        let status = saves.slots().next().unwrap();
        assert_eq!((status.holds.as_deref(), status.save_as.as_str()), (Some("game.wav"), "game.wav"));
        assert_eq!((status.own, status.kept_in), ("computer.deck.save.wav", None));
        saves.change("deck", SlotAction::InsertOwn).unwrap();
        saves.change("deck", SlotAction::Forget).unwrap();
        assert_eq!(saves.slots().next().unwrap().holds.as_deref(), Some("blank tape"));

        // Another blank tape never costs a recording.
        let old = std::fs::read(folder.join("computer.deck.save.old.wav")).unwrap();
        for sample in [1, 2] {
            let tape = Held::Medium(Medium::Tape(tape_of(&[sample; 9])));
            saves.keep(&BTreeMap::from([("deck".into(), tape)]));
            saves.change("deck", SlotAction::InsertBlank).unwrap().apply(slot);
            assert_eq!(slot.downcast_ref::<Deck>().unwrap().tape(), Some(&Tape::blank(5)));
            assert_eq!(saves.slots().next().unwrap().holds.as_deref(), Some("blank tape"));
            let kept = std::fs::read(folder.join(format!("computer.deck.{sample}.save.wav"))).unwrap();
            assert_eq!(kept, tape_of(&[sample; 9]).to_wav());
        }
        assert!(!folder.join("computer.deck.save.wav").exists());
        assert_eq!(std::fs::read(folder.join("computer.deck.save.old.wav")).unwrap(), old);
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// Where the circuit has a tape of its own, a blank one can go in too.
    #[test]
    fn a_blank_tape_goes_in_place_of_the_circuits_own() {
        let (folder, place) = place("blank");
        std::fs::write(folder.join("own.wav"), tape_of(&[1, 2, 3]).to_wav()).unwrap();
        let text = r#"Circuit(format_version: 5, name: "c", nets: {}, parts: {
            "deck": (kind: Chip(name: "cassette", params: { "image": "own.wav", "minutes": "5" })),
        })"#;
        let path = folder.join("computer.ron");
        std::fs::write(&path, text).unwrap();
        let mut netlist = CircuitFile::load(&path).unwrap().netlist().unwrap();
        let mut saves = Saves::open(&mut netlist, Some(place));
        let deck = netlist.parts[0].component.as_any_mut().unwrap();
        saves.change("deck", SlotAction::InsertBlank).unwrap().apply(deck);
        assert_eq!(deck.downcast_ref::<Deck>().unwrap().tape().unwrap().length(), 0);
        let status = saves.slots().next().unwrap();
        assert_eq!((status.holds.as_deref(), status.own), (Some("blank tape"), "own.wav"));
        saves.change("deck", SlotAction::InsertOwn).unwrap().apply(deck);
        assert_eq!(deck.downcast_ref::<Deck>().unwrap().tape().unwrap().image()[..], [1, 2, 3]);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn file_names_are_plain() {
        assert_eq!(file_name("cpu/work ram", &[0, 0], "bin"), "cpu.work_ram.save.bin");
        assert_eq!(file_name("rom", b"a", "img"), "rom.e40c292c.save.img");
    }
}
