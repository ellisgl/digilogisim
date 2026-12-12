//! The example plugin, built as a WASM module and loaded, runs as it does
//! built in.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use dls_core::sim::host::PartHost;
use dls_core::{Component, Logic, Value};
use dls_parts::library;

/// The LFSR example built as a module, once for all the tests.
fn module() -> &'static Path {
    static MODULE: OnceLock<PathBuf> = OnceLock::new();
    MODULE.get_or_init(|| {
        let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("plugin-modules");
        let status = Command::new(env!("CARGO"))
            .args([
                "build",
                "-q",
                "-p",
                "lfsr-noise",
                "--target",
                "wasm32-unknown-unknown",
                "--features",
                "wasm",
            ])
            .arg("--target-dir")
            .arg(&target)
            .status()
            .expect("cargo runs");
        assert!(
            status.success(),
            "the LFSR plugin builds as a module (rustup target add wasm32-unknown-unknown)"
        );
        target.join("wasm32-unknown-unknown/debug/lfsr_noise.wasm")
    })
}

fn loaded() -> &'static library::Plugin {
    dls_plugin_host::load_file(module()).unwrap()
}

#[test]
fn a_module_installs_its_chips() {
    let plugin = loaded();
    assert!(plugin.loaded);
    assert_eq!((plugin.package, plugin.krate, plugin.version), ("lfsr-noise", "lfsr_noise", "0.1.0"));
    assert_eq!(plugin.path, module().display().to_string());
    let chip = library::chip("LFSR").unwrap();
    assert!(std::ptr::eq(library::plugin_of(chip).unwrap(), plugin));
    assert_eq!(chip.category, "Sound");
    let params: Vec<_> = chip.params.iter().map(|p| (p.name, p.default)).collect();
    assert_eq!(params, [("width", "15"), ("taps", "0 1"), ("seed", "1")]);
    // Loading it again gives the same plugin.
    assert!(std::ptr::eq(loaded(), plugin));
}

#[test]
fn the_example_circuit_passes_its_tests_with_the_module() {
    loaded();
    let file = dls_format::CircuitFile::load(Path::new(lfsr_noise::PLUGIN.path).join("noise.ron")).unwrap();
    let reports = file.run_tests();
    assert_eq!(reports.len(), 2);
    for report in reports {
        assert!(report.passed(), "{report}");
    }
}

/// Clocks `part` once, rising at `now`, and gives `q`.
fn step(part: &mut dyn Component, host: &mut PartHost, now: u64) -> Value {
    host.set_input(0, Value::bit(Logic::Zero));
    host.evaluate(part, now, false);
    host.set_input(0, Value::bit(Logic::One));
    let drives = host.evaluate(part, now + 1, false).to_vec();
    assert_eq!(drives.len(), 2);
    assert_eq!(host.delays(), [None, None]);
    drives[0].1.clone()
}

#[test]
fn loaded_parts_step_as_built_in_ones_and_are_copied() {
    loaded();
    let params =
        BTreeMap::from([("width".to_string(), "9".to_string()), ("taps".to_string(), "0 4".to_string())]);
    let mut part = library::chip("lfsr").unwrap().build(&params).unwrap();
    assert_eq!(part.type_name(), "lfsr");
    assert_eq!(part.default_delay(), dls_core::Delay::uniform(10 * dls_core::NS));
    assert!(part.is_sequential());
    let pins = part.pins();
    assert_eq!(
        pins.iter().map(|p| (&*p.name, p.width)).collect::<Vec<_>>(),
        [("clk", 1), ("q", 9), ("out", 1)]
    );
    let mut native = lfsr_noise::Lfsr::new(9, 0b10001, 1).unwrap();
    let mut host = PartHost::new(&pins);
    let mut native_host = PartHost::new(&pins);
    host.set_input(0, Value::bit(Logic::Zero));
    assert_eq!(host.evaluate(part.as_mut(), 0, true)[0], (1, Value::from_u64(9, 1)));
    native_host.evaluate(&mut native, 0, true);
    for t in 0..20 {
        assert_eq!(step(part.as_mut(), &mut host, 10 * t), step(&mut native, &mut native_host, 10 * t));
    }
    let mut copy = part.snapshot().unwrap();
    let ahead: Vec<_> = (0..5).map(|t| step(part.as_mut(), &mut host, 300 + 10 * t)).collect();
    let mut copy_host = PartHost::new(&pins);
    let again: Vec<_> = (0..5).map(|t| step(copy.as_mut(), &mut copy_host, 300 + 10 * t)).collect();
    assert_eq!(ahead, again);
}

#[test]
fn a_module_reports_its_errors() {
    loaded();
    let chip = library::chip("lfsr").unwrap();
    let params = BTreeMap::from([("width".to_string(), "1".to_string())]);
    assert!(chip.build(&params).err().unwrap().contains("width: 1 is not 2 to 64"));
    assert!(dls_plugin_host::load(b"nonsense", "x.wasm").err().unwrap().contains("not a WASM module"));
    let empty = b"\0asm\x01\0\0\0";
    assert!(dls_plugin_host::load(empty, "empty.wasm").err().unwrap().contains("no memory"));
    // The same plugin from somewhere else is refused.
    let bytes = std::fs::read(module()).unwrap();
    assert!(dls_plugin_host::load(&bytes, "elsewhere.wasm").err().unwrap().contains("loaded from"));
}
