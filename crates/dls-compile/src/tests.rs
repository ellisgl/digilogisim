use super::*;
use dls_core::{NS, NullObserver, Simulator, Time};
use dls_format::CircuitFile;

fn example(path: &str) -> CircuitFile {
    let full = format!("{}/../../examples/{path}", env!("CARGO_MANIFEST_DIR"));
    CircuitFile::load(std::path::Path::new(&full)).unwrap()
}

/// Runs `path` interactively and compiled, and compares every net at
/// `samples` times, `step` apart from `start`: the times should fall
/// between clock edges, once the gates have settled.
fn compare(path: &str, start: Time, step: Time, samples: usize) {
    let file = example(path);
    let mut sim = Simulator::new(file.build().unwrap());
    let plan = plan(file.netlist().unwrap()).unwrap();
    let names: Vec<(usize, String)> =
        plan.net_names.iter().take(file.netlist().unwrap().nets.len()).cloned().enumerate().collect();
    let mut m = plan.machine();
    let mut checked = 0;
    for k in 0..samples {
        let t = start + step * k as Time;
        sim.run_until(t, &mut NullObserver).unwrap();
        m.run_until(t);
        for (i, name) in &names {
            let Some(id) = sim.net(name) else { continue };
            assert_eq!(m.net(*i), sim.value(id), "{path}: net {name} at {t} ps");
            checked += 1;
        }
    }
    assert!(checked > 0);
}

#[test]
fn a_counter_counts_as_in_the_simulator() {
    compare("counter.ron", 450 * NS, 500 * NS, 60);
}

#[test]
fn the_sap1_computer_runs_as_in_the_simulator() {
    compare("sap1/computer.ron", 450 * NS, 500 * NS, 400);
}

#[test]
fn the_6502_computer_runs_as_in_the_simulator() {
    compare("micro6502/computer.ron", 450 * NS, 500 * NS, 4000);
}

#[test]
fn gates_are_sorted_inputs_first_and_loops_are_found() {
    let file = example("full_adder.ron");
    let p = plan(file.netlist().unwrap()).unwrap();
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    let order: Vec<&str> = p.groups.iter().flat_map(|g| g.ops.iter().map(|o| o.part.as_str())).collect();
    // Every gate comes after the gates driving its inputs.
    for g in p.groups.iter().flat_map(|g| &g.ops) {
        let at = order.iter().position(|&n| n == g.part).unwrap();
        for &net in &g.inputs {
            for h in p.groups.iter().flat_map(|g| &g.ops) {
                if h.outputs.iter().any(|&d| p.drivers[d as usize] == net) {
                    assert!(
                        order.iter().position(|&n| n == h.part).unwrap() < at,
                        "{} before {}",
                        h.part,
                        g.part
                    );
                }
            }
        }
    }
    let ring = plan(example("ring_oscillator.ron").netlist().unwrap()).unwrap();
    assert!(ring.warnings.iter().any(|w| w.contains("loop")), "{:?}", ring.warnings);
}

/// Prints how long 100 ms of each example takes both ways:
/// `cargo test --release -p dls-compile speed -- --ignored --nocapture`.
#[test]
#[ignore]
fn speed_against_the_simulator() {
    for path in ["micro6502/computer.ron", "sap1/computer.ron"] {
        let file = example(path);
        let mut sim = Simulator::new(file.build().unwrap());
        let t0 = std::time::Instant::now();
        sim.run_until(100 * dls_core::MS, &mut NullObserver).unwrap();
        let a = t0.elapsed();
        let mut m = plan(file.netlist().unwrap()).unwrap().machine();
        let t0 = std::time::Instant::now();
        m.run_until(100 * dls_core::MS);
        let b = t0.elapsed();
        eprintln!(
            "{path}: interactive {a:?}, machine {b:?} for 100 ms\n  sim {:?}\n  machine {:?}",
            sim.stats(),
            m.stats
        );
    }
}

/// Writes the 6502 computer out as a crate, builds it with cargo, runs it
/// and compares every net with the interpreter's.
#[test]
fn generated_code_builds_and_runs_as_the_interpreter() {
    let workspace = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
    let circuit = workspace.join("examples/micro6502/computer.ron");
    let file = CircuitFile::load(&circuit).unwrap();
    let dir = std::env::temp_dir().join(format!("dls-compiled-{}", std::process::id()));
    for (path, text) in emit_crate(&plan(file.netlist().unwrap()).unwrap(), &circuit, &workspace) {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    // The workspace's lock and target directory, so nothing is fetched and
    // the Digilogisim crates are not built again.
    std::fs::copy(workspace.join("Cargo.lock"), dir.join("Cargo.lock")).unwrap();
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let status = std::process::Command::new(&cargo)
        .args(["build", "--quiet", "--offline"])
        .current_dir(&dir)
        .env("CARGO_TARGET_DIR", workspace.join("target/compiled"))
        .status()
        .unwrap();
    assert!(status.success(), "the generated crate builds");
    let exe =
        workspace.join("target/compiled/debug").join(format!("micro6502{}", std::env::consts::EXE_SUFFIX));
    let out = std::process::Command::new(exe).args(["2ms", "--dump"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let dumped = String::from_utf8(out.stdout).unwrap();

    let p = plan(file.netlist().unwrap()).unwrap();
    let names = p.net_names.clone();
    let mut m = p.machine();
    m.run_until(2 * dls_core::MS);
    let expected: String = names.iter().enumerate().map(|(i, n)| format!("{n} {}\n", m.net(i))).collect();
    assert_eq!(dumped, expected);
    std::fs::remove_dir_all(&dir).ok();
}
