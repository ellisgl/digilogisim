//! File > Export picture: the schematic or front panel as SVG, PNG or
//! PDF, at a chosen size, in print colors or as on screen.

use eframe::egui;

use super::EditorApp;
use crate::canvas::{Scene, View, WireLook, document_bounds, panel_bounds};
use crate::export::{self, Format};
use crate::symbol::GridPos;
use crate::theme::ThemeChoice;

/// Sizes offered, in pixels (or PDF points) per grid unit.
pub(super) const SIZES: &[(f32, &str)] =
    &[(12.0, "Normal"), (20.0, "Large"), (30.0, "Large print"), (45.0, "Extra large print")];

/// The export window's settings.
pub(super) struct PictureDialog {
    pub open: bool,
    pub format: Format,
    /// Pixels per grid unit.
    pub scale: f32,
    /// Black on white with thick lines, rather than the screen's colors.
    pub print_colors: bool,
    /// Show the simulation's values on wires and parts.
    pub values: bool,
}

impl Default for PictureDialog {
    fn default() -> PictureDialog {
        PictureDialog { open: false, format: Format::Svg, scale: 20.0, print_colors: true, values: false }
    }
}

/// Grid units of room around the circuit, for names and labels.
const MARGIN: i32 = 3;

impl EditorApp {
    /// The schematic (or the front panel, when it shows) as a picture
    /// file, with the export window's settings: its name and contents.
    pub fn picture(&mut self) -> Result<(String, Vec<u8>), String> {
        let settings = &self.picture;
        let (format, scale, print, values) =
            (settings.format, settings.scale, settings.print_colors, settings.values);
        let bounds = if self.panel { panel_bounds(&self.doc) } else { document_bounds(self.shown()) };
        let (mut min, mut max) = bounds.ok_or("There is nothing to draw yet")?;
        let routes = if self.panel { Vec::new() } else { self.routes().to_vec() };
        for p in routes.iter().flat_map(|r| &r.branches).flat_map(|b| &b.points) {
            min = GridPos::new(min.x.min(p.x), min.y.min(p.y));
            max = GridPos::new(max.x.max(p.x), max.y.max(p.y));
        }
        let (min, max) = (min - GridPos::new(MARGIN, MARGIN), max + GridPos::new(MARGIN, MARGIN));
        let size = egui::vec2((max.x - min.x) as f32, (max.y - min.y) as f32) * scale;
        if size.x.max(size.y) > export::MAX_SIDE {
            return Err(format!(
                "The picture would be {:.0} by {:.0} pixels; choose a smaller size",
                size.x, size.y
            ));
        }
        let view = View { offset: -egui::vec2(min.x as f32, min.y as f32) * scale, scale };
        let theme = if print { ThemeChoice::HighContrastLight } else { self.theme };
        let selection = Default::default();
        let session = &self.session;
        let prefix = self.full_name("");
        let file = self.shown().file();
        let scene = Scene {
            doc: self.shown(),
            routes: &routes,
            palette: theme.palette(),
            view,
            canvas: egui::Rect::from_min_size(egui::Pos2::ZERO, size),
            selection: &selection,
            selected_wire: None,
            highlight: &Default::default(),
            hovered_pin: None,
            net_look: &|net| if values { session.look(&self.full_name(net)) } else { WireLook::Plain },
            part_value: &|name| if values { self.shown_value(name) } else { None },
            part_face: &|name| if values { session.part_face(file, &prefix, name) } else { None },
            panel: self.panel,
            grid: false,
            weight: self.weight,
        };
        let shapes = export::shapes(size, |painter| scene.draw(painter));
        let svg = export::svg(&shapes, size);
        let data = match format {
            Format::Svg => svg.into_bytes(),
            Format::Png => export::png(&svg)?,
            Format::Pdf => export::pdf(&svg)?,
        };
        let what = if self.panel { " panel" } else { "" };
        Ok((format!("{}{what}.{}", self.shown().file().name, format.extension()), data))
    }

    /// The export window, while open.
    pub(super) fn picture_window(&mut self, ctx: &egui::Context) {
        if !self.picture.open {
            return;
        }
        let mut open = true;
        let mut export = false;
        egui::Window::new("Export picture").open(&mut open).resizable(false).show(ctx, |ui| {
            let what = if self.panel { "the front panel" } else { "the schematic" };
            ui.label(format!("A picture of {what}, to print or share."));
            let settings = &mut self.picture;
            ui.horizontal(|ui| {
                let label = ui.label("Format");
                egui::ComboBox::from_id_salt("picture_format")
                    .selected_text(settings.format.label())
                    .show_ui(ui, |ui| {
                        for f in Format::ALL {
                            ui.selectable_value(&mut settings.format, f, f.label());
                        }
                    })
                    .response
                    .labelled_by(label.id);
            });
            ui.horizontal(|ui| {
                let label = ui.label("Size");
                let current = SIZES.iter().find(|s| s.0 == settings.scale).map_or("custom", |s| s.1);
                egui::ComboBox::from_id_salt("picture_size")
                    .selected_text(current)
                    .show_ui(ui, |ui| {
                        for &(scale, name) in SIZES {
                            ui.selectable_value(&mut settings.scale, scale, name);
                        }
                    })
                    .response
                    .labelled_by(label.id);
            });
            ui.checkbox(&mut settings.print_colors, "Print colors: black on white, thick lines");
            ui.checkbox(&mut settings.values, "Show the simulation's values");
            ui.add_space(4.0);
            export = ui.button("Export...").clicked();
        });
        self.picture.open = open;
        if export {
            match self.picture() {
                Ok((name, data)) => self.export_picture(&name, data),
                Err(e) => self.set_error(format!("Could not export the picture: {e}")),
            }
        }
    }

    /// Asks where to put the picture, which is written once the dialog
    /// answers, in [`EditorApp::take_exported_picture`]. The window stays
    /// open until then, so cancelling leaves it as it was.
    #[cfg(not(target_arch = "wasm32"))]
    fn export_picture(&mut self, name: &str, data: Vec<u8>) {
        if let Some(ctx) = self.ctx.clone() {
            super::desktop_files::export_picture(name, self.picture.format.extension(), data, ctx);
        }
    }

    /// Writes the picture where the user has just said to put it.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn take_exported_picture(&mut self) {
        let Some((path, data)) = super::desktop_files::take_picture() else { return };
        match super::desktop_files::write_picture(&path, &data) {
            Ok(saved) => {
                self.picture.open = false;
                self.set_status(format!("Exported {saved}"));
            }
            Err(e) => self.set_error(format!("Could not export the picture: {e}")),
        }
    }

    /// In the browser, the picture downloads.
    #[cfg(target_arch = "wasm32")]
    fn export_picture(&mut self, name: &str, data: Vec<u8>) {
        match super::browser_files::save(name, &data, self.picture.format.mime()) {
            Ok(()) => {
                self.picture.open = false;
                self.set_status(format!("Exported {name} as a download"));
            }
            Err(e) => self.set_error(format!("Could not export the picture: {e}")),
        }
    }
}
