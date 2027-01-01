//! Pictures of a circuit to print or share: SVG, PNG and PDF.
//!
//! The circuit is drawn as on screen, by the same code, into a picture
//! with no window: egui gives back the shapes it would have painted, and
//! [`svg`] writes them out. PNG and PDF are made from the SVG, with the
//! editor's own fonts, so they look the same on every computer.

use eframe::egui::{self, Color32, Pos2, Rect, Shape, Stroke, Vec2, epaint};
use std::fmt::Write;

/// A picture's file type.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Format {
    #[default]
    Svg,
    Png,
    Pdf,
}

impl Format {
    pub const ALL: [Format; 3] = [Format::Svg, Format::Png, Format::Pdf];

    pub fn extension(self) -> &'static str {
        match self {
            Format::Svg => "svg",
            Format::Png => "png",
            Format::Pdf => "pdf",
        }
    }

    pub fn mime(self) -> &'static str {
        match self {
            Format::Svg => "image/svg+xml",
            Format::Png => "image/png",
            Format::Pdf => "application/pdf",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Format::Svg => "SVG (scales to any size)",
            Format::Png => "PNG (an image)",
            Format::Pdf => "PDF (to print)",
        }
    }
}

/// The largest picture, in pixels each way.
pub const MAX_SIDE: f32 = 16_000.0;

/// Paints with `paint` onto a picture of `size` pixels, with no window,
/// and returns the shapes painted.
pub fn shapes(size: Vec2, paint: impl FnOnce(&egui::Painter)) -> Vec<Shape> {
    let ctx = egui::Context::default();
    let input =
        egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)), ..Default::default() };
    let mut paint = Some(paint);
    let mut output = ctx.run_pass(input, |ctx| {
        if let Some(paint) = paint.take() {
            let painter = ctx.layer_painter(egui::LayerId::background());
            paint(&painter);
        }
    });
    // No window to upload the font texture to.
    output.textures_delta.clear();
    output.shapes.into_iter().map(|clipped| clipped.shape).collect()
}

/// The shapes as an SVG document of `size` pixels.
pub fn svg(shapes: &[Shape], size: Vec2) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">"#,
        w = num(size.x),
        h = num(size.y)
    );
    for shape in shapes {
        write_shape(&mut out, shape);
    }
    out.push_str("</svg>\n");
    out
}

/// A number for SVG: two decimals at most.
fn num(v: f32) -> String {
    let s = format!("{v:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

/// ` fill="#rrggbb"` (and its opacity), or ` fill="none"`.
fn paint_attr(name: &str, color: Color32) -> String {
    if color.a() == 0 {
        return format!(r#" {name}="none""#);
    }
    let [r, g, b, a] = color.to_srgba_unmultiplied();
    let mut s = format!(r##" {name}="#{r:02x}{g:02x}{b:02x}""##);
    if a < 255 {
        let _ = write!(s, r#" {name}-opacity="{}""#, num(a as f32 / 255.0));
    }
    s
}

fn stroke_attr(stroke: Stroke) -> String {
    if stroke.width <= 0.0 || stroke.color.a() == 0 {
        return r#" stroke="none""#.into();
    }
    format!(r#"{} stroke-width="{}""#, paint_attr("stroke", stroke.color), num(stroke.width))
}

fn points(pts: &[Pos2]) -> String {
    pts.iter().map(|p| format!("{},{}", num(p.x), num(p.y))).collect::<Vec<_>>().join(" ")
}

fn write_shape(out: &mut String, shape: &Shape) {
    match shape {
        Shape::Vec(shapes) => shapes.iter().for_each(|s| write_shape(out, s)),
        Shape::Circle(c) => {
            let _ = writeln!(
                out,
                r#"<circle cx="{}" cy="{}" r="{}"{}{}/>"#,
                num(c.center.x),
                num(c.center.y),
                num(c.radius),
                paint_attr("fill", c.fill),
                stroke_attr(c.stroke)
            );
        }
        Shape::Ellipse(e) => {
            let _ = writeln!(
                out,
                r#"<ellipse cx="{}" cy="{}" rx="{}" ry="{}"{}{}/>"#,
                num(e.center.x),
                num(e.center.y),
                num(e.radius.x),
                num(e.radius.y),
                paint_attr("fill", e.fill),
                stroke_attr(e.stroke)
            );
        }
        Shape::LineSegment { points: [a, b], stroke } => {
            let _ = writeln!(
                out,
                r#"<line x1="{}" y1="{}" x2="{}" y2="{}"{} stroke-linecap="round"/>"#,
                num(a.x),
                num(a.y),
                num(b.x),
                num(b.y),
                stroke_attr(*stroke)
            );
        }
        Shape::Path(p) => {
            let stroke = match &p.stroke.color {
                epaint::ColorMode::Solid(c) => Stroke::new(p.stroke.width, *c),
                _ => Stroke::NONE,
            };
            let (tag, fill) = if p.closed { ("polygon", p.fill) } else { ("polyline", Color32::TRANSPARENT) };
            let _ = writeln!(
                out,
                r#"<{tag} points="{}"{}{} stroke-linejoin="round" stroke-linecap="round"/>"#,
                points(&p.points),
                paint_attr("fill", fill),
                stroke_attr(stroke)
            );
        }
        Shape::Rect(r) => {
            let radius = r.corner_radius.nw as f32;
            let rect_tag = |rect: Rect, fill: Color32, stroke: Stroke| {
                format!(
                    r#"<rect x="{}" y="{}" width="{}" height="{}" rx="{}"{}{}/>"#,
                    num(rect.min.x),
                    num(rect.min.y),
                    num(rect.width()),
                    num(rect.height()),
                    num(radius),
                    paint_attr("fill", fill),
                    stroke_attr(stroke)
                )
            };
            if r.fill.a() > 0 {
                let _ = writeln!(out, "{}", rect_tag(r.rect, r.fill, Stroke::NONE));
            }
            if r.stroke.width > 0.0 && r.stroke.color.a() > 0 {
                // SVG strokes are centered on the edge.
                let half = r.stroke.width / 2.0;
                let edge = match r.stroke_kind {
                    egui::StrokeKind::Inside => r.rect.shrink(half),
                    egui::StrokeKind::Middle => r.rect,
                    egui::StrokeKind::Outside => r.rect.expand(half),
                };
                let _ = writeln!(out, "{}", rect_tag(edge, Color32::TRANSPARENT, r.stroke));
            }
        }
        Shape::Text(t) => write_text(out, t),
        Shape::QuadraticBezier(q) => {
            let [a, b, c] = q.points;
            let _ = writeln!(
                out,
                r#"<path d="M{} {} Q{} {} {} {}{}"{}{}/>"#,
                num(a.x),
                num(a.y),
                num(b.x),
                num(b.y),
                num(c.x),
                num(c.y),
                if q.closed { " Z" } else { "" },
                paint_attr("fill", if q.closed { q.fill } else { Color32::TRANSPARENT }),
                stroke_attr(match &q.stroke.color {
                    epaint::ColorMode::Solid(c) => Stroke::new(q.stroke.width, *c),
                    _ => Stroke::NONE,
                })
            );
        }
        Shape::CubicBezier(q) => {
            let [a, b, c, d] = q.points;
            let _ = writeln!(
                out,
                r#"<path d="M{} {} C{} {} {} {} {} {}{}"{}{}/>"#,
                num(a.x),
                num(a.y),
                num(b.x),
                num(b.y),
                num(c.x),
                num(c.y),
                num(d.x),
                num(d.y),
                if q.closed { " Z" } else { "" },
                paint_attr("fill", if q.closed { q.fill } else { Color32::TRANSPARENT }),
                stroke_attr(match &q.stroke.color {
                    epaint::ColorMode::Solid(c) => Stroke::new(q.stroke.width, *c),
                    _ => Stroke::NONE,
                })
            );
        }
        Shape::Mesh(mesh) => {
            for tri in mesh.indices.as_chunks::<3>().0 {
                let v = |i: u32| &mesh.vertices[i as usize];
                let pts = [v(tri[0]).pos, v(tri[1]).pos, v(tri[2]).pos];
                let _ = writeln!(
                    out,
                    r#"<polygon points="{}"{}/>"#,
                    points(&pts),
                    paint_attr("fill", v(tri[0]).color)
                );
            }
        }
        Shape::Noop | Shape::Band(_) | Shape::Callback(_) | Shape::Clear(_) => {}
    }
}

/// Text, a row at a time from where egui placed its first glyph; the
/// font is the same, so the rest falls where egui put it.
fn write_text(out: &mut String, t: &epaint::TextShape) {
    let galley = &t.galley;
    let Some(format) = galley.job.sections.first().map(|s| &s.format) else { return };
    let color = t.override_text_color.unwrap_or(if format.color == Color32::PLACEHOLDER {
        t.fallback_color
    } else {
        format.color
    });
    let family = match format.font_id.family {
        egui::FontFamily::Monospace => "monospace",
        _ => "sans-serif",
    };
    let rotate = if t.angle != 0.0 {
        format!(r#" transform="rotate({} {} {})""#, num(t.angle.to_degrees()), num(t.pos.x), num(t.pos.y))
    } else {
        String::new()
    };
    for row in &galley.rows {
        let glyphs: Vec<_> = row.row.glyphs.iter().filter(|g| !g.chr.is_control()).collect();
        let Some(first) = glyphs.first() else { continue };
        let at = |g: &epaint::text::Glyph| t.pos + row.pos.to_vec2() + g.pos.to_vec2();
        let text: String = glyphs
            .iter()
            .map(|g| match g.chr {
                '<' => "&lt;".to_string(),
                '>' => "&gt;".to_string(),
                '&' => "&amp;".to_string(),
                c => c.to_string(),
            })
            .collect();
        let _ = writeln!(
            out,
            r#"<text x="{}" y="{}" font-family="{family}" font-size="{}"{}{rotate} xml:space="preserve">{text}</text>"#,
            num(at(first).x),
            num(at(first).y),
            num(format.font_id.size),
            paint_attr("fill", color),
        );
    }
}

/// Reads an SVG with the editor's fonts as sans-serif and monospace.
fn tree(svg: &str) -> Result<svg2pdf::usvg::Tree, String> {
    use svg2pdf::usvg;
    let mut options = usvg::Options::default();
    let db = options.fontdb_mut();
    let fonts = egui::FontDefinitions::default();
    let family_of = |db: &mut usvg::fontdb::Database, name: &str| {
        let data = fonts.font_data.get(name)?;
        let before = db.len();
        db.load_font_data((*data.font).as_ref().to_vec());
        db.faces().nth(before).and_then(|f| f.families.first()).map(|(family, _)| family.clone())
    };
    let first = |family| fonts.families.get(&family).and_then(|names| names.first()).cloned();
    if let Some(family) = first(egui::FontFamily::Proportional).and_then(|n| family_of(db, &n)) {
        db.set_sans_serif_family(family);
    }
    if let Some(family) = first(egui::FontFamily::Monospace).and_then(|n| family_of(db, &n)) {
        db.set_monospace_family(family);
    }
    usvg::Tree::from_str(svg, &options).map_err(|e| e.to_string())
}

/// The SVG as a PNG image.
pub fn png(svg: &str) -> Result<Vec<u8>, String> {
    let tree = tree(svg)?;
    let size = tree.size().to_int_size();
    let mut pixmap =
        resvg::tiny_skia::Pixmap::new(size.width(), size.height()).ok_or("the picture is too big")?;
    resvg::render(&tree, resvg::tiny_skia::Transform::identity(), &mut pixmap.as_mut());
    pixmap.encode_png().map_err(|e| e.to_string())
}

/// The SVG as a one-page PDF, a pixel to a point.
pub fn pdf(svg: &str) -> Result<Vec<u8>, String> {
    let tree = tree(svg)?;
    svg2pdf::to_pdf(&tree, svg2pdf::ConversionOptions::default(), svg2pdf::PageOptions::default())
        .map_err(|e| format!("{e:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shapes_become_svg_png_and_pdf() {
        let size = Vec2::new(120.0, 60.0);
        let shapes = shapes(size, |p| {
            p.rect_filled(Rect::from_min_size(Pos2::ZERO, size), 0.0, Color32::WHITE);
            p.line_segment([Pos2::new(10.0, 10.0), Pos2::new(110.0, 10.0)], Stroke::new(2.0, Color32::BLACK));
            p.circle_filled(Pos2::new(20.0, 40.0), 5.0, Color32::from_rgb(0xff, 0, 0));
            p.text(
                Pos2::new(40.0, 40.0),
                egui::Align2::LEFT_CENTER,
                "a<b",
                egui::FontId::proportional(14.0),
                Color32::BLACK,
            );
            p.text(
                Pos2::new(80.0, 40.0),
                egui::Align2::LEFT_CENTER,
                "cd",
                egui::FontId::monospace(14.0),
                Color32::BLACK,
            );
        });
        let svg = svg(&shapes, size);
        assert!(svg.contains(r#"font-family="sans-serif""#), "{svg}");
        assert!(svg.starts_with("<svg"), "{svg}");
        assert!(
            svg.contains(
                r##"<rect x="0" y="0" width="120" height="60" rx="0" fill="#ffffff" stroke="none"/>"##
            ),
            "{svg}"
        );
        assert!(
            svg.contains(r##"<line x1="10" y1="10" x2="110" y2="10" stroke="#000000" stroke-width="2""##),
            "{svg}"
        );
        assert!(svg.contains(r##"<circle cx="20" cy="40" r="5" fill="#ff0000""##), "{svg}");
        assert!(svg.contains("a&lt;b</text>"), "{svg}");
        assert!(svg.contains(r#"font-family="monospace""#), "{svg}");

        let png = png(&svg).unwrap();
        assert_eq!(&png[1..4], b"PNG");
        // The text was drawn: dark pixels right of the dot.
        let image = resvg::tiny_skia::Pixmap::decode_png(&png).unwrap();
        let dark = (40..70)
            .flat_map(|x| (30..50).map(move |y| (x, y)))
            .filter(|&(x, y)| image.pixel(x, y).is_some_and(|p| p.red() < 100))
            .count();
        assert!(dark > 10, "{dark} dark pixels where the text is");

        let pdf = pdf(&svg).unwrap();
        assert!(pdf.starts_with(b"%PDF"));
    }
}
