//! The editor with a plugin loaded as a WASM module.

use std::path::{Path, PathBuf};
use std::process::Command;

use dls_core::{Logic, Value};
use dls_gui::app::EditorApp;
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
    let mut h = Harness::builder()
        .with_size([1000.0, 700.0])
        .build_ui_state(|ui, app: &mut EditorApp| app.frame(ui), EditorApp::for_tests());
    h.run();
    h.state_mut().load_plugin_path(&module());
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
