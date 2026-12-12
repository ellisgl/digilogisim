//! Windows showing the pictures of the circuit's monitors.

use std::collections::BTreeMap;

use dls_parts::io::Keyboard;
use eframe::egui;

use super::EditorApp;
use crate::devices::{image, keys_typed, picture};

/// One window per monitor, by part name.
#[derive(Default)]
pub(super) struct Screens {
    /// The texture of each monitor and the frame count it shows.
    textures: BTreeMap<String, (egui::TextureHandle, u64)>,
    /// Monitors whose windows the user closed.
    closed: BTreeMap<String, bool>,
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
            let Some((frame, count, aspect)) = sim.component(id).and_then(picture) else { continue };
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
