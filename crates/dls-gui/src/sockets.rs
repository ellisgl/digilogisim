//! ROMs, SD cards and floppy disks as something to change by hand: how a socket looks on
//! a front panel, and what can be done to what is in it, in the editor and
//! in compiled programs.

use std::collections::BTreeMap;

use dls_format::{ImageFile, PartKind, StartsWith};
use eframe::egui;

use crate::saves::{BLANK_DISK, EMPTY_CARD, Saves, SlotStatus};

/// A part that has a socket or slot on a front panel. A cassette deck has
/// more to it: see [`crate::deck`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Socket {
    /// A ROM or an EEPROM.
    Rom,
    /// An SD card's slot.
    Card,
    /// A floppy disk drive.
    Disk,
}

impl Socket {
    pub fn of(kind: &PartKind) -> Option<Socket> {
        match kind {
            PartKind::Rom { .. } => Some(Socket::Rom),
            PartKind::Chip { name, .. } => match name.as_str() {
                "28C256" | "i4001" => Some(Socket::Rom),
                name if name.starts_with("24C") => Some(Socket::Rom),
                "sd_card" => Some(Socket::Card),
                "FD-400" => Some(Socket::Disk),
                _ => None,
            },
            _ => None,
        }
    }

    /// What its window is called, before the part's name.
    pub fn title(self) -> &'static str {
        match self {
            Socket::Rom => "ROM",
            Socket::Card => "SD card",
            Socket::Disk => "Disk drive",
        }
    }

    /// The one that `slot` is.
    pub fn of_slot(slot: &SlotStatus) -> Socket {
        match slot.noun {
            "disk" => Socket::Disk,
            _ => Socket::Card,
        }
    }
}

/// The size of a socket on a front panel, in grid units.
pub const PANEL_SIZE: (i32, i32) = (12, 7);

/// Where the chip, card or disk is on it, and where the key to change it is.
pub const HOLDER: (f32, f32, f32, f32) = (0.6, 0.6, 11.4, 4.6);
pub const KEY: (f32, f32, f32, f32) = (0.6, 5.0, 11.4, 6.5);

/// What to call what is in the socket of part `name`, of kind `kind`, or
/// `None` if it is empty. `images` are those put in ROMs since.
pub fn holds(
    kind: &PartKind,
    name: &str,
    saves: &Saves,
    images: &BTreeMap<String, ImageFile>,
) -> Option<String> {
    if let Some(slot) = saves.slots().find(|s| s.name == name) {
        return slot.holds.map(|h| h.into_owned());
    }
    if let Some(image) = images.get(name) {
        return Some(image.name().to_string());
    }
    match kind.starts_with()? {
        StartsWith::Nothing => match Socket::of(kind)? {
            Socket::Card => Some(EMPTY_CARD.into()),
            Socket::Disk => Some(BLANK_DISK.into()),
            Socket::Rom => None,
        },
        own => Some(own_name(&own)),
    }
}

/// What to call what the circuit's file starts a memory with.
pub fn own_name(starts_with: &StartsWith) -> String {
    match starts_with {
        StartsWith::Image(path) => path.rsplit(['/', '\\']).next().unwrap_or(path).to_string(),
        StartsWith::Contents => "its own words".into(),
        StartsWith::Nothing => "nothing".into(),
    }
}

/// A ROM, or another memory that can start with an image, as its menu and
/// its window show it.
pub struct MemoryStatus {
    /// What the circuit's file starts it with: see [`own_name`].
    pub own: String,
    /// The image it starts with instead, by its name.
    pub image: Option<String>,
    /// `None` if it cannot be write-protected.
    pub write_protected: Option<bool>,
    /// Whether anything written to it is kept; `None` if it never is.
    pub written: Option<bool>,
}

/// What the user asked of a memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryAsked {
    /// To pick another image for it.
    Pick,
    /// To start it with its own again.
    Back,
    Protect(bool),
    /// To forget what was written to it.
    Forget,
}

impl MemoryStatus {
    /// What it starts with, by its name.
    pub fn holds(&self) -> &str {
        self.image.as_ref().unwrap_or(&self.own)
    }

    /// The buttons to change it.
    pub fn show(&self, ui: &mut egui::Ui) -> Option<MemoryAsked> {
        let mut asked = None;
        if ui.button("Load image…").on_hover_text("The circuit starts again with it").clicked() {
            asked = Some(MemoryAsked::Pick);
        }
        let back = egui::Button::new(format!("Back to {}", self.own));
        if ui.add_enabled(self.image.is_some(), back).clicked() {
            asked = Some(MemoryAsked::Back);
        }
        if let Some(mut protected) = self.write_protected
            && ui.checkbox(&mut protected, "Write-protected").changed()
        {
            asked = Some(MemoryAsked::Protect(protected));
        }
        if let Some(written) = self.written {
            let forget = ui
                .add_enabled(written, egui::Button::new("Forget what was written"))
                .on_hover_text("Its save file is set aside, and the circuit starts again")
                .on_disabled_hover_text("Nothing is kept of it yet");
            if forget.clicked() {
                asked = Some(MemoryAsked::Forget);
            }
        }
        asked
    }

    /// The same in a window of its own, which says what is in the socket
    /// and, with `lasts`, for how long.
    pub fn show_window(&self, ui: &mut egui::Ui, lasts: &str) -> Option<MemoryAsked> {
        ui.horizontal(|ui| {
            ui.label("In the socket:");
            ui.strong(self.holds());
        });
        let asked = self.show(ui);
        ui.weak(lasts);
        asked
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_socket_is_labelled_with_what_is_in_it() {
        let rom = |image: Option<&str>, contents: Option<&str>| PartKind::Rom {
            addr_width: 2,
            data_width: 8,
            contents: contents.map(str::to_string),
            image: image.map(str::to_string),
            byte_order: Default::default(),
            interface: Default::default(),
            write_time: None,
        };
        let named = |kind: &PartKind, images| holds(kind, "rom", &Saves::default(), images);
        let none = BTreeMap::new();
        assert_eq!(named(&rom(Some("roms/basic.bin"), None), &none).as_deref(), Some("basic.bin"));
        assert_eq!(named(&rom(None, Some("1 2")), &none).as_deref(), Some("its own words"));
        assert_eq!(named(&rom(None, None), &none), None);
        let other = BTreeMap::from([("rom".to_string(), ImageFile::new("other.bin", [1]))]);
        assert_eq!(named(&rom(Some("basic.bin"), None), &other).as_deref(), Some("other.bin"));
    }
}
