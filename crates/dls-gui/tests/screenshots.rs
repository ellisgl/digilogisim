//! Renders the editor offscreen to PNG files for visual review.
//!
//! Needs a GPU (or a software Vulkan/GL driver), so it is ignored by
//! default. Run with:
//!
//!     DLS_SCREENSHOT_DIR=/some/dir cargo test -p dls-gui --test screenshots -- --ignored

use std::path::PathBuf;

use dls_gui::app::EditorApp;
use egui_kittest::Harness;

fn example(name: &str) -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples")).join(name)
}

fn shoot(name: &str, mut app: EditorApp, setup: impl FnOnce(&mut Harness<'_, EditorApp>)) {
    let mut harness = Harness::builder().with_size([1100.0, 700.0]).wgpu().build_ui_state(
        |ui, app: &mut EditorApp| app.frame(ui),
        {
            app.fit_on_next_frame();
            app
        },
    );
    harness.run();
    setup(&mut harness);
    harness.run();
    let image = harness.render().expect("render");
    let dir = std::env::var_os("DLS_SCREENSHOT_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let path = dir.join(format!("{name}.png"));
    image.save(&path).expect("save png");
    eprintln!("wrote {}", path.display());
}

#[test]
#[ignore = "needs a GPU; run explicitly for visual review"]
fn screenshots() {
    for ex in ["counter.ron", "two_clocks.ron", "tristate_bus.ron", "half_adder.ron"] {
        let mut app = EditorApp::for_tests();
        app.open_path(&example(ex));
        shoot(ex.trim_end_matches(".ron"), app, |_| {});
    }
    // The counter after running for a while.
    let mut app = EditorApp::for_tests();
    app.open_path(&example("counter.ron"));
    shoot("counter_running", app, |h| {
        for _ in 0..5 {
            h.key_press(eframe::egui::Key::Period);
            h.run();
        }
    });
    // A selected part, with the properties panel filled in.
    let mut app = EditorApp::for_tests();
    app.open_path(&example("counter.ron"));
    shoot("counter_selected", app, |h| {
        h.key_press(eframe::egui::Key::CloseBracket);
        h.key_press(eframe::egui::Key::CloseBracket);
    });
}
