//! Windows showing the pictures of the circuit's monitors.

use std::collections::BTreeMap;

use dls_parts::io::{Frame, Monitor};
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
        let monitors: Vec<_> =
            sim.parts_of_type("monitor").into_iter().map(|id| (sim.part_name(id).to_string(), id)).collect();
        self.screens.textures.retain(|name, _| monitors.iter().any(|(n, _)| n == name));
        for (i, (name, id)) in monitors.into_iter().enumerate() {
            let Some(monitor) = sim.component(id).and_then(|c| c.downcast_ref::<Monitor>()) else { continue };
            // Until a whole picture is drawn, show the one in progress.
            let (frame, count) = match monitor.frames() {
                0 => (monitor.drawing(), u64::MAX),
                n => (monitor.frame(), n),
            };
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
            // A 4:3 picture, whatever its pixel count.
            let at = self.canvas_rect.left_top() + egui::vec2(16.0 + 24.0 * i as f32, 16.0 + 24.0 * i as f32);
            egui::Window::new(format!("Monitor: {name}"))
                .id(egui::Id::unique(("monitor", &name)))
                .open(open)
                .default_pos(at)
                .default_width(480.0)
                .resizable(true)
                .show(ctx, |ui| {
                    let w = ui.available_width().max(320.0);
                    ui.add(
                        egui::Image::new(&texture)
                            .maintain_aspect_ratio(false)
                            .fit_to_exact_size(egui::vec2(w, w * 3.0 / 4.0)),
                    );
                });
        }
    }

    /// Opens the windows of monitors that were closed.
    pub(super) fn show_screens(&mut self) {
        self.screens.closed.clear();
    }
}
