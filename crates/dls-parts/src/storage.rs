//! What a memory or a card holds, to keep after a run and to start the
//! next one with; and write protection.
//!
//! A memory here is a part that can be written: a RAM, or an EEPROM (a
//! [`BusRom`] with a write time). Parts are given as
//! [`dls_core::Component::as_any`] gives them.

use std::any::Any;

use crate::io::SdCard;
use crate::io::sd_card::Card;
use crate::memory::Cells;
use crate::{BusRam, BusRom, Ram};

/// The words of a memory; `None` for any other part.
fn cells(part: &dyn Any) -> Option<&Cells> {
    if let Some(ram) = part.downcast_ref::<Ram>() {
        return Some(ram.cells());
    }
    if let Some(ram) = part.downcast_ref::<BusRam>() {
        return Some(ram.cells());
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
    part.downcast_mut::<BusRom>().map_or(Ok(()), |rom| rom.cells_mut().load(words))
}

/// What a part holds that is to be kept.
#[derive(Clone, Debug, PartialEq)]
pub enum Held {
    /// A memory's words: see [`contents`].
    Words(Vec<Option<u64>>),
    /// The card in a slot, with the blocks written to it.
    Card(Card),
}

/// What `part` holds, if it is a memory that can be written or a slot with
/// a card in it.
pub fn held(part: &dyn Any) -> Option<Held> {
    if let Some(slot) = part.downcast_ref::<SdCard>() {
        return slot.card().cloned().map(Held::Card);
    }
    contents(part).map(Held::Words)
}

/// Whether `part`, an EEPROM or the card in a slot, is write-protected;
/// `None` if it cannot be.
pub fn write_protected(part: &dyn Any) -> Option<bool> {
    if let Some(slot) = part.downcast_ref::<SdCard>() {
        return slot.card().map(|c| c.write_protected);
    }
    let rom = part.downcast_ref::<BusRom>()?;
    rom.is_writable().then(|| rom.write_protected())
}

/// Write-protects `part`, or lets it be written again. False if it is
/// neither an EEPROM nor a slot with a card in it.
pub fn set_write_protected(part: &mut dyn Any, protected: bool) -> bool {
    if let Some(slot) = part.downcast_mut::<SdCard>() {
        return slot.card_mut().map(|c| c.write_protected = protected).is_some();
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
    use crate::Rom;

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
