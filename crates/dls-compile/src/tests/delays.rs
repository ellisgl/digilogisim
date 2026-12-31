//! The kernel with [`Timing::Delays`]: what a part drives comes after the
//! part's own delay, as in the simulator.

use super::*;
use dls_core::{MS, NetId, Value};
use kernel::{Kernel, Timing};

fn with_delays(file: &CircuitFile) -> Kernel {
    Kernel::with_timing(file.netlist().unwrap(), Timing::Delays).unwrap()
}

/// At each rise of the clock a pulse of 10 ns, for as long as an inverter
/// takes to follow it, and parts that are quicker and slower than that.
/// The counters count the pulses they see.
pub(super) const PULSES: &str = r#"Circuit(format_version: 5, name: "pulses", nets: {
    "clk": 1, "late": 1, "pulse": 1, "quick": 1, "slow": 1, "passed": 1, "uneven": 1, "word": 4,
    "pulses": 4, "missed": 4,
}, parts: {
    "clock": (kind: Clock(frequency: "1MHz"), pins: { "out": "clk" }),
    "not": (kind: Not(), pins: { "in": "clk", "out": "late" }, delay: "10ns"),
    "and": (kind: And(), pins: { "in0": "clk", "in1": "late", "out": "pulse" }, delay: "2ns"),
    "quick": (kind: Buffer(), pins: { "in": "pulse", "out": "quick" }, delay: "5ns"),
    "slow": (kind: Buffer(), pins: { "in": "pulse", "out": "slow" }, delay: "20ns"),
    "passed": (kind: Buffer(), pins: { "in": "pulse", "out": "passed" }, delay: "20ns", delay_mode: Transport),
    "uneven": (kind: Buffer(), pins: { "in": "pulse", "out": "uneven" }, delay: "3ns/30ns"),
    "word": (kind: Merge(fields: [1, 1, 1, 1]), delay: "10ns",
        pins: { "in0": "pulse", "in1": "clk", "in2": "pulse", "in3": "late", "out": "word" }),
    "seen": (kind: Counter(width: 4, initial: "0"), pins: { "clk": "pulse", "q": "pulses" }),
    "not_seen": (kind: Counter(width: 4, initial: "0"), pins: { "clk": "slow", "q": "missed" }),
})"#;

/// A pulse shorter than a part's delay does not get through it, and one
/// that is longer comes out as long as it went in, unless the part takes
/// longer to fall than to rise. A transport delay lets every pulse through.
#[test]
fn a_part_swallows_pulses_shorter_than_its_delay() {
    let file = CircuitFile::from_ron(PULSES).unwrap();
    let (mut k, mut sim) = (with_delays(&file), Simulator::new(file.build().unwrap()));
    let mut changes = std::collections::BTreeMap::new();
    // From when the simulator knows them all.
    for ns in 100..1000 {
        k.run_until(ns * NS).unwrap();
        sim.run_until(ns * NS, &mut NullObserver).unwrap();
        for (n, name) in k.net_names().iter().enumerate() {
            // A pin that is not wired has a net only there.
            let (value, Some(id)) = (k.value(n as u32), sim.net(name)) else { continue };
            assert_eq!(sim.value(id).to_u64(), Some(value), "{name} at {ns} ns");
            let changes: &mut Vec<(Time, u64)> = changes.entry(name.clone()).or_default();
            if changes.last().is_none_or(|last| last.1 != value) {
                changes.push((ns, value));
            }
        }
    }
    // When each net changes, in the nanoseconds after the clock's first
    // rise, and to what.
    let after =
        |name: &str| changes[name][1..].iter().map(|&(ns, v)| (ns as i64 - 500, v)).collect::<Vec<_>>();
    assert_eq!(after("clk"), [(0, 1)]);
    assert_eq!(after("pulse"), [(2, 1), (12, 0)]);
    assert_eq!(after("quick"), [(7, 1), (17, 0)]);
    assert_eq!(after("slow"), []);
    assert_eq!(after("passed"), [(22, 1), (32, 0)]);
    assert_eq!(after("uneven"), [(5, 1), (42, 0)]);
    // Each bit that changes, the last after 12 ns, takes back the change of
    // the whole pin that was to come.
    assert_eq!(after("word"), [(22, 0b0010)]);
    assert_eq!((after("pulses").len(), after("missed").len()), (1, 0));
}

/// Every example that depends on its parts' delays, and others of all
/// kinds, run as in the simulator before every clock edge, settled or not.
#[test]
fn circuits_run_with_their_delays_as_in_the_simulator() {
    let examples = [
        "counter.ron",
        "two_clocks.ron",
        "ripple_counter.ron",
        "sap1/sap1.ron",
        "ttl8/ttl8.ron",
        "micro6502/micro6502.ron",
        "eprommint/eprommint.ron",
        "slice16/slice16.ron",
        "mcs4/mcs4.ron",
        "altair8800/altair8800.ron",
        "egl80/egl80.ron",
        "sprite80/sprite80.ron",
        "plugins/lfsr-noise/noise.ron",
    ];
    let mut circuits: Vec<(&str, CircuitFile)> = examples.map(|path| (path, example(path))).into();
    let texts = [
        ("crossed taps", crossed_taps_text()),
        ("shared wire", shared_wire_text()),
        ("crossed parts", crossed_parts_text()),
        ("wiring", wiring_text()),
        ("numbers", numbers_text()),
        ("starting", starting_text()),
        ("large", large_text()),
        ("pulses", PULSES.to_string()),
    ];
    circuits.extend(texts.map(|(name, text)| (name, CircuitFile::from_ron(&text).unwrap())));
    for (name, file) in &circuits {
        let verified = verify(file, &mut with_delays(file), MS).unwrap();
        assert_eq!(verified.mismatches, [], "{name}");
        assert!(verified.compared >= 4, "{name}: {verified}");
    }
}

/// Notes whether a net is given a value that is not known.
struct Unknown(bool);

impl dls_core::Observer for Unknown {
    fn net_changed(&mut self, _: Time, _: NetId, value: &Value) {
        self.0 |= value.to_u64().is_none();
    }
}

/// Runs the circuit made up from `seed` with its delays beside the
/// simulator, setting its inputs now and then, and compares every net at
/// times that fall anywhere, from the start on and until the simulator no
/// longer knows one of them. Gives how many times that was, of how many: none
/// if there is one that it does not know once the circuit has settled.
fn run_made_up(seed: u64, chips: &[&'static dls_parts::library::ChipInfo], contacts: bool) -> (usize, usize) {
    let (times, every) = (400, 30 * NS);
    let file = CircuitFile::from_ron(&random::circuit(seed, 40, chips, contacts)).unwrap();
    let Ok(mut k) = Kernel::with_timing(file.netlist().unwrap(), Timing::Delays) else { return (0, times) };
    let mut sim = Simulator::new(file.build().unwrap());
    let nets: Vec<(u32, NetId)> =
        (0..).zip(k.net_names()).filter_map(|(n, name)| Some((n, sim.net(name)?))).collect();
    // It starts at the time at which the simulator has settled.
    let mut at = k.now();
    sim.run_until(at, &mut NullObserver).unwrap();
    if nets.iter().any(|&(_, id)| sim.value(id).to_u64().is_none()) {
        return (0, times);
    }
    for &(n, id) in &nets {
        let name = &k.net_names()[n as usize];
        assert_eq!(sim.value(id).to_u64(), Some(k.value(n)), "circuit {seed}: {name} at the start");
    }
    nets.iter().for_each(|&(_, id)| sim.watch(id));
    let mut random = random::Random::new(!seed);
    let inputs = random::inputs(&file);
    let mut unknown = Unknown(false);
    for time in 0..times {
        at += 1 + random.next() % (2 * every);
        k.run_until(at).unwrap();
        sim.run_until(at, &mut unknown).unwrap();
        if unknown.0 {
            return (time, times);
        }
        for &(n, id) in &nets {
            let (value, name) = (sim.value(id).to_u64(), &k.net_names()[n as usize]);
            assert_eq!(value, Some(k.value(n)), "circuit {seed}: {name} at {at} ps");
        }
        let (name, width) = &inputs[random.below(inputs.len())];
        let value = random.next() & ((1 << width) - 1);
        k.set_input(name, value).unwrap();
        sim.set_input(sim.part(name).unwrap(), Value::from_u64(*width, value)).unwrap();
    }
    (times, times)
}

/// Circuits made up at random, with delays made up too, run as in the
/// simulator at any time, whatever is on its way then.
#[test]
fn made_up_circuits_run_with_their_delays_as_in_the_simulator() {
    // The chips whose outputs are known once their inputs are.
    let known = |chip: &dls_parts::library::ChipInfo| {
        chip.dip.is_some() && chip.build(&Default::default()).is_ok_and(|part| !part.is_sequential())
    };
    let (gates, all) = (random::chips(known), random::chips(|_| true));
    assert!(gates.len() > 40);
    let sets = [&[][..], &gates, &all].into_iter().flat_map(|chips| [(chips, false), (chips, true)]);
    for (chips, contacts) in sets {
        let runs: Vec<_> = (0..120).map(|seed| run_made_up(seed, chips, contacts)).collect();
        let (compared, all) = runs.iter().fold((0, 0), |sum, run| (sum.0 + run.0, sum.1 + run.1));
        assert!(compared * 6 > all, "{compared} of {all} times, contacts: {contacts}");
    }
}

/// A clock so fast that a part is still to fall when it rises again: every
/// edge is verified if the kernel has the delays, and passed over if not.
#[test]
fn verification_compares_what_has_not_settled() {
    let text = PULSES.replace("1MHz", "20MHz").replace("3ns/30ns", "3ns/45ns");
    let file = CircuitFile::from_ron(&text).unwrap();
    let verified = verify(&file, &mut with_delays(&file), 10 * dls_core::US).unwrap();
    assert_eq!((&verified.mismatches[..], verified.skipped), (&[][..], 1), "{verified}");
    assert!(verified.compared > 190, "{verified}");
    let mut steps = Kernel::new(file.netlist().unwrap()).unwrap();
    let verified = verify(&file, &mut steps, 10 * dls_core::US).unwrap();
    assert!(verified.skipped > 100, "{verified}");
}

/// A circuit is run in steps unless it goes wrong with that, and right with
/// its parts' delays.
#[test]
fn a_circuit_gets_the_timing_it_needs() {
    let needs = |file: &CircuitFile| needs(file).unwrap();
    for path in ["counter.ron", "ring_oscillator.ron", "tristate_bus.ron", "adder4.ron", "switches_spdt.ron"]
    {
        let steps = Needs { timing: Timing::Steps, differs: None };
        assert_eq!(needs(&example(path)), steps, "{path}");
    }
    // Registers that take what is on a bus before slower memories change it.
    let mint = needs(&example("eprommint/eprommint.ron"));
    assert_eq!(mint.timing, Timing::Delays);
    assert!(mint.differs.unwrap().starts_with("address_Q0 at 22.499999us"));
    // Pulses that some parts swallow.
    let pulses = needs(&CircuitFile::from_ron(PULSES).unwrap());
    assert_eq!(pulses.timing, Timing::Delays);
    let how = pulses.differs.unwrap();
    assert!(how.starts_with("missed at ") && how.contains("compiled 0x1, interactive 0"), "{how}");
    // A loop that takes no time to go round, unless it is given its own.
    let gate = needs(&CircuitFile::from_ron(UNSETTLED[0].1).unwrap());
    assert_eq!(gate.timing, Timing::Delays);
    assert!(gate.differs.unwrap().contains("does not settle"));
    // One that cannot start either way is run in steps, for what it is.
    let flip = needs(&CircuitFile::from_ron(UNSETTLED[1].1).unwrap());
    assert_eq!(flip.timing, Timing::Steps);
    assert!(flip.differs.unwrap().contains("does not settle"));
}

/// The program of a circuit that depends on its parts' delays has them,
/// and why is said, unless one without them is asked for.
#[test]
fn a_program_has_the_delays_its_circuit_needs() {
    let workspace = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dir = std::env::temp_dir().join(format!("dls-delays-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let circuit = dir.join("pulses.ron");
    std::fs::write(&circuit, PULSES.replace("1MHz", "10kHz")).unwrap();
    let (native, web) = (crate::Mode::Kernel, crate::Mode::Web);
    for (mode, timing) in [(native, None), (web, None), (native, Some(Timing::Steps))] {
        let written = crate::program::write(&circuit, &dir, &workspace, mode, timing).unwrap();
        assert_eq!(written.warnings, [""; 0], "{mode:?} {timing:?}");
        assert_eq!(written.delays.is_some(), timing.is_none(), "{mode:?} {timing:?}");
        let code = std::fs::read_to_string(dir.join("src/code.rs")).unwrap();
        assert_eq!(code.contains("Timing::Delays"), timing.is_none(), "{mode:?} {timing:?}");
    }
    // One that is not right either way is written all the same, and said so.
    std::fs::write(&circuit, UNSETTLED[1].1).unwrap();
    let written = crate::program::write(&circuit, &dir, &workspace, native, None).unwrap();
    assert!(written.delays.is_none() && written.warnings.len() == 1, "{:?}", written.warnings);
    assert!(written.warnings[0].contains("does not settle"), "{:?}", written.warnings);
    std::fs::remove_dir_all(&dir).ok();
}

/// The example of switches with contacts, thrown every way, with both
/// timings: signals picked and sent, a pull-up passed on, lines swapped.
#[test]
fn switches_with_contacts_run_as_in_the_simulator() {
    let file = example("switches_spdt.ron");
    let switches = ["pick", "pulled", "route", "reverse"];
    for timing in [Timing::Steps, Timing::Delays] {
        let mut k = Kernel::with_timing(file.netlist().unwrap(), timing).unwrap();
        let mut sim = Simulator::new(file.build().unwrap());
        // Every way in turn, one switch thrown at a time; and what the
        // first nets are with each.
        let mut at = 0;
        for turn in 0..32u64 {
            let thrown = turn ^ turn >> 1;
            for (i, name) in switches.iter().enumerate() {
                let to_b = thrown >> i & 1;
                k.set_input(name, to_b).unwrap();
                sim.set_input(sim.part(name).unwrap(), Value::from_u64(1, to_b)).unwrap();
            }
            for _ in 0..3 {
                at += 3 * dls_core::US;
                k.run_until(at).unwrap();
                sim.run_until(at, &mut NullObserver).unwrap();
                for (n, name) in k.net_names().iter().enumerate() {
                    let simulated = sim.value(sim.net(name).unwrap()).to_u64();
                    assert_eq!(Some(k.value(n as u32)), simulated, "{name} at {at} ps, {thrown:04b}");
                }
                let net = |name: &str| k.value(k.net(name).unwrap());
                let [pick, pulled, route, reverse] = [0, 1, 2, 3].map(|i| thrown >> i & 1);
                assert_eq!([net("picked"), net("pulled_out")], [pick, 1 - pulled]);
                let clk = net("clk");
                assert_eq!([net("left"), net("right")], [clk * (1 - route), clk * route]);
                assert_eq!([net("x"), net("y")], [1 - reverse, reverse]);
            }
        }
    }
}

/// Each chip of analog switches, with every level of its controls, passing
/// signals on from its common pins, and to them.
#[test]
fn analog_switches_run_as_in_the_simulator() {
    use dls_core::PinDir;
    for (chip, controls) in [("4051", 4), ("4052", 3), ("4053", 4), ("4066", 4)] {
        let info = dls_parts::library::chips().into_iter().find(|c| c.name == chip).unwrap();
        let pins = info.build(&Default::default()).unwrap().pins();
        for (from_common, timing) in
            [(false, Timing::Steps), (true, Timing::Steps), (false, Timing::Delays), (true, Timing::Delays)]
        {
            let (mut nets, mut parts, mut wires) = (String::new(), String::new(), String::new());
            let mut inputs = Vec::new();
            for spec in &pins {
                let pin = &spec.name;
                let common = pin.ends_with("COM") || chip == "4066" && pin.ends_with('1');
                nets += &format!("\"{pin}\": 1, ");
                wires += &format!("\"{pin}\": \"{pin}\", ");
                let kind = if spec.dir == PinDir::In || common == from_common {
                    inputs.push(format!("in {pin}"));
                    "Input()"
                } else {
                    "PullUp()"
                };
                parts += &format!("\"in {pin}\": (kind: {kind}, pins: {{ \"out\": \"{pin}\" }}),\n");
            }
            let text = format!(
                "Circuit(format_version: 5, name: \"analog\", nets: {{ {nets} }}, parts: {{ {parts}
                \"chip\": (kind: Chip(name: \"{chip}\"), pins: {{ {wires} }}) }})"
            );
            let file = CircuitFile::from_ron(&text).unwrap();
            let mut k = Kernel::with_timing(file.netlist().unwrap(), timing).unwrap();
            let mut sim = Simulator::new(file.build().unwrap());
            let signals = inputs.len() - controls;
            let mut passed = 0;
            for turn in 0..(1u64 << controls) * (signals as u64 + 1) {
                // The controls come first, then the signals: all low, or one
                // of them high.
                let (levels, high) = (turn & ((1 << controls) - 1), turn >> controls);
                let set = levels | (1 << high >> 1) << controls;
                for (i, name) in inputs.iter().enumerate() {
                    k.set_input(name, set >> i & 1).unwrap();
                    sim.set_input(sim.part(name).unwrap(), Value::from_u64(1, set >> i & 1)).unwrap();
                }
                let at = (turn + 1) * dls_core::US;
                k.run_until(at).unwrap();
                sim.run_until(at, &mut NullObserver).unwrap();
                for (n, name) in k.net_names().iter().enumerate() {
                    let simulated = sim.value(sim.net(name).unwrap()).to_u64();
                    let how = format!("{chip} {name}, {set:b}, {timing:?}");
                    assert_eq!(Some(k.value(n as u32)), simulated, "{how}");
                    let input = pins.iter().any(|p| p.name == *name && p.dir == PinDir::In);
                    passed += (!input && simulated == Some(0) && set >> controls == 0) as usize;
                }
            }
            // With all signals low, more nets are than those driven so.
            assert!(passed > signals << controls, "{chip} passes nothing on");
        }
    }
}

/// Switches side by side and round in rings, on a net with a bus tap,
/// thrown every way with both timings.
#[test]
fn rings_of_contacts_run_as_in_the_simulator() {
    const RING: &str = r#"Circuit(format_version: 5, name: "ring",
        nets: { "src": 1, "mid": 1, "end": 1, "far": 1, "bus": 2 },
        parts: {
            "in": (kind: Input(), pins: { "out": "src" }),
            "stop": (kind: Throw(), pins: { "c": "src", "a": "mid" }),
            "one": (kind: Throw(), pins: { "c": "mid", "a": "end", "b": "far" }),
            "two": (kind: Throw(poles: 2), pins: { "c1": "mid", "a1": "end", "c2": "far", "b2": "end" }),
            "tap": (kind: Tap(fields: [1, 1]), pins: { "bus": "bus", "f0": "end" }),
            "pull bus": (kind: PullDown(width: 2), pins: { "out": "bus" }),
            "pull": (kind: PullDown(), pins: { "out": "end" }),
            "pull far": (kind: PullUp(), pins: { "out": "far" }),
        })"#;
    let file = CircuitFile::from_ron(RING).unwrap();
    let inputs = ["in", "stop", "one", "two"];
    for timing in [Timing::Steps, Timing::Delays] {
        let mut k = Kernel::with_timing(file.netlist().unwrap(), timing).unwrap();
        let mut sim = Simulator::new(file.build().unwrap());
        let mut random = random::Random::new(1);
        let mut at = 0;
        for turn in 0..200 {
            let levels = random.next() & 15;
            for (i, name) in inputs.iter().enumerate() {
                k.set_input(name, levels >> i & 1).unwrap();
                sim.set_input(sim.part(name).unwrap(), Value::from_u64(1, levels >> i & 1)).unwrap();
            }
            at += dls_core::US;
            k.run_until(at).unwrap();
            sim.run_until(at, &mut NullObserver).unwrap();
            for name in ["src", "mid", "end", "far"] {
                // A level that is known in the simulator: what floats, or
                // is fought over, is 0 or 1 to a compiled program.
                if let Some(simulated) = sim.value(sim.net(name).unwrap()).to_u64() {
                    let how = format!("{name}, {levels:04b}, turn {turn}, {timing:?}");
                    assert_eq!(k.value(k.net(name).unwrap()), simulated, "{how}");
                }
            }
        }
        // Stopped, with both of the others closed: nothing is held.
        for (name, level) in [("in", 1), ("stop", 0), ("one", 0), ("two", 0)] {
            k.set_input(name, level).unwrap();
        }
        k.run_until(at + dls_core::US).unwrap();
        assert_eq!(k.value(k.net("end").unwrap()), 1);
        k.set_input("stop", 1).unwrap();
        k.run_until(at + 2 * dls_core::US).unwrap();
        assert_eq!(k.value(k.net("end").unwrap()), 0, "{timing:?}");
    }
}

/// Relays: one that holds itself in by a contact beside the button's until
/// another breaks the circuit, and one worked by an open-drain line, with
/// contacts that take different times to pull in and to let go.
pub const RELAYS: &str = r#"Circuit(format_version: 5, name: "relays",
    nets: {
        "clk": 1, "high": 1, "low": 1, "fed": 1, "coil": 1,
        "line": 1, "sink": 1, "left": 4, "right": 4, "either": 4, "on": 1,
    },
    parts: {
        "clock": (kind: Clock(frequency: "20kHz"), pins: { "out": "clk" }),
        "vcc": (kind: Constant(value: "1"), pins: { "out": "high" }),
        "gnd": (kind: Constant(value: "0"), pins: { "out": "low" }),
        "stop": (kind: Throw(), pins: { "c": "high", "a": "fed" }),
        "start": (kind: Throw(), pins: { "c": "fed", "b": "coil" }),
        "hold": (kind: Relay(poles: 2), delay: "5us/3us", pins: {
            "coil1": "coil", "coil2": "low", "c1": "fed", "b1": "coil", "c2": "clk", "b2": "on",
        }),
        "coil pull": (kind: PullDown(), pins: { "out": "coil" }),
        "on pull": (kind: PullUp(), pins: { "out": "on" }),
        "pick": (kind: Input(), pins: { "out": "sink" }),
        "drain": (kind: TriState(), pins: { "in": "low", "en": "sink", "out": "line" }),
        "swap": (kind: Relay(width: 4), delay: "2us/7us", pins: {
            "coil1": "high", "coil2": "line", "c": "either", "a": "left", "b": "right",
        }),
        "count": (kind: Counter(width: 4), pins: { "clk": "clk", "q": "left" }),
        "nine": (kind: Input(width: 4, initial: "9"), pins: { "out": "right" }),
    })"#;

/// Relays run as in the simulator with both timings, and do what they
/// are wired to.
#[test]
fn relays_run_as_in_the_simulator() {
    let file = CircuitFile::from_ron(RELAYS).unwrap();
    let us = dls_core::US;
    for timing in [Timing::Steps, Timing::Delays] {
        let mut k = Kernel::with_timing(file.netlist().unwrap(), timing).unwrap();
        let mut sim = Simulator::new(file.build().unwrap());
        let mut at = 0;
        // Sets an input, and gives the nets after so many microseconds.
        let mut after = |set: Option<(&str, u64)>, wait: Time, net: &str| {
            if let Some((name, level)) = set {
                k.run_until(at - us / 16).unwrap();
                sim.run_until(at - us / 16, &mut NullObserver).unwrap();
                k.set_input(name, level).unwrap();
                sim.set_input(sim.part(name).unwrap(), Value::from_u64(1, level)).unwrap();
            }
            for _ in 0..wait * 4 {
                at += us / 4;
                // Away from the edges and from what the inputs set off,
                // which comes some nanoseconds sooner in steps.
                k.run_until(at - us / 8).unwrap();
                sim.run_until(at - us / 8, &mut NullObserver).unwrap();
                for (n, name) in k.net_names().iter().enumerate() {
                    if let Some(simulated) = sim.net(name).and_then(|net| sim.value(net).to_u64()) {
                        assert_eq!(k.value(n as u32), simulated, "{name} at {at} ps, {timing:?}");
                    }
                }
            }
            k.value(k.net(net).unwrap())
        };
        assert_eq!(after(None, 10, "coil"), 0);
        assert_eq!(after(Some(("start", 1)), 4, "coil"), 1);
        assert_eq!(after(Some(("start", 0)), 10, "coil"), 0, "too short to pull in");
        assert_eq!(after(Some(("start", 1)), 6, "coil"), 1);
        assert_eq!(after(Some(("start", 0)), 60, "coil"), 1, "it holds itself in");
        assert_eq!(after(Some(("start", 1)), 6, "coil"), 1);
        assert_eq!(after(Some(("stop", 1)), 2, "coil"), 0, "with both contacts closed");
        assert_eq!(after(Some(("start", 0)), 6, "coil"), 0);
        assert_eq!(after(Some(("stop", 0)), 9, "coil"), 0);
        assert_ne!(after(None, 1, "either"), 9, "the line floats: no current");
        assert_ne!(after(Some(("pick", 1)), 1, "either"), 9);
        assert_eq!(after(None, 2, "either"), 9);
        assert_eq!(after(Some(("pick", 0)), 6, "either"), 9);
        assert_ne!(after(None, 2, "either"), 9);
    }
}

/// Circuits made up at random start as they stand in the simulator once they
/// have settled there, whatever the timing and whichever part was quicker.
#[test]
fn made_up_circuits_start_as_in_the_simulator() {
    let all = random::chips(|_| true);
    let mut alike = 0;
    for seed in 0..300 {
        let file = CircuitFile::from_ron(&random::circuit(seed, 40, &all, seed % 2 == 1)).unwrap();
        for timing in [Timing::Steps, Timing::Delays] {
            let Ok(k) = Kernel::with_timing(file.netlist().unwrap(), timing) else { continue };
            let mut sim = Simulator::new(file.build().unwrap());
            sim.run_until(k.now(), &mut NullObserver).unwrap();
            let nets = (0..).zip(k.net_names()).filter_map(|(n, name)| Some((n, name, sim.net(name)?)));
            let nets: Vec<_> = nets.map(|(n, name, id)| (name, k.value(n), sim.value(id).to_u64())).collect();
            // What follows from something not known is anyone's guess.
            if nets.iter().any(|(_, _, simulated)| simulated.is_none()) {
                continue;
            }
            for (name, compiled, simulated) in nets {
                assert_eq!(Some(compiled), simulated, "circuit {seed}, {timing:?}: {name}");
            }
            alike += 1;
        }
    }
    assert!(alike > 300, "{alike}");
}

/// A program starts at the time at which its circuit has settled, with the
/// wake-ups that parts have asked for by then still to come.
#[test]
fn a_program_goes_on_from_where_the_simulator_settled() {
    let text = r#"Circuit(
        format_version: 5, name: "start",
        nets: { "on": 1, "off": 1, "a": 1, "q": 1, "nq": 1 },
        parts: {
            "on": (kind: Constant(width: 1, value: "1"), pins: { "out": "on" }),
            "off": (kind: Constant(width: 1, value: "0"), pins: { "out": "off" }),
            "relay": (kind: Relay(poles: 1, width: 1), delay: "50ns",
                pins: { "coil1": "on", "coil2": "off", "c": "a", "a": "off", "b": "on" }),
            "not": (kind: Not(width: 1), delay: "5ns", pins: { "in": "a", "out": "nq" }),
            "buffer": (kind: Buffer(width: 1), delay: "7ns", pins: { "in": "nq", "out": "q" }),
        },
    )"#;
    let file = CircuitFile::from_ron(text).unwrap();
    for timing in [Timing::Steps, Timing::Delays] {
        let mut k = Kernel::with_timing(file.netlist().unwrap(), timing).unwrap();
        let of = |k: &Kernel, name: &str| k.value(k.net(name).unwrap());
        // The gates have settled, and the relay's contacts are to move.
        assert_eq!((k.now(), of(&k, "a"), of(&k, "q")), (12 * NS, 0, 1), "{timing:?}");
        k.run_until(50 * NS - 1).unwrap();
        assert_eq!((of(&k, "a"), of(&k, "q")), (0, 1), "{timing:?}");
        k.run_until(62 * NS).unwrap();
        assert_eq!((of(&k, "a"), of(&k, "q")), (1, 0), "{timing:?}");
    }
}
