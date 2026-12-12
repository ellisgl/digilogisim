//! Windows showing the pictures of the circuit's monitors.

use std::collections::BTreeMap;

use dls_core::{PartId, Simulator};
use dls_parts::io::{Frame, Keyboard, Monitor, TextScreen};
use eframe::egui;

use super::EditorApp;

/// One window per monitor, by part name.
#[derive(Default)]
pub(super) struct Screens {
    /// The texture of each monitor and the frame count it shows.
    textures: BTreeMap<String, (egui::TextureHandle, u64)>,
    /// Monitors whose windows the user closed.
    closed: BTreeMap<String, bool>,
}

/// A display's picture, its frame count (`u64::MAX` for a picture still
/// being drawn) and the width-to-height ratio to show it at.
fn picture(sim: &Simulator, id: PartId) -> Option<(&Frame, u64, f32)> {
    let part = sim.component(id)?;
    if let Some(m) = part.downcast_ref::<Monitor>() {
        // Until a whole picture is drawn, show the one in progress. A CRT
        // is 4:3 whatever its pixel count.
        return Some(match m.frames() {
            0 => (m.drawing(), u64::MAX, 4.0 / 3.0),
            n => (m.frame(), n, 4.0 / 3.0),
        });
    }
    let t = part.downcast_ref::<TextScreen>()?;
    let f = t.frame();
    // Square pixels, doubled up.
    Some((f, t.frames(), f.width as f32 / f.height as f32))
}

fn image(frame: &Frame) -> egui::ColorImage {
    let pixels = frame
        .pixels
        .iter()
        .map(|&p| egui::Color32::from_rgb((p >> 16) as u8, (p >> 8) as u8, p as u8))
        .collect();
    egui::ColorImage::new([frame.width, frame.height], pixels)
}

impl EditorApp {
    pub(super) fn screen_windows(&mut self, ctx: &egui::Context) {
        let Some(sim) = self.session.sim() else {
            self.screens.textures.clear();
            return;
        };
        let mut typed: Vec<u8> = Vec::new();
        let has_keyboard = !sim.parts_of_type("keyboard").is_empty();
        let mut ids = sim.parts_of_type("monitor");
        ids.extend(sim.parts_of_type("text_screen"));
        let monitors: Vec<_> = ids.into_iter().map(|id| (sim.part_name(id).to_string(), id)).collect();
        self.screens.textures.retain(|name, _| monitors.iter().any(|(n, _)| n == name));
        for (i, (name, id)) in monitors.into_iter().enumerate() {
            let Some((frame, count, aspect)) = picture(sim, id) else { continue };
            let texture = match self.screens.textures.get_mut(&name) {
                Some((texture, shown)) => {
                    if *shown != count || count == u64::MAX {
                        texture.set(image(frame), egui::TextureOptions::NEAREST);
                        *shown = count;
                    }
                    texture.clone()
                }
                None => {
                    let texture = ctx.load_texture(
                        format!("screen {name}"),
                        image(frame),
                        egui::TextureOptions::NEAREST,
                    );
                    self.screens.textures.insert(name.clone(), (texture.clone(), count));
                    texture
                }
            };
            let open = self.screens.closed.entry(name.clone()).or_insert(true);
            if !*open {
                continue;
            }
            let at = self.canvas_rect.left_top() + egui::vec2(16.0 + 24.0 * i as f32, 16.0 + 24.0 * i as f32);
            egui::Window::new(format!("Screen: {name}"))
                .id(egui::Id::unique(("monitor", &name)))
                .open(open)
                .default_pos(at)
                .default_width(480.0)
                .resizable(true)
                .show(ctx, |ui| {
                    let w = ui.available_width().max(320.0);
                    let response = ui.add(
                        egui::Image::new(&texture)
                            .maintain_aspect_ratio(false)
                            .fit_to_exact_size(egui::vec2(w, w / aspect))
                            .sense(egui::Sense::click()),
                    );
                    if !has_keyboard {
                        return;
                    }
                    if response.clicked() {
                        response.request_focus();
                    }
                    if response.has_focus() {
                        // Keep Tab, Escape and the arrows for the circuit.
                        let filter = egui::EventFilter {
                            tab: true,
                            horizontal_arrows: true,
                            vertical_arrows: true,
                            escape: true,
                        };
                        ui.memory_mut(|m| m.set_focus_lock_filter(response.id, filter));
                        typed.extend(ui.input(|i| keys_typed(&i.events)));
                        ui.painter().rect_stroke(
                            response.rect,
                            0.0,
                            ui.visuals().selection.stroke,
                            egui::StrokeKind::Outside,
                        );
                        ui.weak("Typing goes to the circuit's keyboard. Click elsewhere to stop.");
                    } else {
                        ui.weak("Click the picture to type on the circuit's keyboard.");
                    }
                });
        }
        // Without a monitor, a small window takes the typing.
        if has_keyboard && self.screens.textures.is_empty() {
            let at = self.canvas_rect.left_top() + egui::vec2(16.0, 16.0);
            egui::Window::new("Keyboard").default_pos(at).resizable(false).show(ctx, |ui| {
                let (rect, response) = ui.allocate_exact_size(egui::vec2(260.0, 48.0), egui::Sense::click());
                if response.clicked() {
                    response.request_focus();
                }
                let focused = response.has_focus();
                let visuals = ui.visuals();
                let stroke =
                    if focused { visuals.selection.stroke } else { visuals.widgets.inactive.bg_stroke };
                ui.painter().rect_stroke(rect, 4.0, stroke, egui::StrokeKind::Inside);
                let text = if focused { "Typing goes to the circuit" } else { "Click here to type" };
                ui.painter().text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    text,
                    egui::FontId::proportional(14.0),
                    visuals.text_color(),
                );
                if focused {
                    let filter = egui::EventFilter {
                        tab: true,
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        escape: true,
                    };
                    ui.memory_mut(|m| m.set_focus_lock_filter(response.id, filter));
                    typed.extend(ui.input(|i| keys_typed(&i.events)));
                }
            });
        }
        if !typed.is_empty() {
            self.type_keys(&typed);
        }
    }

    /// Sends typed keys to every keyboard in the circuit.
    fn type_keys(&mut self, typed: &[u8]) {
        let Some(sim) = self.session.sim_mut() else { return };
        for id in sim.parts_of_type("keyboard") {
            if let Some(kb) = sim.component_mut(id).and_then(|c| c.downcast_mut::<Keyboard>()) {
                for &code in typed {
                    kb.press(code);
                }
                sim.wake(id);
            }
        }
    }

    /// Opens the windows of monitors that were closed.
    pub(super) fn show_screens(&mut self) {
        self.screens.closed.clear();
    }

    /// Opens the window of the monitor `name` if it was closed.
    pub(super) fn show_screen(&mut self, name: &str) {
        self.screens.closed.remove(name);
    }
}

/// ASCII codes for the keys in `events`: text, Enter, Backspace, Tab,
/// Escape, Delete, and Ctrl with a letter for control codes.
pub(super) fn keys_typed(events: &[egui::Event]) -> Vec<u8> {
    let mut out = Vec::new();
    for event in events {
        match event {
            egui::Event::Text(text) => out.extend(text.chars().filter(char::is_ascii).map(|c| c as u8)),
            egui::Event::Key { key, pressed: true, modifiers, .. } => {
                let code = match key {
                    egui::Key::Enter => Some(0x0d),
                    egui::Key::Backspace => Some(0x08),
                    egui::Key::Tab => Some(0x09),
                    egui::Key::Escape => Some(0x1b),
                    egui::Key::Delete => Some(0x7f),
                    _ if modifiers.ctrl => {
                        let name = key.name();
                        let mut chars = name.chars();
                        match (chars.next(), chars.next()) {
                            (Some(c), None) if c.is_ascii_alphabetic() => {
                                Some(c.to_ascii_uppercase() as u8 - b'@')
                            }
                            _ => None,
                        }
                    }
                    _ => None,
                };
                out.extend(code);
            }
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_become_ascii() {
        let key = |key, ctrl| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers { ctrl, ..Default::default() },
        };
        let events = [egui::Event::Text("Hi!".into()), key(egui::Key::Enter, false), key(egui::Key::C, true)];
        assert_eq!(keys_typed(&events), b"Hi!\r\x03");
    }
}
