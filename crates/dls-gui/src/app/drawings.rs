//! Text and shapes on the schematic and the front panel
//! ([`Drawing`]s): placed from the palette's Drawing group, picked,
//! moved, copied and deleted with the parts, and edited in Properties.
//! Each view has its own: the schematic's are the file's `drawings`, the
//! panel's its panel's.

use std::collections::BTreeSet;

use dls_format::{Drawing, Shape};
use eframe::egui::{self, Rect, Stroke};

use super::EditorApp;
use crate::route::distance_to_segment;
use crate::symbol::GridPos;

/// The palette's Drawing group: each shape as it is placed, and its help.
pub(super) fn shapes() -> [(Shape, &'static str); 4] {
    [
        (
            Shape::Text { text: "Text".into(), size: None, fixed_width: false },
            "A note or a title: type it in Properties",
        ),
        (Shape::Rect { size: (8, 5), filled: false }, "A box, to frame or group parts, outlined or filled"),
        (Shape::Ellipse { size: (6, 4), filled: false }, "A circle or ellipse, outlined or filled"),
        (Shape::Line { to: (6, 0) }, "A straight line, such as a divider"),
    ]
}

/// Colors offered for a drawing, besides the color of text, and for wires.
pub(super) const COLORS: &[&str] = &[
    "red", "orange", "amber", "yellow", "green", "blue", "navy", "purple", "magenta", "brown", "beige",
    "grey", "white", "black",
];

/// True if the grid point `(x, y)` is on `d`: within `r` grid units of a
/// line or an outline, or inside text or a filled shape.
pub(super) fn hits(d: &Drawing, x: f32, y: f32, r: f32) -> bool {
    let ((x0, y0), (x1, y1)) = d.bounds();
    let inside = |m: f32| x >= x0 - m && x <= x1 + m && y >= y0 - m && y <= y1 + m;
    match &d.shape {
        Shape::Text { .. } => inside(r),
        Shape::Rect { filled: true, .. } => inside(r),
        Shape::Rect { filled: false, .. } => {
            let within = x > x0 + r && x < x1 - r && y > y0 + r && y < y1 - r;
            inside(r) && !within
        }
        Shape::Ellipse { filled, .. } => {
            let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
            let (a, b) = (((x1 - x0) / 2.0).max(0.01), ((y1 - y0) / 2.0).max(0.01));
            let v = (((x - cx) / a).powi(2) + ((y - cy) / b).powi(2)).sqrt();
            if *filled { v <= 1.0 + r / a.min(b) } else { (v - 1.0).abs() * a.min(b) <= r }
        }
        Shape::Line { to } => {
            let a = GridPos::new(d.pos.0, d.pos.1);
            distance_to_segment(x, y, a, GridPos::new(a.x + to.0, a.y + to.1)) <= r
        }
    }
}

/// How `d` is read out: "text \"ALU\"", "rectangle 8 by 5", ...
pub(super) fn words(d: &Drawing) -> String {
    match &d.shape {
        Shape::Text { text, .. } => format!("text {:?}", text.lines().next().unwrap_or("")),
        Shape::Rect { size, filled } => {
            format!("{}rectangle {} by {}", if *filled { "filled " } else { "" }, size.0, size.1)
        }
        Shape::Ellipse { size, filled } => {
            format!("{}ellipse {} by {}", if *filled { "filled " } else { "" }, size.0, size.1)
        }
        Shape::Line { to } => format!("line {} across, {} down", to.0, to.1),
    }
}

impl EditorApp {
    /// The drawings of the view showing.
    pub(super) fn view_drawings(&self) -> &[Drawing] {
        self.shown().drawings(self.panel)
    }

    /// The topmost drawing at the grid point `(x, y)`, within `r`.
    pub(super) fn drawing_at(&self, x: f32, y: f32, r: f32) -> Option<usize> {
        self.view_drawings().iter().rposition(|d| hits(d, x, y, r))
    }

    /// Forgets selected drawings that are no longer there (after undo).
    pub(super) fn keep_drawing_selection(&mut self) {
        let n = self.view_drawings().len();
        self.edit.drawings.retain(|&i| i < n);
    }

    pub(super) fn start_placing_drawing(&mut self, shape: Shape) {
        self.set_status(format!(
            "Placing {}: click on the canvas (Enter places at the pointer or center, Esc cancels)",
            shape.name().to_lowercase()
        ));
        self.edit.placing = None;
        self.edit.placing_drawing = Some(shape);
    }

    /// Places the drawing being placed with its top-left at `at`.
    pub(super) fn place_drawing_at(&mut self, at: GridPos, keep_placing: bool) {
        let Some(shape) = self.edit.placing_drawing.clone() else { return };
        if !self.can_edit() {
            return;
        }
        let what = shape.name().to_lowercase();
        let i = self.doc.add_drawing(self.panel, Drawing { shape, pos: (at.x, at.y), color: None });
        self.edit.selection.clear();
        self.edit.selected_wire = None;
        self.edit.drawings = BTreeSet::from([i]);
        self.set_status(format!("Added {what}: edit it in Properties"));
        if !keep_placing {
            self.edit.placing_drawing = None;
        }
    }

    /// The palette's Drawing group.
    pub(super) fn drawings_palette(&mut self, ui: &mut egui::Ui, filter: &str) {
        let shapes: Vec<_> = shapes()
            .into_iter()
            .filter(|(s, help)| {
                filter.is_empty()
                    || s.name().to_lowercase().contains(filter)
                    || help.to_lowercase().contains(filter)
            })
            .collect();
        if shapes.is_empty() {
            return;
        }
        egui::CollapsingHeader::new(egui::RichText::new("Drawing").strong())
            .id_salt(("palette group", "Drawing"))
            .default_open(true)
            .open(if filter.is_empty() { None } else { Some(true) })
            .show(ui, |ui| {
                for (shape, help) in shapes {
                    let selected = self
                        .edit
                        .placing_drawing
                        .as_ref()
                        .is_some_and(|p| std::mem::discriminant(p) == std::mem::discriminant(&shape));
                    let response = ui
                        .add_sized(
                            [ui.available_width(), 0.0],
                            egui::Button::selectable(selected, shape.name()),
                        )
                        .on_hover_text(help);
                    if response.clicked() {
                        if selected {
                            self.edit.placing_drawing = None;
                        } else {
                            self.start_placing_drawing(shape);
                        }
                    }
                }
            });
    }

    /// Outlines of the selected drawings, and the one being placed.
    pub(super) fn drawing_overlays(&self, painter: &egui::Painter, canvas: Rect) {
        let palette = self.theme.palette();
        let screen = |((x0, y0), (x1, y1)): ((f32, f32), (f32, f32))| {
            Rect::from_two_pos(self.view.to_screen(canvas, x0, y0), self.view.to_screen(canvas, x1, y1))
        };
        for &i in &self.edit.drawings {
            if let Some(d) = self.view_drawings().get(i) {
                let r = screen(d.bounds()).expand(4.0);
                painter.rect_stroke(r, 3.0, Stroke::new(1.0, palette.selection), egui::StrokeKind::Middle);
            }
        }
        if let (Some(shape), Some(at)) = (&self.edit.placing_drawing, self.edit.pointer_grid) {
            let d = Drawing { shape: shape.clone(), pos: (at.x, at.y), color: None };
            painter.rect(
                screen(d.bounds()).expand(2.0),
                2.0,
                palette.selection.gamma_multiply(0.2),
                Stroke::new(2.0, palette.selection),
                egui::StrokeKind::Middle,
            );
        }
    }

    /// Changes drawing `i` of the view showing to `d`. Changes made one
    /// after another to one drawing, with nothing else between, are undone
    /// together, so typing its text is one step.
    fn edit_drawing(&mut self, i: usize, d: Drawing) {
        if self.view_drawings().get(i) == Some(&d) {
            return;
        }
        let session = (self.panel, i, self.doc.revision());
        if self.props.drawing_edit != Some(session) {
            self.doc.checkpoint();
        }
        self.doc.set_drawing(self.panel, i, d);
        self.props.drawing_edit = Some((self.panel, i, self.doc.revision()));
    }

    /// The properties of drawing `i` of the view showing.
    pub(super) fn drawing_properties(&mut self, ui: &mut egui::Ui, i: usize) {
        let Some(d) = self.view_drawings().get(i).cloned() else { return };
        ui.label(format!(
            "{} on the {}",
            d.shape.name(),
            if self.panel { "front panel" } else { "schematic" }
        ));
        let mut new = d.clone();
        egui::Grid::new("drawing properties").num_columns(2).show(ui, |ui| {
            match &mut new.shape {
                Shape::Text { text, size, fixed_width } => {
                    let label = ui.label("Text");
                    ui.add(egui::TextEdit::multiline(text).desired_rows(2).desired_width(150.0))
                        .labelled_by(label.id);
                    ui.end_row();
                    let label = ui.label("Size");
                    let mut s = size.unwrap_or(1.0);
                    let changed = ui
                        .add(egui::DragValue::new(&mut s).range(0.5..=20.0).speed(0.05).max_decimals(1))
                        .labelled_by(label.id)
                        .on_hover_text("The height of a line, in grid squares")
                        .changed();
                    ui.end_row();
                    if changed {
                        *size = if (s - 1.0).abs() < f32::EPSILON { None } else { Some(s) };
                    }
                    ui.label("");
                    ui.checkbox(fixed_width, "Fixed width")
                        .on_hover_text("Every character as wide as any other, for tables");
                    ui.end_row();
                }
                Shape::Rect { size, filled } | Shape::Ellipse { size, filled } => {
                    for (name, v) in [("Width", &mut size.0), ("Height", &mut size.1)] {
                        let label = ui.label(name);
                        ui.add(egui::DragValue::new(v).range(1..=1000)).labelled_by(label.id);
                        ui.end_row();
                    }
                    ui.label("");
                    ui.checkbox(filled, "Filled");
                    ui.end_row();
                }
                Shape::Line { to } => {
                    for (name, v) in [("Across", &mut to.0), ("Down", &mut to.1)] {
                        let label = ui.label(name);
                        ui.add(egui::DragValue::new(v).range(-1000..=1000))
                            .labelled_by(label.id)
                            .on_hover_text("From its start to its end, in grid squares");
                        ui.end_row();
                    }
                }
            }
            let label = ui.label("Color");
            egui::ComboBox::from_id_salt("drawing color")
                .selected_text(new.color.as_deref().unwrap_or("Text color"))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut new.color, None, "Text color");
                    for &c in COLORS {
                        ui.selectable_value(&mut new.color, Some(c.to_string()), c);
                    }
                })
                .response
                .labelled_by(label.id)
                .on_hover_text("In the file, any name or #rrggbb");
            ui.end_row();
        });
        self.edit_drawing(i, new);
        ui.weak("Drag it, or move it with the arrow keys; Delete removes it.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(shape: Shape) -> Drawing {
        Drawing { shape, pos: (10, 10), color: None }
    }

    #[test]
    fn drawings_are_hit_on_their_lines_or_inside_when_solid() {
        let r = 0.3;
        let outline = at(Shape::Rect { size: (8, 4), filled: false });
        assert!(hits(&outline, 10.1, 12.0, r), "on its left side");
        assert!(!hits(&outline, 14.0, 12.0, r), "not in its middle");
        let solid = at(Shape::Rect { size: (8, 4), filled: true });
        assert!(hits(&solid, 14.0, 12.0, r));
        let ring = at(Shape::Ellipse { size: (8, 4), filled: false });
        assert!(hits(&ring, 18.0, 12.0, r), "its right end");
        assert!(!hits(&ring, 14.0, 12.0, r), "its middle");
        assert!(!hits(&ring, 10.2, 10.2, r), "outside it, in its box's corner");
        let disc = at(Shape::Ellipse { size: (8, 4), filled: true });
        assert!(hits(&disc, 14.0, 12.0, r));
        let line = at(Shape::Line { to: (6, 6) });
        assert!(hits(&line, 13.0, 13.1, r));
        assert!(!hits(&line, 13.0, 15.0, r));
        let text = at(Shape::Text { text: "two\nlines".into(), size: Some(2.0), fixed_width: false });
        assert!(hits(&text, 12.0, 13.5, r), "within its second line");
        assert!(!hits(&text, 12.0, 15.0, r), "below it");
    }

    #[test]
    fn drawings_are_read_out_by_what_they_are() {
        assert_eq!(
            words(&at(Shape::Text { text: "ALU\nflags".into(), size: None, fixed_width: false })),
            "text \"ALU\""
        );
        assert_eq!(words(&at(Shape::Rect { size: (8, 5), filled: true })), "filled rectangle 8 by 5");
        assert_eq!(words(&at(Shape::Line { to: (6, -2) })), "line 6 across, -2 down");
    }
}
