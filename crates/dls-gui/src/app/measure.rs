//! `digilogisim --measure`: how fast the editor simulates and draws a
//! circuit, without a window.

use std::path::Path;
use std::time::{Duration, Instant};

use eframe::egui;

use super::EditorApp;

/// Frames drawn before measuring, while the circuit is fitted into view and
/// windows find their sizes.
const SETTLING: usize = 5;

/// Frames drawn to measure drawing alone.
const DRAWN: u32 = 60;

/// What [`measure`] found.
pub struct Measured {
    /// Simulated time per real time, drawing frames in between.
    pub speed: f64,
    /// The time to draw a frame while the circuit is paused.
    pub frame: Duration,
    /// Frames shown per second while it ran.
    pub rate: f64,
}

/// Runs the circuit in `file` for `time` as the editor's Run does, each
/// frame simulating for as long as it may and then drawing, and measures
/// it. The frames are the editor's own, up to the triangles a graphics
/// card would be given; there is no sound. With `panel` they show the
/// front panel. With `refresh`, the time between two refreshes of a screen,
/// each frame waits for the next one, as in a window.
pub fn measure(
    file: &Path,
    time: Duration,
    panel: bool,
    refresh: Option<Duration>,
) -> Result<Measured, String> {
    let ctx = egui::Context::default();
    // On the heap, as in the window. On the stack, each build would have it
    // at one distance from the simulator's own variables, and a bad one costs
    // a few percent; here the distance is another at each start.
    let mut app = Box::new(EditorApp::for_tests());
    app.audio_failed = true;
    app.theme.apply(&ctx);
    app.open_path(file);
    if app.path.is_none() {
        return Err(app
            .status
            .map_or_else(|| format!("could not open {}", file.display()), |(text, _)| text));
    }
    if panel {
        app.toggle_panel();
    }
    app.fit_on_next_frame();
    let start = Instant::now();
    let frame = |app: &mut EditorApp| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0))),
            time: Some(start.elapsed().as_secs_f64()),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| app.frame(ui));
        // There is no graphics card to give them to.
        out.textures_delta.clear();
        ctx.tessellate(out.shapes, out.pixels_per_point).len()
    };
    for _ in 0..SETTLING {
        frame(&mut app);
    }
    let drawing = Instant::now();
    for _ in 0..DRAWN {
        frame(&mut app);
    }
    let drawn = drawing.elapsed() / DRAWN;
    // More than any circuit keeps up with, so that every frame simulates
    // for as long as it may.
    app.session.speed = 1000 * dls_core::SEC;
    app.session.running = true;
    let (running, from) = (Instant::now(), app.session.now().unwrap_or(0));
    let (mut last, mut frames) = (None, 0u32);
    while app.session.running && running.elapsed() < time {
        let began = Instant::now();
        if let (Some((started, work)), Some(refresh)) = (last, refresh) {
            app.session.fit_frame(work, began - started, refresh);
        }
        frame(&mut app);
        last = Some((began, began.elapsed()));
        frames += 1;
        if let Some(refresh) = refresh {
            let now = running.elapsed().as_secs_f64();
            let next = refresh.mul_f64((now / refresh.as_secs_f64()).ceil());
            std::thread::sleep(next.saturating_sub(running.elapsed()));
        }
    }
    if !app.session.running {
        return Err(app.status.map_or_else(|| "the run stopped".into(), |(text, _)| text));
    }
    let simulated = app.session.now().unwrap_or(0) - from;
    let speed = simulated as f64 / dls_core::SEC as f64 / running.elapsed().as_secs_f64();
    let rate = f64::from(frames) / running.elapsed().as_secs_f64();
    Ok(Measured { speed, frame: drawn, rate })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measures_an_example_and_reports_a_missing_file() {
        let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
        for panel in [false, true] {
            let found =
                measure(&examples.join("sap1/sap1.ron"), Duration::from_millis(50), panel, None).unwrap();
            assert!(found.speed > 0.0 && found.frame > Duration::ZERO);
        }
        let refresh = Some(Duration::from_millis(16));
        measure(&examples.join("sap1/sap1.ron"), Duration::from_millis(50), false, refresh).unwrap();
        assert!(measure(&examples.join("missing.ron"), Duration::ZERO, false, None).is_err());
    }

    /// What was kept from the frame before gives the picture that drawing
    /// all of it anew does, whatever happened in between.
    #[test]
    fn kept_triangles_are_those_drawn_anew() {
        let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
        for file in ["counter.ron", "sap1/sap1.ron", "altair8800/altair8800.ron", "two_clocks.ron"] {
            let ctx = egui::Context::default();
            let mut app = Box::new(EditorApp::for_tests());
            app.theme.apply(&ctx);
            app.open_path(&examples.join(file));
            app.fit_on_next_frame();
            let mut time = 0.0;
            let mut frame = |app: &mut EditorApp, pointer: Option<egui::Pos2>| {
                time += 0.1;
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0))),
                    time: Some(time),
                    events: pointer.map(egui::Event::PointerMoved).into_iter().collect(),
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| app.frame(ui));
                out.textures_delta.clear();
                // The canvas alone: buttons fade and tooltips come with time.
                let canvas = app.canvas_rect;
                ctx.tessellate(out.shapes, out.pixels_per_point)
                    .into_iter()
                    .filter(|p| p.clip_rect == canvas)
                    .filter_map(|p| match p.primitive {
                        egui::epaint::Primitive::Mesh(m) => Some((m.indices, m.vertices)),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            };
            for _ in 0..SETTLING {
                frame(&mut app, None);
            }
            let names: Vec<String> = app.doc.file().parts.keys().cloned().collect();
            let mut kept_any = false;
            for turn in 0..14 {
                match turn {
                    2 => app.select_these(names.iter().take(2).cloned()),
                    4 => app.edit.net = app.doc.file().nets.keys().next().cloned(),
                    5 => app.view.offset.x += 7.5,
                    6 => app.view.scale *= 1.3,
                    7 => app.toggle_panel(),
                    9 => app.toggle_panel(),
                    10 => app.undo(),
                    11 => app.theme = crate::theme::ThemeChoice::HighContrastLight,
                    _ => _ = app.run_for(300 * dls_core::NS),
                }
                // Over a pin now and then.
                let pin = app
                    .doc
                    .placed(&names[turn % names.len()])
                    .and_then(|p| p.symbol.pins.first().map(|pin| app.screen_pos(p.pos + pin.offset)));
                frame(&mut app, pin);
                let kept = frame(&mut app, pin);
                kept_any |= app.drawn.fresh == 0;
                app.drawn = Default::default();
                let anew = frame(&mut app, pin);
                assert!(app.drawn.fresh > 0);
                assert!(kept == anew, "{file}, turn {turn}");
            }
            assert!(kept_any, "{file}: nothing was ever kept");
        }
    }
}
