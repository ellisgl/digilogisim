//! What a memory, a card, a tape or a disk holds, to keep after a run and to start
//! the next one with; and write protection.
//!
//! A memory here is a part that can be written: a RAM, or an EEPROM (a
//! [`BusRom`] with a write time, or an [`Eeprom24`]), or a clock with a
//! battery ([`Ds1307`]). Parts are given as
//! [`dls_core::Component::as_any`] gives them.

use std::any::Any;
use std::sync::Arc;

use crate::io::cassette::Tape;
use crate::io::floppy::Disk;
use crate::io::sd_card::Card;
use crate::io::{Deck, Ds1307, Eeprom24, FloppyDrive, SdCard};
use crate::memory::Cells;
use crate::{BusRam, BusRom, Ram, Rom};
use dls_core::{Logic, Value};

/// The words of a memory; `None` for any other part.
fn cells(part: &dyn Any) -> Option<&Cells> {
    if let Some(ram) = part.downcast_ref::<Ram>() {
        return Some(ram.cells());
    }
    if let Some(ram) = part.downcast_ref::<BusRam>() {
        return Some(ram.cells());
    }
    if let Some(rom) = part.downcast_ref::<Eeprom24>() {
        return Some(rom.cells());
    }
    if let Some(clock) = part.downcast_ref::<Ds1307>() {
        return Some(clock.cells());
    }
    part.downcast_ref::<BusRom>().filter(|rom| rom.is_writable()).map(BusRom::cells)
}

/// True if `part` is a memory that can be written.
pub fn is_memory(part: &dyn Any) -> bool {
    cells(part).is_some()
}

/// The words `part` holds, `None` for those that are not known; `None`
/// if it is not a memory that can be written.
pub fn contents(part: &dyn Any) -> Option<Vec<Option<u64>>> {
    let cells = cells(part)?;
    Some((0..cells.len()).map(|a| cells.known(a)).collect())
}

/// How many bits wide the words of memory `part` are.
pub fn word_width(part: &dyn Any) -> Option<u32> {
    cells(part).map(|c| c.data_width)
}

/// Fills memory `part` with `words`, before it runs.
pub fn set_contents(part: &mut dyn Any, words: &[u64]) -> Result<(), String> {
    if cells(part).is_none() {
        return Err("it is not a memory that can be written".into());
    }
    if let Some(ram) = part.downcast_mut::<Ram>() {
        return ram.cells_mut().load(words);
    }
    if let Some(ram) = part.downcast_mut::<BusRam>() {
        return ram.cells_mut().load(words);
    }
    if let Some(rom) = part.downcast_mut::<Eeprom24>() {
        return rom.cells_mut().load(words);
    }
    if let Some(clock) = part.downcast_mut::<Ds1307>() {
        return clock.cells_mut().load(words);
    }
    part.downcast_mut::<BusRom>().map_or(Ok(()), |rom| rom.cells_mut().load(words))
}

/// The words of a memory, to look at while it runs: see [`words`].
pub struct Words<'a> {
    cells: &'a Cells,
    at: At,
}

/// Where a memory has its address from.
enum At {
    /// Pin 0. It is used while `used` says so, going by the other pins.
    Pins(fn(&dyn Fn(usize) -> Logic) -> bool),
    /// A count of its own.
    Count(usize),
}

/// The words of `part`, of any memory: those [`is_memory`] knows, and ROMs.
pub fn words(part: &dyn Any) -> Option<Words<'_>> {
    // With a bus, `ce_n`, `oe_n` and `we_n` are pins 2 to 4.
    let bus: fn(&dyn Fn(usize) -> Logic) -> bool =
        |pin| pin(2) == Logic::Zero && (pin(3) == Logic::Zero || pin(4) == Logic::Zero);
    if let Some(rom) = part.downcast_ref::<Rom>() {
        return Some(Words { cells: rom.cells(), at: At::Pins(|pin| pin(1) != Logic::Zero) });
    }
    if let Some(ram) = part.downcast_ref::<Ram>() {
        // `we` and `oe`.
        let used = |pin: &dyn Fn(usize) -> Logic| pin(2) == Logic::One || pin(4) != Logic::Zero;
        return Some(Words { cells: ram.cells(), at: At::Pins(used) });
    }
    if let Some(ram) = part.downcast_ref::<BusRam>() {
        return Some(Words { cells: ram.cells(), at: At::Pins(bus) });
    }
    if let Some(rom) = part.downcast_ref::<BusRom>() {
        let used = if rom.is_writable() {
            bus
        } else {
            |pin: &dyn Fn(usize) -> Logic| pin(2) == Logic::Zero && pin(3) == Logic::Zero
        };
        return Some(Words { cells: rom.cells(), at: At::Pins(used) });
    }
    if let Some(rom) = part.downcast_ref::<Eeprom24>() {
        return Some(Words { cells: rom.cells(), at: At::Count(rom.address()) });
    }
    let clock = part.downcast_ref::<Ds1307>()?;
    Some(Words { cells: clock.cells(), at: At::Count(clock.address()) })
}

impl Words<'_> {
    /// How many there are; never 0.
    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> usize {
        self.cells.len()
    }

    /// How many bits each has.
    pub fn width(&self) -> u32 {
        self.cells.data_width
    }

    /// The word at `address`, if it is known.
    pub fn word(&self, address: usize) -> Option<u64> {
        self.cells.known(address)
    }

    /// The address the memory has, if it is known, and whether that word is
    /// read or written now. `pin` gives the value on a pin. For a memory on
    /// a serial bus, it is the word that is next.
    pub fn address<'v>(&self, pin: impl Fn(usize) -> &'v Value) -> Option<(usize, bool)> {
        match self.at {
            At::Pins(used) => Some((pin(0).to_u64()? as usize, used(&|n| pin(n).get(0)))),
            At::Count(address) => Some((address, true)),
        }
    }
}

/// What a part holds that is to be kept.
#[derive(Clone, Debug, PartialEq)]
pub enum Held {
    /// A memory's words: see [`contents`].
    Words(Vec<Option<u64>>),
    /// The card, tape or disk in a slot, with what was written to it.
    Medium(Medium),
}

/// What goes in a slot: a card, or in a cassette deck a tape, or in a
/// floppy disk drive a disk.
#[derive(Clone, Debug, PartialEq)]
pub enum Medium {
    Card(Card),
    Tape(Tape),
    Disk(Disk),
}

impl Medium {
    /// What it is called.
    pub fn noun(&self) -> &'static str {
        match self {
            Medium::Card(_) => "card",
            Medium::Tape(_) => "tape",
            Medium::Disk(_) => "disk",
        }
    }

    /// Another for the same slot, which holds the file `bytes`.
    pub fn another(&self, bytes: &Arc<[u8]>) -> Result<Medium, String> {
        match self {
            Medium::Card(card) => Card::new(bytes.clone(), 0, card.is_high_capacity()).map(Medium::Card),
            Medium::Tape(tape) => Tape::from_wav(bytes, tape.minutes()).map(Medium::Tape),
            Medium::Disk(_) => Disk::new(bytes.clone()).map(Medium::Disk),
        }
    }

    /// Another for the same slot, with nothing on it.
    pub fn blank(&self) -> Medium {
        match self {
            Medium::Card(card) => Medium::Card(card.blank()),
            Medium::Tape(tape) => Medium::Tape(Tape::blank(tape.minutes())),
            Medium::Disk(_) => Medium::Disk(Disk::blank()),
        }
    }

    /// What it held at first, by which it is known.
    pub fn image(&self) -> &Arc<[u8]> {
        match self {
            Medium::Card(card) => card.image(),
            Medium::Tape(tape) => tape.image(),
            Medium::Disk(disk) => disk.image(),
        }
    }

    /// As it was before anything was written to it.
    pub fn at_first(&self) -> Medium {
        match self {
            Medium::Card(card) => Medium::Card(card.at_first()),
            Medium::Tape(tape) => Medium::Tape(tape.at_first()),
            Medium::Disk(disk) => Medium::Disk(disk.at_first()),
        }
    }

    /// Whether `other` holds the same, written since or not.
    pub fn holds_as(&self, other: &Medium) -> bool {
        match (self, other) {
            (Medium::Card(a), Medium::Card(b)) => a.written() == b.written(),
            (Medium::Tape(a), Medium::Tape(b)) => a.recorded() == b.recorded(),
            (Medium::Disk(a), Medium::Disk(b)) => a.written() == b.written(),
            _ => false,
        }
    }

    /// Whether `other` is the same one, whatever was written to either.
    pub fn is(&self, other: &Medium) -> bool {
        let (a, b) = (self.image(), other.image());
        let kind = match (self, other) {
            (Medium::Card(_), Medium::Card(_)) | (Medium::Disk(_), Medium::Disk(_)) => true,
            (Medium::Tape(a), Medium::Tape(b)) => a.rate() == b.rate(),
            _ => false,
        };
        kind && (Arc::ptr_eq(a, b) || a == b)
    }

    pub fn write_protected(&self) -> bool {
        match self {
            Medium::Card(card) => card.write_protected,
            Medium::Tape(tape) => tape.write_protected,
            Medium::Disk(disk) => disk.write_protected,
        }
    }

    pub fn set_write_protected(&mut self, on: bool) {
        match self {
            Medium::Card(card) => card.write_protected = on,
            Medium::Tape(tape) => tape.write_protected = on,
            Medium::Disk(disk) => disk.write_protected = on,
        }
    }
}

/// True if `part` is a slot for a card, a tape or a disk.
pub fn is_slot(part: &dyn Any) -> bool {
    part.is::<SdCard>() || part.is::<Deck>() || part.is::<FloppyDrive>()
}

/// Puts `medium` in slot `part`, or leaves it empty. One that does not go
/// in there leaves it empty too.
pub fn put(part: &mut dyn Any, medium: Option<Medium>) {
    if let Some(slot) = part.downcast_mut::<SdCard>() {
        slot.put(match medium {
            Some(Medium::Card(card)) => Some(card),
            _ => None,
        });
    } else if let Some(deck) = part.downcast_mut::<Deck>() {
        deck.put(match medium {
            Some(Medium::Tape(tape)) => Some(tape),
            _ => None,
        });
    } else if let Some(drive) = part.downcast_mut::<FloppyDrive>() {
        drive.put(match medium {
            Some(Medium::Disk(disk)) => Some(disk),
            _ => None,
        });
    }
}

/// What `part` holds, if it is a memory that can be written or a slot with
/// something in it.
pub fn held(part: &dyn Any) -> Option<Held> {
    if let Some(slot) = part.downcast_ref::<SdCard>() {
        return slot.card().cloned().map(|card| Held::Medium(Medium::Card(card)));
    }
    if let Some(deck) = part.downcast_ref::<Deck>() {
        return deck.tape().cloned().map(|tape| Held::Medium(Medium::Tape(tape)));
    }
    if let Some(drive) = part.downcast_ref::<FloppyDrive>() {
        return drive.disk().cloned().map(|disk| Held::Medium(Medium::Disk(disk)));
    }
    contents(part).map(Held::Words)
}

/// Whether `part`, an EEPROM or what is in a slot, is write-protected;
/// `None` if it cannot be.
pub fn write_protected(part: &dyn Any) -> Option<bool> {
    if let Some(slot) = part.downcast_ref::<SdCard>() {
        return slot.card().map(|c| c.write_protected);
    }
    if let Some(deck) = part.downcast_ref::<Deck>() {
        return deck.tape().map(|t| t.write_protected);
    }
    if let Some(drive) = part.downcast_ref::<FloppyDrive>() {
        return drive.disk().map(|d| d.write_protected);
    }
    let rom = part.downcast_ref::<BusRom>()?;
    rom.is_writable().then(|| rom.write_protected())
}

/// Write-protects `part`, or lets it be written again. False if it is
/// neither an EEPROM nor a slot with something in it.
pub fn set_write_protected(part: &mut dyn Any, protected: bool) -> bool {
    if let Some(slot) = part.downcast_mut::<SdCard>() {
        return slot.card_mut().map(|c| c.write_protected = protected).is_some();
    }
    if let Some(deck) = part.downcast_mut::<Deck>() {
        return deck.tape_mut().map(|t| t.write_protected = protected).is_some();
    }
    if let Some(drive) = part.downcast_mut::<FloppyDrive>() {
        return drive.disk_mut().map(|d| d.write_protected = protected).is_some();
    }
    match part.downcast_mut::<BusRom>() {
        Some(rom) if rom.is_writable() => {
            rom.set_write_protected(protected);
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_memory_that_can_be_written_gives_and_takes_its_words() {
        let mut ram = Ram::new(2, 8, &[1, 2]).unwrap();
        assert_eq!(contents(&ram).unwrap(), [Some(1), Some(2), None, None], "the rest is not known");
        set_contents(&mut ram, &[5, 6, 7, 8]).unwrap();
        assert_eq!(contents(&ram).unwrap(), [5, 6, 7, 8].map(Some));
        assert!(set_contents(&mut ram, &[0; 5]).is_err(), "too many");
        assert_eq!(word_width(&ram), Some(8));

        let mut bus = BusRam::new(1, 4, &[]).unwrap();
        set_contents(&mut bus, &[3, 4]).unwrap();
        assert_eq!(contents(&bus).unwrap(), [3, 4].map(Some));
        let mut eeprom = BusRom::new(1, 8, &[9], Some(0)).unwrap();
        assert_eq!(contents(&eeprom).unwrap(), [9, 0].map(Some));
        assert!(set_write_protected(&mut eeprom, true));
        assert_eq!(write_protected(&eeprom), Some(true));
    }

    #[test]
    fn a_memory_shows_its_words_and_which_one_is_used() {
        let at = |part: &dyn Any, pins: &[&str]| {
            let pins: Vec<Value> =
                pins.iter().map(|p| Value::parse(&format!("0b{p}"), p.len() as u32).unwrap()).collect();
            words(part).unwrap().address(|n| &pins[n])
        };
        let rom = Rom::new(2, 8, &[1, 2]).unwrap();
        let shown = words(&rom).unwrap();
        assert_eq!((shown.len(), shown.width(), shown.word(1)), (4, 8, Some(2)));
        assert_eq!(at(&rom, &["01", "z"]), Some((1, true)), "on unless it is turned off");
        assert_eq!(at(&rom, &["01", "0"]), Some((1, false)));
        assert_eq!(at(&rom, &["xx", "1"]), None);

        // addr, d, we, clk, oe
        let ram = Ram::new(2, 1, &[]).unwrap();
        assert_eq!(words(&ram).unwrap().word(0), None);
        assert_eq!(at(&ram, &["10", "0", "0", "0", "0"]), Some((2, false)));
        assert_eq!(at(&ram, &["10", "0", "1", "0", "0"]), Some((2, true)));

        // a, d, ce_n, oe_n, we_n
        let ram = BusRam::new(2, 1, &[]).unwrap();
        assert_eq!(at(&ram, &["11", "z", "0", "0", "1"]), Some((3, true)));
        assert_eq!(at(&ram, &["11", "z", "1", "0", "1"]), Some((3, false)));
        assert_eq!(at(&ram, &["11", "0", "0", "1", "0"]), Some((3, true)));
        // One that cannot be written has no we_n.
        let rom = BusRom::new(2, 1, &[], None).unwrap();
        assert_eq!(at(&rom, &["11", "z", "0", "1"]), Some((3, false)));
        let eeprom = Eeprom24::new(7, &[], 0).unwrap();
        assert_eq!(at(&eeprom, &[]), Some((0, true)));
        assert!(words(&7u8).is_none());
    }

    #[test]
    fn a_rom_is_not_kept() {
        assert!(contents(&Rom::new(1, 8, &[1]).unwrap()).is_none());
        let mut rom = BusRom::new(1, 8, &[1], None).unwrap();
        assert!(contents(&rom).is_none());
        assert!(set_contents(&mut rom, &[2]).is_err());
        assert_eq!(write_protected(&rom), None);
        assert!(!set_write_protected(&mut rom, true));
        assert_eq!(write_protected(&BusRam::new(1, 8, &[]).unwrap()), None);
    }
}
