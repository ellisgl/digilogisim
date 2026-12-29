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
/// times that fall anywhere, until the simulator no longer knows one of
/// them. Gives how many times that was, of how many: none if there is one
/// that it does not know once the circuit has settled, or if that starts in
/// another state, as it can with nothing to say in which.
fn run_made_up(seed: u64, chips: &[&'static dls_parts::library::ChipInfo]) -> (usize, usize) {
    let (times, every) = (400, 30 * NS);
    let file = CircuitFile::from_ron(&random::circuit(seed, 40, chips)).unwrap();
    let Ok(mut k) = Kernel::with_timing(file.netlist().unwrap(), Timing::Delays) else { return (0, times) };
    let mut sim = Simulator::new(file.build().unwrap());
    let nets: Vec<(u32, NetId)> =
        (0..).zip(k.net_names()).filter_map(|(n, name)| Some((n, sim.net(name)?))).collect();
    let mut at = random::QUIET - 1;
    k.run_until(at).unwrap();
    sim.run_until(at, &mut NullObserver).unwrap();
    if nets.iter().any(|&(n, id)| sim.value(id).to_u64() != Some(k.value(n))) {
        return (0, times);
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
    let gates = random::chips(known);
    assert!(gates.len() > 40);
    for chips in [&[][..], &gates] {
        let runs: Vec<_> = (0..120).map(|seed| run_made_up(seed, chips)).collect();
        let (compared, all) = runs.iter().fold((0, 0), |sum, run| (sum.0 + run.0, sum.1 + run.1));
        assert!(compared * 6 > all, "{compared} of {all} times");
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
