//! The waveform panel: chosen nets drawn over time, like a logic analyser.

use dls_core::{Logic, Time, Value, format_time};
use dls_format::NumberFormat;
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, vec2};

use super::EditorApp;
use crate::theme::Palette;
use crate::waves::Track;

const NAME_WIDTH: f32 = 120.0;
/// The choice of how values are written, after a track.
const FORMAT_WIDTH: f32 = 110.0;
const ROW_HEIGHT: f32 = 22.0;
const AXIS_HEIGHT: f32 = 16.0;
const SPANS: std::ops::RangeInclusive<Time> = dls_core::NS..=1000 * dls_core::SEC;

pub(super) struct WavesView {
    pub open: bool,
    /// Time across the panel.
    span: Time,
    /// Text of the "net to add" field.
    new_net: String,
}

impl Default for WavesView {
    fn default() -> WavesView {
        WavesView { open: false, span: 10 * dls_core::US, new_net: String::new() }
    }
}

impl EditorApp {
    pub(super) fn toggle_waves(&mut self) {
        self.waves_view.open = !self.waves_view.open;
    }

    /// Saves the nets shown as a VCD file, where the user says.
    fn save_waves(&mut self) {
        let circuit = &self.doc.file().name;
        let now = self.session.now().unwrap_or(0);
        let Some(data) = self.session.waves.to_vcd(circuit, now) else { return };
        let name = format!("{circuit}.vcd");
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(ctx) = self.ctx.clone() {
            super::desktop_files::save_waves(&name, data, ctx);
        }
        #[cfg(target_arch = "wasm32")]
        match super::browser_files::save(&name, &data, "text/plain") {
            Ok(()) => self.set_status(format!("Saved {name} as a download")),
            Err(e) => self.set_error(e),
        }
    }

    /// Writes the waveforms where the user has just said to put them.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn take_saved_waves(&mut self) {
        let Some((path, data)) = super::desktop_files::take_waves() else { return };
        match std::fs::write(&path, data) {
            Ok(()) => self.set_status(format!("Saved {}", path.display())),
            Err(e) => self.set_error(format!("Could not save {}: {e}", path.display())),
        }
    }

    /// Nets of the selection: parts with one connected pin, and the
    /// selected wire.
    fn selected_nets(&self) -> Vec<String> {
        let mut nets: Vec<String> = self
            .edit
            .selection
            .iter()
            .filter_map(|name| self.shown().part(name))
            .filter(|e| e.pins.len() == 1)
            .filter_map(|e| e.pins.values().next().cloned())
            .collect();
        if let Some(pin) = &self.edit.selected_wire
            && let Some(net) = self.shown().net_of(pin)
        {
            nets.push(net.to_string());
        }
        if let Some(net) = self.edit.net.as_ref().filter(|_| nets.is_empty()) {
            nets.push(net.clone());
        }
        nets.iter().map(|net| self.full_name(net)).collect()
    }

    pub(super) fn waves_panel(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.strong("Waveforms");
            ui.separator();
            let label = ui.label("Net");
            let field = ui
                .add(egui::TextEdit::singleline(&mut self.waves_view.new_net).desired_width(120.0))
                .labelled_by(label.id);
            let name = self.waves_view.new_net.trim().to_string();
            let known = self.session.net_width(&name).is_some();
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if ui.add_enabled(known, egui::Button::new("Add")).clicked() || (enter && known) {
                self.session.add_wave(&name);
                self.waves_view.new_net.clear();
            }
            let selected = self.selected_nets();
            if ui
                .add_enabled(!selected.is_empty(), egui::Button::new("Add selected"))
                .on_hover_text("The nets of the selected probes, LEDs, switches or wire")
                .clicked()
            {
                for net in selected {
                    self.session.add_wave(&net);
                }
            }
            ui.separator();
            let span = &mut self.waves_view.span;
            if ui.button("Zoom in").clicked() {
                *span = (*span / 2).clamp(*SPANS.start(), *SPANS.end());
            }
            if ui.button("Zoom out").clicked() {
                *span = (*span * 2).clamp(*SPANS.start(), *SPANS.end());
            }
            if ui.button("Show all").clicked() {
                *span = self.session.now().unwrap_or(0).clamp(*SPANS.start(), *SPANS.end());
            }
            ui.weak(format!("{} across", format_time(*span)));
            ui.separator();
            let recorded = self.session.waves.tracks().iter().any(|t| !t.changes.is_empty());
            if ui
                .add_enabled(recorded, egui::Button::new("Save as VCD..."))
                .on_hover_text("The nets shown, from when they were added, for GTKWave and other viewers")
                .clicked()
            {
                self.save_waves();
            }
        });
        let now = self.session.now().unwrap_or(0);
        let span = self.waves_view.span;
        // The panel's right edge is now, or the span's end early on.
        let t1 = now.max(span);
        let t0 = t1 - span;
        let palette = self.theme.palette();
        let mut remove = None;
        let mut reformat = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            if self.session.waves.tracks().is_empty() {
                ui.weak("Add nets by name, or select probes or a wire and press Add selected.");
                return;
            }
            let width = (ui.available_width() - NAME_WIDTH - 70.0 - FORMAT_WIDTH).max(50.0);
            let (axis, _) = ui.allocate_exact_size(vec2(NAME_WIDTH + width, AXIS_HEIGHT), Sense::hover());
            let axis = Rect::from_min_size(axis.min + vec2(NAME_WIDTH, 0.0), vec2(width, AXIS_HEIGHT));
            draw_axis(ui, axis, t0, span);
            let mut cursor_rects = Vec::new();
            for (i, track) in self.session.waves.tracks().iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.add_sized([NAME_WIDTH - 8.0, ROW_HEIGHT], egui::Label::new(&track.name).truncate());
                    let (rect, response) = ui.allocate_exact_size(vec2(width, ROW_HEIGHT), Sense::hover());
                    draw_track(ui.painter(), rect, track, t0, span, now, &palette);
                    cursor_rects.push((rect, response.hover_pos()));
                    // (Of one bit there is nothing to choose.)
                    let wide = track.changes.back().is_some_and(|(_, v)| v.width() > 1);
                    let choice = vec2(FORMAT_WIDTH - 8.0, ROW_HEIGHT);
                    ui.allocate_ui_with_layout(
                        choice,
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.set_min_size(choice);
                            if !wide {
                                return;
                            }
                            let mut format = track.format;
                            let combo = egui::ComboBox::from_id_salt(("wave format", i))
                                .width(FORMAT_WIDTH - 16.0)
                                .selected_text(format.name())
                                .show_ui(ui, |ui| {
                                    for f in NumberFormat::ALL {
                                        ui.selectable_value(&mut format, f, f.name());
                                    }
                                });
                            let name = format!("Number format of {}", track.name);
                            ui.ctx().accesskit_node_builder(combo.response.id, |node| node.set_label(name));
                            combo
                                .response
                                .on_hover_text(format!("How the values of {} are written", track.name));
                            if format != track.format {
                                reformat = Some((i, format));
                            }
                        },
                    );
                    if ui
                        .small_button("Remove")
                        .on_hover_text(format!("Stop showing {}", track.name))
                        .clicked()
                    {
                        remove = Some(i);
                    }
                });
            }
            // A cursor across every track where the pointer is, with the
            // values there.
            if let Some(x) = cursor_rects.iter().find_map(|(_, p)| p.map(|p| p.x)) {
                let t = t0 as f64 + ((x - axis.left()) / width) as f64 * span as f64;
                let t = t.max(0.0) as Time;
                for (rect, _) in &cursor_rects {
                    ui.painter().vline(x, rect.y_range(), Stroke::new(1.0, palette.selection));
                }
                let lines: Vec<String> = std::iter::once(format!("t = {}", format_time(t)))
                    .chain(self.session.waves.tracks().iter().map(|tr| {
                        let v = if t <= now { tr.value_at(t) } else { None };
                        let text = v.map(|v| match tr.format {
                            NumberFormat::Auto => v.to_string(),
                            format => format.text(v),
                        });
                        format!("{} = {}", tr.name, text.as_deref().unwrap_or("-"))
                    }))
                    .collect();
                egui::Tooltip::always_open(
                    ui.ctx().clone(),
                    ui.layer_id(),
                    egui::Id::unique("wave cursor"),
                    egui::PopupAnchor::Pointer,
                )
                .show(|ui| {
                    for l in lines {
                        ui.monospace(l);
                    }
                });
            }
        });
        if let Some((i, format)) = reformat {
            self.session.waves.set_format(i, format);
        }
        if let Some(i) = remove {
            self.session.waves.remove(i);
        }
    }
}

fn x_of(rect: Rect, t0: Time, span: Time, t: Time) -> f32 {
    rect.left() + ((t as f64 - t0 as f64) / span as f64) as f32 * rect.width()
}

fn draw_axis(ui: &egui::Ui, rect: Rect, t0: Time, span: Time) {
    let painter = ui.painter();
    let color = ui.visuals().weak_text_color();
    // About five ticks, at a 1-2-5 step.
    let rough = span as f64 / 5.0;
    let base = 10f64.powf(rough.log10().floor());
    let step =
        [1.0, 2.0, 5.0, 10.0].iter().map(|m| m * base).find(|s| *s >= rough).unwrap_or(base * 10.0) as Time;
    let step = step.max(1);
    let mut t = t0.div_ceil(step) * step;
    while t <= t0 + span {
        let x = x_of(rect, t0, span, t);
        painter.vline(x, rect.y_range(), Stroke::new(1.0, color));
        painter.text(
            Pos2::new(x + 2.0, rect.top()),
            Align2::LEFT_TOP,
            format_time(t),
            FontId::monospace(10.0),
            color,
        );
        t += step;
    }
}

/// Text for a bus value in `format`, without the sign of a hexadecimal or
/// binary number: by itself hex when known, else its bits.
fn bus_text(v: &Value, format: NumberFormat) -> String {
    if *v == Value::x(v.width()) {
        return "X".into();
    }
    if *v == Value::z(v.width()) {
        return "Z".into();
    }
    match (v.to_u64(), format) {
        (Some(n), NumberFormat::Auto) => format!("{n:X}"),
        (None, _) if !v.is_known() => v.to_string(),
        _ => {
            let text = format.text(v);
            text.strip_prefix("0x").or(text.strip_prefix("0b")).unwrap_or(&text).to_string()
        }
    }
}

fn draw_track(
    painter: &egui::Painter,
    rect: Rect,
    track: &Track,
    t0: Time,
    span: Time,
    now: Time,
    p: &Palette,
) {
    let painter = painter.with_clip_rect(rect);
    painter.rect_filled(rect, 0.0, p.background.gamma_multiply(0.6));
    if track.id.is_none() {
        painter.text(
            rect.left_center(),
            Align2::LEFT_CENTER,
            "  no such net",
            FontId::proportional(11.0),
            p.unknown,
        );
        return;
    }
    let (top, bottom, mid) = (rect.top() + 3.0, rect.bottom() - 3.0, rect.center().y);
    let changes = &track.changes;
    let first = changes.partition_point(|(t, _)| *t <= t0).saturating_sub(1);
    let end = (t0 + span).min(now);
    let mut last_px = f32::NEG_INFINITY;
    let mut prev_y: Option<f32> = None;
    for i in first..changes.len() {
        let (start, value) = &changes[i];
        let stop = changes.get(i + 1).map_or(end, |(t, _)| *t).min(end);
        if *start > end {
            break;
        }
        let x0 = x_of(rect, t0, span, (*start).max(t0));
        let x1 = x_of(rect, t0, span, stop);
        if x1 - x0 < 1.0 {
            // Too many changes for the pixels: mark the column as busy.
            if x0.floor() != last_px {
                painter.vline(x0, top..=bottom, Stroke::new(1.0, p.bus));
                last_px = x0.floor();
            }
            prev_y = None;
            continue;
        }
        if value.width() == 1 {
            let (y, color) = match value.get(0) {
                Logic::One => (top, p.one),
                Logic::Zero => (bottom, p.zero),
                Logic::Z => (mid, p.high_z),
                Logic::X => {
                    painter.rect_filled(
                        Rect::from_x_y_ranges(x0..=x1, top..=bottom),
                        0.0,
                        p.unknown.gamma_multiply(0.35),
                    );
                    (mid, p.unknown)
                }
            };
            if let Some(py) = prev_y {
                painter.vline(x0, py.min(y)..=py.max(y), Stroke::new(1.0, color));
            }
            painter.hline(x0..=x1, y, Stroke::new(1.5, color));
            prev_y = Some(y);
        } else {
            let color = if value.is_known() { p.bus } else { p.unknown };
            let slant = 3.0f32.min((x1 - x0) / 2.0);
            let stroke = Stroke::new(1.5, color);
            painter.line_segment([Pos2::new(x0, mid), Pos2::new(x0 + slant, top)], stroke);
            painter.line_segment([Pos2::new(x0, mid), Pos2::new(x0 + slant, bottom)], stroke);
            painter.hline(x0 + slant..=x1, top, stroke);
            painter.hline(x0 + slant..=x1, bottom, stroke);
            if !value.is_known() {
                painter.rect_filled(
                    Rect::from_x_y_ranges(x0 + slant..=x1, top..=bottom),
                    0.0,
                    color.gamma_multiply(0.25),
                );
            }
            let text = bus_text(value, track.format);
            let font = FontId::monospace(11.0);
            let galley = painter.layout_no_wrap(text, font, color);
            if galley.size().x + 2.0 * slant + 2.0 < x1 - x0 {
                painter.galley(
                    Pos2::new(x0 + slant + 2.0, mid - galley.size().y / 2.0),
                    galley,
                    Color32::WHITE,
                );
            }
            prev_y = None;
        }
    }
}
