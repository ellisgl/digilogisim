//! The menus for the slots of a running circuit, for SD cards and tapes, in
//! the editor and in compiled programs: put one in, take it out,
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
            let title = match slot.holds {
                Some(holds) => format!("{}: {holds}", slot.name),
                None => format!("{}: no {noun}", slot.name),
            };
            ui.menu_button(title, |ui| {
                let mut ask = |action| asked = Some((slot.name.to_string(), action));
                if ui
                    .button(format!("Insert {noun}…"))
                    .on_hover_text(match noun {
                        "tape" => "A WAV file",
                        _ => "Any file is a card that holds its bytes",
                    })
                    .clicked()
                {
                    self.pick(&slot, ui.ctx());
                    ui.close();
                }
                let own = egui::Button::new(format!("Insert {}", slot.own));
                if !slot.is_own && ui.add(own).clicked() {
                    ask(SlotAction::InsertOwn);
                    ui.close();
                }
                let is_in = slot.holds.is_some();
                if ui.add_enabled(is_in, egui::Button::new("Eject")).clicked() {
                    ask(SlotAction::Eject);
                    ui.close();
                }
                let mut protected = slot.write_protected;
                let checkbox = egui::Checkbox::new(&mut protected, "Write-protected");
                if ui.add_enabled(is_in, checkbox).changed() {
                    ask(SlotAction::Protect(protected));
                }
                let forget = ui
                    .add_enabled(slot.written, egui::Button::new("Forget what was written"))
                    .on_hover_text(format!("Goes back to the {noun} as it was, and sets its save file aside"))
                    .on_disabled_hover_text("Nothing is kept of it yet");
                if forget.clicked() {
                    ask(SlotAction::Forget);
                    ui.close();
                }
            });
        }
        asked
    }

    /// Asks the user for an image for `slot`, which [`SlotMenus::take`] gives.
    pub fn pick(&self, slot: &SlotStatus, ctx: &egui::Context) {
        pick(slot.noun, slot.name.to_string(), self.to_arrivals.clone(), ctx.clone());
    }

    /// An image the user picked, for the slot of that name.
    pub fn take(&self) -> Option<(String, Result<SlotAction, String>)> {
        let (slot, image) = self.arrivals.try_recv().ok()?;
        Some((slot, image.map(SlotAction::Insert)))
    }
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
