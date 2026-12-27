//! The menus for the slots of a running circuit, for SD cards, tapes and
//! floppy disks, in the editor and in compiled programs: put one in, take it out,
//! write-protect it.
//!
//! An image comes from a file the user picks. It is read whole and handed
//! over with its name, as in a browser there is no path to read it from
//! later.

use std::sync::mpsc::{Receiver, Sender, channel};

use dls_format::ImageFile;
use eframe::egui;

use crate::saves::{Saves, SlotAction, SlotStatus};
use crate::terminal::aside;

/// What becomes of a recording when a blank tape goes in.
pub const BLANK_HINT: &str = "What you recorded before is not lost: it stays in its own WAV file";
const BLANK_DISK_HINT: &str = "What was written to the last one is not lost: it stays in its own file";

/// An image picked for a slot, or why it could not be read.
type Picked = (String, Result<ImageFile, String>);

/// The menus, and the images on their way to the slots.
pub struct SlotMenus {
    arrivals: Receiver<Picked>,
    to_arrivals: Sender<Picked>,
}

impl Default for SlotMenus {
    fn default() -> SlotMenus {
        let (to_arrivals, arrivals) = channel();
        SlotMenus { arrivals, to_arrivals }
    }
}

impl SlotMenus {
    /// A menu for each slot in `saves`; gives what the user asked of one,
    /// by its name.
    pub fn show(&self, ui: &mut egui::Ui, saves: &Saves) -> Option<(String, SlotAction)> {
        let mut asked = None;
        for slot in saves.slots() {
            let noun = slot.noun;
            let title = match &slot.holds {
                Some(holds) => format!("{}: {holds}", slot.name),
                None => format!("{}: no {noun}", slot.name),
            };
            ui.menu_button(title, |ui| {
                let Some(this) = show_slot(ui, &slot) else { return };
                if !matches!(this, Asked::Slot(SlotAction::Protect(_))) {
                    ui.close();
                }
                match this {
                    Asked::Pick => self.pick(&slot, ui.ctx()),
                    Asked::Slot(action) => asked = Some((slot.name.to_string(), action)),
                }
            });
        }
        asked
    }

    /// Asks the user for an image for `slot`, which [`SlotMenus::take`] gives.
    pub fn pick(&self, slot: &SlotStatus, ctx: &egui::Context) {
        self.pick_image(slot.noun, slot.name, ctx);
    }

    /// The same for the memory or slot `name`, to hold a `noun`.
    pub fn pick_image(&self, noun: &str, name: &str, ctx: &egui::Context) {
        pick(noun, name.to_string(), self.to_arrivals.clone(), ctx.clone());
    }

    /// Asks the user for a name for the tape in `slot`, writes `wav`, all
    /// of it, to that file, and gives it to [`SlotMenus::take`]: from then
    /// on it is the tape in the slot.
    pub fn save_tape(&self, slot: &SlotStatus, wav: Vec<u8>, ctx: &egui::Context) {
        let (name, to, ctx) = (slot.name.to_string(), self.to_arrivals.clone(), ctx.clone());
        let dialog = rfd::AsyncFileDialog::new()
            .set_title("Save tape as")
            .add_filter("WAV file", &["wav"])
            .set_file_name(&slot.save_as)
            .save_file();
        aside(async move {
            let Some(file) = dialog.await else { return };
            #[cfg(not(target_arch = "wasm32"))]
            let saved = write_wav(file.path(), wav);
            #[cfg(target_arch = "wasm32")]
            let saved = match file.write(&wav).await {
                Ok(()) => Ok(ImageFile::new(file.file_name(), wav)),
                Err(e) => Err(format!("{}: {e}", file.file_name())),
            };
            let _ = to.send((name, saved));
            ctx.request_repaint();
        });
    }

    /// An image the user picked, for the slot of that name.
    pub fn take(&self) -> Option<(String, Result<SlotAction, String>)> {
        let (slot, image) = self.arrivals.try_recv().ok()?;
        Some((slot, image.map(SlotAction::Insert)))
    }
}

/// What the user asked of a slot.
#[derive(Debug, PartialEq)]
pub enum Asked {
    /// To pick another card, tape or disk for it.
    Pick,
    Slot(SlotAction),
}

/// The buttons to change what is in `slot`.
pub fn show_slot(ui: &mut egui::Ui, slot: &SlotStatus) -> Option<Asked> {
    let noun = slot.noun;
    let mut asked = None;
    let mut ask = |action| asked = Some(Asked::Slot(action));
    let own = egui::Button::new(format!("Insert {}", slot.own));
    let insert = ui.button(format!("Insert {noun}…")).on_hover_text(match noun {
        "tape" => "A WAV file",
        "disk" => "An image of an Altair disk; their names often end in .dsk",
        _ => "Any file is a card that holds its bytes",
    });
    let blank_hint = match noun {
        "tape" => Some(BLANK_HINT),
        "disk" => Some(BLANK_DISK_HINT),
        _ => None,
    };
    // The button for a blank one does the same.
    let own_is_blank = blank_hint.is_some() && slot.own == slot.blank;
    if !slot.is_own && !own_is_blank && ui.add(own).clicked() {
        ask(SlotAction::InsertOwn);
    }
    if let Some(hint) = blank_hint
        && slot.holds.as_deref() != Some(slot.blank)
    {
        let blank = ui.button(format!("Insert {}", slot.blank)).on_hover_text(hint);
        if blank.clicked() {
            ask(SlotAction::InsertBlank);
        }
    }
    let is_in = slot.holds.is_some();
    if ui.add_enabled(is_in, egui::Button::new("Eject")).clicked() {
        ask(SlotAction::Eject);
    }
    let mut protected = slot.write_protected;
    let checkbox = egui::Checkbox::new(&mut protected, "Write-protected");
    if ui.add_enabled(is_in, checkbox).changed() {
        ask(SlotAction::Protect(protected));
    }
    let forget = ui
        .add_enabled(slot.kept_in.is_some(), egui::Button::new("Forget what was written"))
        .on_hover_text(format!("Goes back to the {noun} as it was, and sets its save file aside"))
        .on_disabled_hover_text("Nothing is kept of it yet");
    if forget.clicked() {
        ask(SlotAction::Forget);
    }
    if insert.clicked() {
        asked = Some(Asked::Pick);
    }
    asked
}

/// The same in a window of its own, which says what is in the slot and
/// where what is written to it goes.
pub fn show_slot_window(ui: &mut egui::Ui, slot: &SlotStatus) -> Option<Asked> {
    ui.horizontal(|ui| match &slot.holds {
        Some(holds) => {
            ui.label("In the slot:");
            ui.strong(&**holds);
        }
        None => {
            ui.weak(format!("No {} in the slot", slot.noun));
        }
    });
    let asked = show_slot(ui, slot);
    if let Some(file) = &slot.kept_in {
        ui.weak(if cfg!(target_arch = "wasm32") {
            "What is written to it is kept in this browser".to_string()
        } else {
            format!("What is written to it is kept in {file}, beside the circuit")
        });
    }
    asked
}

/// Asks the user for the image of a `noun` for `slot`, and sends it to `to`.
fn pick(noun: &str, slot: String, to: Sender<Picked>, ctx: egui::Context) {
    // Started here, on the thread the platforms want dialogs started on.
    let dialog = rfd::AsyncFileDialog::new().set_title(format!("New {noun} for {slot}")).pick_file();
    aside(async move {
        let Some(file) = dialog.await else { return };
        #[cfg(not(target_arch = "wasm32"))]
        let image = ImageFile::read(file.path());
        #[cfg(target_arch = "wasm32")]
        let image = Ok(ImageFile::new(file.file_name(), file.read().await));
        let _ = to.send((slot, image));
        ctx.request_repaint();
    });
}

/// Writes `wav` to `path`, whose name is made to end in `.wav`.
#[cfg(not(target_arch = "wasm32"))]
fn write_wav(path: &std::path::Path, wav: Vec<u8>) -> Result<ImageFile, String> {
    let mut path = path.to_path_buf();
    if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("wav")) {
        path.as_mut_os_string().push(".wav");
        // The dialog only asked about the name without it.
        if path.exists() {
            return Err(format!("{} is there already, so the tape was not saved", path.display()));
        }
    }
    std::fs::write(&path, &wav).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(ImageFile::new(path.file_name().unwrap_or_default().to_string_lossy(), wav))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_tape_has_a_name_that_ends_in_wav() {
        let folder = std::env::temp_dir().join(format!("dls-save-tape-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let save = |name: &str, wav: &[u8]| write_wav(&folder.join(name), wav.to_vec());
        assert_eq!(save("game.v2", b"1").unwrap().name(), "game.v2.wav");
        assert!(save("game.v2", b"2").is_err(), "the dialog did not ask about that one");
        assert_eq!(std::fs::read(folder.join("game.v2.wav")).unwrap(), b"1");
        assert_eq!(save("GAME.WAV", b"3").unwrap().name(), "GAME.WAV");
        assert_eq!(save("GAME.WAV", b"4").unwrap().bytes()[..], *b"4", "the dialog asked");
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
