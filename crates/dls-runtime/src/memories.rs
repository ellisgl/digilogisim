//! The window's Machine menu: starting the machine again, starting its
//! memories with other images, and what is kept of them between runs.
//!
//! An image comes from a file the user picks, or drops on the window. Both
//! ways it is read whole and handed over with its name, as in a browser
//! there is no path to read it from later.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};

use dls_format::{CircuitFile, ImageFile, Memory, StartsWith};
use dls_gui::saves::{Saves, SlotAction};
use dls_gui::slots::{self, SlotMenus, show_slot_window};
use dls_gui::sockets::{MemoryAsked, MemoryStatus, Socket, own_name};
use dls_gui::terminal::aside;
use eframe::egui;

/// How long an image put in a ROM stays there.
const LASTS: &str = "Another image stays until you close the program.";

/// What the user asked for.
#[derive(Debug, PartialEq)]
pub(crate) enum Asked {
    /// Start the machine again.
    Restart,
    /// Start memory `.0` with this image, or its own, and the machine with
    /// it.
    Load(String, Option<ImageFile>),
    /// Forget what was written to this memory, kept from run to run, and
    /// start the machine again.
    Forget(String),
    /// Write-protect this memory, or let it be written again.
    Protect(String, bool),
    /// Do this to a slot, or say why there is no image for it.
    Slot(String, Result<SlotAction, String>),
}

/// A file read for a memory (one dropped on the window does not say which),
/// or why it could not be.
type Arrival = (Option<String>, Result<ImageFile, String>);

/// The circuit's memories, and the images on their way to them.
pub(crate) struct Memories {
    /// Those that start with something, are kept or can be
    /// write-protected; not slots.
    shown: Vec<Memory>,
    pub slot_menus: SlotMenus,
    /// Files picked and dropped arrive here.
    arrivals: Receiver<Arrival>,
    to_arrivals: Sender<Arrival>,
    /// A file dropped on the window, until the user says for which memory.
    dropped: Option<ImageFile>,
    /// The memories and slots whose windows are open.
    open: BTreeSet<String>,
    /// Why the last image did not do.
    pub error: Option<String>,
}

impl Memories {
    pub fn new(file: &CircuitFile) -> Memories {
        let mut shown = file.memories().unwrap_or_default();
        shown.retain(|m| !m.slot);
        shown.retain(|m| {
            m.starts_with != StartsWith::Nothing
                || m.saved
                || m.write_protected.is_some()
                || file.images.contains_key(&m.name)
                || file.panel.as_ref().is_some_and(|p| p.parts.contains_key(&m.name))
        });
        let (to_arrivals, arrivals) = channel();
        Memories {
            shown,
            slot_menus: SlotMenus::default(),
            arrivals,
            to_arrivals,
            dropped: None,
            open: BTreeSet::new(),
            error: None,
        }
    }

    /// The Machine menu, for the circuit in `file`, whose memories are kept
    /// in `saves`.
    pub fn menu(&mut self, ui: &mut egui::Ui, file: &CircuitFile, saves: &Saves) -> Option<Asked> {
        let mut asked = None;
        ui.menu_button("Machine", |ui| {
            if ui.button("Restart").clicked() {
                asked = Some(Asked::Restart);
                ui.close();
            }
            if !self.shown.is_empty() || saves.slots().next().is_some() {
                ui.separator();
            }
            if let Some((slot, action)) = self.slot_menus.show(ui, saves) {
                asked = Some(Asked::Slot(slot, Ok(action)));
            }
            for memory in &self.shown {
                let status = status(memory, file, saves);
                ui.menu_button(format!("{}: {}", label(memory), status.holds()), |ui| {
                    let Some(this) = status.show(ui) else { return };
                    if !matches!(this, MemoryAsked::Protect(_)) {
                        ui.close();
                    }
                    asked = self.asked(memory, this, ui.ctx());
                });
            }
        });
        asked
    }

    /// Opens the window of the memory or slot `name`.
    pub fn open(&mut self, name: String) {
        self.open.insert(name);
    }

    /// A window for each memory and slot clicked on the front panel, until
    /// it is closed.
    pub fn windows(&mut self, ctx: &egui::Context, file: &CircuitFile, saves: &Saves) -> Option<Asked> {
        let mut asked = None;
        for (i, name) in self.open.clone().into_iter().enumerate() {
            let mut open = true;
            let title = |socket: Socket| format!("{}: {name}", socket.title());
            let window = |title: String| {
                egui::Window::new(title)
                    .id(egui::Id::unique(("socket", &name)))
                    .default_pos(egui::pos2(16.0 + 280.0 * i as f32, 50.0))
                    .default_width(260.0)
                    .resizable(false)
            };
            if let Some(slot) = saves.slots().find(|s| s.name == name) {
                let shown = window(title(Socket::of_slot(&slot))).open(&mut open);
                let shown = shown.show(ctx, |ui| show_slot_window(ui, &slot));
                match shown.and_then(|r| r.inner.flatten()) {
                    Some(slots::Asked::Pick) => self.slot_menus.pick(&slot, ctx),
                    Some(slots::Asked::Slot(action)) => asked = Some(Asked::Slot(name.clone(), Ok(action))),
                    None => {}
                }
            } else if let Some(memory) = self.shown.iter().find(|m| m.name == name) {
                let status = status(memory, file, saves);
                let shown = window(title(Socket::Rom)).open(&mut open);
                let shown = shown.show(ctx, |ui| status.show_window(ui, LASTS));
                if let Some(this) = shown.and_then(|r| r.inner.flatten()) {
                    asked = self.asked(memory, this, ctx);
                }
            }
            if !open {
                self.open.remove(&name);
            }
        }
        asked
    }

    /// What the user asked of `memory`; for another image, asks for it.
    fn asked(&self, memory: &Memory, asked: MemoryAsked, ctx: &egui::Context) -> Option<Asked> {
        let name = memory.name.clone();
        Some(match asked {
            MemoryAsked::Pick => {
                pick_image(name, self.to_arrivals.clone(), ctx.clone());
                return None;
            }
            MemoryAsked::Back => Asked::Load(name, None),
            MemoryAsked::Protect(on) => Asked::Protect(name, on),
            MemoryAsked::Forget => Asked::Forget(name),
        })
    }

    /// Takes the files picked, and dropped on the window. With several
    /// memories and card slots, asks which one a dropped file is for.
    pub fn take(&mut self, ctx: &egui::Context, saves: &Saves) -> Option<Asked> {
        if let Some((slot, action)) = self.slot_menus.take() {
            return Some(Asked::Slot(slot, action));
        }
        for file in ctx.input_mut(|i| std::mem::take(&mut i.raw.dropped_files)) {
            read_dropped(file, self.to_arrivals.clone(), ctx.clone());
        }
        match self.arrivals.try_recv() {
            Ok((Some(name), Ok(image))) => return Some(Asked::Load(name, Some(image))),
            Ok((None, Ok(image))) => return self.drop_image(image, saves),
            Ok((_, Err(e))) => self.error = Some(e),
            Err(_) => {}
        }
        self.ask(ctx, saves)
    }

    /// `image` was dropped on the window.
    fn drop_image(&mut self, image: ImageFile, saves: &Saves) -> Option<Asked> {
        let full = self.shown.iter().filter(|m| m.starts_with != StartsWith::Nothing);
        let load = full.map(|m| Asked::Load(m.name.clone(), Some(image.clone())));
        let insert = saves.slots().map(|s| Asked::Slot(s.name.into(), Ok(SlotAction::Insert(image.clone()))));
        let mut places: Vec<Asked> = load.chain(insert).take(2).collect();
        match places.len() {
            0 => {
                self.error = Some("This circuit has no memory to load an image into.".into());
                None
            }
            1 => places.pop(),
            _ => {
                self.dropped = Some(image);
                None
            }
        }
    }

    /// Asks which memory the file dropped is for.
    fn ask(&mut self, ctx: &egui::Context, saves: &Saves) -> Option<Asked> {
        let image = self.dropped.clone()?;
        let mut asked = None;
        egui::Window::new("Load image")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                ui.label(format!("Which memory is {} for?", image.name()));
                egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                    for memory in &self.shown {
                        if ui
                            .button(format!("{}: {}", label(memory), own_name(&memory.starts_with)))
                            .clicked()
                        {
                            asked = Some(Asked::Load(memory.name.clone(), Some(image.clone())));
                        }
                    }
                    for slot in saves.slots() {
                        if ui.button(format!("{} (as a {})", slot.name, slot.noun)).clicked() {
                            let insert = SlotAction::Insert(image.clone());
                            asked = Some(Asked::Slot(slot.name.to_string(), Ok(insert)));
                        }
                    }
                });
                ui.separator();
                if ui.button("Cancel").clicked() {
                    self.dropped = None;
                }
            });
        if asked.is_some() {
            self.dropped = None;
        }
        asked
    }
}

/// `memory`'s name, and what it is if that does not say.
fn label(memory: &Memory) -> String {
    if memory.name.to_lowercase().contains(&memory.part.to_lowercase()) {
        memory.name.clone()
    } else {
        format!("{} ({})", memory.name, memory.part)
    }
}

/// `memory` of the circuit in `file` as its menu shows it.
fn status(memory: &Memory, file: &CircuitFile, saves: &Saves) -> MemoryStatus {
    MemoryStatus {
        own: own_name(&memory.starts_with),
        image: file.images.get(&memory.name).map(|i| i.name().to_string()),
        write_protected: memory.write_protected.map(|p| saves.protected(&memory.name).unwrap_or(p)),
        written: saves.memories().find(|(name, _)| *name == memory.name).map(|(_, written)| written),
    }
}

/// Reads a file dropped on the window, and sends it to `to`.
fn read_dropped(file: egui::DroppedFileHandle, to: Sender<Arrival>, ctx: egui::Context) {
    aside(async move {
        #[cfg(not(target_arch = "wasm32"))]
        let bytes = file.bytes();
        #[cfg(target_arch = "wasm32")]
        let bytes = file.bytes_async().await;
        let name = file_name(file.path());
        let image = match bytes {
            Ok(bytes) => Ok(ImageFile::new(name, bytes)),
            Err(e) => Err(format!("cannot read image {name}: {e}")),
        };
        let _ = to.send((None, image));
        ctx.request_repaint();
    });
}

fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
}

/// Asks the user for an image file for memory `name`, and sends it to
/// `to`.
fn pick_image(name: String, to: Sender<Arrival>, ctx: egui::Context) {
    // Started here, on the thread the platforms want dialogs started on.
    let dialog = rfd::AsyncFileDialog::new().set_title(format!("Image for {name}")).pick_file();
    aside(async move {
        let Some(file) = dialog.await else { return };
        #[cfg(not(target_arch = "wasm32"))]
        let image = ImageFile::read(file.path());
        #[cfg(target_arch = "wasm32")]
        let image = Ok(ImageFile::new(file.file_name(), file.read().await));
        let _ = to.send((Some(name), image));
        ctx.request_repaint();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn circuit(parts: &str) -> CircuitFile {
        let text = format!(r#"Circuit(format_version: 5, name: "m", nets: {{}}, parts: {{ {parts} }})"#);
        CircuitFile::from_ron(&text).unwrap()
    }

    #[test]
    fn a_dropped_image_goes_to_the_only_memory_or_asks_for_which() {
        let rom = r#""rom": (kind: Rom(addr_width: 2, data_width: 8, contents: "1")),"#;
        let other = r#""other": (kind: Rom(addr_width: 2, data_width: 8, contents: "2")),"#;
        let empty = r#""ram": (kind: Ram(addr_width: 2, data_width: 8)),"#;
        let image = || ImageFile::new("a.bin", [7]);

        // A RAM that starts empty is not one to load an image into.
        let mut one = Memories::new(&circuit(&format!("{rom}{empty}")));
        assert_eq!(
            one.drop_image(image(), &Saves::default()),
            Some(Asked::Load("rom".into(), Some(image())))
        );

        let mut two = Memories::new(&circuit(&format!("{rom}{other}")));
        assert_eq!(two.drop_image(image(), &Saves::default()), None);
        assert_eq!(two.dropped, Some(image()), "it waits for an answer");

        let mut none = Memories::new(&circuit(empty));
        assert_eq!(none.drop_image(image(), &Saves::default()), None);
        assert!(none.error.is_some());
    }
}
