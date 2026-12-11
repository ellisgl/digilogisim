//! Engine benchmarks. Run with `cargo bench -p dls-parts`.
//!
//! Set `DLS_BENCH_SCALE` (default 1.0) to shrink or grow the workloads; CI
//! uses a small scale to catch large regressions quickly.

use std::time::{Duration, Instant};

use dls_core::{Circuit, Delay, NS, NullObserver, Simulator, US, Value};
use dls_parts::{Adder, Clock, Input, Not, Register};

fn scale() -> f64 {
    std::env::var("DLS_BENCH_SCALE").ok().and_then(|s| s.parse().ok()).unwrap_or(1.0)
}

fn scaled(n: usize) -> usize {
    ((n as f64 * scale()) as usize).max(1)
}

fn report(name: &str, build: Duration, run: Duration, events: u64, evaluations: u64) {
    let secs = run.as_secs_f64();
    println!(
        "{name:<34} build {:>8.1} ms   run {:>8.1} ms   {:>7.2} M events/s   {:>7.2} M evals/s",
        build.as_secs_f64() * 1e3,
        secs * 1e3,
        events as f64 / secs / 1e6,
        evaluations as f64 / secs / 1e6,
    );
}

/// A chain of inverters; the input toggles `toggles` times and each edge
/// ripples down the whole chain.
fn inverter_chain(len: usize, toggles: usize) {
    let started = Instant::now();
    let mut c = Circuit::new("chain");
    let mut prev = c.add_net("n0", 1).unwrap();
    c.add_part("in", Box::new(Input::new(Value::zero(1))), &[("out", prev)]).unwrap();
    for i in 0..len {
        let next = c.add_net(format!("n{}", i + 1), 1).unwrap();
        let p = c.add_part(format!("inv{i}"), Box::new(Not::new(1)), &[("in", prev), ("out", next)]).unwrap();
        c.set_delay(p, Delay::uniform(NS));
        prev = next;
    }
    let mut sim = Simulator::new(c);
    let input = sim.part("in").unwrap();
    // Space toggles so each edge has fully propagated before the next.
    let gap = (len as u64 + 10) * NS;
    for t in 0..toggles {
        sim.schedule_input(input, Value::from_u64(1, (t as u64 + 1) % 2), (t as u64 + 1) * gap).unwrap();
    }
    let build = started.elapsed();

    let started = Instant::now();
    sim.run_until((toggles as u64 + 2) * gap, &mut NullObserver).unwrap();
    let run = started.elapsed();
    let s = sim.stats();
    report(&format!("inverter chain ({len} x {toggles} edges)"), build, run, s.events, s.evaluations);
}

/// A wide register + adder accumulator clocked `cycles` times:
/// acc <= acc + step, all `width` bits wide.
fn wide_accumulator(width: u32, cycles: usize) {
    let started = Instant::now();
    let mut c = Circuit::new("acc");
    let (clk, acc, next, step) = (
        c.add_net("clk", 1).unwrap(),
        c.add_net("acc", width).unwrap(),
        c.add_net("next", width).unwrap(),
        c.add_net("step", width).unwrap(),
    );
    c.add_part("clock", Box::new(Clock::with_period(US)), &[("out", clk)]).unwrap();
    c.add_part("step", Box::new(Input::new(Value::ones(width))), &[("out", step)]).unwrap();
    c.add_part("add", Box::new(Adder::new(width)), &[("a", acc), ("b", step), ("sum", next)]).unwrap();
    c.add_part(
        "reg",
        Box::new(Register::new(width, Some(Value::zero(width)))),
        &[("d", next), ("clk", clk), ("q", acc)],
    )
    .unwrap();
    let mut sim = Simulator::new(c);
    let build = started.elapsed();

    let started = Instant::now();
    sim.run_until(cycles as u64 * US, &mut NullObserver).unwrap();
    let run = started.elapsed();
    // Adding all-ones subtracts 1 each cycle.
    let expect = Value::zero(width).add(&Value::from_u64(width, cycles as u64), dls_core::Logic::Zero).0;
    let mut neg = expect.not();
    neg = neg.add(&Value::zero(width), dls_core::Logic::One).0;
    assert_eq!(sim.value(acc), &neg, "accumulator result");
    let s = sim.stats();
    report(&format!("{width}-bit accumulator ({cycles} clocks)"), build, run, s.events, s.evaluations);
}

fn main() {
    println!("DLS_BENCH_SCALE = {}", scale());
    inverter_chain(scaled(1_000_000), 4);
    inverter_chain(scaled(1_000), scaled(2_000));
    wide_accumulator(64, scaled(200_000));
    wide_accumulator(2048, scaled(200_000));
    wide_accumulator(65_536, scaled(5_000));
}
