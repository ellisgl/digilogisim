//! What was drawn in the frame before, so that a net or a part that looks
//! the same need not be worked out again.
//!
//! The canvas is a list of elements, one on top of the other: the ground,
//! each net, each part. Each keeps its triangles with what they were made
//! from ([`Look`]); what all of them depend on is the [`Ground`].

use std::cell::RefCell;
use std::sync::Arc;

use dls_core::Value;
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Galley, Mesh, Pos2, Rect, Shape, Stroke, StrokeKind,
};
use eframe::epaint::{CircleShape, ClippedShape, Primitive, RectShape};

use crate::canvas::{Face, View, WireLook};
use crate::model::PinRef;
use crate::theme::Palette;

/// Collects the shapes of an element, where an [`egui::Painter`] would show
/// them at once.
pub struct Pen<'a> {
    painter: &'a egui::Painter,
    shapes: RefCell<Vec<Shape>>,
}

impl<'a> Pen<'a> {
    pub fn new(painter: &'a egui::Painter) -> Pen<'a> {
        Pen { painter, shapes: RefCell::default() }
    }

    /// The shapes drawn since the last time.
    pub fn take(&self) -> Vec<Shape> {
        self.shapes.take()
    }

    pub fn add(&self, shape: impl Into<Shape>) {
        self.shapes.borrow_mut().push(shape.into());
    }

    pub fn extend(&self, shapes: impl IntoIterator<Item = Shape>) {
        self.shapes.borrow_mut().extend(shapes);
    }

    pub fn line_segment(&self, points: [Pos2; 2], stroke: impl Into<Stroke>) {
        self.add(Shape::line_segment(points, stroke.into()));
    }

    pub fn circle(&self, center: Pos2, radius: f32, fill: Color32, stroke: impl Into<Stroke>) {
        self.add(CircleShape { center, radius, fill, stroke: stroke.into() });
    }

    pub fn circle_filled(&self, center: Pos2, radius: f32, fill: Color32) {
        self.add(CircleShape::filled(center, radius, fill));
    }

    pub fn circle_stroke(&self, center: Pos2, radius: f32, stroke: impl Into<Stroke>) {
        self.add(CircleShape::stroke(center, radius, stroke));
    }

    pub fn rect(
        &self,
        rect: Rect,
        corners: impl Into<CornerRadius>,
        fill: Color32,
        stroke: impl Into<Stroke>,
        kind: StrokeKind,
    ) {
        self.add(RectShape::new(rect, corners, fill, stroke, kind));
    }

    pub fn rect_filled(&self, rect: Rect, corners: impl Into<CornerRadius>, fill: Color32) {
        self.add(RectShape::filled(rect, corners, fill));
    }

    pub fn rect_stroke(
        &self,
        rect: Rect,
        corners: impl Into<CornerRadius>,
        stroke: impl Into<Stroke>,
        kind: StrokeKind,
    ) {
        self.add(RectShape::stroke(rect, corners, stroke, kind));
    }

    pub fn text(&self, at: Pos2, align: Align2, text: impl ToString, font: FontId, color: Color32) {
        let galley = self.painter.layout_no_wrap(text.to_string(), font, color);
        let min = align.anchor_size(at, galley.size()).min;
        if !galley.is_empty() {
            self.add(Shape::galley(min, galley, color));
        }
    }
}

/// What all elements depend on. If any of it changes, all are drawn again.
#[derive(Clone, PartialEq)]
pub struct Ground {
    /// The document's revision; no two documents share one.
    pub revision: u64,
    pub view: View,
    pub canvas: Rect,
    pub palette: Palette,
    pub panel: bool,
    pub weight: f32,
}

/// Where the letters of the font are in its texture. They are in the
/// triangles, and egui moves them when it runs out of room.
#[derive(Clone)]
struct Letters {
    /// The same galley from frame to frame, for as long as none has moved.
    galley: Arc<Galley>,
    texture: [usize; 2],
    pixels_per_point: f32,
}

impl Letters {
    fn now(ctx: &egui::Context) -> Letters {
        let pixels_per_point = ctx.pixels_per_point();
        ctx.fonts_mut(|f| Letters {
            galley: f.layout_no_wrap("0".into(), FontId::proportional(10.0), Color32::WHITE),
            texture: f.font_image_resolution(),
            pixels_per_point,
        })
    }

    fn same(&self, other: &Letters) -> bool {
        Arc::ptr_eq(&self.galley, &other.galley)
            && self.texture == other.texture
            && self.pixels_per_point == other.pixels_per_point
    }
}

/// What one element was drawn from, besides the [`Ground`].
#[derive(Clone, Debug, PartialEq)]
pub enum Look {
    /// The background, the grid and the drawings.
    Ground,
    Net {
        look: WireLook,
        lit: bool,
        /// The wire of it that is selected.
        selected: Option<PinRef>,
    },
    Part {
        selected: bool,
        /// The pin under the pointer.
        pin: Option<String>,
        value: Option<Value>,
        face: Option<Face>,
    },
}

/// An element as last drawn.
struct Element {
    look: Look,
    mesh: Mesh,
    /// Where its triangles are in [`Kept::all`]: its first vertex and index.
    at: (usize, usize),
}

/// The elements as last drawn.
#[derive(Default)]
pub struct Kept {
    ground: Option<(Ground, Rect, Letters)>,
    elements: Vec<Element>,
    /// All of their triangles. egui copies one mesh of the right size once;
    /// it would copy many small ones again and again as its own grows.
    all: Arc<Mesh>,
    /// How many were drawn anew in the last frame.
    pub fresh: usize,
}

impl Kept {
    /// Draws the elements that look like `looks`, calling `draw` with the
    /// number of each that is not as it was.
    pub fn draw(
        &mut self,
        painter: &egui::Painter,
        ground: Ground,
        looks: impl IntoIterator<Item = Look>,
        mut draw: impl FnMut(&Pen<'_>, usize),
    ) {
        let (ctx, clip) = (painter.ctx(), painter.clip_rect());
        let letters = Letters::now(ctx);
        if !self.ground.as_ref().is_some_and(|(g, c, l)| *g == ground && *c == clip && l.same(&letters)) {
            self.elements.clear();
        }
        let pen = Pen::new(painter);
        // Whether the triangles still fit where they were in the one mesh.
        let (mut count, mut fits) = (0, !self.elements.is_empty());
        self.fresh = 0;
        for (i, look) in looks.into_iter().enumerate() {
            count = i + 1;
            if self.elements.get(i).is_some_and(|e| e.look == look) {
                continue;
            }
            self.fresh += 1;
            draw(&pen, i);
            let shapes = pen.take().into_iter().map(|shape| ClippedShape::new(clip, shape)).collect();
            let mut mesh = Mesh::default();
            for p in ctx.tessellate(shapes, letters.pixels_per_point) {
                if let Primitive::Mesh(m) = p.primitive {
                    mesh.append(m);
                }
            }
            match self.elements.get_mut(i) {
                Some(e) => {
                    fits &= e.mesh.vertices.len() == mesh.vertices.len()
                        && e.mesh.indices.len() == mesh.indices.len();
                    (e.look, e.mesh) = (look, mesh);
                    if fits {
                        write_over(Arc::make_mut(&mut self.all), e);
                    }
                }
                None => {
                    fits = false;
                    self.elements.push(Element { look, mesh, at: (0, 0) });
                }
            }
        }
        fits &= self.elements.len() == count;
        self.elements.truncate(count);
        if !fits {
            self.join();
        }
        self.ground = Some((ground, clip, letters));
        painter.add(Shape::Mesh(self.all.clone()));
    }

    /// Puts the triangles of all elements together.
    fn join(&mut self) {
        let all = Arc::make_mut(&mut self.all);
        all.clear();
        all.reserve_vertices(self.elements.iter().map(|e| e.mesh.vertices.len()).sum());
        all.reserve_triangles(self.elements.iter().map(|e| e.mesh.indices.len() / 3).sum());
        for e in &mut self.elements {
            e.at = (all.vertices.len(), all.indices.len());
            all.append_ref(&e.mesh);
        }
    }

    /// To be called once all of a frame is laid out: if its text moved the
    /// letters, has the frame drawn again before it is shown, or if egui
    /// will not, soon after.
    pub fn check_letters(&mut self, ctx: &egui::Context) {
        let Some((_, _, letters)) = &self.ground else { return };
        if !letters.same(&Letters::now(ctx)) {
            self.ground = None;
            ctx.request_discard("the letters have moved in the font's texture");
            ctx.request_repaint();
        }
    }
}

/// Puts the triangles of `e` into `all`, over as many of its old ones.
fn write_over(all: &mut Mesh, e: &Element) {
    let (vertex, index) = e.at;
    all.vertices[vertex..][..e.mesh.vertices.len()].copy_from_slice(&e.mesh.vertices);
    for (to, from) in all.indices[index..].iter_mut().zip(&e.mesh.indices) {
        *to = from + vertex as u32;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Text laid out after the canvas can need a larger texture for the
    /// font, where the letters that were drawn before have other places.
    #[test]
    fn letters_that_move_are_drawn_again() {
        let ctx = egui::Context::default();
        let ground = Ground {
            revision: 1,
            view: View::default(),
            canvas: Rect::EVERYTHING,
            palette: crate::theme::ThemeChoice::default().palette(),
            panel: false,
            weight: 1.0,
        };
        let mut kept = Kept::default();
        // How often the text was drawn in the last pass of a frame, and how
        // many passes there were, with text of other sizes after it.
        let mut frame = |sizes: std::ops::Range<u8>| {
            let (at, font) = (Pos2::new(20.0, 30.0), FontId::proportional(14.0));
            let mut passes = 0;
            let mut out = ctx.run_ui(Default::default(), |ui| {
                passes += 1;
                kept.draw(ui.painter(), ground.clone(), [Look::Ground], |pen, _| {
                    pen.text(at, Align2::LEFT_TOP, "74LS181", font.clone(), Color32::RED);
                });
                ui.painter().text(at, Align2::LEFT_TOP, "74LS181", font.clone(), Color32::RED);
                for size in sizes.clone() {
                    let font = FontId::proportional(f32::from(size));
                    ui.painter().text(at, Align2::LEFT_TOP, "ABCDEFGHIJKLM", font, Color32::RED);
                }
                kept.check_letters(ui.ctx());
            });
            out.textures_delta.clear();
            let drawn = ctx.tessellate(out.shapes, out.pixels_per_point);
            let Primitive::Mesh(mesh) = &drawn[0].primitive else { panic!("no triangles") };
            let letters = kept.all.vertices.len();
            assert!(letters > 0);
            assert_eq!(mesh.vertices[..letters], mesh.vertices[letters..][..letters], "kept and drawn now");
            (kept.fresh, passes)
        };
        frame(0..0);
        assert_eq!(frame(0..0), (0, 1), "nothing to draw");
        assert_eq!(frame(20..60), (1, 2), "the texture grew");
        assert_eq!(frame(20..60), (0, 1), "all sizes are there");
        // So many that egui starts over with an empty texture.
        let full = || ctx.fonts(|f| f.font_atlas_fill_ratio());
        let (mut before, mut started_over) = (full(), false);
        for from in (60..250).step_by(10) {
            frame(from..from + 10);
            let now = full();
            started_over |= now < before;
            before = now;
        }
        assert!(started_over);
    }
}
