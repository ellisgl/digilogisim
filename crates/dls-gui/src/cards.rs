//! The menus for the SD card slots of a running circuit, in the editor and
//! in compiled programs: put a card in, take it out, write-protect it.
//!
//! An image comes from a file the user picks. It is read whole and handed
//! over with its name, as in a browser there is no path to read it from
//! later.

use std::sync::mpsc::{Receiver, Sender, channel};

use dls_format::ImageFile;
use eframe::egui;

use crate::saves::{CardAction, Saves};
use crate::terminal::aside;

/// An image picked for a slot, or why it could not be read.
type Picked = (String, Result<ImageFile, String>);

/// The menus, and the images on their way to the slots.
pub struct CardMenus {
    arrivals: Receiver<Picked>,
    to_arrivals: Sender<Picked>,
}

impl Default for CardMenus {
    fn default() -> CardMenus {
        let (to_arrivals, arrivals) = channel();
        CardMenus { arrivals, to_arrivals }
    }
}

impl CardMenus {
    /// A menu for each slot in `saves`; gives what the user asked of one,
    /// by its name.
    pub fn show(&self, ui: &mut egui::Ui, saves: &Saves) -> Option<(String, CardAction)> {
        let mut asked = None;
        for slot in saves.slots() {
            ui.menu_button(format!("{}: {}", slot.name, slot.card.unwrap_or("no card")), |ui| {
                let mut ask = |action| asked = Some((slot.name.to_string(), action));
                if ui
                    .button("Insert card…")
                    .on_hover_text("Any file is a card that holds its bytes")
                    .clicked()
                {
                    pick(slot.name.to_string(), self.to_arrivals.clone(), ui.ctx().clone());
                    ui.close();
                }
                let own = egui::Button::new(format!("Insert {}", slot.own));
                if !slot.is_own && ui.add(own).clicked() {
                    ask(CardAction::InsertOwn);
                    ui.close();
                }
                let is_in = slot.card.is_some();
                if ui.add_enabled(is_in, egui::Button::new("Eject")).clicked() {
                    ask(CardAction::Eject);
                    ui.close();
                }
                let mut protected = slot.write_protected;
                let checkbox = egui::Checkbox::new(&mut protected, "Write-protected");
                if ui.add_enabled(is_in, checkbox).changed() {
                    ask(CardAction::Protect(protected));
                }
                let forget = ui
                    .add_enabled(slot.written, egui::Button::new("Forget what was written"))
                    .on_hover_text("Goes back to the card as it was, and sets its save file aside")
                    .on_disabled_hover_text("Nothing is kept of it yet");
                if forget.clicked() {
                    ask(CardAction::Forget);
                    ui.close();
                }
            });
        }
        asked
    }

    /// An image the user picked, for the slot of that name.
    pub fn take(&self) -> Option<(String, Result<CardAction, String>)> {
        let (slot, image) = self.arrivals.try_recv().ok()?;
        Some((slot, image.map(CardAction::Insert)))
    }
}

/// Asks the user for the image of a card for `slot`, and sends it to `to`.
fn pick(slot: String, to: Sender<Picked>, ctx: egui::Context) {
    // Started here, on the thread the platforms want dialogs started on.
    let dialog = rfd::AsyncFileDialog::new().set_title(format!("Card for {slot}")).pick_file();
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
