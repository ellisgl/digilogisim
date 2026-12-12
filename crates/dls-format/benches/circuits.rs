//! Whole-circuit benchmarks: example machines run for a stretch of
//! simulated time. Run with `cargo bench -p dls-format`.
//!
//! Set `DLS_BENCH_SCALE` (default 1.0) to shrink or grow the runs.

use std::path::Path;
use std::time::Instant;

use dls_core::{MS, NullObserver, Simulator};
use dls_format::CircuitFile;

fn scale() -> f64 {
    std::env::var("DLS_BENCH_SCALE").ok().and_then(|s| s.parse().ok()).unwrap_or(1.0)
}

/// Runs `file` for `ms` milliseconds of simulated time and prints how fast
/// that was compared with real time.
fn run(file: &str, ms: f64) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(file);
    let mut circuit = CircuitFile::load(&path).expect("example loads");
    circuit.resolve_subcircuits();
    let started = Instant::now();
    let mut sim = Simulator::new(circuit.build().expect("example builds"));
    let build = started.elapsed();
    let simulated = ((ms * scale()) * MS as f64) as u64;
    let started = Instant::now();
    sim.run_for(simulated, &mut NullObserver).expect("example runs");
    let wall = started.elapsed().as_secs_f64();
    let s = sim.stats();
    println!(
        "{file:<28} {:>5} parts  build {:>6.1} ms  run {:>7.1} ms for {:>6.2} ms simulated  \
         {:>5.2}x real time  {:>6.2} M events/s",
        sim.part_count(),
        build.as_secs_f64() * 1e3,
        wall * 1e3,
        simulated as f64 / MS as f64,
        simulated as f64 / 1e12 / wall,
        s.events as f64 / wall / 1e6,
    );
}

fn main() {
    println!("DLS_BENCH_SCALE = {}", scale());
    run("examples/sap1/computer.ron", 20.0);
    run("examples/micro6502/computer.ron", 100.0);
    run("examples/ttl8/computer.ron", 20.0);
}
