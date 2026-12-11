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
