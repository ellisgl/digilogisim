//! Engine behavior tests, using real parts.

use super::*;
use dls_core::analysis::combinational_loops;
use dls_core::{
    Circuit, DelayMode, Diagnostic, NetId, NullObserver, Observer, PartId, SimError, Simulator, US, VcdWriter,
};

/// Records every change on watched nets.
#[derive(Default)]
struct Recorder(Vec<(Time, NetId, String)>);

impl Observer for Recorder {
    fn net_changed(&mut self, time: Time, net: NetId, value: &Value) {
        self.0.push((time, net, value.to_string()));
    }
}

impl Recorder {
    fn changes(&self, net: NetId) -> Vec<(Time, &str)> {
        self.0.iter().filter(|c| c.1 == net).map(|c| (c.0, c.2.as_str())).collect()
    }
}

fn bit(b: bool) -> Value {
    Value::bit(Logic::from(b))
}

/// `in` -> inverter -> `out`, with a given delay.
fn inverter(delay: Delay) -> Simulator {
    let mut c = Circuit::new("inv");
    let a = c.add_net("a", 1).unwrap();
    let y = c.add_net("y", 1).unwrap();
    c.add_part("in", Box::new(Input::new(bit(false))), &[("out", a)]).unwrap();
    let inv = c.add_part("inv", Box::new(Not::new(1)), &[("in", a), ("out", y)]).unwrap();
    c.set_delay(inv, delay);
    let mut sim = Simulator::new(c);
    let y = sim.net("y").unwrap();
    sim.watch(y);
    sim
}

#[test]
fn inverter_output_changes_after_its_delay() {
    let mut sim = inverter(Delay::uniform(10 * NS));
    let y = sim.net("y").unwrap();
    assert_eq!(sim.value(y), &Value::x(1), "outputs start unknown");
    let mut rec = Recorder::default();
    sim.run_until(100 * NS, &mut rec).unwrap();
    assert_eq!(rec.changes(y), vec![(10 * NS, "1")]);
}

#[test]
fn rise_and_fall_delays_differ() {
    let mut sim = inverter(Delay { rise: 5 * NS, fall: 20 * NS, mode: DelayMode::Inertial });
    let (input, y) = (sim.part("in").unwrap(), sim.net("y").unwrap());
    sim.schedule_input(input, bit(true), 100 * NS).unwrap();
    let mut rec = Recorder::default();
    sim.run_until(200 * NS, &mut rec).unwrap();
    assert_eq!(rec.changes(y), vec![(5 * NS, "1"), (120 * NS, "0")]);
}

/// A 3ns pulse into a 10ns gate.
fn short_pulse(mode: DelayMode) -> Vec<(Time, String)> {
    let mut sim = inverter(Delay { rise: 10 * NS, fall: 10 * NS, mode });
    let (input, y) = (sim.part("in").unwrap(), sim.net("y").unwrap());
    sim.schedule_input(input, bit(true), 100 * NS).unwrap();
    sim.schedule_input(input, bit(false), 103 * NS).unwrap();
    let mut rec = Recorder::default();
    sim.run_until(200 * NS, &mut rec).unwrap();
    rec.changes(y).into_iter().map(|(t, v)| (t, v.to_string())).collect()
}

#[test]
fn inertial_delay_swallows_short_pulses() {
    assert_eq!(short_pulse(DelayMode::Inertial), vec![(10 * NS, "1".to_string())]);
}

#[test]
fn transport_delay_passes_short_pulses() {
    assert_eq!(
        short_pulse(DelayMode::Transport),
        vec![(10 * NS, "1".into()), (110 * NS, "0".into()), (113 * NS, "1".into())]
    );
}

#[test]
fn unconnected_input_reads_z_and_gives_x() {
    let mut c = Circuit::new("t");
    let a = c.add_net("a", 1).unwrap();
    let y = c.add_net("y", 1).unwrap();
    c.add_part("in", Box::new(Input::new(bit(true))), &[("out", a)]).unwrap();
    c.add_part("g", Box::new(Gate::new(GateOp::And, 2, 1)), &[("in0", a), ("out", y)]).unwrap();
    let mut sim = Simulator::new(c);
    sim.run_until(US, &mut NullObserver).unwrap();
    assert_eq!(sim.value(sim.net("y").unwrap()), &Value::x(1));
}

/// Two tri-state buffers driving one 4-bit bus, optionally with a pull-up.
fn bus(pull_up: bool) -> Simulator {
    let mut c = Circuit::new("bus");
    let bus = c.add_net("bus", 4).unwrap();
    for (name, value) in [("a", 0x5), ("b", 0xA)] {
        let data = c.add_net(format!("{name}_data"), 4).unwrap();
        let en = c.add_net(format!("{name}_en"), 1).unwrap();
        c.add_part(
            format!("{name}_val"),
            Box::new(Constant::new(Value::from_u64(4, value))),
            &[("out", data)],
        )
        .unwrap();
        c.add_part(format!("{name}_oe"), Box::new(Input::new(bit(false))), &[("out", en)]).unwrap();
        c.add_part(
            format!("{name}_buf"),
            Box::new(TriState::new(4)),
            &[("in", data), ("en", en), ("out", bus)],
        )
        .unwrap();
    }
    if pull_up {
        c.add_part("pull", Box::new(Pull::up(4)), &[("out", bus)]).unwrap();
    }
    Simulator::new(c)
}

#[test]
fn tristate_bus_resolution_and_contention() {
    let mut sim = bus(false);
    let net = sim.net("bus").unwrap();
    let (a, b) = (sim.part("a_oe").unwrap(), sim.part("b_oe").unwrap());

    sim.run_until(US, &mut NullObserver).unwrap();
    assert_eq!(sim.value(net), &Value::z(4), "nobody driving");

    sim.set_input(a, bit(true)).unwrap();
    sim.run_for(US, &mut NullObserver).unwrap();
    assert_eq!(sim.value(net).to_u64(), Some(0x5));
    assert!(sim.diagnostics().is_empty());

    sim.set_input(b, bit(true)).unwrap();
    sim.run_for(US, &mut NullObserver).unwrap();
    assert_eq!(sim.value(net), &Value::x(4), "0101 vs 1010 fight on every bit");
    assert!(matches!(
        sim.diagnostics().as_slice(),
        [Diagnostic::Contention { net, count: 1, ongoing: true, .. }] if net == "bus"
    ));

    sim.set_input(a, bit(false)).unwrap();
    sim.run_for(US, &mut NullObserver).unwrap();
    assert_eq!(sim.value(net).to_u64(), Some(0xA));
    let d = sim.diagnostics().remove(0);
    assert!(matches!(d, Diagnostic::Contention { count: 1, ongoing: false, longest: US, .. }), "{d:?}");
    assert_eq!(d.to_string(), "contention on net \"bus\" (drivers disagree) at 2.01us, lasting 1us");

    // Again: one diagnostic per net, counting each time.
    sim.set_input(a, bit(true)).unwrap();
    sim.run_for(US, &mut NullObserver).unwrap();
    sim.set_input(a, bit(false)).unwrap();
    sim.run_for(US, &mut NullObserver).unwrap();
    let d = sim.diagnostics();
    assert_eq!(d.len(), 1);
    assert!(d[0].to_string().contains("2 times from 2.01us, longest 1us"), "{}", d[0]);
}

#[test]
fn pull_up_fills_undriven_bus() {
    let mut sim = bus(true);
    let net = sim.net("bus").unwrap();
    sim.run_until(US, &mut NullObserver).unwrap();
    assert_eq!(sim.value(net).to_u64(), Some(0xF));
    sim.set_input(sim.part("b_oe").unwrap(), bit(true)).unwrap();
    sim.run_for(US, &mut NullObserver).unwrap();
    assert_eq!(sim.value(net).to_u64(), Some(0xA), "strong driver beats the pull-up");
}

#[test]
fn clock_period_duty_and_phase() {
    let mut c = Circuit::new("clk");
    let n = c.add_net("clk", 1).unwrap();
    c.add_part("clk", Box::new(Clock::new(100 * NS, 0.25, 50 * NS).unwrap()), &[("out", n)]).unwrap();
    let mut sim = Simulator::new(c);
    sim.watch(n);
    let mut rec = Recorder::default();
    sim.run_until(300 * NS, &mut rec).unwrap();
    assert_eq!(
        rec.changes(n),
        vec![
            (0, "0"),
            (50 * NS, "1"),
            (75 * NS, "0"),
            (150 * NS, "1"),
            (175 * NS, "0"),
            (250 * NS, "1"),
            (275 * NS, "0"),
        ]
    );
}

/// Adds a free-running `width`-bit counter clocked by `clk` to `c`.
fn add_counter(c: &mut Circuit, prefix: &str, clk: NetId, width: u32) -> NetId {
    let count = c.add_net(format!("{prefix}count"), width).unwrap();
    let next = c.add_net(format!("{prefix}next"), width).unwrap();
    let one = c.add_net(format!("{prefix}one"), width).unwrap();
    c.add_part(format!("{prefix}k1"), Box::new(Constant::new(Value::from_u64(width, 1))), &[("out", one)])
        .unwrap();
    c.add_part(
        format!("{prefix}add"),
        Box::new(Adder::new(width)),
        &[("a", count), ("b", one), ("sum", next)],
    )
    .unwrap();
    c.add_part(
        format!("{prefix}reg"),
        Box::new(Register::new(width, Some(Value::zero(width)))),
        &[("d", next), ("clk", clk), ("q", count)],
    )
    .unwrap();
    count
}

#[test]
fn counter_counts_and_wraps() {
    let mut c = Circuit::new("counter");
    let clk = c.add_net("clk", 1).unwrap();
    c.add_part("clk", Box::new(Clock::with_period(US)), &[("out", clk)]).unwrap();
    let count = add_counter(&mut c, "", clk, 4);
    let mut sim = Simulator::new(c);
    assert!(combinational_loops(&sim).is_empty(), "the register breaks the loop");
    // Rising edges at 0.5us, 1.5us, ...: 20 edges by 20us.
    sim.run_until(20 * US, &mut NullObserver).unwrap();
    assert_eq!(sim.value(count).to_u64(), Some(20 % 16));
}

#[test]
fn independent_clock_domains() {
    let mut c = Circuit::new("domains");
    let slow = c.add_net("slow_clk", 1).unwrap();
    let fast = c.add_net("fast_clk", 1).unwrap();
    c.add_part("slow", Box::new(Clock::with_period(US)), &[("out", slow)]).unwrap();
    // 3 MHz-ish with an odd period that does not divide 1us.
    c.add_part("fast", Box::new(Clock::with_period(333_333)), &[("out", fast)]).unwrap();
    let slow_count = add_counter(&mut c, "slow_", slow, 16);
    let fast_count = add_counter(&mut c, "fast_", fast, 16);
    let mut sim = Simulator::new(c);
    sim.run_until(100 * US, &mut NullObserver).unwrap();
    assert_eq!(sim.value(slow_count).to_u64(), Some(100));
    // Edges at 166_666 + k * 333_333 <= 100us  ->  k = 0..=299
    assert_eq!(sim.value(fast_count).to_u64(), Some(300));
}

/// A ring oscillator: a NAND gate (enabled by input `start`) followed by
/// `inverters` inverters (an even number), each with `delay`. It settles
/// while `start` is 0 and oscillates once `start` is 1.
fn ring(inverters: usize, delay: Time) -> Circuit {
    let mut c = Circuit::new("ring");
    let start = c.add_net("start", 1).unwrap();
    c.add_part("s", Box::new(Input::new(bit(false))), &[("out", start)]).unwrap();
    let nets: Vec<NetId> = (0..=inverters).map(|i| c.add_net(format!("n{i}"), 1).unwrap()).collect();
    let g = c
        .add_part(
            "nand",
            Box::new(Gate::new(GateOp::Nand, 2, 1)),
            &[("in0", nets[inverters]), ("in1", start), ("out", nets[0])],
        )
        .unwrap();
    c.set_delay(g, Delay::uniform(delay));
    for i in 0..inverters {
        let p = c
            .add_part(format!("inv{i}"), Box::new(Not::new(1)), &[("in", nets[i]), ("out", nets[i + 1])])
            .unwrap();
        c.set_delay(p, Delay::uniform(delay));
    }
    c
}

#[test]
fn zero_delay_ring_hits_delta_limit() {
    // Start the ring from a known value: inv0's input is X otherwise.
    let mut c = Circuit::new("ring0");
    let a = c.add_net("a", 1).unwrap();
    let y = c.add_net("y", 1).unwrap();
    let start = c.add_net("start", 1).unwrap();
    c.add_part("s", Box::new(Input::new(bit(false))), &[("out", start)]).unwrap();
    // y = NOT(a AND start)... with start=1, y = NOT a, and a = y: a zero-delay loop.
    let g = c
        .add_part("nand", Box::new(Gate::new(GateOp::Nand, 2, 1)), &[("in0", a), ("in1", start), ("out", y)])
        .unwrap();
    c.set_delay(g, Delay::ZERO);
    let b = c.add_part("buf", Box::new(Buffer::new(1)), &[("in", y), ("out", a)]).unwrap();
    c.set_delay(b, Delay::ZERO);
    let mut sim = Simulator::new(c);
    assert_eq!(combinational_loops(&sim).len(), 1);
    sim.run_until(US, &mut NullObserver).expect("stable while start = 0");
    sim.set_input(sim.part("s").unwrap(), bit(true)).unwrap();
    let err = sim.run_for(US, &mut NullObserver).unwrap_err();
    assert!(matches!(err, SimError::DeltaLimit { .. }), "{err}");
}

#[test]
fn delayed_ring_hits_oscillation_limit_unless_disabled() {
    let start = |sim: &mut Simulator| {
        sim.run_until(US, &mut NullObserver).expect("settles while disabled");
        sim.set_input(sim.part("s").unwrap(), bit(true)).unwrap();
    };
    let mut sim = Simulator::new(ring(2, NS));
    let loops = combinational_loops(&sim);
    assert_eq!(loops.len(), 1);
    assert_eq!(loops[0].len(), 3);
    start(&mut sim);
    let err = sim.run_for(dls_core::SEC, &mut NullObserver).unwrap_err();
    assert!(matches!(err, SimError::Oscillation { .. }), "{err}");

    let mut sim = Simulator::new(ring(2, NS));
    sim.config_mut().oscillation_limit = None;
    start(&mut sim);
    let n0 = sim.net("n0").unwrap();
    sim.watch(n0);
    let mut rec = Recorder::default();
    sim.run_for(US, &mut rec).unwrap();
    // Period is 2 * 3 gates * 1ns = 6ns, so about 333 changes in 1us.
    assert!((330..=334).contains(&rec.changes(n0).len()), "{}", rec.changes(n0).len());
}

#[test]
fn nand_latch_is_a_loop_but_stable() {
    // Cross-coupled NAND SR latch with active-low set / reset.
    let mut c = Circuit::new("latch");
    let (s, r, q, qn) = (
        c.add_net("s_n", 1).unwrap(),
        c.add_net("r_n", 1).unwrap(),
        c.add_net("q", 1).unwrap(),
        c.add_net("q_n", 1).unwrap(),
    );
    c.add_part("set", Box::new(Input::new(bit(true))), &[("out", s)]).unwrap();
    c.add_part("reset", Box::new(Input::new(bit(false))), &[("out", r)]).unwrap();
    c.add_part("n1", Box::new(Gate::new(GateOp::Nand, 2, 1)), &[("in0", s), ("in1", qn), ("out", q)])
        .unwrap();
    c.add_part("n2", Box::new(Gate::new(GateOp::Nand, 2, 1)), &[("in0", r), ("in1", q), ("out", qn)])
        .unwrap();
    let mut sim = Simulator::new(c);
    assert_eq!(combinational_loops(&sim).len(), 1, "reported as a warning");
    sim.run_until(US, &mut NullObserver).unwrap();
    assert_eq!(sim.value(q).to_u64(), Some(0), "reset");
    // Release reset: latch holds.
    sim.set_input(sim.part("reset").unwrap(), bit(true)).unwrap();
    sim.run_for(US, &mut NullObserver).unwrap();
    assert_eq!(sim.value(q).to_u64(), Some(0), "holds");
    // Pulse set.
    let now = sim.now();
    let set = sim.part("set").unwrap();
    sim.schedule_input(set, bit(false), now + 100 * NS).unwrap();
    sim.schedule_input(set, bit(true), now + 200 * NS).unwrap();
    sim.run_for(US, &mut NullObserver).unwrap();
    assert_eq!(sim.value(q).to_u64(), Some(1), "set and held");
}

#[test]
fn adder_2048_bits() {
    let w = 2048;
    let mut c = Circuit::new("wide");
    let (a, b, s, co) = (
        c.add_net("a", w).unwrap(),
        c.add_net("b", w).unwrap(),
        c.add_net("s", w).unwrap(),
        c.add_net("co", 1).unwrap(),
    );
    c.add_part("ia", Box::new(Input::new(Value::ones(w))), &[("out", a)]).unwrap();
    c.add_part("ib", Box::new(Input::new(Value::from_u64(w, 1))), &[("out", b)]).unwrap();
    c.add_part("add", Box::new(Adder::new(w)), &[("a", a), ("b", b), ("sum", s), ("cout", co)]).unwrap();
    let mut sim = Simulator::new(c);
    sim.run_until(US, &mut NullObserver).unwrap();
    assert_eq!(sim.value(s), &Value::zero(w));
    assert_eq!(sim.value(co).get(0), Logic::One);
}

#[test]
fn input_errors() {
    let mut sim = inverter(Delay::ZERO);
    let inv = sim.part("inv").unwrap();
    assert!(matches!(sim.set_input(inv, bit(true)), Err(SimError::NotAnInput { .. })));
    let input = sim.part("in").unwrap();
    assert!(matches!(sim.set_input(input, Value::zero(2)), Err(SimError::InputWidth { .. })));
    sim.run_until(US, &mut NullObserver).unwrap();
    assert!(matches!(sim.schedule_input(input, bit(true), 0), Err(SimError::InPast { .. })));
}

#[test]
fn vcd_output() {
    let mut sim = inverter(Delay::uniform(10 * NS));
    let nets: Vec<NetId> = sim.nets().collect();
    let mut vcd = VcdWriter::new(Vec::new(), &mut sim, &nets).unwrap();
    sim.run_until(50 * NS, &mut vcd).unwrap();
    let text = String::from_utf8(vcd.finish(50 * NS).unwrap()).unwrap();
    let expected = "\
$timescale 1ps $end
$scope module inv $end
$var wire 1 ! a $end
$var wire 1 \" y $end
$upscope $end
$enddefinitions $end
#0
$dumpvars
x!
x\"
$end
0!
#10000
1\"
#50000
";
    assert!(text.ends_with(expected), "got:\n{text}");
}

#[test]
fn settle_stops_at_the_first_clock_edge() {
    // A clock and an inverter chain fed by a constant: settling runs the
    // chain's delays, then stops before the clock's first rising edge.
    let mut c = Circuit::new("settle");
    let k = c.add_net("k", 1).unwrap();
    let a = c.add_net("a", 1).unwrap();
    let b = c.add_net("b", 1).unwrap();
    let clk = c.add_net("clk", 1).unwrap();
    c.add_part("one", Box::new(Constant::new(bit(true))), &[("out", k)]).unwrap();
    c.add_part("n1", Box::new(Not::new(1)), &[("in", k), ("out", a)]).unwrap();
    c.add_part("n2", Box::new(Not::new(1)), &[("in", a), ("out", b)]).unwrap();
    c.add_part("clock", Box::new(Clock::new(US, 0.5, US / 2).unwrap()), &[("out", clk)]).unwrap();
    let mut sim = Simulator::new(c);
    assert!(sim.settle(10 * US, &mut NullObserver).unwrap());
    let b = sim.net("b").unwrap();
    assert_eq!(sim.value(b), &bit(true));
    assert_eq!(sim.now(), 2 * GATE_DELAY, "stopped after the last gate, not at the clock edge");
    assert_eq!(sim.value(sim.net("clk").unwrap()), &bit(false));
}

#[test]
fn settle_finishes_changes_that_span_a_clock_edge() {
    // An input changes just before the clock's rising edge, and its
    // inverter answers just after: settling goes past the edge to finish.
    let mut c = Circuit::new("span");
    let i = c.add_net("i", 1).unwrap();
    let o = c.add_net("o", 1).unwrap();
    let clk = c.add_net("clk", 1).unwrap();
    let input = c.add_part("in", Box::new(Input::new(bit(false))), &[("out", i)]).unwrap();
    c.add_part("not", Box::new(Not::new(1)), &[("in", i), ("out", o)]).unwrap();
    c.add_part("clock", Box::new(Clock::new(US, 0.5, US / 2).unwrap()), &[("out", clk)]).unwrap();
    let mut sim = Simulator::new(c);
    sim.run_until(US / 2 - GATE_DELAY / 2, &mut NullObserver).unwrap();
    sim.set_input(input, bit(true)).unwrap();
    assert!(sim.settle(US, &mut NullObserver).unwrap());
    assert_eq!(sim.value(o), &bit(false), "the inverter's change was not lost");
    assert_eq!(sim.value(clk), &bit(true), "the edge in between was processed");
    assert_eq!(sim.now(), US / 2 + GATE_DELAY / 2, "stopped before the next edge");
}

#[test]
fn settled_means_no_output_is_on_its_way() {
    // An input, an inverter chain it feeds and a clock.
    let mut c = Circuit::new("settled");
    let i = c.add_net("i", 1).unwrap();
    let a = c.add_net("a", 1).unwrap();
    let b = c.add_net("b", 1).unwrap();
    let clk = c.add_net("clk", 1).unwrap();
    let input = c.add_part("in", Box::new(Input::new(bit(false))), &[("out", i)]).unwrap();
    c.add_part("n1", Box::new(Not::new(1)), &[("in", i), ("out", a)]).unwrap();
    c.add_part("n2", Box::new(Not::new(1)), &[("in", a), ("out", b)]).unwrap();
    c.add_part("clock", Box::new(Clock::new(US, 0.5, US / 2).unwrap()), &[("out", clk)]).unwrap();
    let mut sim = Simulator::new(c);
    assert!(!sim.is_settled(), "the parts' first outputs are on their way");
    sim.run_until(2 * GATE_DELAY, &mut NullObserver).unwrap();
    assert!(sim.is_settled(), "with the clock's first edge still to come");
    sim.set_input(input, bit(true)).unwrap();
    assert!(sim.is_settled(), "an input set is a change still to come");
    sim.run_until(sim.now() + GATE_DELAY, &mut NullObserver).unwrap();
    assert_eq!(sim.value(a), &bit(false));
    assert!(!sim.is_settled(), "half way down the chain");
    sim.run_until(sim.now() + GATE_DELAY, &mut NullObserver).unwrap();
    assert_eq!(sim.value(b), &bit(true));
    assert!(sim.is_settled());
    sim.run_until(US / 2, &mut NullObserver).unwrap();
    assert_eq!(sim.value(clk), &bit(true));
    assert!(sim.is_settled(), "nothing reads the clock");
}

#[test]
fn a_standing_has_what_every_part_holds_and_drives() {
    // A register that a low `en` keeps from its first word, onto a bus
    // through a tri-state buffer that is off, with a pull-up.
    let mut c = Circuit::new("standing");
    let nets = ["d", "off", "clk", "q", "bus"].map(|name| c.add_net(name, 1).unwrap());
    let [d, off, clk, q, bus] = nets;
    c.add_part("d", Box::new(Constant::new(bit(true))), &[("out", d)]).unwrap();
    c.add_part("off", Box::new(Constant::new(bit(false))), &[("out", off)]).unwrap();
    let clock = Box::new(Clock::new(US, 0.5, US / 2).unwrap());
    let clock = c.add_part("clock", clock, &[("out", clk)]).unwrap();
    let register = Box::new(Register::new(1, Some(bit(true))));
    let wires = [("d", off), ("clk", clk), ("en", off), ("q", q)];
    let register = c.add_part("register", register, &wires).unwrap();
    let wires = [("in", d), ("en", off), ("out", bus)];
    let buffer = c.add_part("buffer", Box::new(TriState::new(1)), &wires).unwrap();
    let mut sim = Simulator::new(c);
    sim.run_until(US / 4, &mut NullObserver).unwrap();
    let standing = sim.into_standing();
    assert_eq!((standing.now, &standing.wakes[..]), (US / 4, &[(US / 2, clock)][..]));
    let of = |part: dls_core::PartId| &standing.parts[part.index()];
    let drives = |part| of(part).drives.iter().flatten().cloned().collect::<Vec<_>>();
    assert_eq!(drives(register), [(bit(true), None)]);
    assert_eq!(drives(buffer), [(Value::z(1), None)]);
    assert!(!of(register).unsure && !of(buffer).unsure);
    assert_eq!(of(register).component.type_name(), "register");
}

#[test]
fn step_clock_stops_after_each_rising_edge() {
    // A 1MHz clock (first rising edge at 500ns) and a counter it drives.
    let mut c = Circuit::new("step");
    let clk = c.add_net("clk", 1).unwrap();
    let q = c.add_net("q", 4).unwrap();
    c.add_part("clock", Box::new(Clock::new(US, 0.5, US / 2).unwrap()), &[("out", clk)]).unwrap();
    c.add_part("count", Box::new(Counter::new(4, Some(Value::zero(4)))), &[("clk", clk), ("q", q)]).unwrap();
    let mut sim = Simulator::new(c);
    assert_eq!(sim.clock_nets(), vec![clk]);
    for n in 1..=3 {
        assert!(sim.step_clock(10 * US, &mut NullObserver).unwrap());
        assert_eq!(sim.value(q).to_u64(), Some(n), "edge {n}");
        assert_eq!(sim.value(clk), &bit(true));
        assert!(sim.now() < US / 2 + (n - 1) * US + US / 2, "stopped soon after the edge");
    }

    // No clock: nothing to wait for.
    let mut sim = Simulator::new(Circuit::new("empty"));
    assert!(!sim.step_clock(US, &mut NullObserver).unwrap());
}

#[test]
fn settle_gives_up_on_oscillation_after_the_limit() {
    // A NAND feeding itself: an inverter loop while `en` is 1, held still
    // while it is 0.
    let mut c = Circuit::new("ring");
    let en = c.add_net("en", 1).unwrap();
    let a = c.add_net("a", 1).unwrap();
    let input = c.add_part("en", Box::new(Input::new(bit(false))), &[("out", en)]).unwrap();
    c.add_part("nand", Box::new(Gate::new(GateOp::Nand, 2, 1)), &[("in0", a), ("in1", en), ("out", a)])
        .unwrap();
    let mut sim = Simulator::new(c);
    sim.config_mut().oscillation_limit = None;
    assert!(sim.settle(US, &mut NullObserver).unwrap(), "still while disabled");
    sim.set_input(input, bit(true)).unwrap();
    let start = sim.now();
    assert!(!sim.settle(US, &mut NullObserver).unwrap(), "never quiet");
    assert!(sim.now() <= start + US);
}

#[test]
fn net_aliases_find_the_same_net() {
    let mut c = Circuit::new("alias");
    let a = c.add_net("a", 1).unwrap();
    c.add_alias("also_a", a).unwrap();
    assert!(c.add_alias("a", a).is_err(), "names stay unique");
    c.add_part("one", Box::new(Constant::new(bit(true))), &[("out", a)]).unwrap();
    let mut sim = Simulator::new(c);
    sim.run_for(US, &mut NullObserver).unwrap();
    assert_eq!(sim.net("also_a"), sim.net("a"));
    assert_eq!(sim.nets().count(), 1, "an alias is not another net");
}

#[test]
fn sampled_inputs_do_not_evaluate_their_part() {
    let mut c = Circuit::new("reg");
    let (d, clk, q) = (c.add_net("d", 4).unwrap(), c.add_net("clk", 1).unwrap(), c.add_net("q", 4).unwrap());
    c.add_part("d_in", Box::new(Input::new(Value::zero(4))), &[("out", d)]).unwrap();
    c.add_part("clk_in", Box::new(Input::new(bit(false))), &[("out", clk)]).unwrap();
    c.add_part("reg", Box::new(Register::new(4, None)), &[("d", d), ("clk", clk), ("q", q)]).unwrap();
    let mut sim = Simulator::new(c);
    let (d_in, clk_in) = (sim.part("d_in").unwrap(), sim.part("clk_in").unwrap());
    sim.run_for(US, &mut NullObserver).unwrap();
    let before = sim.stats().evaluations;
    sim.set_input(d_in, Value::from_u64(4, 9)).unwrap();
    sim.run_for(US, &mut NullObserver).unwrap();
    assert_eq!(sim.stats().evaluations, before + 1, "only the input part runs");
    sim.set_input(clk_in, bit(true)).unwrap();
    sim.run_for(US, &mut NullObserver).unwrap();
    assert_eq!(sim.value(q).to_u64(), Some(9), "d is read at the clock edge");
}

/// `in` (8 bits) -> split into nibbles -> merge high nibble first -> `out`.
fn nibble_swap(split_delay: Option<Delay>) -> Simulator {
    let mut c = Circuit::new("swap");
    let a = c.add_net("a", 8).unwrap();
    let (lo, hi) = (c.add_net("lo", 4).unwrap(), c.add_net("hi", 4).unwrap());
    let y = c.add_net("y", 8).unwrap();
    c.add_part("in", Box::new(Input::new(Value::zero(8))), &[("out", a)]).unwrap();
    let split = Split::new(vec![4, 4]).unwrap();
    let split = c.add_part("split", Box::new(split), &[("in", a), ("out0", lo), ("out1", hi)]).unwrap();
    if let Some(delay) = split_delay {
        c.set_delay(split, delay);
    }
    let merge = Merge::new(vec![4, 4]).unwrap();
    c.add_part("merge", Box::new(merge), &[("in0", hi), ("in1", lo), ("out", y)]).unwrap();
    Simulator::new(c)
}

#[test]
fn splitters_and_mergers_are_just_wiring() {
    let mut sim = nibble_swap(None);
    let (input, y, hi) = (sim.part("in").unwrap(), sim.net("y").unwrap(), sim.net("hi").unwrap());
    sim.watch(y);
    sim.watch(hi);
    sim.run_for(US, &mut NullObserver).unwrap();
    assert_eq!(sim.value(y).to_u64(), Some(0));
    let before = sim.stats().evaluations;
    sim.set_input(input, Value::from_u64(8, 0x3c)).unwrap();
    let mut rec = Recorder::default();
    sim.run_for(US, &mut rec).unwrap();
    assert_eq!(sim.stats().evaluations, before + 1, "only the input part runs");
    assert_eq!(rec.changes(hi), [(US, "0b0011")]);
    assert_eq!(rec.changes(y), [(US, "0b11000011")]);
}

#[test]
fn wiring_nothing_reads_is_worked_out_when_a_run_returns() {
    // No part has a pin on `lo`, `hi` or `y`, and nothing watches them.
    let mut sim = nibble_swap(None);
    let (input, y, hi) = (sim.part("in").unwrap(), sim.net("y").unwrap(), sim.net("hi").unwrap());
    sim.run_for(US, &mut NullObserver).unwrap();
    let before = sim.stats().net_changes;
    sim.schedule_input(input, Value::from_u64(8, 0x3c), 2 * US).unwrap();
    sim.schedule_input(input, Value::from_u64(8, 0x5a), 3 * US).unwrap();
    sim.run_until(4 * US, &mut NullObserver).unwrap();
    assert_eq!(sim.stats().net_changes, before + 2, "only the input's net is followed");
    assert_eq!((sim.value(y).to_u64(), sim.value(hi).to_u64()), (Some(0xa5), Some(5)));
    // Each way of running leaves every net with its value.
    sim.set_input(input, Value::from_u64(8, 0x12)).unwrap();
    assert!(sim.step(&mut NullObserver).unwrap());
    assert_eq!(sim.value(y).to_u64(), Some(0x21));
    sim.set_input(input, Value::from_u64(8, 0x34)).unwrap();
    assert!(sim.settle(US, &mut NullObserver).unwrap());
    assert_eq!(sim.value(y).to_u64(), Some(0x43));
    // A net watched from now on has its changes reported.
    sim.watch(y);
    sim.set_input(input, Value::from_u64(8, 0x56)).unwrap();
    let mut rec = Recorder::default();
    sim.run_for(US, &mut rec).unwrap();
    assert_eq!(rec.changes(y).len(), 1);
    assert_eq!(sim.value(y).to_u64(), Some(0x65));
}

#[test]
fn a_part_reads_through_wiring_nothing_else_reads() {
    // in -> split -> merge (nibbles swapped) -> inverter: the inverter's
    // input is worked out from `a` in one go, past `lo` and `hi`.
    let mut c = Circuit::new("swap");
    let a = c.add_net("a", 8).unwrap();
    let (lo, hi) = (c.add_net("lo", 4).unwrap(), c.add_net("hi", 4).unwrap());
    let (y, z) = (c.add_net("y", 8).unwrap(), c.add_net("z", 8).unwrap());
    c.add_part("in", Box::new(Input::new(Value::zero(8))), &[("out", a)]).unwrap();
    let split = Split::new(vec![4, 4]).unwrap();
    c.add_part("split", Box::new(split), &[("in", a), ("out0", lo), ("out1", hi)]).unwrap();
    let merge = Merge::new(vec![4, 4]).unwrap();
    c.add_part("merge", Box::new(merge), &[("in0", hi), ("in1", lo), ("out", y)]).unwrap();
    let inv = c.add_part("inv", Box::new(Not::new(8)), &[("in", y), ("out", z)]).unwrap();
    c.set_delay(inv, Delay::uniform(5 * NS));
    let mut sim = Simulator::new(c);
    let (input, z, lo) = (sim.part("in").unwrap(), sim.net("z").unwrap(), sim.net("lo").unwrap());
    sim.watch(z);
    sim.run_for(US, &mut NullObserver).unwrap();
    sim.set_input(input, Value::from_u64(8, 0x3c)).unwrap();
    let mut rec = Recorder::default();
    sim.run_for(US, &mut rec).unwrap();
    assert_eq!(rec.changes(z), [(US + 5 * NS, "0b00111100")]);
    assert_eq!(sim.value(lo).to_u64(), Some(0xc));
}

#[test]
fn wiring_nothing_reads_goes_back_with_a_snapshot() {
    let mut sim = nibble_swap(None);
    let (input, y, hi) = (sim.part("in").unwrap(), sim.net("y").unwrap(), sim.net("hi").unwrap());
    sim.set_input(input, Value::from_u64(8, 0x3c)).unwrap();
    sim.run_for(US, &mut NullObserver).unwrap();
    let saved = sim.snapshot().unwrap();
    sim.watch(hi);
    sim.set_input(input, Value::from_u64(8, 0x5a)).unwrap();
    sim.run_for(US, &mut NullObserver).unwrap();
    assert_eq!(sim.value(y).to_u64(), Some(0xa5));
    sim.restore(&saved);
    assert_eq!((sim.value(y).to_u64(), sim.value(hi).to_u64()), (Some(0xc3), Some(3)));
    sim.set_input(input, Value::from_u64(8, 0x5a)).unwrap();
    let mut rec = Recorder::default();
    sim.run_for(US, &mut rec).unwrap();
    assert_eq!(sim.value(y).to_u64(), Some(0xa5));
    assert_eq!(rec.changes(hi), [(US, "0b0101")], "watched since the snapshot, and still");
}

#[test]
fn a_splitter_with_a_delay_is_simulated() {
    let mut sim = nibble_swap(Some(Delay::uniform(5 * NS)));
    let (input, y) = (sim.part("in").unwrap(), sim.net("y").unwrap());
    sim.watch(y);
    sim.run_for(US, &mut NullObserver).unwrap();
    sim.set_input(input, Value::from_u64(8, 0x3c)).unwrap();
    let mut rec = Recorder::default();
    sim.run_for(US, &mut rec).unwrap();
    assert_eq!(rec.changes(y), [(US + 5 * NS, "0b11000011")]);
}

#[test]
fn a_splitter_sharing_its_output_is_simulated() {
    // A tri-state buffer also drives one of the split's outputs.
    let mut c = Circuit::new("shared");
    let (a, b, en) = (c.add_net("a", 2).unwrap(), c.add_net("b", 1).unwrap(), c.add_net("en", 1).unwrap());
    let (lo, hi) = (c.add_net("lo", 1).unwrap(), c.add_net("hi", 1).unwrap());
    c.add_part("a_in", Box::new(Input::new(Value::from_u64(2, 0b01))), &[("out", a)]).unwrap();
    c.add_part("b_in", Box::new(Input::new(bit(false))), &[("out", b)]).unwrap();
    c.add_part("en_in", Box::new(Input::new(bit(true))), &[("out", en)]).unwrap();
    let split = Split::new(vec![1, 1]).unwrap();
    c.add_part("split", Box::new(split), &[("in", a), ("out0", lo), ("out1", hi)]).unwrap();
    c.add_part("buf", Box::new(TriState::new(1)), &[("in", b), ("en", en), ("out", lo)]).unwrap();
    let mut sim = Simulator::new(c);
    sim.run_for(US, &mut NullObserver).unwrap();
    let lo = sim.net("lo").unwrap();
    assert_eq!(sim.value(lo).get(0), Logic::X, "1 and 0 fight");
    assert_eq!(sim.diagnostics().len(), 1);
}

#[test]
fn wiring_in_a_loop_still_runs_and_is_reported() {
    // a -> split -> b -> split -> a: no driver anywhere else.
    let mut c = Circuit::new("loop");
    let (a, b) = (c.add_net("a", 1).unwrap(), c.add_net("b", 1).unwrap());
    c.add_part("s1", Box::new(Split::new(vec![1]).unwrap()), &[("in", a), ("out0", b)]).unwrap();
    c.add_part("s2", Box::new(Split::new(vec![1]).unwrap()), &[("in", b), ("out0", a)]).unwrap();
    // An inverter loop through a split.
    let (x, y) = (c.add_net("x", 1).unwrap(), c.add_net("y", 1).unwrap());
    c.add_part("inv", Box::new(Not::new(1)), &[("in", x), ("out", y)]).unwrap();
    c.add_part("s3", Box::new(Split::new(vec![1]).unwrap()), &[("in", y), ("out0", x)]).unwrap();
    let mut sim = Simulator::new(c);
    sim.run_for(US, &mut NullObserver).unwrap();
    let loops = combinational_loops(&sim);
    let names = |l: &Vec<PartId>| l.iter().map(|&p| sim.part_name(p).to_string()).collect::<Vec<_>>();
    let loops: Vec<Vec<String>> = loops.iter().map(names).collect();
    assert_eq!(loops, [vec!["s1", "s2"], vec!["inv", "s3"]]);
}

/// The lamps' two-state code lights those the simulation's does, for random
/// levels on the pins, some of them floating.
#[test]
fn two_state_lamps_light_as_the_simulation_does() {
    use crate::io::{HexDisplay, LedMatrix, MatrixWiring, RgbLed, SevenSegment};
    use dls_core::sim::host::PartHost;
    use dls_core::{BitIo, Component, MS};
    fn compare<T: Component>(make: impl Fn() -> T, lit: impl Fn(&T, Time, Time) -> Vec<bool>) {
        let (mut four, mut two) = (make(), make());
        let pins = four.pins();
        let mut host = PartHost::new(&pins);
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut random = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        assert!(two.has_bits());
        let mut seen = 0;
        for step in 0..500 {
            let now = step * MS;
            let (mut values, mut floating) = (Vec::new(), Vec::new());
            for (i, p) in pins.iter().enumerate() {
                let all = if p.width == 64 { !0 } else { (1u64 << p.width) - 1 };
                let float = random() & random() & random() & all;
                let value = random() & all & !float;
                host.set_input(i, Value::from_planes_u64(p.width, value, float));
                values.push(value);
                floating.push(float);
            }
            host.evaluate(&mut four, now, step == 0);
            two.eval_bits(&mut BitIo::new(now, false, &values, &floating, &mut vec![(0, 0); pins.len()]));
            for window in [0, 3 * MS] {
                let lit = [lit(&four, now, window), lit(&two, now, window)];
                assert_eq!(lit[0], lit[1], "{} step {step} window {window}", four.type_name());
                seen += lit[0].iter().filter(|&&l| l).count();
            }
        }
        assert!(seen > 0);
    }
    use MatrixWiring::*;
    for (cols, rows, wiring) in [
        (8, 8, Direct),
        (16, 1, Direct),
        (3, 2, Direct),
        (5, 7, Scanned),
        (64, 64, Scanned),
        (5, 7, Crossed),
        (64, 64, Crossed),
        (5, 7, Rows),
        (64, 3, Rows),
        (5, 7, Columns),
        (3, 64, Columns),
    ] {
        for msb_first in [false, true] {
            let make = || LedMatrix::new(cols, rows, wiring, 0).unwrap().msb_first(msb_first);
            compare(make, |m, now, window| m.lit(now, window));
        }
    }
    compare(HexDisplay::new, |h, now, window| {
        let lit = h.lit(now, window);
        (0..30).map(|i| lit >> i & 1 == 1).collect()
    });
    let bits = |byte: u8| (0..8).map(move |i| byte >> i & 1 == 1);
    for anode in [false, true] {
        compare(|| RgbLed::new(anode), |l, now, window| bits(l.lit(now, window)).collect());
        for (digits, colon) in [(1, false), (3, false), (4, true), (8, true)] {
            compare(
                || SevenSegment::new(anode, 0).with_digits(digits, colon).unwrap(),
                |s, now, window| {
                    let digits = s.digits_lit(now, window).into_iter().flat_map(bits);
                    digits.chain(s.colon_lit(now, window)).collect()
                },
            );
        }
    }
    assert!(!LedMatrix::new(16, 16, Direct, 0).unwrap().has_bits(), "more bits than a word");
}

/// The plain parts' two-state code drives what their simulation code
/// does, for random inputs, wherever the simulation drives a known level
/// or lets go: with every input driven, then with the pins that may be
/// left unconnected floating.
#[test]
fn two_state_code_matches_the_simulation() {
    use dls_core::sim::host::PartHost;
    use dls_core::{BitIo, Component};
    type Make = Box<dyn Fn() -> Box<dyn Component>>;
    fn make<T: Component + 'static>(f: impl Fn() -> T + 'static) -> Make {
        Box::new(move || Box::new(f()))
    }
    use crate::io::keypad::{Keypad, Wiring};
    use crate::io::{Ds1307, Eeprom24, Max7219, Pit8254, Ppi8255, Tms9918, Z80Ctc, Z80Pio};
    use crate::sound::{Ay, AyKind, Sn76489, Sn76489Kind};
    // A keypad with a key held.
    fn held(wiring: Wiring) -> Keypad {
        let mut pad = Keypad::new(4, 4, None, wiring, false).unwrap();
        pad.hold(Some(6));
        pad
    }
    let parts: Vec<Make> = vec![
        make(|| Register::new(8, Some(Value::from_u64(8, 0x5a)))),
        make(|| Register::new(64, None)),
        make(|| Counter::new(3, None)),
        make(|| Counter::new(8, Some(Value::from_u64(8, 0xfd)))),
        make(|| ShiftRegister::new(1, 8, Some(Value::from_u64(8, 0x5a))).unwrap()),
        make(|| ShiftRegister::new(4, 3, None).unwrap()),
        make(|| Random::new(8, 1).unwrap()),
        make(|| Random::new(64, 2).unwrap()),
        make(|| ShiftRegister::new(64, 1, None).unwrap()),
        make(|| ShiftRegister::new(1, 64, None).unwrap()),
        make(|| Mux::new(8, 2).unwrap()),
        make(|| Mux::new(1, 1).unwrap()),
        make(|| Decoder::new(3).unwrap()),
        make(|| Encoder::new(3).unwrap()),
        make(|| Comparator::new(2, false)),
        make(|| Comparator::new(64, false)),
        make(|| Comparator::new(1, true)),
        make(|| Comparator::new(3, true)),
        make(|| Comparator::new(64, true)),
        make(|| Shifter::new(8, ShiftKind::Left)),
        make(|| Shifter::new(8, ShiftKind::Right)),
        make(|| Shifter::new(64, ShiftKind::Arithmetic)),
        make(|| Shifter::new(5, ShiftKind::Left)),
        make(|| Shifter::new(5, ShiftKind::Right)),
        make(|| Shifter::new(5, ShiftKind::Arithmetic)),
        make(|| Shifter::new(5, ShiftKind::RotateLeft)),
        make(|| Shifter::new(5, ShiftKind::RotateRight)),
        make(|| Shifter::new(64, ShiftKind::RotateLeft)),
        make(|| Shifter::new(64, ShiftKind::RotateRight)),
        make(|| Shifter::new(1, ShiftKind::Arithmetic)),
        make(|| Multiplier::new(1, false).unwrap()),
        make(|| Multiplier::new(8, false).unwrap()),
        make(|| Multiplier::new(8, true).unwrap()),
        make(|| Multiplier::new(64, false).unwrap()),
        make(|| Multiplier::new(64, true).unwrap()),
        make(|| Divider::new(1, false).unwrap()),
        make(|| Divider::new(8, false).unwrap()),
        make(|| Divider::new(8, true).unwrap()),
        make(|| Divider::new(64, false).unwrap()),
        make(|| Divider::new(64, true).unwrap()),
        make(|| Alu::new(1)),
        make(|| Alu::new(8)),
        make(|| Alu::new(64)),
        make(|| Adder::new(8)),
        make(|| Adder::new(64)),
        make(|| FlipFlop::new(FlipFlopKind::D, None)),
        make(|| FlipFlop::new(FlipFlopKind::T, Some(true))),
        make(|| FlipFlop::new(FlipFlopKind::Jk, Some(false))),
        make(|| Latch::new(LatchKind::D)),
        make(|| Latch::new(LatchKind::Sr)),
        make(|| held(Wiring::Matrix)),
        make(|| held(Wiring::Encoded)),
        make(|| Sn76489::new(Sn76489Kind::Ti)),
        make(|| Sn76489::new(Sn76489Kind::Sega)),
        make(|| Ay::new(AyKind::Ay8910)),
        make(|| Ay::new(AyKind::Ym2149).separate(true)),
        make(Ppi8255::new),
        make(|| Pit8254::new(false)),
        make(|| Pit8254::new(true)),
        make(Z80Ctc::new),
        make(Z80Pio::new),
        make(|| Eeprom24::new(8, &[1, 2, 3], 0).unwrap()),
        make(|| Ds1307::new(None).unwrap()),
        make(Max7219::new),
        make(|| Tms9918::new(false)),
    ];
    let optional = ["en", "clr", "load", "cin", "set", "reset", "row", "add", "high", "shift"];
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut random = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let ones = |w: u32| if w == 64 { !0 } else { (1u64 << w) - 1 };
    for (make, float) in parts.iter().flat_map(|m| [(m, false), (m, true)]) {
        let (mut four, mut two) = (make(), make());
        let name = four.type_name();
        assert!(two.has_bits(), "{name}");
        let pins = four.pins();
        let mut host = PartHost::new(&pins);
        let n = pins.len();
        let (mut values, mut floating) = (vec![0u64; n], vec![0u64; n]);
        let mut out = vec![(0u64, 0u64); n];
        let mut driven: Vec<Option<Value>> = vec![None; n];
        let mut compared = 0;
        // The engine's part: the part is told which of its rising clocks
        // have risen (see `Component::rising_clocks`).
        let clocks = two.rising_clocks();
        let mut seen = 0u64;
        for step in 0..2000 {
            for (i, p) in pins.iter().enumerate().filter(|(_, p)| p.is_input()) {
                if float && optional.contains(&p.name.as_ref()) {
                    floating[i] = ones(p.width);
                    host.set_input(i, Value::z(p.width));
                    continue;
                }
                // Change few pins at a time, so edges come one by one.
                if step == 0 || random() % 4 == 0 {
                    values[i] = random() & ones(p.width);
                    host.set_input(i, Value::from_u64(p.width, values[i]));
                }
            }
            for (pin, v) in host.evaluate(four.as_mut(), 0, step == 0) {
                driven[*pin as usize] = Some(v.clone());
            }
            let level: u64 = (0..n as u32)
                .filter(|pin| clocks >> pin & 1 == 1)
                .fold(0, |m, pin| m | (values[pin as usize] & 1) << pin);
            let rose = level & !seen;
            seen = level;
            let mut io = BitIo::new(0, false, &values, &floating, &mut out).with_rose(rose);
            if step == 0 {
                two.init_bits(&mut io);
            } else {
                two.eval_bits(&mut io);
            }
            for (pin, v) in driven.iter().enumerate().filter_map(|(pin, v)| Some((pin, v.as_ref()?))) {
                let (bits, enabled) = out[pin];
                for bit in 0..v.width() {
                    let got = (bits >> bit & 1, enabled >> bit & 1);
                    let what =
                        || format!("{name} pin {} bit {bit} step {step} (floating: {float})", pins[pin].name);
                    match v.get(bit) {
                        Logic::Z => assert_eq!(got.1, 0, "{}", what()),
                        Logic::X => continue,
                        level => assert_eq!(got, ((level == Logic::One) as u64, 1), "{}", what()),
                    }
                    compared += 1;
                }
            }
        }
        // A counter never loaded or cleared and a latch never enabled
        // stay unknown.
        let unknown =
            float && ["counter", "d_latch"].contains(&name) && driven.iter().flatten().all(|v| !v.is_known());
        assert!(compared > 1000 || unknown, "{name}: only {compared} known bits to compare");
    }
}

/// Parts that say which inputs hold them as they are
/// ([`dls_core::EvalContext::hold`]) still put out what a part does that
/// looks at all its inputs each time, and are evaluated less often.
#[test]
fn held_parts_miss_nothing() {
    use dls_core::Component;
    use dls_core::sim::host::PartHost;
    let gate = |op, width| Box::new(move || Box::new(Gate::new(op, 3, width)) as Box<dyn Component>);
    let mut parts: Vec<Box<dyn Fn() -> Box<dyn Component>>> = Vec::new();
    for op in [GateOp::And, GateOp::Or, GateOp::Nand, GateOp::Nor, GateOp::Xor, GateOp::Xnor] {
        for width in [1, 2, 64, 65] {
            parts.push(gate(op, width));
        }
    }
    parts.push(Box::new(|| Box::new(TriState::new(2))));
    parts.push(Box::new(|| Box::new(Mux::new(2, 2).unwrap())));
    parts.push(Box::new(|| Box::new(Rom::new(2, 2, &[1, 2, 3, 0]).unwrap())));
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut random = move |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    for make in &parts {
        let pins = make().pins();
        let out = pins.len() - 1;
        let mut c = Circuit::new("t");
        let nets: Vec<NetId> = pins.iter().map(|p| c.add_net(p.name.to_string(), p.width).unwrap()).collect();
        let inputs: Vec<PartId> = (0..out)
            .map(|i| {
                let input = Box::new(Input::new(Value::zero(pins[i].width)));
                c.add_part(format!("input{i}"), input, &[("out", nets[i])]).unwrap()
            })
            .collect();
        let connected: Vec<(&str, NetId)> =
            pins.iter().zip(&nets).map(|(p, &net)| (p.name.as_ref(), net)).collect();
        c.add_part("part", make(), &connected).unwrap();
        let mut sim = Simulator::new(c);
        sim.run_for(US, &mut NullObserver).unwrap();
        let (steps, before) = (3000, sim.stats().evaluations);
        for step in 0..steps {
            let pin = random(out as u64) as usize;
            let width = pins[pin].width;
            // Mostly all zeros or all ones, which are what holds a gate.
            let value = match random(8) {
                0..3 => Value::zero(width),
                3..6 => Value::ones(width),
                6 => Value::from_u64(width.min(64), random(4) & ((1 << width.min(2)) - 1)),
                _ => [Value::x(width), Value::z(width)][random(2) as usize].clone(),
            };
            if value.width() == width {
                sim.set_input(inputs[pin], value).unwrap();
            }
            sim.run_for(US, &mut NullObserver).unwrap();
            let mut host = PartHost::new(&pins);
            for (i, &net) in nets[..out].iter().enumerate() {
                host.set_input(i, sim.value(net).clone());
            }
            let mut fresh = make();
            let name = fresh.type_name();
            let expected = host.evaluate(fresh.as_mut(), 0, true)[0].1.clone();
            assert_eq!(sim.value(nets[out]), &expected, "{name} {} step {step}", pins[out].width);
        }
        // Each step evaluates the input that was set, and the part only if
        // it is not held.
        let runs = sim.stats().evaluations - before;
        let always = matches!(make().type_name(), "xor" | "xnor") || pins[out].width > 64;
        assert!(always || runs < steps * 9 / 5, "{} {}: {runs}", make().type_name(), pins[out].width);
    }
}

/// Clocked parts that say a rise of their clock will do nothing
/// ([`dls_core::EvalContext::settle`]) do the same as when they are
/// evaluated on every edge, whatever their pins do, at once or in turn, and
/// are evaluated less often.
#[test]
fn settled_parts_miss_nothing() {
    use dls_core::{Component, SimConfig};
    type Make = fn() -> Box<dyn Component>;
    let parts: [Make; 11] = [
        || Box::new(Register::new(2, Some(Value::zero(2)))),
        || Box::new(Register::new(2, None)),
        || Box::new(Counter::new(2, None)),
        || Box::new(ShiftRegister::new(1, 3, None).unwrap()),
        || Box::new(Random::new(4, 0).unwrap()),
        || Box::new(ShiftRegister::new(2, 1, Some(Value::zero(2))).unwrap()),
        || Box::new(FlipFlop::new(FlipFlopKind::D, None)),
        || Box::new(FlipFlop::new(FlipFlopKind::T, Some(true))),
        || Box::new(FlipFlop::new(FlipFlopKind::Jk, Some(false))),
        || Box::new(Ram::new(2, 2, &[1, 2]).unwrap()),
        || Box::new(Ram::new(1, 1, &[]).unwrap()),
    ];
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut random = move |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    for make in parts {
        let pins = make().pins();
        let name = make().type_name();
        let clock = make().rising_clocks().trailing_zeros() as usize;
        let mut sims = [true, false].map(|skip_falls| {
            let mut c = Circuit::new("t");
            let nets: Vec<NetId> =
                pins.iter().map(|p| c.add_net(p.name.to_string(), p.width).unwrap()).collect();
            for (p, &net) in pins.iter().zip(&nets).filter(|(p, _)| p.is_input()) {
                let input = Box::new(Input::new(Value::zero(p.width)));
                c.add_part(format!("set_{}", p.name), input, &[("out", net)]).unwrap();
            }
            let connected: Vec<(&str, NetId)> =
                pins.iter().zip(&nets).map(|(p, &net)| (p.name.as_ref(), net)).collect();
            c.add_part("part", make(), &connected).unwrap();
            let mut sim = Simulator::with_config(c, SimConfig { skip_falls, ..SimConfig::default() });
            for net in nets {
                sim.watch(net);
            }
            sim
        });
        let mut logs = [Recorder::default(), Recorder::default()];
        for _ in 0..20_000 {
            // Mostly the clock alone; at times others, with it or not.
            let mut set = vec![];
            if random(4) != 0 {
                set.push(clock);
            }
            if random(4) == 0 {
                set.extend((0..pins.len()).filter(|&i| i != clock && pins[i].is_input() && random(3) == 0));
            }
            for i in set {
                let p = &pins[i];
                let value = match random(40) {
                    0 => Value::x(p.width),
                    1 => Value::z(p.width),
                    r => Value::from_u64(p.width, r & ((1 << p.width) - 1)),
                };
                for sim in &mut sims {
                    let input = sim.part(&format!("set_{}", p.name)).unwrap();
                    sim.set_input(input, value.clone()).unwrap();
                }
            }
            for (sim, log) in sims.iter_mut().zip(&mut logs) {
                sim.run_for(US, log).unwrap();
            }
        }
        assert!(logs[0].0.len() > 1000, "{name}");
        assert!(logs[0].0 == logs[1].0, "{name} does otherwise when settled");
        let [skipping, every] = sims.map(|sim| sim.stats().evaluations);
        assert!(skipping < every, "{name}: {skipping} of {every}");
    }
}

/// What a clocked part says it knows after its clock was unknown is so,
/// whichever level the clock really was at.
#[test]
fn clocked_parts_are_right_after_an_unknown_clock() {
    use dls_core::Component;
    type Make = fn() -> Box<dyn Component>;
    let parts: [Make; 8] = [
        || Box::new(Register::new(2, Some(Value::zero(2)))),
        || Box::new(Counter::new(2, Some(Value::zero(2)))),
        || Box::new(ShiftRegister::new(1, 3, Some(Value::zero(3))).unwrap()),
        || Box::new(Random::new(4, 0).unwrap()),
        || Box::new(FlipFlop::new(FlipFlopKind::D, Some(false))),
        || Box::new(FlipFlop::new(FlipFlopKind::T, Some(false))),
        || Box::new(FlipFlop::new(FlipFlopKind::Jk, Some(false))),
        || Box::new(Ram::new(2, 2, &[0, 1, 2, 3]).unwrap()),
    ];
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut random = move |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    for make in parts {
        let pins = make().pins();
        let name = make().type_name();
        let clock = make().rising_clocks().trailing_zeros() as usize;
        // With the clock unknown at times, and with it low, or high, then.
        let mut sims = [Value::x(1), bit(false), bit(true)].map(|unknown| {
            let mut c = Circuit::new("t");
            let nets: Vec<NetId> =
                pins.iter().map(|p| c.add_net(p.name.to_string(), p.width).unwrap()).collect();
            let mut inputs = Vec::new();
            for (p, &net) in pins.iter().zip(&nets) {
                let input = Box::new(Input::new(Value::zero(p.width)));
                inputs.push(
                    p.is_input()
                        .then(|| c.add_part(format!("set_{}", p.name), input, &[("out", net)]).unwrap()),
                );
            }
            let connected: Vec<(&str, NetId)> =
                pins.iter().zip(&nets).map(|(p, &net)| (p.name.as_ref(), net)).collect();
            c.add_part("part", make(), &connected).unwrap();
            let mut sim = Simulator::new(c);
            sim.run_for(US, &mut NullObserver).unwrap();
            (sim, nets, inputs, unknown)
        });
        let mut found = [0, 0];
        for step in 0..10_000 {
            let i = if random(2) == 0 { clock } else { random(pins.len() as u64) as usize };
            if !pins[i].is_input() {
                continue;
            }
            // Clears are rare, so that there is something to lose.
            let one_in = if ["clr", "set", "reset"].contains(&pins[i].name.as_ref()) { 8 } else { 1 };
            let level = random(1 << pins[i].width) * (random(one_in) == 0) as u64;
            let lost = i == clock && random(8) == 0;
            for (sim, _, inputs, unknown) in &mut sims {
                let value = if lost { unknown.clone() } else { Value::from_u64(pins[i].width, level) };
                sim.set_input(inputs[i].unwrap(), value).unwrap();
                sim.run_for(US, &mut NullObserver).unwrap();
            }
            for (o, pin) in pins.iter().enumerate().filter(|(_, p)| p.is_output()) {
                let [maybe, low, high] = [0, 1, 2].map(|s| sims[s].0.value(sims[s].1[o]).clone());
                for b in 0..pin.width {
                    let level = maybe.get(b);
                    found[(level == Logic::X) as usize] += 1;
                    if level != Logic::X {
                        let is = format!("{name} {} after step {step}", pin.name);
                        assert_eq!((level, level), (low.get(b), high.get(b)), "{is}");
                    }
                }
            }
        }
        assert!(found[0] > 1000 && found[1] > 100, "{name}: {found:?} known and unknown");
    }
}
