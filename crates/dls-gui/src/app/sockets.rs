//! The windows that change what is in a ROM's socket, a card's slot or a
//! disk drive.

use dls_format::ImageFile;
use eframe::egui;

use super::EditorApp;
use crate::saves::SlotAction;
use crate::slots::{self, show_slot_window};
use crate::sockets::{MemoryAsked, MemoryStatus, Socket, own_name};

/// How long an image put in a ROM stays there.
const LASTS: &str = "Another image stays until you close the circuit. To change it for good, set image in the ROM's Properties.";

impl EditorApp {
    /// Opens the window of the ROM, card slot or disk drive `name`.
    pub(super) fn show_socket(&mut self, name: &str) {
        self.sockets.insert(name.to_string());
    }

    /// True if a click on the part `name` opens such a window.
    pub(super) fn is_socket(&self, name: &str) -> bool {
        self.doc.part(name).is_some_and(|e| Socket::of(&e.kind).is_some())
    }

    pub(super) fn socket_windows(&mut self, ctx: &egui::Context) {
        for (i, name) in self.sockets.clone().into_iter().enumerate() {
            let socket = self.doc.part(&name).and_then(|e| Socket::of(&e.kind));
            let Some(socket) = socket else {
                self.sockets.remove(&name);
                continue;
            };
            let mut open = true;
            let at = self.canvas_rect.left_top() + egui::vec2(16.0 + 280.0 * i as f32, 16.0);
            let window = egui::Window::new(format!("{}: {name}", socket.title()))
                .id(egui::Id::unique(("socket", &name)))
                .open(&mut open)
                .default_pos(at)
                .default_width(260.0)
                .resizable(false);
            match socket {
                Socket::Card | Socket::Disk => {
                    let Some(slot) = self.session.saves.slots().find(|s| s.name == name) else { continue };
                    let asked = window.show(ctx, |ui| show_slot_window(ui, &slot));
                    match asked.and_then(|r| r.inner.flatten()) {
                        Some(slots::Asked::Pick) => self.slot_menus.pick(&slot, ctx),
                        Some(slots::Asked::Slot(action)) => self.change_slot(&name, Ok(action)),
                        None => {}
                    }
                }
                Socket::Rom => {
                    let Some(status) = self.memory_status(&name) else { continue };
                    let asked = window.show(ctx, |ui| status.show_window(ui, LASTS));
                    if let Some(asked) = asked.and_then(|r| r.inner.flatten()) {
                        self.change_memory(ctx, &name, asked);
                    }
                }
            }
            if !open {
                self.sockets.remove(&name);
            }
        }
    }

    fn memory_status(&self, name: &str) -> Option<MemoryStatus> {
        let saves = &self.session.saves;
        Some(MemoryStatus {
            own: own_name(&self.doc.part(name)?.kind.starts_with()?),
            image: self.session.image(name).map(|i| i.name().to_string()),
            write_protected: self.session.write_protected(name),
            written: saves.memories().find(|(n, _)| *n == name).map(|(_, written)| written),
        })
    }

    /// Does what the user asked of memory `name`.
    fn change_memory(&mut self, ctx: &egui::Context, name: &str, asked: MemoryAsked) {
        match asked {
            MemoryAsked::Pick => self.slot_menus.pick_image("image", name, ctx),
            MemoryAsked::Back => self.load_image(name, None),
            MemoryAsked::Protect(on) => self.session.protect(name, on),
            MemoryAsked::Forget => self.forget_memory(name),
        }
    }

    /// Starts memory `name` with `image`, or its own, and the circuit with
    /// it.
    fn load_image(&mut self, name: &str, image: Option<ImageFile>) {
        let shown = image.as_ref().map_or("its own contents".into(), |i| i.name().to_string());
        match self.session.set_image(self.doc.file(), name, image) {
            Ok(()) => self.set_status(format!("{name} starts with {shown}")),
            Err(e) => self.set_error(format!("{shown} does not go in {name}: {e}")),
        }
    }

    /// Puts the images the user picked where they are for.
    pub(super) fn take_images(&mut self) {
        let Some((name, action)) = self.slot_menus.take() else { return };
        if self.session.saves.slots().any(|s| s.name == name) {
            return self.change_slot(&name, action);
        }
        match action {
            Ok(SlotAction::Insert(image)) => self.load_image(&name, Some(image)),
            Ok(_) => {}
            Err(e) => self.set_error(e),
        }
    }

    /// Puts `image` in the ROM or slot `name`, as if picked (for tests).
    pub fn insert_image(&mut self, name: &str, image: ImageFile) {
        if self.session.saves.slots().any(|s| s.name == name) {
            self.change_slot(name, Ok(SlotAction::Insert(image)));
        } else {
            self.load_image(name, Some(image));
        }
    }
}
