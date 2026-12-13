//! The editor with a plugin loaded as a WASM module.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, MutexGuard};

use dls_core::{Logic, Value};
use dls_gui::app::EditorApp;
use eframe::egui::{Event, Modifiers, PointerButton, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

/// The plugin host's test parts, built as a module.
fn module() -> PathBuf {
    let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("plugin-modules");
    let status = Command::new(env!("CARGO"))
        .args(["build", "-q", "-p", "test-parts", "--target", "wasm32-unknown-unknown", "--features", "wasm"])
        .arg("--target-dir")
        .arg(&target)
        .status()
        .expect("cargo runs");
    assert!(status.success(), "the test parts build as a module");
    target.join("wasm32-unknown-unknown/debug/test_parts.wasm")
}

/// An editor with the test parts' plugin loaded, and the plugin to
/// itself: a test that stops the plugin stops it for them all.
fn editor() -> (Harness<'static, EditorApp>, MutexGuard<'static, ()>) {
    static PLUGIN: Mutex<()> = Mutex::new(());
    let alone = PLUGIN.lock().unwrap_or_else(|e| e.into_inner());
    let mut h = Harness::builder()
        .with_size([1000.0, 700.0])
        .build_ui_state(|ui, app: &mut EditorApp| app.frame(ui), EditorApp::for_tests());
    h.run();
    h.state_mut().load_plugin_path(&module());
    (h, alone)
}

/// A circuit with a `stuck` chip whose `go` is `go`.
fn circuit(go: u8) -> String {
    format!(
        r#"Circuit(
            format_version: 3,
            name: "stuck",
            nets: {{ "go": 1, "q": 1 }},
            parts: {{
                "go": (kind: Constant(width: 1, value: "{go}"), pins: {{ "out": "go" }}),
                "stuck": (kind: Chip(name: "stuck"), pins: {{ "go": "go", "q": "q" }}),
            }},
        )"#
    )
}

#[test]
fn a_part_that_never_returns_is_stopped_and_said() {
    let (mut h, _alone) = editor();
    h.state_mut().open_text("fine.ron", &circuit(0));
    h.run();
    assert_eq!(h.state().net_value("q"), Some(Value::bit(Logic::Zero)));

    // The part never returns: the editor goes on, and says so.
    h.state_mut().open_text("stuck.ron", &circuit(1));
    h.run();
    assert_eq!(h.state().net_value("q"), Some(Value::x(1)));
    h.get_by_label_contains("A plugin's part failed: stuck: the plugin was stopped");

    // The next circuit built has the plugin again.
    h.state_mut().open_text("fine.ron", &circuit(0));
    h.run();
    assert_eq!(h.state().net_value("q"), Some(Value::bit(Logic::Zero)));
}

#[test]
fn a_plugins_part_shows_its_picture_and_takes_typing() {
    let (mut h, _alone) = editor();
    h.state_mut().open_text(
        "console.ron",
        r#"Circuit(
            format_version: 3,
            name: "console",
            nets: { "d": 4, "q": 8 },
            parts: {
                "five": (kind: Constant(width: 4, value: "5"), pins: { "out": "d" }),
                "console": (kind: Chip(name: "console", params: { "width": "4" }), pins: { "d": "d", "q": "q" }),
            },
        )"#,
    );
    h.run();
    assert_eq!(h.state().net_value("q"), Some(Value::from_u64(8, 0)));
    // Its picture has a window, as a screen built in has; a click on the
    // picture, above the hint, takes the typing.
    h.get_by_label("Screen: console");
    let hint = h.get_by_label("Click the picture to type on the circuit's keyboard.").rect();
    let at = hint.left_top() + vec2(40.0, -40.0);
    for pressed in [true, false] {
        h.event(Event::PointerMoved(at));
        h.event(Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        h.step();
    }
    h.run();
    h.get_by_label("Typing goes to the circuit's keyboard. Click elsewhere to stop.");
    h.event(Event::Text("k".into()));
    h.run();
    h.state_mut().run_for(dls_core::US).unwrap();
    h.run();
    assert_eq!(h.state().net_value("q"), Some(Value::from_u64(8, b'k'.into())));
}
