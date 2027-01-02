//! Drawing the schematic: the view transform, grid, part symbols and wires.

use std::collections::{BTreeMap, BTreeSet};
use std::f32::consts::PI;

use dls_core::{Logic, Value};
use dls_format::{Drawing, LabelAt, NumberFormat, PartKind, PortDir, Shape as Drawn, Shift, SwitchStyle};
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Shape, Stroke, Vec2, vec2};

use crate::deck::{self, DeckStatus};
use crate::drawn::{Ground, Kept, Look, Pen};
use crate::model::{Document, PinRef};
use crate::route::NetRoute;
use crate::saves::Saves;
use crate::sockets::{self, Socket};
use crate::symbol::{GridPos, PanelLook, Placed, Side, has_pin_labels};
use crate::theme::Palette;
use dls_parts::io::cassette::Button;

/// Maps grid coordinates to screen pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    /// Screen offset of grid origin from the canvas' top-left, in pixels.
    pub offset: Vec2,
    /// Pixels per grid unit.
    pub scale: f32,
}

impl Default for View {
    fn default() -> View {
        View { offset: vec2(80.0, 80.0), scale: 12.0 }
    }
}

pub const MIN_SCALE: f32 = 3.0;
pub const MAX_SCALE: f32 = 80.0;

impl View {
    pub fn to_screen(&self, canvas: Rect, x: f32, y: f32) -> Pos2 {
        canvas.min + self.offset + vec2(x, y) * self.scale
    }

    pub fn grid_to_screen(&self, canvas: Rect, p: GridPos) -> Pos2 {
        self.to_screen(canvas, p.x as f32, p.y as f32)
    }

    /// Screen position to (fractional) grid coordinates.
    pub fn to_grid(&self, canvas: Rect, p: Pos2) -> (f32, f32) {
        let v = (p - canvas.min - self.offset) / self.scale;
        (v.x, v.y)
    }

    /// Screen position to the nearest grid point.
    pub fn snap(&self, canvas: Rect, p: Pos2) -> GridPos {
        let (x, y) = self.to_grid(canvas, p);
        GridPos::new(x.round() as i32, y.round() as i32)
    }

    /// Zooms by `factor`, keeping the grid point under `anchor` fixed.
    pub fn zoom_at(&mut self, canvas: Rect, anchor: Pos2, factor: f32) {
        let new_scale = (self.scale * factor).clamp(MIN_SCALE, MAX_SCALE);
        let (gx, gy) = self.to_grid(canvas, anchor);
        self.scale = new_scale;
        self.offset = anchor - canvas.min - vec2(gx, gy) * new_scale;
    }

    /// Fits the given grid bounds into the canvas.
    pub fn fit(&mut self, canvas: Rect, min: GridPos, max: GridPos) {
        let w = (max.x - min.x).max(1) as f32 + 8.0;
        let h = (max.y - min.y).max(1) as f32 + 8.0;
        self.scale = (canvas.width() / w).min(canvas.height() / h).clamp(MIN_SCALE, 30.0);
        let center = vec2((min.x + max.x) as f32, (min.y + max.y) as f32) / 2.0;
        self.offset = canvas.size() / 2.0 - center * self.scale;
    }
}

/// The grid squares `drawing` covers.
fn drawing_box(drawing: &Drawing) -> (GridPos, GridPos) {
    let ((x0, y0), (x1, y1)) = drawing.bounds();
    (GridPos::new(x0.floor() as i32, y0.floor() as i32), GridPos::new(x1.ceil() as i32, y1.ceil() as i32))
}

/// Bounds of the front panel's parts and drawings, if any.
pub fn panel_bounds(doc: &Document) -> Option<(GridPos, GridPos)> {
    let panel = doc.file().panel.as_ref()?;
    let mut boxes: Vec<(GridPos, GridPos)> = doc
        .layout(true)
        .into_iter()
        .filter_map(|(name, _)| doc.panel_box(&name))
        .map(|(x0, y0, x1, y1)| {
            let lo = GridPos::new(x0.floor() as i32, y0.floor() as i32);
            (lo, GridPos::new(x1.ceil() as i32, y1.ceil() as i32 + 2))
        })
        .collect();
    boxes.extend(panel.drawings.iter().map(drawing_box));
    let first = *boxes.first()?;
    Some(boxes.iter().fold(first, |(lo, hi), &(a, b)| {
        (GridPos::new(lo.x.min(a.x), lo.y.min(a.y)), GridPos::new(hi.x.max(b.x), hi.y.max(b.y)))
    }))
}

/// Bounds of all parts and drawings, if any.
pub fn document_bounds(doc: &Document) -> Option<(GridPos, GridPos)> {
    let file = doc.file();
    let mut boxes = file.parts.values().map(Placed::of).map(|p| (p.pos, p.pos + p.symbol.size));
    let first = boxes.next().or_else(|| file.drawings.first().map(drawing_box))?;
    Some(boxes.chain(file.drawings.iter().map(drawing_box)).fold(first, |(lo, hi), (a, b)| {
        (GridPos::new(lo.x.min(a.x), lo.y.min(a.y)), GridPos::new(hi.x.max(b.x), hi.y.max(b.y)))
    }))
}

/// How a wire is drawn.
#[derive(Clone, Debug, PartialEq)]
pub enum WireLook {
    /// No simulation value.
    Plain,
    Zero,
    One,
    Unknown,
    HighZ,
    /// A multi-bit value, labeled.
    Bus(String),
    /// A multi-bit value with some unknown or undriven bits.
    BusUnknown(String),
}

impl WireLook {
    pub fn of(value: &Value) -> WireLook {
        if value.width() == 1 {
            return match value.get(0) {
                Logic::Zero => WireLook::Zero,
                Logic::One => WireLook::One,
                Logic::X => WireLook::Unknown,
                Logic::Z => WireLook::HighZ,
            };
        }
        if value.is_known() {
            WireLook::Bus(format_value(value))
        } else if *value == Value::z(value.width()) {
            WireLook::HighZ
        } else {
            WireLook::BusUnknown(value.to_string())
        }
    }
}

/// Compact text for a value: binary up to 4 bits, hexadecimal above.
pub fn format_value(value: &Value) -> String {
    NumberFormat::Auto.text(value)
}

/// A highlighted net: the names it has in the file, as tunnels can join
/// several, and what is on it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Highlight {
    pub nets: BTreeSet<String>,
    /// Where its pins are.
    pub pins: Vec<GridPos>,
    /// The tunnels on it, by part name.
    pub tunnels: BTreeSet<String>,
}

/// Everything needed to draw one frame of the schematic.
pub struct Scene<'a> {
    pub doc: &'a Document,
    pub routes: &'a [NetRoute],
    pub palette: Palette,
    pub view: View,
    pub canvas: Rect,
    pub selection: &'a BTreeSet<String>,
    pub selected_wire: Option<&'a PinRef>,
    pub highlight: &'a Highlight,
    pub hovered_pin: Option<&'a PinRef>,
    /// Simulation look of a net, by name.
    pub net_look: &'a dyn Fn(&str) -> WireLook,
    /// Simulation value seen by a part's first pin (for LEDs, probes,
    /// switches).
    pub part_value: &'a dyn Fn(&str) -> Option<Value>,
    /// What a display part shows, by part name.
    pub part_face: &'a dyn Fn(&str) -> Option<Face>,
    /// Draw the front panel: only its parts, at their panel places,
    /// without pins or wires.
    pub panel: bool,
    /// Draw the grid's dots (not on a printed picture).
    pub grid: bool,
    /// How much heavier than usual lines and labels are, at any zoom:
    /// 1 as usual.
    pub weight: f32,
}

/// What a display part shows right now.
#[derive(Clone, Debug, PartialEq)]
pub enum Face {
    /// 7-segment digits, left to right: segments a .. g, dp lit in bits
    /// 0 .. 7; and the colon, if there is one.
    Segments { lit: Vec<u8>, colon: Option<bool>, color: u32 },
    /// A TIL311: its dots, as [`dls_parts::io::HexDisplay::lit`] gives them.
    Hex { lit: u32, color: u32 },
    /// An RGB LED: red, green and blue lit in bits 0 .. 2.
    Rgb { lit: u8 },
    /// A grid of LEDs, row by row.
    Leds { cols: usize, rows: usize, lit: Vec<bool>, color: u32 },
    /// A character LCD: five by eight dots per character, row by row,
    /// true for a dark dot; dot and glass colors; the backlight.
    Lcd { dots: Vec<bool>, ink: u32, paper: u32, backlight: bool },
    /// A graphic panel: pixels row by row, true for lit (or dark), the
    /// color of each row's pixels, and the panel's.
    Pixels { lit: Vec<bool>, colors: Vec<u32>, back: u32 },
    /// A keypad: the key held down, if any, row by row from the top left.
    Keys { held: Option<usize> },
    /// A relay: whether its contacts are pulled in.
    Relay { pulled_in: bool },
    /// A cassette deck, and what the tape in it is called.
    Deck { status: DeckStatus, tape: String },
    /// The socket of a ROM or a card, and what is in it, if anything.
    Socket { holds: Option<String> },
}

impl Face {
    /// With the name of the tape in it, if it is that of deck `name`.
    pub fn with_tape(mut self, name: &str, saves: &Saves) -> Face {
        if let Face::Deck { tape, .. } = &mut self
            && let Some(holds) =
                saves.slots().find(|s| s.name == name).and_then(|s| s.holds.map(|h| h.into_owned()))
        {
            *tape = holds.to_string();
        }
        self
    }
}

/// `name`, cut to what fits a label on a tape, a card or a chip.
fn shortened(name: &str) -> String {
    let mut short: String = name.chars().take(24).collect();
    if name.chars().count() > 24 {
        short.push('…');
    }
    short
}

/// One segment of a 7-segment digit: a bar `t` thick running from `a`
/// to `b`, tip to tip, its ends cut back at an angle so that it meets
/// its neighbours at a mitred corner, as a real display's segments do.
/// `a` is the left end of a level bar, or the top of an upright one.
fn segment_shape(a: (f32, f32), b: (f32, f32), t: f32) -> Vec<(f32, f32)> {
    let h = t / 2.0;
    if (a.1 - b.1).abs() < (a.0 - b.0).abs() {
        let y = a.1;
        vec![(a.0, y), (a.0 + h, y - h), (b.0 - h, y - h), (b.0, y), (b.0 - h, y + h), (a.0 + h, y + h)]
    } else {
        let x = a.0;
        vec![(x, a.1), (x + h, a.1 + h), (x + h, b.1 - h), (x, b.1), (x - h, b.1 - h), (x - h, a.1 + h)]
    }
}

/// A color by name or as `#rrggbb`.
pub fn parse_color(name: &str) -> Option<u32> {
    let name = name.trim();
    if let Some(hex) = name.strip_prefix('#') {
        return u32::from_str_radix(hex, 16).ok().filter(|_| hex.len() == 6);
    }
    Some(match name {
        "orange" => 0xe86a10,
        "purple" => 0x8040c0,
        "magenta" => 0xc03080,
        "black" => 0x202020,
        "grey" | "gray" => 0x808488,
        "brown" => 0x7a4a20,
        "beige" => 0xd8ccb0,
        "navy" => 0x1c2a4a,
        other => return dls_format::parts_lamp_color(other),
    })
}

/// The colors of a styled switch: from its `color` setting (names or
/// `#rrggbb`, comma-separated), or the style's own.
fn switch_colors(style: SwitchStyle, color: Option<&str>) -> Vec<u32> {
    let given: Vec<u32> = color.map(|c| c.split(',').filter_map(parse_color).collect()).unwrap_or_default();
    if !given.is_empty() {
        return given;
    }
    match style {
        // The two-tone octal groups of a minicomputer panel.
        SwitchStyle::Paddle => vec![0xe86a10, 0xf0c020],
        SwitchStyle::Rocker => vec![0xff3030],
        SwitchStyle::Dip => vec![0xc02020],
        SwitchStyle::Lit => vec![0x30ff50],
        SwitchStyle::Slide => vec![0x303236],
        SwitchStyle::Toggle => vec![0xdce0e4],
    }
}

fn rgb(color: u32) -> Color32 {
    Color32::from_rgb((color >> 16) as u8, (color >> 8) as u8, color as u8)
}

impl Scene<'_> {
    fn px(&self, units: f32) -> f32 {
        units * self.view.scale
    }

    fn line_width(&self, base: f32) -> f32 {
        (base * self.weight * self.palette.line_scale * (self.view.scale / 12.0).clamp(0.6, 2.5)).max(1.0)
    }

    /// Draws all of it, afresh.
    pub fn draw(&self, painter: &egui::Painter) {
        let (pen, parts) = (Pen::new(painter), self.parts());
        for i in 0..self.looks(&parts).count() {
            self.draw_element(&pen, &parts, i);
        }
        painter.extend(pen.take());
    }

    /// Draws it, working out only what does not look as it did in `drawn`.
    pub fn draw_changed(&self, painter: &egui::Painter, drawn: &mut Kept) {
        let parts = self.parts();
        let ground = Ground {
            revision: self.doc.revision(),
            view: self.view,
            canvas: self.canvas,
            palette: self.palette,
            panel: self.panel,
            weight: self.weight,
        };
        drawn.draw(painter, ground, self.looks(&parts), |pen, i| self.draw_element(pen, &parts, i));
        let pen = Pen::new(painter);
        self.draw_highlight(&pen);
        painter.extend(pen.take());
    }

    /// The names of the parts shown, in the order they are drawn.
    fn parts(&self) -> Vec<&str> {
        let file = self.doc.file();
        match (&file.panel, self.panel) {
            (Some(panel), true) => panel.parts.keys().map(String::as_str).collect(),
            (None, true) => Vec::new(),
            (_, false) => file.parts.keys().map(String::as_str).collect(),
        }
    }

    /// The nets shown.
    fn nets(&self) -> &[NetRoute] {
        if self.panel { &[] } else { self.routes }
    }

    /// What each element depends on: the ground, the nets, and then the
    /// parts.
    fn looks(&self, parts: &[&str]) -> impl Iterator<Item = Look> {
        let nets = self.nets().iter().map(|route| Look::Net {
            look: (self.net_look)(&route.net),
            lit: self.highlight.nets.contains(&route.net),
            selected: (self.selected_wire)
                .filter(|sink| route.branches.iter().any(|b| b.sink == **sink))
                .cloned(),
        });
        let parts = parts.iter().map(|&name| Look::Part {
            selected: self.selection.contains(name),
            pin: self.hovered_pin.filter(|h| h.part == name).map(|h| h.pin.clone()),
            value: (self.part_value)(name),
            face: (self.part_face)(name),
        });
        std::iter::once(Look::Ground).chain(nets).chain(parts)
    }

    /// Draws one element, as [`Scene::looks`] counts them.
    fn draw_element(&self, pen: &Pen<'_>, parts: &[&str], i: usize) {
        let nets = self.nets();
        if i == 0 {
            self.draw_ground(pen);
        } else if let Some(route) = nets.get(i - 1) {
            self.draw_net(pen, route);
        } else {
            let name = parts[i - 1 - nets.len()];
            if self.panel {
                self.draw_panel_part(pen, name);
            } else if let Some(entry) = self.doc.part(name) {
                self.draw_part(pen, name, &Placed::of(entry), &entry.kind);
            }
        }
    }

    fn draw_ground(&self, pen: &Pen<'_>) {
        if self.panel {
            self.draw_panel(pen);
            return;
        }
        pen.rect_filled(self.canvas, 0.0, self.palette.background);
        if self.grid {
            self.draw_grid(pen);
        }
        self.draw_drawings(pen, &self.doc.file().drawings, self.palette.text);
    }

    /// The highlighted net's pins, each in a ring, and its tunnels, each
    /// in a frame: shapes, so that the net can be told without colors.
    fn draw_highlight(&self, pen: &Pen<'_>) {
        let stroke = Stroke::new(self.line_width(1.5), self.palette.selection);
        for &pin in &self.highlight.pins {
            pen.circle_stroke(self.view.grid_to_screen(self.canvas, pin), self.px(0.5).max(4.0), stroke);
        }
        for name in &self.highlight.tunnels {
            let Some((x0, y0, x1, y1)) = self.doc.shown_box(name, false) else { continue };
            let r = Rect::from_min_max(
                self.view.to_screen(self.canvas, x0, y0),
                self.view.to_screen(self.canvas, x1, y1),
            );
            pen.rect_stroke(r.expand(self.px(0.25)), self.px(0.3), stroke, egui::StrokeKind::Outside);
        }
    }

    /// The ground of the front panel: a plate in the panel's color.
    fn draw_panel(&self, pen: &Pen<'_>) {
        pen.rect_filled(self.canvas, 0.0, self.palette.background);
        let parts = self.doc.layout(true);
        let Some(panel) = &self.doc.file().panel else {
            let text = "No parts on the front panel yet: select parts on the schematic and tick \
                        \"On the front panel\" in Properties.";
            self.label(pen, self.canvas.center(), text, Align2::CENTER_CENTER, 0.9, self.palette.text);
            return;
        };
        let plate = panel.color.as_deref().and_then(parse_color).map(rgb);
        let text = self.plate_ink();
        if let Some(plate) = plate {
            let mut bounds: Option<Rect> = None;
            let mut add = |r: Rect| bounds = Some(bounds.map_or(r, |b| b.union(r)));
            for (name, _) in &parts {
                let Some((x0, y0, x1, y1)) = self.doc.panel_box(name) else { continue };
                add(Rect::from_min_max(egui::pos2(x0, y0 - 1.0), egui::pos2(x1, y1 + 1.5)));
            }
            for d in &panel.drawings {
                let ((x0, y0), (x1, y1)) = d.bounds();
                add(Rect::from_min_max(egui::pos2(x0, y0), egui::pos2(x1, y1)));
            }
            if let Some(b) = bounds {
                let b = b.expand(2.0);
                let r = Rect::from_min_max(
                    self.view.to_screen(self.canvas, b.min.x, b.min.y),
                    self.view.to_screen(self.canvas, b.max.x, b.max.y),
                );
                pen.rect(
                    r,
                    self.px(0.6),
                    plate,
                    Stroke::new(1.0, plate.gamma_multiply(0.6)),
                    egui::StrokeKind::Inside,
                );
            }
        }
        self.draw_drawings(pen, &panel.drawings, text);
    }

    /// A part on the front panel, with its label.
    fn draw_panel_part(&self, pen: &Pen<'_>, name: &str) {
        let file = self.doc.file();
        if let (Some(panel), Some(placed)) = (&file.panel, &self.doc.placed_in(name, true)) {
            let text = self.plate_ink();
            self.draw_part(pen, name, placed, &self.doc.file().parts[name].kind);
            let part = panel.parts.get(name);
            let label = part.and_then(|at| at.label.as_deref()).unwrap_or(name);
            let entry = &self.doc.file().parts[name];
            let key = part.filter(|_| panel.show_keys).and_then(|p| crate::bindings::shown(entry, p));
            let caption = match key {
                Some(key) => format!("{label} ({key})").trim_start().to_string(),
                None => label.to_string(),
            };
            if !caption.is_empty() {
                let at = panel.parts.get(name).map(|p| p.label_at).unwrap_or_default();
                // Beside what the part shows, not its whole body.
                let (x0, y0, x1, y1) = self.doc.panel_box(name).unwrap_or_else(|| {
                    let (x, y) = (placed.pos.x as f32, placed.pos.y as f32);
                    (x, y, x + placed.symbol.size.x as f32, y + placed.symbol.size.y as f32)
                });
                let (w, h) = (x1 - x0, y1 - y0);
                let (x, y, align) = match at {
                    LabelAt::Below => (x0 + w / 2.0, y0 + h + 0.3, Align2::CENTER_TOP),
                    LabelAt::Above => (x0 + w / 2.0, y0 - 0.3, Align2::CENTER_BOTTOM),
                    LabelAt::Left => (x0 - 0.3, y0 + h / 2.0, Align2::RIGHT_CENTER),
                    LabelAt::Right => (x0 + w + 0.3, y0 + h / 2.0, Align2::LEFT_CENTER),
                };
                let at = self.view.to_screen(self.canvas, x, y);
                self.caption(pen, at, &caption, align, 0.75, text);
            }
        }
    }

    fn draw_grid(&self, pen: &Pen<'_>) {
        let step = if self.view.scale >= 8.0 { 1 } else { 5 };
        let (x0, y0) = self.view.to_grid(self.canvas, self.canvas.min);
        let (x1, y1) = self.view.to_grid(self.canvas, self.canvas.max);
        let r = (self.view.scale / 12.0).clamp(0.6, 1.5);
        let mut x = (x0.floor() as i32).div_euclid(step) * step;
        while (x as f32) <= x1 {
            let mut y = (y0.floor() as i32).div_euclid(step) * step;
            while (y as f32) <= y1 {
                pen.circle_filled(self.view.to_screen(self.canvas, x as f32, y as f32), r, self.palette.grid);
                y += step;
            }
            x += step;
        }
    }

    fn wire_stroke(&self, look: &WireLook) -> (Stroke, LineStyle) {
        let p = &self.palette;
        let (color, width, style) = match look {
            WireLook::Plain => (p.wire, 2.0, LineStyle::Solid),
            WireLook::Zero => (p.zero, 2.0, LineStyle::Solid),
            WireLook::One => (p.one, 3.0, LineStyle::Solid),
            WireLook::Unknown => (p.unknown, 2.5, LineStyle::Dotted),
            WireLook::HighZ => (p.high_z, 2.0, LineStyle::Dashed),
            WireLook::Bus(_) => (p.bus, 4.0, LineStyle::Solid),
            WireLook::BusUnknown(_) => (p.unknown, 4.0, LineStyle::Dashed),
        };
        (Stroke::new(self.line_width(width), color), style)
    }

    fn draw_net(&self, pen: &Pen<'_>, route: &NetRoute) {
        let look = (self.net_look)(&route.net);
        let (stroke, style) = self.wire_stroke(&look);
        let lit = self.highlight.nets.contains(&route.net);
        let color = self.doc.file().wire_colors.get(&route.net).and_then(|c| parse_color(c)).map(rgb);
        let band = stroke.width + 1.5 + self.line_width(4.0);
        let lines: Vec<Vec<Pos2>> = route
            .branches
            .iter()
            .map(|branch| {
                let corners: Vec<Pos2> =
                    branch.points.iter().map(|&p| self.view.grid_to_screen(self.canvas, p)).collect();
                turn_corners(&corners, branch.corners, self.px(0.6))
            })
            .collect();
        for (branch, pts) in route.branches.iter().zip(&lines) {
            let selected = self.selected_wire == Some(&branch.sink);
            if selected || lit {
                let strength = if selected { 0.6 } else { 0.35 };
                let width = if color.is_some() { band } else { stroke.width };
                let halo = Stroke::new(width + 6.0, self.palette.selection.gamma_multiply(strength));
                pen.add(Shape::line(pts.clone(), halo));
            }
        }
        // The color the user gave the net, as a band around its wires: what
        // is in the middle still tells the value. All of it goes under the
        // wires, so that no branch cuts through another.
        if let Some(color) = color {
            let gap = Stroke::new(stroke.width + 1.5, self.palette.background);
            for layer in [Stroke::new(band, color), gap] {
                pen.extend(lines.iter().map(|pts| Shape::line(pts.clone(), layer)));
            }
        }
        for pts in lines {
            match style {
                LineStyle::Solid => {
                    pen.add(Shape::line(pts, stroke));
                }
                LineStyle::Dashed => {
                    pen.extend(Shape::dashed_line(&pts, stroke, self.px(0.6), self.px(0.4)));
                }
                LineStyle::Dotted => {
                    pen.add(Shape::line(pts.clone(), Stroke::new(1.0, stroke.color)));
                    pen.extend(Shape::dotted_line(&pts, stroke.color, self.px(0.5), stroke.width * 0.75));
                }
            }
        }
        // Handles on the selected wire's corners, to drag.
        for branch in route.branches.iter().filter(|b| self.selected_wire == Some(&b.sink)) {
            for &p in &branch.points[1..branch.points.len().saturating_sub(1)] {
                let at = self.view.grid_to_screen(self.canvas, p);
                let r = egui::Rect::from_center_size(at, vec2(7.0, 7.0));
                pen.rect_filled(r, 1.0, self.palette.selection);
            }
        }
        for &j in &route.junctions {
            pen.circle_filled(self.view.grid_to_screen(self.canvas, j), stroke.width * 1.4, stroke.color);
        }
        // Label buses with their value at the root's first bend.
        if let WireLook::Bus(text) | WireLook::BusUnknown(text) = &look
            && let Some(branch) = route.branches.first()
            && branch.points.len() >= 2
        {
            let a = self.view.grid_to_screen(self.canvas, branch.points[0]);
            let b = self.view.grid_to_screen(self.canvas, branch.points[1]);
            let at = a + (b - a) * 0.5 + vec2(0.0, -self.px(0.6));
            self.caption(pen, at, text, Align2::CENTER_BOTTOM, 0.8, stroke.color);
        }
    }

    /// Text and shapes, in their own colors or `ink`.
    fn draw_drawings(&self, pen: &Pen<'_>, drawings: &[Drawing], ink: Color32) {
        for d in drawings {
            let color = d.color.as_deref().and_then(parse_color).map_or(ink, rgb);
            let at = |x: f32, y: f32| self.view.to_screen(self.canvas, x, y);
            let (x, y) = (d.pos.0 as f32, d.pos.1 as f32);
            let stroke = Stroke::new(self.line_width(1.5), color);
            match &d.shape {
                Drawn::Text { text, size, fixed_width } => {
                    // A line `size` high: the font is a little smaller.
                    let px = (self.px(size.unwrap_or(1.0)) * 0.85).max(3.0);
                    let font = if *fixed_width { FontId::monospace(px) } else { FontId::proportional(px) };
                    pen.text(at(x, y), Align2::LEFT_TOP, text, font, color);
                }
                Drawn::Rect { size, filled } => {
                    let r = Rect::from_min_max(at(x, y), at(x + size.0 as f32, y + size.1 as f32));
                    if *filled {
                        pen.rect_filled(r, 0.0, color);
                    } else {
                        pen.rect_stroke(r, 0.0, stroke, egui::StrokeKind::Middle);
                    }
                }
                Drawn::Ellipse { size, filled } => {
                    let r = Rect::from_min_max(at(x, y), at(x + size.0 as f32, y + size.1 as f32));
                    let radius = r.size() / 2.0;
                    pen.add(if *filled {
                        Shape::ellipse_filled(r.center(), radius, color)
                    } else {
                        Shape::ellipse_stroke(r.center(), radius, stroke)
                    });
                }
                Drawn::Line { to } => {
                    pen.line_segment([at(x, y), at(x + to.0 as f32, y + to.1 as f32)], stroke);
                }
            }
        }
    }

    fn label(&self, pen: &Pen<'_>, at: Pos2, text: &str, align: Align2, size_units: f32, color: Color32) {
        let size = self.px(size_units).clamp(7.0, 40.0);
        pen.text(at, align, text, FontId::proportional(size), color);
    }

    /// Text outside the parts (their names, bus values), as heavy as
    /// [`Scene::weight`] asks; text inside a part keeps to its size.
    fn caption(&self, pen: &Pen<'_>, at: Pos2, text: &str, align: Align2, size_units: f32, color: Color32) {
        let size = (self.px(size_units) * self.weight).clamp(7.0 * self.weight, 40.0 * self.weight);
        pen.text(at, align, text, FontId::proportional(size), color);
    }

    fn draw_part(&self, pen: &Pen<'_>, name: &str, placed: &Placed, kind: &PartKind) {
        let p = &self.palette;
        let selected = self.selection.contains(name);
        let stroke = Stroke::new(self.line_width(1.5), if selected { p.selection } else { p.body_stroke });
        let mut local = LocalFrame::new(placed, self.view, self.canvas);
        // On a front panel a part that shows a real thing keeps only
        // that, in the middle of where the body box was.
        let look = match self.panel {
            true => self.doc.file().parts.get(name).map_or(PanelLook::Body, crate::symbol::panel_look),
            false => PanelLook::Body,
        };
        if look != PanelLook::Body {
            local = self.face_frame(name, placed, &local);
        }
        let (w, h) = (local.w, local.h);

        let inverted = matches!(
            kind,
            PartKind::Nand { .. } | PartKind::Nor { .. } | PartKind::Xnor { .. } | PartKind::Not { .. }
        );
        if !self.draw_fan(pen, name, &local, stroke) {
            let body_right = if inverted { w - 0.5 } else { w };
            match kind {
                PartKind::And { .. } | PartKind::Nand { .. } => {
                    let pts = and_outline(body_right, h);
                    self.fill_and_outline(pen, &local, &pts, (body_right * 0.4, h / 2.0), stroke);
                }
                PartKind::Or { .. } | PartKind::Nor { .. } | PartKind::Xor { .. } | PartKind::Xnor { .. } => {
                    let pts = or_outline(body_right, h);
                    self.fill_and_outline(pen, &local, &pts, (body_right * 0.4, h / 2.0), stroke);
                    if matches!(kind, PartKind::Xor { .. } | PartKind::Xnor { .. }) {
                        let ctrl_x = h * 0.08 + body_right * 0.12 - 0.4;
                        let back: Vec<Pos2> = quad_curve((-0.4, h), (ctrl_x, h / 2.0), (-0.4, 0.0))
                            .into_iter()
                            .map(|(x, y)| local.to_screen(x, y))
                            .collect();
                        pen.add(Shape::line(back, stroke));
                    }
                }
                PartKind::Tunnel { .. } => {
                    // A tag pointing at its pin.
                    let pts = vec![(0.0, h / 2.0), (1.0, 0.0), (w, 0.0), (w, h), (1.0, h)];
                    self.fill_and_outline(pen, &local, &pts, (w / 2.0, h / 2.0), stroke);
                }
                // Lines alone, without a body: see `draw_part_face`.
                PartKind::Vcc | PartKind::Gnd => {}
                PartKind::Not { .. } | PartKind::Buffer { .. } | PartKind::TriState { .. } => {
                    let pts = vec![(0.0, 0.0), (body_right, h / 2.0), (0.0, h)];
                    self.fill_and_outline(pen, &local, &pts, (body_right * 0.3, h / 2.0), stroke);
                }
                _ => {
                    let pts = vec![(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)];
                    match look {
                        PanelLook::Body => {
                            self.fill_and_outline(pen, &local, &pts, (w / 2.0, h / 2.0), stroke)
                        }
                        PanelLook::Bezel => self.draw_bezel(pen, &local, kind, stroke),
                        // Nothing around a lamp or a switch; selecting it
                        // in the editor still has to show, though.
                        PanelLook::Bare if selected => {
                            let outline = pts.iter().map(|&(x, y)| local.to_screen(x, y)).collect();
                            pen.add(Shape::closed_line(outline, stroke));
                        }
                        PanelLook::Bare => {}
                    }
                }
            }
            if inverted {
                let c = local.to_screen(w - 0.25, h / 2.0);
                pen.circle(c, self.px(0.25), p.body_fill, stroke);
            }
            let ink = match look {
                PanelLook::Bare => self.plate_ink(),
                _ => p.text,
            };
            self.draw_part_face(pen, name, placed, kind, &local, (stroke, ink));
        }
        // On the schematic, pins and the part's name above it (a panel
        // puts its label below).
        if !self.panel {
            self.draw_pins(pen, name, placed);
            use dls_format::LabelPlace;
            let place =
                self.doc.file().parts.get(name).map_or(LabelPlace::Above, |e| {
                    e.label.unwrap_or_else(|| LabelPlace::default_for(&e.kind))
                });
            if self.view.scale >= 7.0 && place != LabelPlace::Hidden {
                let (x, y) = (placed.pos.x as f32, placed.pos.y as f32);
                let (w, h) = (placed.symbol.size.x as f32, placed.symbol.size.y as f32);
                let (gx, gy, align) = match place {
                    LabelPlace::Below => (x + w / 2.0, y + h + 0.2, Align2::CENTER_TOP),
                    LabelPlace::Left => (x - 0.6, y + h / 2.0, Align2::RIGHT_CENTER),
                    LabelPlace::Right => (x + w + 0.6, y + h / 2.0, Align2::LEFT_CENTER),
                    _ => (x + w / 2.0, y - 0.2, Align2::CENTER_BOTTOM),
                };
                let at = self.view.to_screen(self.canvas, gx, gy);
                self.caption(pen, at, name, align, 0.7, p.text.gamma_multiply(0.7));
            }
        }
    }

    /// The contacts of `poles` poles from `top` down, with a lever from each
    /// common pin to its upper or lower throw. Gives the middles of the
    /// levers.
    fn draw_contacts(
        &self,
        pen: &Pen<'_>,
        local: &LocalFrame,
        stroke: Stroke,
        poles: u32,
        top: f32,
        up: bool,
    ) -> Vec<Pos2> {
        let r = self.px(0.15);
        let mut levers = Vec::new();
        for pole in 0..poles {
            let y = top + 4.0 * pole as f32;
            let (c, upper, lower) = ((0.8, y + 2.0), (local.w - 0.8, y + 1.0), (local.w - 0.8, y + 3.0));
            pen.line_segment([local.to_screen(0.0, c.1), local.to_screen(c.0, c.1)], stroke);
            for t in [upper, lower] {
                pen.line_segment([local.to_screen(t.0, t.1), local.to_screen(local.w, t.1)], stroke);
                pen.circle_filled(local.to_screen(t.0, t.1), r, stroke.color);
            }
            pen.circle_filled(local.to_screen(c.0, c.1), r, stroke.color);
            let t = if up { upper } else { lower };
            pen.line_segment([local.to_screen(c.0, c.1), local.to_screen(t.0, t.1)], stroke);
            levers.push(local.to_screen((c.0 + t.0) / 2.0, (c.1 + t.1) / 2.0));
        }
        levers
    }

    /// The text / glyphs inside box-shaped parts. `ink` draws the lines
    /// and lettering of the face itself: the text color, except on a
    /// panel, where a part with no body box behind it has to tell
    /// against the plate.
    fn draw_part_face(
        &self,
        pen: &Pen<'_>,
        name: &str,
        placed: &Placed,
        kind: &PartKind,
        local: &LocalFrame,
        (stroke, ink): (Stroke, Color32),
    ) {
        let p = &self.palette;
        let center = local.to_screen(local.w / 2.0, local.h / 2.0);
        let body = local;
        let local = &self.face_frame(name, placed, body);
        let value = (self.part_value)(name);
        if let Some(entry) = self.doc.file().parts.get(name)
            && let Some((style, bits)) = crate::symbol::styled_switch(entry)
        {
            // A button shows its press, whatever it gives.
            let low = matches!(
                entry.kind,
                PartKind::Button { active_low: true } | PartKind::Throw { momentary: true, to_b: true, .. }
            );
            let on: Vec<bool> =
                (0..bits).map(|b| value.as_ref().is_some_and(|v| v.get(b) == Logic::One) != low).collect();
            if let Some(row) = crate::symbol::SwitchRow::of(entry) {
                self.draw_switches(pen, local, style, entry.color.as_deref(), &on, row);
            }
            return;
        }
        let lit = |v: &Option<Value>| v.as_ref().map(|v| v.get(0));
        if self.panel
            && let Some(socket) = Socket::of(kind)
        {
            let holds = match (self.part_face)(name) {
                Some(Face::Socket { holds }) => holds,
                // As the circuit starts it.
                _ => sockets::holds(kind, name, &Saves::default(), &Default::default()),
            };
            self.draw_socket(pen, local, socket, holds.as_deref());
            return;
        }
        match kind {
            PartKind::Adder { .. } => self.label(pen, center, "+", Align2::CENTER_CENTER, 1.6, ink),
            PartKind::Clock { .. } => {
                let wave = [(0.6, 1.4), (1.1, 1.4), (1.1, 0.6), (1.9, 0.6), (1.9, 1.4), (2.4, 1.4)];
                let pts: Vec<Pos2> =
                    wave.iter().map(|&(x, y)| local.to_screen(x, y * local.h / 2.0)).collect();
                pen.add(Shape::line(pts, Stroke::new(stroke.width, ink)));
            }
            PartKind::Constant { value: text, .. } => {
                self.label(pen, center, text, Align2::CENTER_CENTER, 0.9, ink)
            }
            PartKind::Vcc => {
                // A bar on a stem up from the pin, its name beyond it.
                let line = |a: (f32, f32), b: (f32, f32)| {
                    pen.line_segment([local.to_screen(a.0, a.1), local.to_screen(b.0, b.1)], stroke);
                };
                line((1.0, 2.0), (1.0, 0.9));
                line((0.2, 0.9), (1.8, 0.9));
                let align = match placed.symbol.pins.first().map(|pin| pin.side) {
                    Some(Side::Left) => Align2::LEFT_CENTER,
                    Some(Side::Right) => Align2::RIGHT_CENTER,
                    Some(Side::Top) => Align2::CENTER_TOP,
                    _ => Align2::CENTER_BOTTOM,
                };
                self.label(pen, local.to_screen(1.0, 0.75), "VCC", align, 0.7, ink);
            }
            PartKind::Gnd => {
                // Three bars, each shorter, on a stem down from the pin.
                let line = |a: (f32, f32), b: (f32, f32)| {
                    pen.line_segment([local.to_screen(a.0, a.1), local.to_screen(b.0, b.1)], stroke);
                };
                line((1.0, 0.0), (1.0, 0.9));
                for (half, y) in [(0.9, 0.9), (0.55, 1.3), (0.2, 1.7)] {
                    line((1.0 - half, y), (1.0 + half, y));
                }
            }
            PartKind::Input { width, .. } | PartKind::Port { dir: PortDir::In, width } if *width > 1 => {
                let text = value.map_or("?".to_string(), |v| format_value(&v));
                self.label(pen, center, &text, Align2::CENTER_CENTER, 0.8, ink);
            }
            PartKind::Button { active_low } => {
                // A round cap in a square housing. Pressed, it sits lower
                // (smaller, in shadow) and is lit, whatever it gives.
                let pressed = value.as_ref().is_some_and(|v| (v.get(0) == Logic::One) != *active_low);
                let outline = Stroke::new(stroke.width, ink);
                let housing = Rect::from_center_size(center, Vec2::splat(self.px(1.7)));
                pen.rect(housing, self.px(0.25), p.body_fill, outline, egui::StrokeKind::Middle);
                let cap = if pressed { p.one } else { p.body_fill.lerp_to_gamma(ink, 0.3) };
                if pressed {
                    pen.circle_filled(center, self.px(0.62), Color32::from_black_alpha(80));
                    pen.circle(center, self.px(0.48), cap, outline);
                } else {
                    pen.circle(center, self.px(0.62), cap, outline);
                    // A raised cap catches the light.
                    let shine = center - Vec2::splat(self.px(0.2));
                    pen.circle_filled(shine, self.px(0.16), Color32::from_white_alpha(120));
                }
            }
            PartKind::Input { .. } | PartKind::Port { dir: PortDir::In, .. } => {
                let on = lit(&value) == Some(Logic::One);
                let knob = Rect::from_center_size(center, Vec2::splat(self.px(1.2)));
                let fill = if on { p.one } else { p.body_fill };
                pen.rect(knob, self.px(0.15), fill, Stroke::new(stroke.width, ink), egui::StrokeKind::Middle);
                self.label(
                    pen,
                    center,
                    if on { "1" } else { "0" },
                    Align2::CENTER_CENTER,
                    0.8,
                    if on { p.background } else { ink },
                );
            }
            PartKind::Throw { poles, to_b: rest, momentary, .. } => {
                let to_b = lit(&value) == Some(Logic::One);
                let s = Stroke::new(stroke.width, ink);
                let levers = self.draw_contacts(pen, local, s, *poles, 0.0, !to_b);
                // Poles thrown together: a dashed link between the levers.
                if levers.len() > 1 {
                    pen.extend(Shape::dashed_line(&levers, s, self.px(0.3), self.px(0.3)));
                }
                // A push button's plunger on the first lever, pushed down
                // while the button is pressed.
                if *momentary && let Some(&lever) = levers.first() {
                    let (x, y) = (local.w / 2.0, if to_b != *rest { 0.75 } else { 0.35 });
                    let top = local.to_screen(x, y);
                    pen.extend(Shape::dashed_line(&[lever, top], s, self.px(0.2), self.px(0.2)));
                    let cap = Stroke::new(stroke.width * 1.6, ink);
                    pen.line_segment([local.to_screen(x - 0.6, y), local.to_screen(x + 0.6, y)], cap);
                }
            }
            PartKind::Relay { poles, .. } => {
                // The coil above the contacts, linked to them: it pulls them
                // up to it, to `b`.
                let pulled_in = matches!((self.part_face)(name), Some(Face::Relay { pulled_in: true }));
                let s = Stroke::new(stroke.width, ink);
                let mut link = vec![local.to_screen(local.w / 2.0, 1.5)];
                link.extend(self.draw_contacts(pen, local, s, *poles, 2.0, pulled_in));
                pen.extend(Shape::dashed_line(&link, s, self.px(0.3), self.px(0.3)));
                let (left, right) = (local.w / 2.0 - 1.0, local.w / 2.0 + 1.0);
                pen.line_segment([local.to_screen(0.0, 1.0), local.to_screen(left, 1.0)], s);
                pen.line_segment([local.to_screen(right, 1.0), local.to_screen(local.w, 1.0)], s);
                let coil = Rect::from_two_pos(local.to_screen(left, 0.5), local.to_screen(right, 1.5));
                let fill = if pulled_in { p.one } else { p.body_fill };
                pen.rect(coil, 0.0, fill, s, egui::StrokeKind::Middle);
            }
            PartKind::Led => {
                let entry = self.doc.file().parts.get(name);
                let color = entry.and_then(|e| e.color.as_deref());
                let radius = entry.map_or(0.8, |e| crate::symbol::led_diameter(e) / 2.0);
                let on = color.and_then(parse_color).map_or(p.one, rgb);
                let color = lamp_color(lit(&value), on, p.unknown);
                pen.circle(center, self.px(radius), color, Stroke::new(stroke.width, ink));
            }
            PartKind::Probe { .. } | PartKind::Port { dir: PortDir::Out, .. } => {
                let format = match kind {
                    PartKind::Probe { format, .. } => *format,
                    _ => NumberFormat::Auto,
                };
                let text = value.map_or("-".to_string(), |v| format.text(&v));
                self.label(pen, center, &text, Align2::CENTER_CENTER, 0.8, ink);
            }
            PartKind::PullUp { .. } | PartKind::PullDown { .. } => {
                // "R" with an arrow pointing to the rail it pulls toward.
                let up = matches!(kind, PartKind::PullUp { .. });
                self.label(pen, local.to_screen(1.0, local.h / 2.0), "R", Align2::CENTER_CENTER, 0.9, ink);
                let (tip, tail) = if up { (0.45, 1.55) } else { (1.55, 0.45) };
                let s = Stroke::new(stroke.width, ink);
                let ax = 2.1;
                let dir = if up { 1.0 } else { -1.0 };
                pen.line_segment([local.to_screen(ax, tail), local.to_screen(ax, tip)], s);
                pen.line_segment([local.to_screen(ax, tip), local.to_screen(ax - 0.3, tip + 0.35 * dir)], s);
                pen.line_segment([local.to_screen(ax, tip), local.to_screen(ax + 0.3, tip + 0.35 * dir)], s);
            }
            PartKind::Tunnel { label, .. } => {
                let at = local.to_screen((local.w + 1.0) / 2.0, local.h / 2.0);
                self.label(pen, at, label, Align2::CENTER_CENTER, 0.8, ink);
            }
            PartKind::Chip { name: chip, params } if chip == "7seg" => {
                let (digits, colon) = crate::symbol::digit_layout(params);
                let (lit, colon, color) = match (self.part_face)(name) {
                    Some(Face::Segments { lit, colon, color }) => (lit, colon, color),
                    _ => (vec![0; digits], colon.then_some(false), crate::symbol::chip_color(params)),
                };
                // Digits of the height the display is set to, in a row
                // down the middle of the body, the colon between the
                // middle two.
                let tall = crate::symbol::digit_height(params);
                let cell = crate::symbol::digit_cell(tall);
                let top = (local.h - tall) / 2.0;
                let mut x = crate::symbol::DIGITS_LEFT;
                for (d, &segments) in lit.iter().enumerate() {
                    if d == lit.len() / 2
                        && let Some(on) = colon
                    {
                        let c = if on { rgb(color) } else { self.unlit(rgb(color)) };
                        let r = self.px(crate::symbol::digit_stroke(tall) * 0.55);
                        let cx = x + crate::symbol::colon_cell(tall) * 0.45;
                        for y in [top + tall * 0.3, top + tall * 0.7] {
                            pen.circle_filled(local.to_screen(cx, y), r, c);
                        }
                        x += crate::symbol::colon_cell(tall);
                    }
                    self.draw_digit(pen, local, (x, top), tall, segments, color);
                    x += cell;
                }
            }
            PartKind::Chip { name: chip, params } if chip == "til311" => {
                let (lit, color) = match (self.part_face)(name) {
                    Some(Face::Hex { lit, color }) => (lit, color),
                    _ => (0, crate::symbol::chip_color(params)),
                };
                self.draw_hex(pen, local, crate::symbol::hex_pitch(params), lit, color);
            }
            PartKind::Chip { name: chip, .. } if chip == "rgb_led" => {
                let lit = match (self.part_face)(name) {
                    Some(Face::Rgb { lit }) => lit,
                    _ => 0,
                };
                let color = if lit == 0 {
                    Color32::BLACK
                } else {
                    let c = |bit: u8| if lit >> bit & 1 == 1 { 0xff } else { 0x30 };
                    Color32::from_rgb(c(0), c(1), c(2))
                };
                let at = local.to_screen(local.w - 2.0, local.h / 2.0);
                pen.circle(at, self.px(1.2), color, Stroke::new(stroke.width, ink));
            }
            PartKind::Chip { name: chip, params } if chip == "keypad" => {
                let held = match (self.part_face)(name) {
                    Some(Face::Keys { held }) => held,
                    _ => None,
                };
                let panel = self.doc.file().panel.as_ref().filter(|p| self.panel && p.show_keys);
                let bound = panel.and_then(|p| p.parts.get(name)).map(|part| &part.keys);
                self.draw_keys(pen, local, params, held, bound);
            }
            PartKind::Chip { .. } if self.panel && crate::panel::is_deck(kind) => {
                let (status, tape) = match (self.part_face)(name) {
                    Some(Face::Deck { status, tape }) => (Some(status), tape),
                    _ => (None, String::new()),
                };
                self.draw_deck(pen, local, status, &tape);
            }
            PartKind::Chip { name: chip, params } if chip == "led_matrix" => {
                let (cols, rows) = crate::symbol::matrix_size(params);
                let (lit, color) = match (self.part_face)(name) {
                    Some(Face::Leds { lit, color, .. }) => (lit, color),
                    _ => (vec![false; cols * rows], crate::symbol::chip_color(params)),
                };
                let pitch = crate::symbol::matrix_pitch(params);
                self.draw_leds(pen, local, (cols, rows, pitch), &lit, color);
            }
            PartKind::Chip { name: chip, params } if chip == "char_lcd" => {
                let (cols, rows) = crate::symbol::lcd_size(params);
                let face = match (self.part_face)(name) {
                    Some(Face::Lcd { dots, ink, paper, backlight }) => (dots, ink, paper, backlight),
                    _ => {
                        let (ink, paper) = crate::symbol::lcd_colors(params);
                        (vec![false; cols * rows * 40], ink, paper, true)
                    }
                };
                self.draw_lcd(pen, local, (cols, rows), face);
            }
            PartKind::Chip { name: chip, params }
                if let Some(size) = crate::symbol::panel_size(chip, params) =>
            {
                let face = match (self.part_face)(name) {
                    Some(Face::Pixels { lit, colors, back }) => (lit, colors, back),
                    // Not running: the panel, blank.
                    _ => (Vec::new(), Vec::new(), if chip == "oled" { 0x08080a } else { 0x9aa890 }),
                };
                self.draw_pixels(pen, local, size, face);
            }
            PartKind::Chip { name, .. } => {
                self.label(pen, center, name, Align2::CENTER_CENTER, 0.9, ink);
                if !placed.symbol.package.is_empty() {
                    self.draw_package(pen, placed, local, stroke);
                }
            }
            PartKind::Subcircuit { path, .. } => {
                let stem = std::path::Path::new(path).file_stem().map(|s| s.to_string_lossy());
                self.label(pen, center, stem.as_deref().unwrap_or("?"), Align2::CENTER_CENTER, 0.7, ink);
            }
            _ => {
                if let Some(text) = face_text(kind) {
                    self.label(pen, center, text, Align2::CENTER_CENTER, 0.8, ink);
                }
            }
        }
        // Clock inputs on box parts get the edge-triggered triangle,
        // which is notation for a schematic to carry, not a panel.
        if !self.panel
            && has_pin_labels(kind)
            && let Some(clk) = placed.symbol.pin("clk")
        {
            let (cx, cy) = body.unrotate(clk.offset);
            let tri: Vec<Pos2> = match clk.side.rotated(4 - placed.symbol.quarters) {
                Side::Bottom => vec![(cx - 0.4, cy), (cx, cy - 0.5), (cx + 0.4, cy)],
                _ => vec![(cx, cy - 0.4), (cx + 0.5, cy), (cx, cy + 0.4)],
            }
            .into_iter()
            .map(|(x, y)| body.to_screen(x, y))
            .collect();
            pen.add(Shape::line(tri, stroke));
        }
    }

    /// The frame a part's face is drawn in, given its body's: see
    /// [`Placed::face_lies`].
    fn face_frame(&self, name: &str, placed: &Placed, body: &LocalFrame) -> LocalFrame {
        let (shift, mirrored) = match self.doc.file().parts.get(name) {
            Some(entry) => placed.face_lies(entry, self.panel),
            None => (body.shift, body.mirrored),
        };
        LocalFrame { shift, mirrored, ..*body }
    }

    /// A 7-segment digit `tall` grid units high, its top-left corner at
    /// `(x0, y0)` in local units, as wide for that as a real one is.
    fn draw_digit(
        &self,
        pen: &Pen<'_>,
        local: &LocalFrame,
        (x0, y0): (f32, f32),
        tall: f32,
        lit: u8,
        color: u32,
    ) {
        let on = rgb(color);
        let off = self.unlit(on);
        let (x1, y1) = (x0 + crate::symbol::digit_width(tall), y0 + tall);
        let ym = (y0 + y1) / 2.0;
        let t = crate::symbol::digit_stroke(tall).max(0.2);
        // Each segment is a bar cut back to a point at both ends, which
        // is the shape a real display's are, and leaves the small gap at
        // each corner that a stroke's round cap filled in.
        let seg = |i: u8, a: (f32, f32), b: (f32, f32)| {
            let pts = segment_shape(a, b, t).into_iter().map(|(x, y)| local.to_screen(x, y)).collect();
            let color = if lit >> i & 1 == 1 { on } else { off };
            pen.add(Shape::convex_polygon(pts, color, Stroke::NONE));
        };
        let g = t * 0.3;
        seg(0, (x0 + g, y0), (x1 - g, y0));
        seg(1, (x1, y0 + g), (x1, ym - g));
        seg(2, (x1, ym + g), (x1, y1 - g));
        seg(3, (x0 + g, y1), (x1 - g, y1));
        seg(4, (x0, ym + g), (x0, y1 - g));
        seg(5, (x0, y0 + g), (x0, ym - g));
        seg(6, (x0 + g, ym), (x1 - g, ym));
        let dp = local.to_screen(x1 + t * 0.65, y1);
        pen.circle_filled(dp, self.px(t * 0.55), if lit >> 7 & 1 == 1 { on } else { off });
    }

    /// A keypad's keys, the one `held` pushed in, each with its label, and
    /// in its corner the key of the keyboard `bound` to it.
    fn draw_keys(
        &self,
        pen: &Pen<'_>,
        local: &LocalFrame,
        params: &BTreeMap<String, String>,
        held: Option<usize>,
        bound: Option<&BTreeMap<u32, String>>,
    ) {
        let (cols, rows) = crate::symbol::keypad_size(params);
        let pitch = crate::symbol::keypad_pitch(params);
        let labels = crate::symbol::keypad_labels(params);
        let (x0, y0, _, _) = crate::symbol::keypad_keys(params, local.w, local.h);
        let gap = pitch * 0.12;
        for r in 0..rows {
            for c in 0..cols {
                let k = r * cols + c;
                let (x, y) = (x0 + c as f32 * pitch, y0 + r as f32 * pitch);
                let down = held == Some(k);
                // A key held down sits lower and lighter, lit from above.
                let sink = if down { pitch * 0.05 } else { 0.0 };
                let rect = Rect::from_two_pos(
                    local.to_screen(x + gap, y + gap + sink),
                    local.to_screen(x + pitch - gap, y + pitch - gap + sink),
                );
                let fill = if down {
                    Color32::from_rgb(0x6c, 0x71, 0x7a)
                } else {
                    Color32::from_rgb(0x3a, 0x3d, 0x43)
                };
                let edge = Color32::from_rgb(0x15, 0x16, 0x18);
                pen.rect(
                    rect,
                    self.px(pitch * 0.12),
                    fill,
                    Stroke::new(self.px(0.08), edge),
                    egui::StrokeKind::Inside,
                );
                if let Some(key) = bound.and_then(|keys| keys.get(&(k as u32))) {
                    // A longer name is smaller, to stay above the label.
                    let size = match key.chars().count() {
                        1 => 0.24,
                        n => 0.16f32.min(1.1 / n as f32),
                    };
                    let size = pitch * size;
                    let corner = rect.left_top() + Vec2::splat(self.px(pitch * 0.05));
                    self.label(pen, corner, key, Align2::LEFT_TOP, size, Color32::from_rgb(0xff, 0xc8, 0x57));
                }
                if let Some(text) = labels.get(k) {
                    // A long one goes on a line for each name, sized to fit.
                    let long = text.chars().count() > 2;
                    let text = if long { text.replace('/', "\n") } else { text.clone() };
                    let across = text.lines().map(|l| l.chars().count()).max().unwrap_or(1);
                    let size = pitch * if long { 0.3f32.min(1.05 / across as f32) } else { 0.42 };
                    self.label(
                        pen,
                        rect.center(),
                        &text,
                        Align2::CENTER_CENTER,
                        size,
                        Color32::from_gray(0xee),
                    );
                }
            }
        }
    }

    /// A cassette deck on a front panel: the tape in it, its reels as far
    /// round and as full as they are, and the keys. Without a `status`, the
    /// circuit does not run.
    fn draw_deck(&self, pen: &Pen<'_>, local: &LocalFrame, status: Option<DeckStatus>, tape: &str) {
        let status = status.unwrap_or(DeckStatus {
            button: Button::Stop,
            turns: false,
            position: 0,
            length: None,
            write_protected: false,
        });
        let area = |(x0, y0, x1, y1): (f32, f32, f32, f32), gap: f32| {
            Rect::from_two_pos(local.to_screen(x0 + gap, y0 + gap), local.to_screen(x1 - gap, y1 - gap))
        };
        let fill = |box_, gap, round: f32, color| pen.rect_filled(area(box_, gap), self.px(round), color);
        let text = |x, y, t: &str, align, size, color| {
            self.label(pen, local.to_screen(x, y), t, align, size, color);
        };
        let (pale, dim) = (Color32::from_gray(0xe8), Color32::from_gray(0x9a));
        fill((0.0, 0.0, local.w, local.h), 0.1, 0.4, Color32::from_rgb(0x2a, 0x2c, 0x30));
        let (x0, y0, x1, y1) = deck::TAPE;
        let middle = (x0 + x1) / 2.0;
        fill(deck::TAPE, 0.0, 0.3, Color32::from_rgb(0x12, 0x13, 0x15));
        if status.length.is_none() {
            text(middle, (y0 + y1) / 2.0 - 0.6, "NO TAPE", Align2::CENTER_CENTER, 1.0, dim);
            text(middle, (y0 + y1) / 2.0 + 0.8, "Click to insert one", Align2::CENTER_CENTER, 0.7, dim);
        } else {
            // The cassette, a paper label on it, and a window for the reels.
            let shell = (middle - 5.0, y0 + 0.3, middle + 5.0, y1 - 0.3);
            fill(shell, 0.0, 0.4, Color32::from_rgb(0x4a, 0x4e, 0x55));
            fill((shell.0 + 0.5, shell.1 + 0.3, shell.2 - 0.5, shell.1 + 1.5), 0.0, 0.15, pale);
            text(
                middle,
                shell.1 + 0.9,
                &shortened(tape),
                Align2::CENTER_CENTER,
                0.7,
                Color32::from_gray(0x22),
            );
            let window = (shell.0 + 1.4, shell.1 + 1.8, shell.2 - 1.4, shell.3 - 0.3);
            fill(window, 0.0, 0.3, Color32::from_rgb(0x1d, 0x1f, 0x22));
            let y = (window.1 + window.3) / 2.0;
            let seconds = status.position as f64 / dls_core::SEC as f64;
            // How much is wound over, of half an hour.
            let wound = (seconds / 1800.0).min(1.0) as f32;
            for (x, full) in [(middle - 1.9, 1.0 - wound), (middle + 1.9, wound)] {
                let at = local.to_screen(x, y);
                let brown = Color32::from_rgb(0x5a, 0x40, 0x30);
                pen.circle_filled(at, self.px((0.36 + 0.75 * full).sqrt()), brown);
                pen.circle_filled(at, self.px(0.55), pale);
                let turned = (seconds * 0.6).fract() as f32 * std::f32::consts::TAU;
                for spoke in 0..3 {
                    let (sin, cos) = (turned + spoke as f32 * std::f32::consts::TAU / 3.0).sin_cos();
                    let line = [local.to_screen(x, y), local.to_screen(x + 0.5 * cos, y - 0.5 * sin)];
                    pen.line_segment(line, Stroke::new(self.px(0.14), Color32::from_gray(0x30)));
                }
            }
            let (counter, lamp) = ((middle + 5.0 + x1) / 2.0, (x0 + middle - 5.0) / 2.0);
            text(counter, y0 + 1.6, "COUNTER", Align2::CENTER_CENTER, 0.55, dim);
            text(counter, y0 + 2.8, &deck::clock(seconds), Align2::CENTER_CENTER, 1.0, pale);
            let (on, color) = match status.button {
                Button::Record => (true, Color32::from_rgb(0xff, 0x40, 0x30)),
                Button::Play => (true, Color32::from_rgb(0x40, 0xe0, 0x60)),
                Button::Stop => (false, Color32::from_gray(0x40)),
            };
            // Dim while the deck waits for the motor.
            let color = if on && !status.turns { color.gamma_multiply(0.5) } else { color };
            pen.circle_filled(local.to_screen(lamp, y0 + 1.8), self.px(0.45), color);
            for (i, word) in status.doing_shortly().split(" FOR ").enumerate() {
                let word = if i == 1 { format!("FOR {word}") } else { word.to_string() };
                text(lamp, y0 + 3.1 + 0.8 * i as f32, &word, Align2::CENTER_CENTER, 0.55, pale);
            }
        }
        for (i, key) in deck::Key::ALL.into_iter().enumerate() {
            let down = key.is_down(&status);
            let gray = if down { 0x6c } else { 0x3e };
            let (x0, y0, x1, y1) = deck::Key::place(i);
            let sink = if down { 0.12 } else { 0.0 };
            fill((x0, y0 + sink, x1, y1 + sink), 0.12, 0.2, Color32::from_gray(gray));
            let color = match key {
                _ if key.asks(&status).is_none() => Color32::from_gray(0x78),
                deck::Key::Record => Color32::from_rgb(0xff, 0x70, 0x60),
                _ => pale,
            };
            let at = ((x0 + x1) / 2.0, (y0 + y1) / 2.0 + sink);
            text(at.0, at.1, key.label(&status), Align2::CENTER_CENTER, 0.75, color);
        }
    }

    /// The socket of a ROM or SD card, or a disk drive, on a front panel, with the name of
    /// what is in it, and the key to change that.
    fn draw_socket(&self, pen: &Pen<'_>, local: &LocalFrame, socket: Socket, holds: Option<&str>) {
        let area = |(x0, y0, x1, y1): (f32, f32, f32, f32)| {
            Rect::from_two_pos(local.to_screen(x0, y0), local.to_screen(x1, y1))
        };
        let fill = |box_, round: f32, color| pen.rect_filled(area(box_), self.px(round), color);
        let text = |x, y, t: &str, size, color| {
            self.label(pen, local.to_screen(x, y), t, Align2::CENTER_CENTER, size, color);
        };
        let (pale, dim) = (Color32::from_gray(0xe8), Color32::from_gray(0x9a));
        let dark = Color32::from_rgb(0x12, 0x13, 0x15);
        fill((0.1, 0.1, local.w - 0.1, local.h - 0.1), 0.4, Color32::from_rgb(0x2a, 0x2c, 0x30));
        let (x0, y0, x1, y1) = sockets::HOLDER;
        fill(sockets::HOLDER, 0.3, dark);
        let middle = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        match (socket, holds) {
            (Socket::Rom, None) => text(middle.0, middle.1, "BLANK", 1.0, dim),
            (Socket::Card, None) => text(middle.0, middle.1, "NO CARD", 1.0, dim),
            (Socket::Disk, None) => text(middle.0, middle.1, "NO DISK", 1.0, dim),
            (Socket::Rom, Some(name)) => {
                // A chip, its pins above and below, with a paper label.
                for i in 0..12 {
                    let x = x0 + 0.85 + i as f32 * 0.8;
                    fill((x, y0 + 0.25, x + 0.3, y1 - 0.25), 0.0, Color32::from_gray(0xa0));
                }
                fill((x0 + 0.4, y0 + 0.65, x1 - 0.4, y1 - 0.65), 0.15, Color32::from_rgb(0x3c, 0x3f, 0x45));
                pen.circle_filled(local.to_screen(x0 + 0.4, middle.1), self.px(0.3), dark);
                fill((x0 + 1.0, middle.1 - 0.7, x1 - 0.6, middle.1 + 0.7), 0.1, pale);
                text(middle.0 + 0.2, middle.1, &shortened(name), 0.7, Color32::from_gray(0x22));
            }
            (Socket::Card, Some(name)) => {
                // A card, one corner cut off, partly in its slot.
                let (l, t, r, b) = (x0 + 0.5, y0 + 0.3, x1 - 0.5, y1);
                let points = [(l, t), (r - 0.8, t), (r, t + 0.8), (r, b), (l, b)];
                let card = points.iter().map(|&(x, y)| local.to_screen(x, y)).collect();
                pen.add(Shape::convex_polygon(card, Color32::from_rgb(0x2f, 0x55, 0x8c), Stroke::NONE));
                fill((l + 0.3, t + 1.0, r - 0.3, t + 2.4), 0.1, pale);
                text(middle.0, t + 1.7, &shortened(name), 0.7, Color32::from_gray(0x22));
                fill((x0, y1 - 0.6, x1, y1), 0.0, dark);
            }
            (Socket::Disk, Some(name)) => {
                // The edge of a disk in its black sleeve, with a paper
                // label, behind the bar that locks the drive's door.
                fill((x0 + 0.3, y0 + 0.3, x1 - 0.3, y1), 0.1, Color32::from_rgb(0x3a, 0x38, 0x3c));
                fill((x0 + 0.8, y0 + 0.6, x1 - 0.8, y0 + 2.0), 0.1, pale);
                text(middle.0, y0 + 1.3, &shortened(name), 0.7, Color32::from_gray(0x22));
                fill((x0, y1 - 1.5, x1, y1), 0.1, Color32::from_gray(0x24));
                fill((middle.0 - 1.6, y1 - 1.8, middle.0 + 1.6, y1 - 0.5), 0.15, Color32::from_gray(0x78));
            }
        }
        let (x0, y0, x1, y1) = sockets::KEY;
        fill(sockets::KEY, 0.2, Color32::from_gray(0x3e));
        let key = match (socket, holds) {
            (Socket::Rom, None) => "LOAD…",
            (Socket::Card | Socket::Disk, None) => "INSERT…",
            _ => "CHANGE…",
        };
        text((x0 + x1) / 2.0, (y0 + y1) / 2.0, key, 0.75, pale);
    }

    /// LEDs `pitch` grid units apart, `cols` across and `rows` down,
    /// inside the body.
    fn draw_leds(
        &self,
        pen: &Pen<'_>,
        local: &LocalFrame,
        (cols, rows, pitch): (usize, usize, f32),
        lit: &[bool],
        color: u32,
    ) {
        let on = rgb(color);
        let off = self.unlit(on);
        let (x0, y0) = crate::symbol::matrix_origin(local.w, local.h, cols, rows, pitch);
        let r = self.px(crate::symbol::matrix_led(pitch) / 2.0);
        for row in 0..rows {
            for c in 0..cols {
                let at = local.to_screen(x0 + c as f32 * pitch, y0 + row as f32 * pitch);
                let l = lit.get(row * cols + c).copied().unwrap_or(false);
                pen.circle_filled(at, r, if l { on } else { off });
            }
        }
    }

    /// A TIL311's dots, `pitch` apart: around the edge of its character and
    /// across the middle, which is all it has, leaning a little to the
    /// right, and a decimal point on either side.
    fn draw_hex(&self, pen: &Pen<'_>, local: &LocalFrame, pitch: f32, lit: u32, color: u32) {
        use dls_parts::io::{HEX_COLS, HEX_ROWS};
        let on = rgb(color);
        let off = self.unlit(on);
        let bottom = local.h / 2.0 + 3.0 * pitch;
        let left = crate::symbol::HEX_LEFT + 1.85 * pitch;
        let dot = |i: usize, x: f32, y: f32| {
            let size = Vec2::splat(self.px(pitch * 0.62));
            let color = if lit >> i & 1 == 1 { on } else { off };
            pen.rect_filled(Rect::from_center_size(local.to_screen(x, y), size), 0.0, color);
        };
        for row in 0..HEX_ROWS {
            let up = (HEX_ROWS - 1 - row) as f32;
            for col in 0..HEX_COLS {
                if row % 3 == 0 || col == 0 || col == HEX_COLS - 1 {
                    dot(row * HEX_COLS + col, left + (col as f32 + up * 0.09) * pitch, bottom - up * pitch);
                }
            }
        }
        dot(HEX_ROWS * HEX_COLS, left - 1.35 * pitch, bottom);
        dot(HEX_ROWS * HEX_COLS + 1, left + 4.35 * pitch, bottom);
    }

    /// A row of styled switches, bit `on[b]` for each, most significant on
    /// the left, spaced out as `row` says.
    fn draw_switches(
        &self,
        pen: &Pen<'_>,
        local: &LocalFrame,
        style: SwitchStyle,
        color: Option<&str>,
        on: &[bool],
        row: crate::symbol::SwitchRow,
    ) {
        use crate::symbol::SWITCH_CELL;
        let bits = on.len();
        let cy = local.h / 2.0;
        let colors = switch_colors(style, color);
        let rect = |x0: f32, y0: f32, x1: f32, y1: f32| {
            Rect::from_two_pos(local.to_screen(x0, y0), local.to_screen(x1, y1))
        };
        let dark = Color32::from_rgb(0x22, 0x23, 0x26);
        let outline = Stroke::new(self.line_width(1.0), Color32::from_rgb(0x10, 0x10, 0x12));
        if style == SwitchStyle::Dip {
            // One body behind each group of switches, as a DIP switch
            // is one package however many are spaced away from it.
            let mut b = bits as u32;
            while b > 0 {
                let last = b - 1;
                let first = last.saturating_sub(row.group - 1);
                let (l, r) = (row.center(local.w, last), row.center(local.w, first));
                let body = rect(l - SWITCH_CELL / 2.0 + 0.1, cy - 1.8, r + SWITCH_CELL / 2.0 - 0.1, cy + 1.8);
                pen.rect(body, self.px(0.15), rgb(colors[0]), outline, egui::StrokeKind::Middle);
                b = first;
            }
        }
        for b in (0..bits).rev() {
            let up = on[b];
            let cx = row.center(local.w, b as u32);
            let color = rgb(colors[b / 3 % colors.len()]);
            match style {
                SwitchStyle::Toggle => {
                    let nut = local.to_screen(cx, cy);
                    pen.circle(nut, self.px(0.6), Color32::from_rgb(0x9a, 0xa0, 0xa8), outline);
                    pen.circle_filled(nut, self.px(0.35), Color32::from_rgb(0x50, 0x55, 0x5c));
                    let tip = local.to_screen(cx, if up { cy - 1.5 } else { cy + 1.5 });
                    let bat = color;
                    pen.line_segment([nut, tip], Stroke::new(self.px(0.3), bat));
                    pen.circle(tip, self.px(0.24), bat, outline);
                }
                SwitchStyle::Paddle => {
                    // The end flipped toward the viewer catches the light.
                    // Shaded lightly, so each paddle still reads as one color.
                    let (near, far) = (
                        color.lerp_to_gamma(Color32::WHITE, 0.15),
                        color.lerp_to_gamma(Color32::BLACK, 0.15),
                    );
                    let (top, bottom) = if up { (near, far) } else { (far, near) };
                    pen.rect_filled(rect(cx - 0.6, cy - 1.7, cx + 0.6, cy), 0.0, top);
                    pen.rect_filled(rect(cx - 0.6, cy, cx + 0.6, cy + 1.7), 0.0, bottom);
                    pen.rect_stroke(
                        rect(cx - 0.6, cy - 1.7, cx + 0.6, cy + 1.7),
                        0.0,
                        outline,
                        egui::StrokeKind::Middle,
                    );
                    // A grip line across the raised end.
                    let y = if up { cy - 1.4 } else { cy + 1.4 };
                    pen.line_segment(
                        [local.to_screen(cx - 0.45, y), local.to_screen(cx + 0.45, y)],
                        Stroke::new(self.line_width(1.0), Color32::from_black_alpha(140)),
                    );
                }
                SwitchStyle::Rocker => {
                    pen.rect(
                        rect(cx - 0.75, cy - 1.75, cx + 0.75, cy + 1.75),
                        self.px(0.15),
                        dark,
                        outline,
                        egui::StrokeKind::Middle,
                    );
                    let face = if up { color } else { color.lerp_to_gamma(Color32::BLACK, 0.7) };
                    pen.rect_filled(rect(cx - 0.55, cy - 1.55, cx + 0.55, cy + 1.55), self.px(0.1), face);
                    // The half pressed in is in shadow.
                    let shade = Color32::from_black_alpha(90);
                    if up {
                        pen.rect_filled(rect(cx - 0.55, cy, cx + 0.55, cy + 1.55), 0.0, shade);
                    } else {
                        pen.rect_filled(rect(cx - 0.55, cy - 1.55, cx + 0.55, cy), 0.0, shade);
                    }
                    let mark = Stroke::new(self.line_width(1.2), Color32::from_white_alpha(200));
                    pen.line_segment([local.to_screen(cx, cy - 1.2), local.to_screen(cx, cy - 0.5)], mark);
                    pen.circle_stroke(local.to_screen(cx, cy + 0.85), self.px(0.3), mark);
                }
                SwitchStyle::Slide => {
                    pen.rect(
                        rect(cx - 0.35, cy - 1.6, cx + 0.35, cy + 1.6),
                        self.px(0.1),
                        dark,
                        outline,
                        egui::StrokeKind::Middle,
                    );
                    let (y0, y1) = if up { (cy - 1.5, cy - 0.2) } else { (cy + 0.2, cy + 1.5) };
                    pen.rect(
                        rect(cx - 0.55, y0, cx + 0.55, y1),
                        self.px(0.1),
                        color,
                        outline,
                        egui::StrokeKind::Middle,
                    );
                }
                SwitchStyle::Dip => {
                    pen.rect_filled(rect(cx - 0.4, cy - 1.3, cx + 0.4, cy + 1.3), 0.0, dark);
                    let (y0, y1) = if up { (cy - 1.3, cy - 0.1) } else { (cy + 0.1, cy + 1.3) };
                    pen.rect_filled(
                        rect(cx - 0.4, y0, cx + 0.4, y1),
                        0.0,
                        Color32::from_rgb(0xf0, 0xf0, 0xea),
                    );
                }
                SwitchStyle::Lit => {
                    let c = local.to_screen(cx, cy);
                    pen.circle(c, self.px(0.95), Color32::from_rgb(0x40, 0x44, 0x48), outline);
                    let ring = if up { color } else { color.lerp_to_gamma(Color32::BLACK, 0.75) };
                    pen.circle_filled(c, self.px(0.78), ring);
                    // A pressed cap sits lower: smaller and darker.
                    let (r, cap) = if up { (0.48, 0xb8) } else { (0.56, 0xdc) };
                    pen.circle(c, self.px(r), Color32::from_gray(cap), outline);
                }
            }
        }
    }

    /// The glass of a character LCD with its dots.
    fn draw_lcd(
        &self,
        pen: &Pen<'_>,
        local: &LocalFrame,
        (cols, rows): (usize, usize),
        (dots, ink, paper, backlight): (Vec<bool>, u32, u32, bool),
    ) {
        use crate::symbol::{LCD_DOT, LCD_LEFT};
        let paper = if backlight { rgb(paper) } else { rgb(paper).gamma_multiply(0.45).to_opaque() };
        let ink = rgb(ink);
        // An unlit dot shows faintly, as on a real panel.
        let faint = paper.lerp_to_gamma(ink, 0.1);
        // Five dots and a gap across a character, eight and a gap down.
        let (nx, ny) = (cols * 6 - 1, rows * 9 - 1);
        let center = (LCD_LEFT + (local.w - LCD_LEFT - 0.5) / 2.0, local.h / 2.0);
        let room = (self.px(local.w - LCD_LEFT - 0.5), self.px(local.h - 0.5));
        let grid = DotGrid::new(local, center, (nx, ny), self.px(LCD_DOT), (1.0, room));
        pen.rect_filled(grid.area(1.0), self.px(0.15), paper);
        let width = cols * 5;
        let mut mesh = egui::Mesh::default();
        for r in 0..rows * 8 {
            for c in 0..width {
                let dark = dots.get(r * width + c).copied().unwrap_or(false);
                grid.dot(&mut mesh, c / 5 * 6 + c % 5, r / 8 * 9 + r % 8, if dark { ink } else { faint });
            }
        }
        pen.add(mesh);
    }

    /// A graphic panel with its lit pixels.
    fn draw_pixels(
        &self,
        pen: &Pen<'_>,
        local: &LocalFrame,
        (width, height, dot): (usize, usize, f32),
        (lit, colors, back): (Vec<bool>, Vec<u32>, u32),
    ) {
        use crate::symbol::LCD_LEFT;
        let center = (LCD_LEFT + (local.w - LCD_LEFT - 0.5) / 2.0, local.h / 2.0);
        let room = (self.px(local.w - LCD_LEFT - 0.5), self.px(local.h - 0.5));
        let grid = DotGrid::new(local, center, (width, height), self.px(dot), (2.0, room));
        pen.rect_filled(grid.area(2.0), self.px(0.1), rgb(back));
        let mut mesh = egui::Mesh::default();
        for y in 0..height {
            let color = rgb(colors.get(y).copied().unwrap_or(0xffffff));
            for x in 0..width {
                if lit.get(y * width + x).copied().unwrap_or(false) {
                    grid.dot(&mut mesh, x, y, color);
                }
            }
        }
        pen.add(mesh);
    }

    /// The parts of a chip package that are not wired pins: the notch at
    /// the pin 1 end, pin numbers, and the supply pins.
    fn draw_package(&self, pen: &Pen<'_>, placed: &Placed, local: &LocalFrame, stroke: Stroke) {
        let p = &self.palette;
        let notch: Vec<Pos2> = (0..=12)
            .map(|i| {
                let a = std::f32::consts::PI * i as f32 / 12.0;
                local.to_screen(local.w / 2.0 + 0.5 * a.cos(), 0.5 * a.sin())
            })
            .collect();
        pen.add(Shape::line(notch, stroke));
        if self.view.scale < 10.0 {
            return;
        }
        let dim = p.text.gamma_multiply(0.6);
        for pin in &placed.symbol.package {
            let at = self.view.grid_to_screen(self.canvas, placed.pos + pin.offset);
            let out = vec2(pin.side.normal().x as f32, pin.side.normal().y as f32);
            // The number sits just outside the body, beside the wire.
            let (beside, align) = if pin.side.is_horizontal() {
                (
                    vec2(0.0, -0.35),
                    if pin.side == Side::Left { Align2::RIGHT_BOTTOM } else { Align2::LEFT_BOTTOM },
                )
            } else {
                (vec2(0.35, 0.0), if pin.side == Side::Top { Align2::LEFT_BOTTOM } else { Align2::LEFT_TOP })
            };
            let num_at = at + (out * 0.3 + beside) * self.px(1.0);
            self.label(pen, num_at, &pin.number.to_string(), align, 0.5, dim);
            if pin.passive {
                pen.line_segment([at, at + out * self.px(0.6)], Stroke::new(stroke.width, dim));
                let align = match pin.side {
                    Side::Left => Align2::LEFT_CENTER,
                    Side::Right => Align2::RIGHT_CENTER,
                    Side::Top => Align2::CENTER_TOP,
                    Side::Bottom => Align2::CENTER_BOTTOM,
                };
                self.label(pen, at - out * self.px(0.4), &pin.name, align, 0.6, dim);
            }
        }
    }

    /// A splitter or merger drawn as a fan: its spine, a wire to each
    /// field labelled with its bits, and one to the bus. False for any
    /// other part.
    fn draw_fan(&self, pen: &Pen<'_>, name: &str, local: &LocalFrame, stroke: Stroke) -> bool {
        let Some(entry) = self.doc.file().parts.get(name) else { return false };
        let (Some(fan), Some((fields, merge))) = (entry.fan, crate::symbol::splitter(entry)) else {
            return false;
        };
        let (bus, ys) = crate::symbol::fan_layout(fan, fields.len(), entry.msb_first);
        let (bus_x, field_x) = if merge { (2.0, 0.0) } else { (0.0, 2.0) };
        let line = |a: (f32, f32), b: (f32, f32), s: Stroke| {
            pen.line_segment([local.to_screen(a.0, a.1), local.to_screen(b.0, b.1)], s);
        };
        let thick = Stroke::new(stroke.width * 2.0, stroke.color);
        // The bus meets the spine on a diagonal, or straight when centered.
        let bus = bus as f32;
        let corner = match fan {
            dls_format::FanStyle::Left => bus + 1.0,
            dls_format::FanStyle::Right => bus - 1.0,
            dls_format::FanStyle::Centered => bus,
        };
        line((bus_x, bus), (1.0, corner), thick);
        let lo = ys.iter().map(|&y| y as f32).fold(corner, f32::min);
        let hi = ys.iter().map(|&y| y as f32).fold(corner, f32::max);
        line((1.0, lo), (1.0, hi), thick);
        let show = self.view.scale >= 10.0;
        for (&y, range) in ys.iter().zip(crate::symbol::field_ranges(fields)) {
            let y = y as f32;
            line((1.0, y), (field_x, y), stroke);
            if show {
                // Beside the wire, on its upper side before rotation.
                let mid = (1.0 + field_x) / 2.0;
                let at = local.to_screen(mid, y - 0.1);
                let up = local.to_screen(mid, y - 1.0) - local.to_screen(mid, y);
                let align = if up.y.abs() >= up.x.abs() {
                    if up.y < 0.0 { Align2::CENTER_BOTTOM } else { Align2::CENTER_TOP }
                } else if up.x < 0.0 {
                    Align2::RIGHT_CENTER
                } else {
                    Align2::LEFT_CENTER
                };
                self.label(pen, at, &range, align, 0.5, self.palette.text.gamma_multiply(0.8));
            }
        }
        true
    }

    fn draw_pins(&self, pen: &Pen<'_>, name: &str, placed: &Placed) {
        let p = &self.palette;
        let entry = &self.doc.file().parts[name];
        for pin in &placed.symbol.pins {
            let at = self.view.grid_to_screen(self.canvas, placed.pos + pin.offset);
            let connected = entry.pins.contains_key(&pin.name);
            let hovered = self.hovered_pin.is_some_and(|h| h.part == name && h.pin == pin.name);
            let r = self.px(if hovered { 0.35 } else { 0.2 }).max(2.0);
            if hovered {
                pen.circle_filled(at, r, p.selection);
            } else if connected {
                pen.circle_filled(at, r, p.body_stroke);
            } else {
                pen.circle_stroke(at, r, Stroke::new(1.0, p.body_stroke));
            }
            // Pin labels on box parts, when zoomed in enough to read.
            let fan = entry.fan.is_some() && crate::symbol::splitter(entry).is_some();
            if has_pin_labels(&entry.kind) && !fan && self.view.scale >= 10.0 && pin.name != "clk" {
                let inward = -vec2(pin.side.normal().x as f32, pin.side.normal().y as f32);
                let align = match pin.side {
                    Side::Left => Align2::LEFT_CENTER,
                    Side::Right => Align2::RIGHT_CENTER,
                    Side::Top => Align2::CENTER_TOP,
                    Side::Bottom => Align2::CENTER_BOTTOM,
                };
                self.label(
                    pen,
                    at + inward * self.px(0.4),
                    &pin.name,
                    align,
                    0.6,
                    p.text.gamma_multiply(0.8),
                );
            }
        }
    }

    /// What text and lines on the front panel's plate are drawn in:
    /// dark on a light plate, light on a dark one, and the theme's own
    /// text color on a panel that sets no color.
    fn plate_ink(&self) -> Color32 {
        let plate =
            self.doc.file().panel.as_ref().and_then(|p| p.color.as_deref()).and_then(parse_color).map(rgb);
        match plate {
            Some(c) if c.r() as u32 * 3 + c.g() as u32 * 6 + c.b() as u32 > 1300 => Color32::from_gray(20),
            Some(_) => Color32::from_gray(235),
            None => self.palette.text,
        }
    }

    /// An unlit segment or dot of a display: faint, as a real one is,
    /// against the dark front a panel gives the module, where the
    /// schematic's dim body stroke would be lost.
    fn unlit(&self, on: Color32) -> Color32 {
        if self.panel { on.gamma_multiply(0.22) } else { self.palette.body_stroke.gamma_multiply(0.25) }
    }

    /// The dark front of a display module, in place of the body box: a
    /// real display is a part in itself, with its glass or its digits set
    /// in a face of their own, and nothing of the body's width that the
    /// pin names were taking.
    fn draw_bezel(&self, pen: &Pen<'_>, local: &LocalFrame, kind: &PartKind, stroke: Stroke) {
        let Some((x0, y0, x1, y1)) = crate::symbol::bezel_box(kind, local.w, local.h) else { return };
        let r = Rect::from_two_pos(local.to_screen(x0, y0), local.to_screen(x1, y1));
        // Dark, but not as dark as glass: the front stands apart from
        // the plate behind it and from the display set into it, and its
        // edge is the shadow of a part sitting proud of the panel.
        let front = Color32::from_rgb(0x20, 0x22, 0x26);
        let edge = if stroke.color == self.palette.selection {
            stroke.color
        } else {
            Color32::from_rgb(0x0e, 0x0f, 0x11)
        };
        pen.rect(r, self.px(0.4), front, Stroke::new(self.line_width(1.0), edge), egui::StrokeKind::Inside);
    }

    /// Fills a star-shaped outline (given in unrotated local units) with a
    /// triangle fan from `center`, then strokes it.
    fn fill_and_outline(
        &self,
        pen: &Pen<'_>,
        local: &LocalFrame,
        pts: &[(f32, f32)],
        center: (f32, f32),
        stroke: Stroke,
    ) {
        let screen: Vec<Pos2> = pts.iter().map(|&(x, y)| local.to_screen(x, y)).collect();
        let mut mesh = egui::Mesh::default();
        let c = local.to_screen(center.0, center.1);
        mesh.colored_vertex(c, self.palette.body_fill);
        for &s in &screen {
            mesh.colored_vertex(s, self.palette.body_fill);
        }
        let n = screen.len() as u32;
        for i in 0..n {
            mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n);
        }
        pen.add(Shape::mesh(mesh));
        pen.add(Shape::closed_line(screen, stroke));
    }
}

enum LineStyle {
    Solid,
    Dashed,
    Dotted,
}

/// The dots of a display panel on whole screen pixels: every dot the
/// same size with the same gap, so the picture stays sharp at any zoom.
struct DotGrid {
    /// The screen corner of the first dot.
    origin: Pos2,
    /// One dot pitch across and down the panel, on screen.
    across: Vec2,
    down: Vec2,
    /// How much of the pitch a dot fills.
    fill: f32,
    count: (usize, usize),
}

impl DotGrid {
    /// `count` dots centered on `center` (in part units), `pitch` screen
    /// pixels apart, rounded to whole pixels: to the nearest if the dots
    /// with `margin` dots round them still fit `room` (in screen pixels),
    /// else down.
    fn new(
        local: &LocalFrame,
        center: (f32, f32),
        count: (usize, usize),
        pitch: f32,
        (margin, room): (f32, (f32, f32)),
    ) -> DotGrid {
        let fits = (room.0 / (count.0 as f32 + 2.0 * margin)).min(room.1 / (count.1 as f32 + 2.0 * margin));
        let pitch = pitch.round().min(fits.floor()).max(1.0);
        let at = local.to_screen(center.0, center.1);
        let across = (local.to_screen(center.0 + 1.0, center.1) - at).normalized() * pitch;
        let down = (local.to_screen(center.0, center.1 + 1.0) - at).normalized() * pitch;
        let origin = (at - across * count.0 as f32 / 2.0 - down * count.1 as f32 / 2.0).round();
        // A one-pixel gap once dots are big enough to keep their shape.
        let fill = if pitch >= 3.0 { (pitch - 1.0) / pitch } else { 1.0 };
        DotGrid { origin, across, down, fill, count }
    }

    /// Adds dot `x`, `y` to `mesh`. A mesh is not anti-aliased, so even a
    /// one-pixel dot shows at full strength.
    fn dot(&self, mesh: &mut egui::Mesh, x: usize, y: usize, color: Color32) {
        let corner = self.origin + self.across * x as f32 + self.down * y as f32;
        mesh.add_colored_rect(
            Rect::from_two_pos(corner, corner + (self.across + self.down) * self.fill),
            color,
        );
    }

    /// The panel behind the dots, with a margin of `margin` dots.
    fn area(&self, margin: f32) -> Rect {
        let (w, h) = (self.count.0 as f32, self.count.1 as f32);
        Rect::from_two_pos(
            self.origin - (self.across + self.down) * margin,
            self.origin + self.across * (w + margin) + self.down * (h + margin),
        )
    }
}

/// A part's unrotated drawing frame: local coordinates (0..w, 0..h) are
/// rotated and placed like the part's pins.
struct LocalFrame {
    w: f32,
    h: f32,
    /// How far along the body the face is moved before it is mirrored
    /// and turned: a front panel centers a face the schematic drew clear
    /// of the pin names (see [`Placed::face_lies`]).
    shift: f32,
    quarters: u8,
    /// Mirrored left to right before it is turned.
    mirrored: bool,
    pos: (f32, f32),
    view: View,
    canvas: Rect,
}

impl LocalFrame {
    fn new(placed: &Placed, view: View, canvas: Rect) -> LocalFrame {
        let s = &placed.symbol;
        let (w, h) = if s.quarters % 2 == 1 { (s.size.y, s.size.x) } else { (s.size.x, s.size.y) };
        LocalFrame {
            w: w as f32,
            h: h as f32,
            shift: 0.0,
            quarters: s.quarters,
            mirrored: s.mirrored,
            pos: (placed.pos.x as f32, placed.pos.y as f32),
            view,
            canvas,
        }
    }

    fn to_screen(&self, x: f32, y: f32) -> Pos2 {
        let (w, h) = (self.w, self.h);
        let x = x + self.shift;
        let x = if self.mirrored { w - x } else { x };
        let (rx, ry) = match self.quarters % 4 {
            0 => (x, y),
            1 => (h - y, x),
            2 => (w - x, h - y),
            _ => (y, w - x),
        };
        self.view.to_screen(self.canvas, self.pos.0 + rx, self.pos.1 + ry)
    }

    /// Rotated offset back to unrotated local coordinates.
    fn unrotate(&self, p: GridPos) -> (f32, f32) {
        let (x, y) = (p.x as f32, p.y as f32);
        let (w, h) = (self.w, self.h);
        let (x, y) = match self.quarters % 4 {
            0 => (x, y),
            1 => (y, h - x),
            2 => (w - x, h - y),
            _ => (w - y, x),
        };
        if self.mirrored { (w - x, y) } else { (x, y) }
    }
}

/// The color of an LED given `value`: `on` for a 1, and black for a 0 and
/// for nothing at all. An unknown level is neither, and shows as `unknown`.
fn lamp_color(value: Option<Logic>, on: Color32, unknown: Color32) -> Color32 {
    match value {
        Some(Logic::One) => on,
        Some(Logic::X) => unknown,
        Some(Logic::Zero | Logic::Z) | None => Color32::BLACK,
    }
}

fn quad_curve(a: (f32, f32), c: (f32, f32), b: (f32, f32)) -> Vec<(f32, f32)> {
    (0..=12)
        .map(|i| {
            let t = i as f32 / 12.0;
            let u = 1.0 - t;
            (u * u * a.0 + 2.0 * u * t * c.0 + t * t * b.0, u * u * a.1 + 2.0 * u * t * c.1 + t * t * b.1)
        })
        .collect()
}

/// AND body: flat back, half-ellipse front.
fn and_outline(w: f32, h: f32) -> Vec<(f32, f32)> {
    let cx = w * 0.45;
    let (rx, ry) = (w - cx, h / 2.0);
    let mut pts = vec![(0.0, h), (0.0, 0.0)];
    for i in 0..=16 {
        let a = -PI / 2.0 + PI * i as f32 / 16.0;
        pts.push((cx + rx * a.cos(), h / 2.0 + ry * a.sin()));
    }
    pts
}

/// OR body: curved back, two curves meeting at the tip.
fn or_outline(w: f32, h: f32) -> Vec<(f32, f32)> {
    let mut pts = quad_curve((0.0, 0.0), (w * 0.6, 0.0), (w, h / 2.0));
    pts.extend(quad_curve((w, h / 2.0), (w * 0.6, h), (0.0, h)).into_iter().skip(1));
    pts.extend(quad_curve((0.0, h), (h * 0.08 + w * 0.12, h / 2.0), (0.0, 0.0)).into_iter().skip(1));
    pts.pop(); // closed_line closes it
    pts
}

/// Text in the middle of box-shaped parts without a drawn face.
fn face_text(kind: &PartKind) -> Option<&'static str> {
    Some(match kind {
        PartKind::Register { .. } => "REG",
        PartKind::DFlipFlop { .. } => "DFF",
        PartKind::TFlipFlop { .. } => "TFF",
        PartKind::JkFlipFlop { .. } => "JKFF",
        PartKind::DLatch => "D LATCH",
        PartKind::SrLatch => "SR",
        PartKind::Counter { .. } => "CTR",
        PartKind::ShiftRegister { .. } => "SHIFT",
        PartKind::Random { .. } => "RND",
        PartKind::Rom { .. } => "ROM",
        PartKind::Ram { .. } => "RAM",
        PartKind::Mux { .. } => "MUX",
        PartKind::Decoder { .. } => "DEC",
        PartKind::Encoder { .. } => "ENC",
        PartKind::Comparator { .. } => "CMP",
        PartKind::Multiplier { .. } => "MUL",
        PartKind::Divider { .. } => "DIV",
        PartKind::Shifter { shift, .. } => match shift {
            Shift::Left => "SHL",
            Shift::Right => "SHR",
            Shift::Arithmetic => "SAR",
            Shift::RotateLeft => "ROL",
            Shift::RotateRight => "ROR",
        },
        PartKind::Alu { .. } => "ALU",
        _ => return None,
    })
}

/// A wire's polyline with its corners cut off at 45 degrees or rounded,
/// by up to `r` (and at most half of each run) on each side.
pub fn turn_corners(pts: &[Pos2], corners: dls_format::Corners, r: f32) -> Vec<Pos2> {
    use dls_format::Corners;
    if corners == Corners::Square || pts.len() < 3 {
        return pts.to_vec();
    }
    let mut out = vec![pts[0]];
    for w in pts.windows(3) {
        let (a, v, b) = (w[0], w[1], w[2]);
        let (to_a, to_b) = (a - v, b - v);
        let d = r.min(to_a.length() / 2.0).min(to_b.length() / 2.0);
        // Straight on, or doubling back: nothing to cut.
        if d <= 0.0 || to_a.normalized().dot(to_b.normalized()) < -0.999 {
            out.push(v);
            continue;
        }
        let (p, q) = (v + to_a.normalized() * d, v + to_b.normalized() * d);
        match corners {
            Corners::Bevel => out.extend([p, q]),
            _ => {
                // A quadratic curve from p to q, pulled toward the corner.
                const STEPS: usize = 6;
                out.extend((0..=STEPS).map(|i| {
                    let t = i as f32 / STEPS as f32;
                    let u = 1.0 - t;
                    Pos2::new(
                        u * u * p.x + 2.0 * u * t * v.x + t * t * q.x,
                        u * u * p.y + 2.0 * u * t * v.y + t * t * q.y,
                    )
                }));
            }
        }
    }
    out.push(pts[pts.len() - 1]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An LED that is off or connected to nothing is black in every theme.
    #[test]
    fn an_led_without_a_signal_is_black() {
        let (on, unknown) = (Color32::GREEN, Color32::RED);
        let color = |value| lamp_color(value, on, unknown);
        assert_eq!(color(Some(Logic::One)), on);
        assert_eq!(color(Some(Logic::X)), unknown);
        for value in [Some(Logic::Zero), Some(Logic::Z), None] {
            assert_eq!(color(value), Color32::from_rgb(0, 0, 0), "{value:?}");
        }
    }

    #[test]
    fn corners_are_cut_or_rounded() {
        use dls_format::Corners;
        let l = [Pos2::new(0.0, 0.0), Pos2::new(10.0, 0.0), Pos2::new(10.0, 10.0)];
        assert_eq!(turn_corners(&l, Corners::Square, 2.0), l.to_vec());
        assert_eq!(
            turn_corners(&l, Corners::Bevel, 2.0),
            vec![l[0], Pos2::new(8.0, 0.0), Pos2::new(10.0, 2.0), l[2]]
        );
        let round = turn_corners(&l, Corners::Round, 2.0);
        assert_eq!((round[1], round[round.len() - 2]), (Pos2::new(8.0, 0.0), Pos2::new(10.0, 2.0)));
        // The curve bends inside the corner.
        assert!(
            round[2..round.len() - 2].iter().all(|p| p.x > 8.0 && p.y < 2.0 && p.x <= 10.0 && p.y >= 0.0)
        );
        // Short runs are cut by at most half their length.
        let short = [Pos2::new(0.0, 0.0), Pos2::new(1.0, 0.0), Pos2::new(1.0, 10.0)];
        assert_eq!(turn_corners(&short, Corners::Bevel, 2.0)[1], Pos2::new(0.5, 0.0));
    }
    use eframe::egui::pos2;

    #[test]
    fn view_round_trip_and_zoom_anchor() {
        let canvas = Rect::from_min_size(pos2(10.0, 20.0), vec2(800.0, 600.0));
        let mut v = View::default();
        let p = v.to_screen(canvas, 3.0, -2.0);
        let (x, y) = v.to_grid(canvas, p);
        assert!((x - 3.0).abs() < 1e-4 && (y + 2.0).abs() < 1e-4);
        let anchor = pos2(300.0, 200.0);
        let before = v.to_grid(canvas, anchor);
        v.zoom_at(canvas, anchor, 2.0);
        let after = v.to_grid(canvas, anchor);
        assert!((before.0 - after.0).abs() < 1e-3 && (before.1 - after.1).abs() < 1e-3);
        assert_eq!(v.snap(canvas, v.to_screen(canvas, 4.4, 1.6)), GridPos::new(4, 2));
    }

    #[test]
    fn local_frame_matches_pin_rotation() {
        use crate::symbol::symbol;
        let canvas = Rect::from_min_size(Pos2::ZERO, vec2(100.0, 100.0));
        let view = View { offset: Vec2::ZERO, scale: 1.0 };
        for rot in [0, 90, 180, 270] {
            let s = symbol(&PartKind::Register { width: 1, initial: None }, rot);
            let placed = Placed { pos: GridPos::new(0, 0), symbol: s };
            let frame = LocalFrame::new(&placed, view, canvas);
            for pin in &placed.symbol.pins {
                let (lx, ly) = frame.unrotate(pin.offset);
                let back = frame.to_screen(lx, ly);
                assert_eq!(back, pos2(pin.offset.x as f32, pin.offset.y as f32), "rot {rot} {}", pin.name);
            }
        }
    }

    #[test]
    fn wire_looks() {
        assert_eq!(WireLook::of(&Value::bit(Logic::One)), WireLook::One);
        assert_eq!(WireLook::of(&Value::z(8)), WireLook::HighZ);
        assert_eq!(WireLook::of(&Value::from_u64(8, 0x5a)), WireLook::Bus("0x5A".into()));
        assert_eq!(format_value(&Value::from_u64(3, 5)), "0b101");
        assert!(matches!(WireLook::of(&Value::parse("0b1x", 4).unwrap()), WireLook::BusUnknown(_)));
    }
}
