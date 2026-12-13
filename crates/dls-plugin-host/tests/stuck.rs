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

#[test]
fn a_part_that_loops_forever_is_stopped() {
    let (mut part, mut host) = stuck("loop");
    host.set_input(0, Value::bit(Logic::One));
    let start = Instant::now();
    // It is stopped, and drives X from then on.
    assert_eq!(host.evaluate(part.as_mut(), 10, false), [(1, Value::x(1))]);
    assert!(start.elapsed().as_secs() < 60, "stopped after {:?}", start.elapsed());
    host.set_input(0, Value::bit(Logic::Zero));
    assert_eq!(host.evaluate(part.as_mut(), 20, false), []);
}
