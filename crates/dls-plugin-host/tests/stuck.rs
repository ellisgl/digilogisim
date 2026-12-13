//! A part in a module that never returns is stopped.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::Instant;

use dls_core::sim::host::PartHost;
use dls_core::{Logic, Value};
use dls_parts::library;

/// The test parts built as a module, once for all the tests.
fn module() -> &'static Path {
    static MODULE: OnceLock<PathBuf> = OnceLock::new();
    MODULE.get_or_init(|| {
        let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("plugin-modules");
        let status = Command::new(env!("CARGO"))
            .args([
                "build",
                "-q",
                "-p",
                "test-parts",
                "--target",
                "wasm32-unknown-unknown",
                "--features",
                "wasm",
            ])
            .arg("--target-dir")
            .arg(&target)
            .status()
            .expect("cargo runs");
        assert!(status.success(), "the test parts build as a module");
        target.join("wasm32-unknown-unknown/debug/test_parts.wasm")
    })
}

/// A `stuck` part that never returns the way `how` says, its `go` at 0.
fn stuck(how: &str) -> (Box<dyn dls_core::Component>, PartHost) {
    dls_plugin_host::load_file(module()).unwrap();
    let params = BTreeMap::from([("how".to_string(), how.to_string())]);
    let mut part = library::chip("stuck").unwrap().build(&params).unwrap();
    let mut host = PartHost::new(&part.pins());
    host.set_input(0, Value::bit(Logic::Zero));
    assert_eq!(host.evaluate(part.as_mut(), 0, false), [(1, Value::bit(Logic::Zero))]);
    (part, host)
}

/// Sets `go` at `now`, and gives what the part drives.
fn go(part: &mut dyn dls_core::Component, host: &mut PartHost, now: u64, go: Logic) -> Vec<(u32, Value)> {
    host.set_input(0, Value::bit(go));
    host.evaluate(part, now, false).to_vec()
}

// One test, as its parts are in one module, which each of them stops.
#[test]
fn a_part_that_never_returns_is_stopped_and_its_plugin_starts_again() {
    let (mut first, mut first_host) = stuck("loop");
    let (mut second, mut second_host) = stuck("loop");
    assert_eq!(dls_plugin_host::take_errors(), [""; 0]);

    // A part that loops forever is stopped, and drives X from then on.
    let start = Instant::now();
    assert_eq!(go(first.as_mut(), &mut first_host, 10, Logic::One), [(1, Value::x(1))]);
    assert!(start.elapsed().as_secs() < 60, "stopped after {:?}", start.elapsed());
    assert_eq!(go(first.as_mut(), &mut first_host, 20, Logic::Zero), []);
    let errors = dls_plugin_host::take_errors();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].starts_with("stuck: ") && errors[0].contains("ran too long"), "{errors:?}");

    // The plugin's other parts stop with it, without saying so again.
    assert_eq!(go(second.as_mut(), &mut second_host, 20, Logic::Zero), [(1, Value::x(1))]);
    assert!(second.snapshot().is_none());
    assert_eq!(dls_plugin_host::take_errors(), [""; 0]);

    // A part built now is in the plugin started afresh; the old ones are
    // not, and dropping them does not drop it.
    let (mut third, mut third_host) = stuck("deep");
    assert_eq!(go(first.as_mut(), &mut first_host, 30, Logic::Zero), []);
    assert!(first.snapshot().is_none());
    drop((first, second));
    assert_eq!(go(third.as_mut(), &mut third_host, 30, Logic::Zero), [(1, Value::bit(Logic::Zero))]);
    let mut copy = third.snapshot().unwrap();
    assert_eq!(dls_plugin_host::take_errors(), [""; 0]);

    // A part that calls itself without end runs out of stack, and is
    // stopped too; its copy with it.
    assert_eq!(go(third.as_mut(), &mut third_host, 40, Logic::One), [(1, Value::x(1))]);
    let errors = dls_plugin_host::take_errors();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].starts_with("stuck: the plugin failed"), "{errors:?}");
    assert_eq!(go(copy.as_mut(), &mut third_host, 50, Logic::Zero), [(1, Value::x(1))]);

    // And the plugin starts again.
    let (mut fourth, mut fourth_host) = stuck("loop");
    assert_eq!(go(fourth.as_mut(), &mut fourth_host, 60, Logic::Zero), [(1, Value::bit(Logic::Zero))]);
    assert_eq!(dls_plugin_host::take_errors(), [""; 0]);
}
