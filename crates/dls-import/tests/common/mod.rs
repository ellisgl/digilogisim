//! Imports circuits written by tests, and runs what comes of them.

use std::path::{Path, PathBuf};

use dls_format::{CircuitFile, PartKind, Step, TestCase};
use dls_import::{Imported, import};

pub fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("imports").join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Imports the first of these files, writes what comes of it and loads
/// that.
pub fn bring(test: &str, files: &[(&str, String)]) -> (Imported, CircuitFile) {
    let dir = scratch(test);
    for (name, text) in files {
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let imported = import(&dir.join(files[0].0), &[]).unwrap();
    for (name, file) in &imported.files {
        let path = dir.join("out").join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, file.to_ron()).unwrap();
    }
    let circuit = CircuitFile::load(dir.join("out").join(&imported.main)).unwrap();
    (imported, circuit)
}

pub fn table(circuit: &CircuitFile, inputs: &str, outputs: &str, rows: &[&str]) {
    let words = |t: &str| t.split_whitespace().map(String::from).collect();
    let report = circuit.run_test(&TestCase::Table {
        name: circuit.name.clone(),
        inputs: words(inputs),
        outputs: words(outputs),
        rows: rows.iter().map(|r| r.to_string()).collect(),
    });
    assert!(report.passed(), "{report}\n{}", circuit.to_ron());
}

/// Steps such as `D=1`, `^C` for a pulse and `Q?1` for what Q should be.
pub fn script(circuit: &CircuitFile, steps: &str) {
    let one = |name: &str, value: &str| [(name.to_string(), value.to_string())].into();
    let step = |s: &str| {
        if let Some(clock) = s.strip_prefix('^') {
            Step::Pulse(clock.into())
        } else if let Some((name, value)) = s.split_once('=') {
            Step::Set(one(name, value))
        } else {
            let (name, value) = s.split_once('?').unwrap();
            Step::Expect(one(name, value))
        }
    };
    let steps = steps.split_whitespace().map(step).collect();
    let report = circuit.run_test(&TestCase::Script { name: circuit.name.clone(), steps });
    assert!(report.passed(), "{report}\n{}", circuit.to_ron());
}

/// The kinds of the parts, but for its ports.
pub fn kinds(circuit: &CircuitFile) -> Vec<&PartKind> {
    circuit.parts.values().map(|p| &p.kind).filter(|k| !matches!(k, PartKind::Port { .. })).collect()
}
