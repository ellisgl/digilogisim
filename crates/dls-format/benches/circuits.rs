//! Whole-circuit benchmarks: example machines run for a stretch of
//! simulated time. Run with `cargo bench -p dls-format`.
//!
//! Each runs twice: in the simulator as `dls run` and the editor run it,
//! then with its gates compiled (`dls-compile`'s plan): its plain gates,
//! and its combinational parts that need no timers, sorted into one
//! four-state block computed in order with no delay, inside a simulator
//! that runs the other parts as usual. `dls compile --four-state` builds
//! the block as Rust code; here it is interpreted. A gate in the block is
//! not an event, so compare the two by real-time speed, not events a
//! second.
//!
//! Set `DLS_BENCH_SCALE` (default 1.0) to shrink or grow the runs.

use std::path::Path;
use std::time::Instant;

use dls_core::{MS, NullObserver, Simulator};
use dls_format::CircuitFile;

fn scale() -> f64 {
    std::env::var("DLS_BENCH_SCALE").ok().and_then(|s| s.parse().ok()).unwrap_or(1.0)
}

/// How a machine is run.
#[derive(Clone, Copy)]
enum Mode {
    Simulator,
    Compiled,
}

/// Runs `file` for `ms` milliseconds of simulated time and prints how fast
/// that was compared with real time.
fn run(file: &str, ms: f64, mode: Mode) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(file);
    let mut circuit = CircuitFile::load(&path).expect("example loads");
    circuit.resolve_subcircuits();
    let started = Instant::now();
    let mut sim = match mode {
        Mode::Simulator => Simulator::new(circuit.build().expect("example builds")),
        Mode::Compiled => {
            let netlist = circuit.netlist().expect("example flattens");
            dls_compile::plan(netlist).expect("example compiles").simulator()
        }
    };
    let build = started.elapsed();
    let simulated = ((ms * scale()) * MS as f64) as u64;
    let started = Instant::now();
    sim.run_for(simulated, &mut NullObserver).expect("example runs");
    let wall = started.elapsed().as_secs_f64();
    let s = sim.stats();
    let how = match mode {
        Mode::Simulator => "simulator",
        Mode::Compiled => "compiled",
    };
    println!(
        "{file:<32} {how:<9} {:>5} parts  build {:>6.1} ms  run {:>7.1} ms for {:>6.2} ms simulated  \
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
    for (file, ms) in [
        ("examples/sap1/computer.ron", 200.0),
        ("examples/micro6502/computer.ron", 100.0),
        ("examples/ttl8/computer.ron", 20.0),
    ] {
        run(file, ms, Mode::Simulator);
        run(file, ms, Mode::Compiled);
    }
}
