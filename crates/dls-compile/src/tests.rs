use super::*;
use dls_core::{NS, NullObserver, Simulator, Time};
use dls_format::CircuitFile;
use kernel::Timing;

mod delays;
mod random;

/// An `n`-bit counter whose incrementer is gates: a half adder a bit,
/// rippling the carry, feeding a register on a 1 MHz clock.
fn gate_counter(n: usize) -> CircuitFile {
    let mut nets = String::from("\"clk\": 1, \"q\": %N, \"d\": %N, \"one\": 1, ");
    let mut parts = String::from(
        "\"clock\": (kind: Clock(frequency: \"1MHz\"), pins: { \"out\": \"clk\" }),
         \"reg\": (kind: Register(width: %N, initial: \"0\"), pins: { \"d\": \"d\", \"clk\": \"clk\", \"q\": \"q\" }),
         \"c0\": (kind: Constant(value: \"1\"), pins: { \"out\": \"one\" }),",
    );
    let fields = vec!["1"; n].join(", ");
    let mut split = String::new();
    let mut merge = String::new();
    for i in 0..n {
        nets.push_str(&format!("\"q{i}\": 1, \"s{i}\": 1, \"c{}\": 1, ", i + 1));
        let carry = if i == 0 { "one".to_string() } else { format!("c{i}") };
        parts.push_str(&format!(
            "\"x{i}\": (kind: Xor(), pins: {{ \"in0\": \"q{i}\", \"in1\": \"{carry}\", \"out\": \"s{i}\" }}),
             \"a{i}\": (kind: And(), pins: {{ \"in0\": \"q{i}\", \"in1\": \"{carry}\", \"out\": \"c{}\" }}),",
            i + 1
        ));
        split.push_str(&format!("\"out{i}\": \"q{i}\", "));
        merge.push_str(&format!("\"in{i}\": \"s{i}\", "));
    }
    parts.push_str(&format!(
        "\"split\": (kind: Split(fields: [{fields}]), pins: {{ \"in\": \"q\", {split} }}),
         \"merge\": (kind: Merge(fields: [{fields}]), pins: {{ {merge}\"out\": \"d\" }}),"
    ));
    let text = format!(
        "Circuit(format_version: 2, name: \"gate_counter\", nets: {{ {nets} }}, parts: {{ {parts} }})"
    )
    .replace("%N", &n.to_string());
    CircuitFile::from_ron(&text).unwrap()
}

/// A circuit from `examples/`, with the example plugin installed for the
/// circuits that use it.
fn example(path: &str) -> CircuitFile {
    dls_parts::library::install(&lfsr_noise::PLUGIN).unwrap();
    let full = format!("{}/../../examples/{path}", env!("CARGO_MANIFEST_DIR"));
    CircuitFile::load(std::path::Path::new(&full)).unwrap()
}

/// Runs `path` interactively and compiled, and compares every net at
/// `samples` times, `step` apart from `start`: the times should fall
/// between clock edges, once the gates have settled.
fn compare(path: &str, start: Time, step: Time, samples: usize) {
    compare_file(path, example(path), start, step, samples);
}

fn compare_file(path: &str, file: CircuitFile, start: Time, step: Time, samples: usize) {
    compare_nets(path, file, SimConfig::default(), start, step, samples, |_| true);
}

/// As [`compare`], both run with `config`, for the nets `pick` chooses.
fn compare_nets(
    path: &str,
    file: CircuitFile,
    config: SimConfig,
    start: Time,
    step: Time,
    samples: usize,
    pick: impl Fn(&str) -> bool,
) {
    let mut sim = Simulator::with_config(file.build().unwrap(), config.clone());
    let plan = plan(file.netlist().unwrap()).unwrap();
    let names: Vec<(usize, String)> =
        plan.net_names.iter().take(file.netlist().unwrap().nets.len()).cloned().enumerate().collect();
    let block = plan.interpreter();
    let mut compiled = plan.simulator_with(Box::new(block), config);
    let mut checked = 0;
    for k in 0..samples {
        let t = start + step * k as Time;
        sim.run_until(t, &mut NullObserver).unwrap();
        compiled.run_until(t, &mut NullObserver).unwrap();
        for (_, name) in names.iter().filter(|(_, n)| pick(n)) {
            let Some(id) = sim.net(name) else { continue };
            let mine = compiled.net(name).unwrap();
            assert_eq!(compiled.value(mine), sim.value(id), "{path}: net {name} at {t} ps");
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
fn a_counter_of_gates_counts_as_in_the_simulator() {
    compare_file("gate_counter", gate_counter(16), 450 * NS, 500 * NS, 200);
}

/// Each clock's edges come in time order, whatever the other does.
#[test]
fn two_clock_domains_count_as_in_the_simulator() {
    let file = example("two_clocks.ron");
    compare_nets("two_clocks.ron", file, SimConfig::default(), 0, 37 * NS, 2000, |n| n.ends_with("_count"));
}

#[test]
fn the_sap1_computer_runs_as_in_the_simulator() {
    compare("sap1/sap1.ron", 4500 * NS, 5000 * NS, 400);
}

#[test]
fn the_6502_computer_runs_as_in_the_simulator() {
    compare("micro6502/micro6502.ron", 450 * NS, 500 * NS, 4000);
}

#[test]
fn the_ttl_computer_runs_as_in_the_simulator() {
    compare("ttl8/ttl8.ron", 450 * NS, 500 * NS, 4000);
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
    for path in ["micro6502/micro6502.ron", "sap1/sap1.ron", "ttl8/ttl8.ron", "gate_counter"] {
        let file = if path == "gate_counter" { gate_counter(64) } else { example(path) };
        let mut sim = Simulator::new(file.build().unwrap());
        let t0 = std::time::Instant::now();
        sim.run_until(100 * dls_core::MS, &mut NullObserver).unwrap();
        let a = t0.elapsed();
        let mut c = plan(file.netlist().unwrap()).unwrap().simulator();
        let t0 = std::time::Instant::now();
        c.run_until(100 * dls_core::MS, &mut NullObserver).unwrap();
        let b = t0.elapsed();
        let mut k = kernel::Kernel::new(file.netlist().unwrap()).unwrap();
        let t0 = std::time::Instant::now();
        k.run_until(100 * dls_core::MS).unwrap();
        let kt = t0.elapsed();
        eprintln!(
            "{path}: interactive {a:?}, compiled {b:?}, kernel {kt:?} ({} evaluations) for 100 ms\n  sim {:?}\n  compiled {:?}",
            k.evaluations(),
            sim.stats(),
            c.stats()
        );
    }
}

/// Writes the 6502 computer out as a crate, builds it with cargo, runs it
/// and compares every net with the interpreter's.
#[test]
fn generated_code_builds_and_runs_as_the_interpreter() {
    let workspace = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
    let circuit = workspace.join("examples/micro6502/micro6502.ron");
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
    let mut sim = p.simulator();
    sim.run_until(2 * dls_core::MS, &mut NullObserver).unwrap();
    let expected: String =
        names.iter().map(|n| format!("{n} {}\n", sim.value(sim.net(n).unwrap()))).collect();
    assert_eq!(dumped, expected);
    std::fs::remove_dir_all(&dir).ok();
}

/// Combinational parts are computed in the block; sequential ones keep
/// their delays in the simulator.
#[test]
fn combinational_parts_join_the_block() {
    let p = plan(example("sap1/sap1.ron").netlist().unwrap()).unwrap();
    let parts: Vec<&str> = p
        .groups
        .iter()
        .flat_map(|g| &g.ops)
        .filter(|o| matches!(o.kind, OpKind::Part(_)))
        .map(|o| o.part.as_str())
        .collect();
    for name in ["microcode", "alu", "step_decoder"] {
        assert!(parts.contains(&name), "{name} in {parts:?}");
    }
    for name in ["pc", "a_reg", "ram", "osc"] {
        assert!(!parts.contains(&name), "{name} in {parts:?}");
    }
}

/// Runs `file` interactively and in the kernel, and compares the known
/// bits of the nets `pick` chooses at each of `times`, which should fall
/// where the simulator's parts have settled.
fn compare_kernel_at(path: &str, file: CircuitFile, times: &[Time], pick: impl Fn(&str) -> bool) {
    let mut sim = Simulator::new(file.build().unwrap());
    let netlist = file.netlist().unwrap();
    let names: Vec<String> = netlist.nets.iter().map(|n| n.name.clone()).filter(|n| pick(n)).collect();
    let mut k = kernel::Kernel::new(netlist).unwrap();
    let mut checked = 0;
    for &t in times {
        sim.run_until(t, &mut NullObserver).unwrap();
        k.run_until(t).unwrap();
        for name in &names {
            let Some(id) = sim.net(name) else { continue };
            let Some((val, unknown)) = sim.value(id).to_planes_u64() else { continue };
            let mine = k.value(k.net(name).unwrap());
            assert_eq!(
                (mine ^ val) & !unknown,
                0,
                "{path}: net {name} at {t} ps: {mine:#x}, simulator {}",
                sim.value(id)
            );
            checked += 1;
        }
    }
    assert!(checked > 0);
}

/// [`compare_kernel_at`] every net, at `samples` times `step` apart from
/// `start`.
fn compare_kernel(path: &str, file: CircuitFile, start: Time, step: Time, samples: usize) {
    let times: Vec<Time> = (0..samples).map(|s| start + step * s as Time).collect();
    compare_kernel_at(path, file, &times, |_| true);
}

#[test]
fn the_kernel_counts_as_the_simulator() {
    compare_kernel("counter.ron", example("counter.ron"), 450 * NS, 500 * NS, 60);
    compare_kernel("gate_counter", gate_counter(16), 450 * NS, 500 * NS, 200);
}

/// Each clock's count, just before each of its own rising edges.
#[test]
fn the_kernel_runs_two_clocks_as_the_simulator() {
    let file = || example("two_clocks.ron");
    let slow: Vec<Time> = (1..400).map(|k| 1000 * NS * k - 500 * NS - 5 * NS).collect();
    compare_kernel_at("two_clocks.ron", file(), &slow, |n| n == "slow_count");
    // 3.3 MHz, a quarter of it high: the first rise after the low part.
    let period = dls_core::parse_frequency("3.3MHz").unwrap();
    let low = period - (period as f64 * 0.25).round() as Time;
    let fast: Vec<Time> = (0..1000).map(|k| low + period * k - 5 * NS).collect();
    compare_kernel_at("two_clocks.ron", file(), &fast, |n| n == "fast_count");
}

#[test]
fn the_kernel_runs_the_sap1_as_the_simulator() {
    compare_kernel("sap1", example("sap1/sap1.ron"), 4500 * NS, 5000 * NS, 400);
}

#[test]
fn the_kernel_runs_the_6502_computer_as_the_simulator() {
    compare_kernel("micro6502", example("micro6502/micro6502.ron"), 450 * NS, 500 * NS, 4000);
}

#[test]
fn the_kernel_runs_the_ttl_computer_as_the_simulator() {
    compare_kernel("ttl8", example("ttl8/ttl8.ron"), 450 * NS, 500 * NS, 4000);
}

/// `old` in `text`, where it is once, replaced by `new`.
fn swap(text: String, old: &str, new: &str) -> String {
    assert_eq!(text.matches(old).count(), 1, "{old}");
    text.replace(old, new)
}

/// The 6502 computer's file, in `examples`, made from `text`.
fn micro6502_from(text: &str) -> CircuitFile {
    let mut file = CircuitFile::from_ron(text).unwrap();
    file.base_dir = Some(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/micro6502"));
    file
}

/// The 6502 computer with memories as chips have them: a bus RAM and a
/// bus ROM, selected and enabled by active-low pins.
fn micro6502_on_bus_memories() -> CircuitFile {
    micro6502_from(&micro6502_on_bus_memories_text())
}

/// The text of [`micro6502_on_bus_memories`].
fn micro6502_on_bus_memories_text() -> String {
    let path = format!("{}/../../examples/micro6502/micro6502.ron", env!("CARGO_MANIFEST_DIR"));
    // As checked out on Windows, the file may have CRLF line ends.
    let text = std::fs::read_to_string(&path).unwrap().replace("\r\n", "\n");
    let text = swap(
        text,
        r#""one": 1,"#,
        r#""one": 1, "ram_ce_n": 1, "ram_oe_n": 1, "ram_we_n": 1, "rom_ce_n": 1, "rom_oe_n": 1,"#,
    );
    let text = swap(
        text,
        r#""ram": (kind: Ram(addr_width: 15, data_width: 8), pins: {
            "addr": "ram_addr", "d": "data", "we": "ram_we", "clk": "nclk", "oe": "ram_oe", "q": "data",
        }"#,
        r#""ram_ce": (kind: Not(), pins: { "in": "ram_sel", "out": "ram_ce_n" }),
        "ram_oe_inv": (kind: Not(), pins: { "in": "ram_oe", "out": "ram_oe_n" }),
        "ram_we_inv": (kind: Nand(), pins: { "in0": "ram_we", "in1": "clk", "out": "ram_we_n" }),
        "ram": (kind: Ram(addr_width: 15, data_width: 8, interface: Bus), pins: {
            "a": "ram_addr", "d": "data", "ce_n": "ram_ce_n", "oe_n": "ram_oe_n", "we_n": "ram_we_n",
        }"#,
    );
    swap(
        text,
        r#""rom": (kind: Rom(addr_width: 13, data_width: 8, image: "rom.bin"), pins: {
            "addr": "rom_addr", "oe": "rom_oe", "data": "data",
        }"#,
        r#""rom_ce": (kind: Not(), pins: { "in": "rom_sel", "out": "rom_ce_n" }),
        "rom_oe_inv": (kind: Not(), pins: { "in": "rom_oe", "out": "rom_oe_n" }),
        "rom": (kind: Rom(addr_width: 13, data_width: 8, image: "rom.bin", interface: Bus), pins: {
            "a": "rom_addr", "d": "data", "ce_n": "rom_ce_n", "oe_n": "rom_oe_n",
        }"#,
    )
}

/// The text of [`micro6502_on_bus_memories`] with its RAM on a data bus of
/// its own, joined to the CPU's by two two-way bus taps that meet at
/// their fields.
fn micro6502_with_taps_text() -> String {
    let text = micro6502_on_bus_memories_text();
    let text = swap(text, r#""a": "ram_addr", "d": "data","#, r#""a": "ram_addr", "d": "ram_data","#);
    let text = swap(text, r#""data": 8,"#, r#""data": 8, "ram_data": 8, "lo": 3, "hi": 5,"#);
    swap(
        text,
        r#""ram": ("#,
        r#""ram_tap": (kind: Tap(fields: [3, 5]), pins: { "bus": "ram_data", "f0": "lo", "f1": "hi" }),
        "cpu_tap": (kind: Tap(fields: [3, 5]), pins: { "bus": "data", "f0": "lo", "f1": "hi" }),
        "ram": ("#,
    )
}

/// The 6502 runs the same program the same way from bus memories, and the
/// kernel runs them as the simulator does.
#[test]
fn the_6502_computer_runs_the_same_on_bus_memories() {
    let times: Vec<Time> = (0..3000).map(|s| 450 * NS + 500 * NS * s as Time).collect();
    let mut basic = Simulator::new(example("micro6502/micro6502.ron").build().unwrap());
    let mut bus = Simulator::new(micro6502_on_bus_memories().build().unwrap());
    for &t in &times {
        basic.run_until(t, &mut NullObserver).unwrap();
        bus.run_until(t, &mut NullObserver).unwrap();
        for net in ["addr", "data", "rw"] {
            let (a, b) = (basic.value(basic.net(net).unwrap()), bus.value(bus.net(net).unwrap()));
            assert_eq!(a, b, "{net} at {t} ps");
        }
    }
    compare_kernel_at("micro6502 on bus memories", micro6502_on_bus_memories(), &times, |_| true);
}

/// Two buses of two bits, each driven half the time, joined by two two-way
/// bus taps with their wires crossed: each bus carries the other's bits
/// the other way round.
fn crossed_taps_text() -> String {
    r#"Circuit(format_version: 2, name: "crossed", nets: {
        "clk": 1, "count": 8, "next": 8, "one": 8, "low": 2, "high": 2, "dir": 1, "ndir": 1,
        "x": 2, "y": 2, "a": 1, "b": 1,
    }, parts: {
        "plus_one": (kind: Constant(width: 8, value: "1"), pins: { "out": "one" }),
        "clock": (kind: Clock(frequency: "1MHz"), pins: { "out": "clk" }),
        "add": (kind: Adder(width: 8), pins: { "a": "count", "b": "one", "sum": "next" }),
        "reg": (kind: Register(width: 8, initial: "0"), pins: { "d": "next", "clk": "clk", "q": "count" }),
        "bits": (kind: Split(fields: [2, 2, 4]), pins: { "in": "count", "out0": "low", "out1": "high" }),
        "turn": (kind: Clock(frequency: "100kHz"), pins: { "out": "dir" }),
        "back": (kind: Not(), pins: { "in": "dir", "out": "ndir" }),
        "to_x": (kind: TriState(width: 2), pins: { "in": "low", "en": "dir", "out": "x" }),
        "to_y": (kind: TriState(width: 2), pins: { "in": "high", "en": "ndir", "out": "y" }),
        "tap_x": (kind: Tap(fields: [1, 1]), pins: { "bus": "x", "f0": "a", "f1": "b" }),
        "tap_y": (kind: Tap(fields: [1, 1]), pins: { "bus": "y", "f0": "b", "f1": "a" }),
    })"#
    .to_string()
}

/// The kernel runs two-way bus taps as the simulator does: it keeps the
/// nets they join in one word and leaves the taps out.
#[test]
fn the_kernel_runs_two_way_bus_taps_as_the_simulator() {
    let file = micro6502_from(&micro6502_with_taps_text());
    let flows = file.tap_flows();
    for tap in ["ram_tap", "cpu_tap"] {
        assert_eq!(flows[tap], dls_format::TapFlow::Both, "{tap}");
    }
    let k = kernel::Kernel::new(file.netlist().unwrap()).unwrap();
    assert!(!k.has_part("ram_tap") && !k.has_part("cpu_tap") && k.has_part("ram"));
    let times: Vec<Time> = (0..3000).map(|s| 450 * NS + 500 * NS * s as Time).collect();
    compare_kernel_at("micro6502 with taps", file, &times, |_| true);

    // Crossed, `a` and `b` are in `x` one way round and in `y` the other:
    // still the same wires, so both taps are left out.
    let crossed = CircuitFile::from_ron(&crossed_taps_text()).unwrap();
    let flows = crossed.tap_flows();
    assert_eq!((flows["tap_x"], flows["tap_y"]), (dls_format::TapFlow::Both, dls_format::TapFlow::Both));
    let mut k = kernel::Kernel::new(crossed.netlist().unwrap()).unwrap();
    assert!(!k.has_part("tap_x") && !k.has_part("tap_y"));
    // `y` is driven with 0b01, and `x` reads it the other way round; then
    // `x` is driven with 0b01.
    let buses = |k: &kernel::Kernel| (k.value(k.net("x").unwrap()), k.value(k.net("y").unwrap()));
    k.run_until(4450 * NS).unwrap();
    assert_eq!(buses(&k), (0b10, 0b01));
    k.run_until(5450 * NS).unwrap();
    assert_eq!(buses(&k), (0b01, 0b10));
    let times: Vec<Time> = (0..400).map(|s| 450 * NS + 500 * NS * s as Time).collect();
    compare_kernel_at("crossed taps", crossed, &times, |_| true);
}

/// A tap whose nets the block drives must be told they have moved: it
/// keeps what its fields drive between evaluations, so a net the block
/// changed behind its back would leave it holding a stale field. Two-way
/// taps are joined by default, so both simulators here run them as parts.
#[test]
fn a_block_tells_a_bus_tap_about_the_nets_it_drives() {
    let parts = SimConfig { join_taps: false, ..SimConfig::default() };
    let crossed = CircuitFile::from_ron(&crossed_taps_text()).unwrap();
    compare_nets("crossed taps in a block", crossed, parts.clone(), 450 * NS, 500 * NS, 400, |_| true);
    let shared = CircuitFile::from_ron(&shared_wire_text()).unwrap();
    compare_nets("shared wire in a block", shared, parts, 450 * NS, 500 * NS, 400, |_| true);
}

/// Two buses with their first wire in common, each driven half the time:
/// `x` is `a` then `b`, and `y` is `a` then `c`. `b` and `c` are different
/// wires, and `c` is pulled down.
fn shared_wire_text() -> String {
    r#"Circuit(format_version: 2, name: "shared", nets: {
        "clk": 1, "count": 8, "next": 8, "one": 8, "low": 2, "high": 2, "dir": 1, "ndir": 1,
        "x": 2, "y": 2, "a": 1, "b": 1, "c": 1,
    }, parts: {
        "plus_one": (kind: Constant(width: 8, value: "1"), pins: { "out": "one" }),
        "clock": (kind: Clock(frequency: "1MHz"), pins: { "out": "clk" }),
        "add": (kind: Adder(width: 8), pins: { "a": "count", "b": "one", "sum": "next" }),
        "reg": (kind: Register(width: 8, initial: "0"), pins: { "d": "next", "clk": "clk", "q": "count" }),
        "bits": (kind: Split(fields: [2, 2, 4]), pins: { "in": "count", "out0": "low", "out1": "high" }),
        "turn": (kind: Clock(frequency: "100kHz"), pins: { "out": "dir" }),
        "back": (kind: Not(), pins: { "in": "dir", "out": "ndir" }),
        "to_x": (kind: TriState(width: 2), pins: { "in": "low", "en": "dir", "out": "x" }),
        "to_y": (kind: TriState(width: 2), pins: { "in": "high", "en": "ndir", "out": "y" }),
        "tap_x": (kind: Tap(fields: [1, 1]), pins: { "bus": "x", "f0": "a", "f1": "b" }),
        "tap_y": (kind: Tap(fields: [1, 1]), pins: { "bus": "y", "f0": "a", "f1": "c" }),
        "pull": (kind: PullDown(width: 1), pins: { "out": "c" }),
    })"#
    .to_string()
}

/// Buses that share one wire are kept in one word, but not laid over each
/// other: the wires they do not share stay apart, and both taps are left
/// out.
#[test]
fn the_kernel_keeps_the_wires_two_buses_do_not_share_apart() {
    let shared = CircuitFile::from_ron(&shared_wire_text()).unwrap();
    let flows = shared.tap_flows();
    assert_eq!((flows["tap_x"], flows["tap_y"]), (dls_format::TapFlow::Both, dls_format::TapFlow::Both));
    let mut k = kernel::Kernel::new(shared.netlist().unwrap()).unwrap();
    assert!(!k.has_part("tap_x") && !k.has_part("tap_y"));
    // `x` is driven with 0b11: `b` is 1, and `c`, which nothing drives,
    // is pulled down.
    k.run_until(7450 * NS).unwrap();
    let net = |name: &str| k.value(k.net(name).unwrap());
    assert_eq!((net("dir"), net("low")), (1, 0b11));
    assert_eq!((net("x"), net("y"), net("b"), net("c")), (0b11, 0b01, 1, 0));
    let times: Vec<Time> = (0..400).map(|s| 450 * NS + 500 * NS * s as Time).collect();
    compare_kernel_at("a shared wire", shared, &times, |_| true);
}

/// Buses whose wires cross, with gates, registers, tri-states, a splitter
/// and a tap on nets that are not in a row in their words. `x` is `a`
/// then `b`, and `y`, a bit wider, `b` then `a` then `s`: `y` is laid out
/// first, so `x` is two runs of the word. A gate, a register and a
/// splitter with a delay read `x`, and a tri-state drives it; the
/// splitter drives `x13`, which one-way taps cross into `e`. A register
/// drives `w`, crossed into `v` the same way. And of two 64-bit buses
/// joined through crossed bytes, `p` (pulled down) through `k` and `q`
/// through `k2`, the second tap cannot share the word (it would make 120
/// bits): it stays a part, with `k2` two runs of the word.
fn crossed_parts_text() -> String {
    r#"Circuit(format_version: 2, name: "crossed_parts", nets: {
        "clk": 1, "count": 8, "next": 8, "one": 8, "low": 4, "high": 5, "dir": 1, "ndir": 1,
        "x": 4, "y": 5, "a": 2, "b": 2, "s": 1, "nx": 4, "held": 4, "x0": 1, "x13": 3,
        "e": 4, "e0": 1, "e12": 2, "e3": 1, "w": 4, "v": 5, "c": 2, "d": 2, "u": 1, "nv": 5,
        "p": 64, "q": 64, "k": 8, "k2": 8, "k_lo": 4, "k_hi": 4, "pr": 56, "qr": 56,
        "ncount": 8, "top": 56, "qv": 64,
    }, parts: {
        "plus_one": (kind: Constant(width: 8, value: "1"), pins: { "out": "one" }),
        "clock": (kind: Clock(frequency: "1MHz"), pins: { "out": "clk" }),
        "add": (kind: Adder(width: 8), pins: { "a": "count", "b": "one", "sum": "next" }),
        "reg": (kind: Register(width: 8, initial: "0"), pins: { "d": "next", "clk": "clk", "q": "count" }),
        "bits": (kind: Split(fields: [4, 4]), pins: { "in": "count", "out0": "low" }),
        "bits5": (kind: Split(fields: [3, 5]), pins: { "in": "count", "out1": "high" }),
        "turn": (kind: Clock(frequency: "100kHz"), pins: { "out": "dir" }),
        "back": (kind: Not(), pins: { "in": "dir", "out": "ndir" }),
        "to_x": (kind: TriState(width: 4), pins: { "in": "low", "en": "dir", "out": "x" }),
        "to_y": (kind: TriState(width: 5), pins: { "in": "high", "en": "ndir", "out": "y" }),
        "tap_x": (kind: Tap(fields: [2, 2]), pins: { "bus": "x", "f0": "a", "f1": "b" }),
        "tap_y": (kind: Tap(fields: [2, 2, 1]), pins: { "bus": "y", "f0": "b", "f1": "a", "f2": "s" }),
        "inv": (kind: Not(width: 4), pins: { "in": "x", "out": "nx" }),
        "latch": (kind: Register(width: 4, initial: "0"), pins: { "d": "x", "clk": "clk", "q": "held" }),
        "slow": (kind: Split(fields: [1, 3]), pins: { "in": "x", "out0": "x0", "out1": "x13" }, delay: "5ns"),
        "tap_e1": (kind: Tap(fields: [1, 2]), pins: { "bus": "x13", "f0": "e0", "f1": "e12" }),
        "tap_e2": (kind: Tap(fields: [2, 1, 1]), pins: { "bus": "e", "f0": "e12", "f1": "e0", "f2": "e3" }),
        "set_e3": (kind: Constant(width: 1, value: "1"), pins: { "out": "e3" }),
        "keep": (kind: Register(width: 4, initial: "0"), pins: { "d": "low", "clk": "clk", "q": "w" }),
        "tap_w": (kind: Tap(fields: [2, 2]), pins: { "bus": "w", "f0": "c", "f1": "d" }),
        "tap_v": (kind: Tap(fields: [2, 2, 1]), pins: { "bus": "v", "f0": "d", "f1": "c", "f2": "u" }),
        "set_u": (kind: Constant(width: 1, value: "1"), pins: { "out": "u" }),
        "inv_v": (kind: Not(width: 5), pins: { "in": "v", "out": "nv" }),
        "flip": (kind: Not(width: 8), pins: { "in": "count", "out": "ncount" }),
        "top_bits": (kind: Constant(width: 56, value: "0xA5C3E1F00F1E3C"), pins: { "out": "top" }),
        "make_q": (kind: Merge(fields: [8, 56]), pins: { "in0": "ncount", "in1": "top", "out": "qv" }),
        "to_k": (kind: TriState(width: 8), pins: { "in": "count", "en": "dir", "out": "k" }),
        "to_q": (kind: TriState(width: 64), pins: { "in": "qv", "en": "ndir", "out": "q" }),
        "pull_p": (kind: PullDown(width: 64), pins: { "out": "p" }),
        "tap_k": (kind: Tap(fields: [4, 4]), pins: { "bus": "k", "f0": "k_lo", "f1": "k_hi" }),
        "tap_k2": (kind: Tap(fields: [4, 4]), pins: { "bus": "k2", "f0": "k_hi", "f1": "k_lo" }),
        "tap_p": (kind: Tap(fields: [8, 56]), pins: { "bus": "p", "f0": "k", "f1": "pr" }),
        "tap_q": (kind: Tap(fields: [8, 56]), pins: { "bus": "q", "f0": "k2", "f1": "qr" }),
    })"#
    .to_string()
}

/// The kernel reads and drives a net that is several runs of its word as
/// the simulator does, whichever way the part on it is computed.
#[test]
fn the_kernel_runs_parts_on_crossed_wires_as_the_simulator() {
    use dls_format::TapFlow::{Both, Merge, Split};
    let file = CircuitFile::from_ron(&crossed_parts_text()).unwrap();
    let flows = file.tap_flows();
    let two_way = ["tap_x", "tap_y", "tap_k", "tap_k2", "tap_p", "tap_q"].map(|tap| (tap, Both));
    let one_way = [("tap_e1", Split), ("tap_e2", Merge), ("tap_w", Split), ("tap_v", Merge)];
    for (tap, flow) in two_way.into_iter().chain(one_way) {
        assert_eq!(flows[tap], flow, "{tap}");
    }
    let mut k = kernel::Kernel::new(file.netlist().unwrap()).unwrap();
    let wiring =
        ["tap_x", "tap_y", "tap_e1", "tap_e2", "tap_w", "tap_v", "tap_k", "tap_k2", "tap_p", "tap_q", "slow"];
    let kept: Vec<&str> = wiring.into_iter().filter(|p| k.has_part(p)).collect();
    assert_eq!(kept, ["tap_q", "slow"]);
    let runs = ["x", "y", "x13", "e", "w", "v", "k", "k2", "p", "q"].map(|n| k.runs_of(n));
    assert_eq!(runs, [2, 1, 2, 1, 2, 1, 1, 2, 1, 1]);
    // Each crossed net carries its partner's bits in their order, whichever
    // side drives them: `y` drives before 5 us, `x` after.
    let swap = |v: u64, half: u32| (v & ((1 << half) - 1)) << half | v >> half;
    for t in [4450, 5450, 14450, 15450] {
        k.run_until(t * NS).unwrap();
        let net = |name: &str| k.value(k.net(name).unwrap());
        assert_eq!(net("y") & 0xf, swap(net("x"), 2), "at {t} ns");
        assert_eq!(net("e"), 0b1000 | (net("x13") & 1) << 2 | net("x13") >> 1, "at {t} ns");
        assert_eq!(net("v"), 0b1_0000 | swap(net("w"), 2), "at {t} ns");
        assert_eq!(net("k2"), swap(net("k"), 4), "at {t} ns");
    }
    let times: Vec<Time> = (0..400).map(|s| 450 * NS + 500 * NS * s as Time).collect();
    compare_kernel_at("parts on crossed wires", file, &times, |_| true);
}

/// Gates that make two pulses of each rise of the clock, on the clock of a
/// chip that the kernel hosts, which counts from 1. In steps it is computed
/// for both before it drives anything: its lowest bit is then high as it
/// was, and is not to clock the counter that is on it.
const TWICE: &str = r#"Circuit(format_version: 5, name: "twice", nets: {
    "clk": 1, "nclk": 1, "first": 1, "late": 1, "later": 1, "nlater": 1, "second": 1, "pulses": 1,
    "low": 1, "high": 1, "load": 1, "load_n": 1, "qa": 1, "qb": 1, "qc": 1, "qd": 1,
    "seen": 4, "counted": 4,
}, parts: {
    "clock": (kind: Clock(frequency: "1MHz"), pins: { "out": "clk" }),
    "not1": (kind: Not(), pins: { "in": "clk", "out": "nclk" }, delay: "5ns"),
    "and1": (kind: And(), pins: { "in0": "clk", "in1": "nclk", "out": "first" }, delay: "1ns"),
    "buffer1": (kind: Buffer(), pins: { "in": "clk", "out": "late" }, delay: "5ns"),
    "buffer2": (kind: Buffer(), pins: { "in": "late", "out": "later" }, delay: "5ns"),
    "not2": (kind: Not(), pins: { "in": "later", "out": "nlater" }, delay: "5ns"),
    "and2": (kind: And(), pins: { "in0": "later", "in1": "nlater", "out": "second" }, delay: "1ns"),
    "or": (kind: Or(), pins: { "in0": "first", "in1": "second", "out": "pulses" }, delay: "1ns"),
    "low": (kind: Constant(value: "0"), pins: { "out": "low" }),
    "high": (kind: Constant(value: "1"), pins: { "out": "high" }),
    "start": (kind: DFlipFlop(initial: "0"),
        pins: { "d": "high", "clk": "nclk", "q": "load_n", "nq": "load" }),
    "chip": (kind: Chip(name: "74191"), delay: "50ns", pins: {
        "CLK": "pulses", "~CTEN": "low", "D/~U": "low", "~LOAD": "load_n",
        "A": "high", "B": "low", "C": "low", "D": "low", "QA": "qa", "QB": "qb", "QC": "qc", "QD": "qd",
    }),
    "seen": (kind: Counter(width: 4, initial: "0"), pins: { "clk": "qa", "clr": "load", "q": "seen" }),
    "counted": (kind: Counter(width: 4, initial: "0"), pins: { "clk": "qb", "q": "counted" }),
})"#;

/// Wires that one part takes over from another at the same moment, each on
/// the clock of a counter: `line` between two chips, one of which the kernel
/// hosts, and `loop` between two buffers that it selects itself, once a third
/// has started it. In steps they change hands in some order, and the wire
/// goes low in between if the old one lets go first.
const HANDED: &str = r#"Circuit(format_version: 5, name: "handed", nets: {
    "clk": 1, "zero": 1, "one": 1, "turn": 1, "nturn": 1, "line": 1, "seen": 4,
    "start": 1, "started": 1, "help": 1, "loop": 1, "which": 2, "low": 1, "high": 1, "counted": 4,
}, parts: {
    "clock": (kind: Clock(frequency: "1MHz"), pins: { "out": "clk" }),
    "zero": (kind: Constant(value: "0"), pins: { "out": "zero" }),
    "one": (kind: Constant(value: "1"), pins: { "out": "one" }),
    "flip": (kind: DFlipFlop(initial: "0"),
        pins: { "d": "nturn", "clk": "clk", "q": "turn", "nq": "nturn" }),
    "latch": (kind: Chip(name: "74373"), delay: "10ns",
        pins: { "~OE": "turn", "LE": "one", "1D": "one", "1Q": "line" }),
    "register": (kind: Chip(name: "74374"), delay: "10ns",
        pins: { "~OE": "nturn", "CLK": "clk", "1D": "one", "1Q": "line" }),
    "pull_line": (kind: PullDown(), pins: { "out": "line" }),
    "seen": (kind: Counter(width: 4, initial: "0"), pins: { "clk": "line", "q": "seen" }),
    "start": (kind: DFlipFlop(initial: "1"),
        pins: { "d": "zero", "clk": "clk", "q": "start", "nq": "started" }),
    "help": (kind: DFlipFlop(initial: "1"), pins: { "d": "start", "clk": "clk", "q": "help" }),
    "first": (kind: TriState(), pins: { "in": "one", "en": "help", "out": "loop" }),
    "which": (kind: Merge(fields: [1, 1]), pins: { "in0": "clk", "in1": "loop", "out": "which" }),
    "decode": (kind: Decoder(select: 2),
        pins: { "in": "which", "en": "started", "out2": "low", "out3": "high" }),
    "hold0": (kind: TriState(), pins: { "in": "one", "en": "low", "out": "loop" }),
    "hold1": (kind: TriState(), pins: { "in": "one", "en": "high", "out": "loop" }),
    "pull_loop": (kind: PullDown(), pins: { "out": "loop" }),
    "counted": (kind: Counter(width: 4, initial: "0"), pins: { "clk": "loop", "q": "counted" }),
})"#;

/// A chip that the kernel hosts and that a gate computed after it reads, so
/// that what it drives waits for the end of the step; and another, computed
/// between the two, that drives at once. The gate makes a pulse of each edge
/// of the clock, as the chip follows it late.
const LATE: &str = r#"Circuit(format_version: 5, name: "late", nets: {
    "clk": 1, "late": 1, "differ": 1, "through": 1, "back": 1, "pulses": 4,
}, parts: {
    "clock": (kind: Clock(frequency: "1MHz"), pins: { "out": "clk" }),
    "slow": (kind: Chip(name: "4050"), pins: { "1A": "clk", "1Y": "late", "2A": "back" }),
    "differ": (kind: Xor(), pins: { "in0": "clk", "in1": "late", "out": "differ" }),
    "other": (kind: Chip(name: "4050"), pins: { "1A": "differ", "1Y": "back", "2A": "clk", "2Y": "through" }),
    "pulses": (kind: Counter(width: 4, initial: "0"), pins: { "clk": "differ", "q": "pulses" }),
})"#;

/// Parts whose pins nothing drives yet when the circuit starts, and nets
/// that are pulled up until then: a decoder and a ROM that keep themselves
/// enabled, as a floating enable reads high; a RAM and a full counter that
/// turn out not to be; a flip-flop that is not set, and one that is, by a
/// net that two parts drive at once, which starts at 0; and a decoder, a
/// chip and a clock that start with a 0.
fn starting_text() -> String {
    r#"Circuit(format_version: 2, name: "starting", nets: {
        "clk": 1, "zero": 1, "one": 1, "a": 2, "own": 1, "held": 1, "word": 4, "bit": 1, "kept": 1,
        "off": 1, "bus": 4, "nbus": 4, "count": 4, "carry": 1, "ncarry": 1, "y1": 1, "ny1": 1,
        "set_n": 1, "q": 1, "nq": 1, "sel_n": 1, "nsel": 1, "both": 1, "q2": 1,
    }, parts: {
        "clock": (kind: Clock(frequency: "1MHz"), pins: { "out": "clk" }),
        "low": (kind: Constant(value: "0"), pins: { "out": "zero" }),
        "high": (kind: Constant(value: "1"), pins: { "out": "one" }),
        "first": (kind: Constant(width: 2, value: "0"), pins: { "out": "a" }),
        "decode": (kind: Decoder(select: 2), pins: { "in": "a", "en": "held", "out0": "own", "out1": "y1" }),
        "hold": (kind: Or(), pins: { "in0": "own", "in1": "zero", "out": "held" }),
        "rom": (kind: Rom(addr_width: 2, data_width: 4, contents: "5 6 7 8"),
            pins: { "addr": "a", "oe": "kept", "data": "word" }),
        "bits": (kind: Split(fields: [1, 3]), pins: { "in": "word", "out0": "bit" }),
        "keep": (kind: Or(), pins: { "in0": "bit", "in1": "zero", "out": "kept" }),
        "never": (kind: Buffer(), pins: { "in": "zero", "out": "off" }),
        "ram": (kind: Ram(addr_width: 2, data_width: 4, contents: "9 a b c"),
            pins: { "addr": "a", "clk": "clk", "oe": "off", "q": "bus" }),
        "see_bus": (kind: Not(width: 4), pins: { "in": "bus", "out": "nbus" }),
        "counter": (kind: Counter(width: 4, initial: "15"),
            pins: { "clk": "clk", "en": "off", "q": "count", "carry": "carry" }),
        "see_carry": (kind: Not(), pins: { "in": "carry", "out": "ncarry" }),
        "always": (kind: Buffer(), pins: { "in": "one", "out": "set_n" }),
        "flip": (kind: Chip(name: "7474", params: { "family": "HC" }),
            pins: { "~1PRE": "set_n", "~1CLR": "one", "1D": "zero", "1CLK": "zero", "1Q": "q", "~1Q": "nq" }),
        "select": (kind: Chip(name: "74138"), pins: {
            "A": "zero", "B": "zero", "C": "zero", "G1": "one", "~G2A": "zero", "~G2B": "zero", "~Y0": "sel_n" }),
        "see_y1": (kind: Not(), pins: { "in": "y1", "out": "ny1" }),
        "see_sel": (kind: Not(), pins: { "in": "sel_n", "out": "nsel" }),
        "ram2": (kind: Ram(addr_width: 2, data_width: 1, contents: "0 0 0 0"),
            pins: { "addr": "a", "clk": "zero", "oe": "one", "q": "both" }),
        "gate2": (kind: Not(), pins: { "in": "zero", "out": "both" }),
        "set2": (kind: Chip(name: "7474"),
            pins: { "~1PRE": "both", "~1CLR": "one", "1D": "zero", "1CLK": "zero", "1Q": "q2" }),
        "pull_clk": (kind: PullUp(), pins: { "out": "clk" }),
        "pull_y1": (kind: PullUp(), pins: { "out": "y1" }),
        "pull_set": (kind: PullUp(), pins: { "out": "set_n" }),
        "pull_q": (kind: PullUp(), pins: { "out": "q" }),
        "pull_sel": (kind: PullUp(), pins: { "out": "sel_n" }),
    })"#
    .to_string()
}

/// A count cut into fields by a splitter; the fields joined again the
/// other way round by one merger, and the clock and a constant joined by
/// another; and a splitter with a delay.
fn wiring_text() -> String {
    r#"Circuit(format_version: 2, name: "wiring", nets: {
        "clk": 1, "count": 8, "next": 8, "one": 8, "low": 2, "high": 2, "mid": 4, "back": 8,
        "wide": 9, "slow": 2,
    }, parts: {
        "plus_one": (kind: Constant(width: 8, value: "1"), pins: { "out": "one" }),
        "clock": (kind: Clock(frequency: "1MHz"), pins: { "out": "clk" }),
        "add": (kind: Adder(width: 8), pins: { "a": "count", "b": "one", "sum": "next" }),
        "reg": (kind: Register(width: 8, initial: "0"), pins: { "d": "next", "clk": "clk", "q": "count" }),
        "bits": (kind: Split(fields: [2, 2, 4]),
            pins: { "in": "count", "out0": "low", "out1": "high", "out2": "mid" }),
        "swap": (kind: Merge(fields: [4, 2, 2]),
            pins: { "in0": "mid", "in1": "high", "in2": "low", "out": "back" }),
        "join": (kind: Merge(fields: [1, 8]), pins: { "in0": "clk", "in1": "one", "out": "wide" }),
        "late": (kind: Split(fields: [2, 6]), pins: { "in": "count", "out0": "slow" }, delay: "5ns"),
    })"#
    .to_string()
}

/// Parts that work with numbers, on the two halves of a count.
fn numbers_text() -> String {
    r#"Circuit(format_version: 2, name: "numbers", nets: {
        "clk": 1, "count": 8, "a": 4, "b": 4,
        "lt": 1, "eq": 1, "gt": 1, "slt": 1, "seq": 1, "sgt": 1,
        "left": 8, "sar": 8, "ror": 8, "by": 3, "rest": 5,
        "low": 4, "high": 4, "slow": 4, "shigh": 4, "q": 4, "r": 4, "sq": 4, "sr": 4, "lq": 4, "lr": 4,
        "stages": 8, "last": 2, "loaded": 8, "f0": 2, "f1": 2, "noise": 12,
    }, parts: {
        "clock": (kind: Clock(frequency: "1MHz"), pins: { "out": "clk" }),
        "counter": (kind: Counter(width: 8, initial: "0"), pins: { "clk": "clk", "q": "count" }),
        "halves": (kind: Split(fields: [4, 4]), pins: { "in": "count", "out0": "a", "out1": "b" }),
        "compare": (kind: Comparator(width: 4), pins: { "a": "a", "b": "b", "lt": "lt", "eq": "eq", "gt": "gt" }),
        "signed": (kind: Comparator(width: 4, signed: true),
            pins: { "a": "a", "b": "b", "lt": "slt", "eq": "seq", "gt": "sgt" }),
        "mul": (kind: Multiplier(width: 4), pins: { "a": "a", "b": "b", "low": "low", "high": "high" }),
        "mac": (kind: Multiplier(width: 4, signed: true),
            pins: { "a": "a", "b": "b", "add": "high", "low": "slow", "high": "shigh" }),
        "div": (kind: Divider(width: 4), pins: { "a": "a", "b": "b", "q": "q", "r": "r" }),
        "idiv": (kind: Divider(width: 4, signed: true), pins: { "a": "a", "b": "b", "q": "sq", "r": "sr" }),
        "long": (kind: Divider(width: 4),
            pins: { "a": "low", "high": "high", "b": "b", "q": "lq", "r": "lr" }),
        "random": (kind: Random(width: 12, seed: 3), pins: { "clk": "clk", "en": "gt", "clr": "eq", "q": "noise" }),
        "sr": (kind: ShiftRegister(width: 2, length: 4, initial: "27"),
            pins: { "in": "f0", "clk": "clk", "q": "stages", "out": "last" }),
        "psr": (kind: ShiftRegister(length: 8, initial: "0"),
            pins: { "in": "lt", "clk": "clk", "shift": "gt", "d": "count", "load": "eq", "q": "loaded" }),
        "pair": (kind: Split(fields: [2, 2]), pins: { "in": "a", "out0": "f0", "out1": "f1" }),
        "fields": (kind: Split(fields: [3, 5]), pins: { "in": "count", "out0": "by", "out1": "rest" }),
        "left": (kind: Shifter(width: 8), pins: { "in": "count", "by": "by", "out": "left" }),
        "sar": (kind: Shifter(width: 8, shift: Arithmetic), pins: { "in": "left", "by": "by", "out": "sar" }),
        "ror": (kind: Shifter(width: 8, shift: RotateRight), pins: { "in": "count", "by": "by", "out": "ror" }),
    })"#
    .to_string()
}

#[test]
fn the_kernel_works_with_numbers_as_the_simulator() {
    let file = CircuitFile::from_ron(&numbers_text()).unwrap();
    compare_kernel("numbers", file, 450 * NS, 500 * NS, 600);
}

/// A splitter or a merger with no delay is left out of the kernel: its
/// outputs are the bits of its inputs, in the same word, even one that
/// puts them in another order. One with a delay stays a part.
#[test]
fn the_kernel_leaves_out_wiring() {
    let file = CircuitFile::from_ron(&wiring_text()).unwrap();
    let mut k = kernel::Kernel::new(file.netlist().unwrap()).unwrap();
    let kept: Vec<bool> = ["bits", "join", "swap", "late"].iter().map(|p| k.has_part(p)).collect();
    assert_eq!(kept, [false, false, false, true]);
    // The count is 0b0110_1101.
    k.run_until(109_450 * NS).unwrap();
    let net = |name: &str| k.value(k.net(name).unwrap());
    assert_eq!((net("count"), net("low"), net("high"), net("mid")), (0x6d, 0b01, 0b11, 0b0110));
    assert_eq!((net("back"), net("slow"), net("wide") >> 1), (0b0111_0110, 0b01, 1));
    compare_kernel("wiring", file, 450 * NS, 500 * NS, 600);
    // The example computers' splitters and mergers are all left out.
    for path in ["ttl8/ttl8.ron", "sap1/sap1.ron", "micro6502/micro6502.ron"] {
        let k = kernel::Kernel::new(example(path).netlist().unwrap()).unwrap();
        assert!(k.parts_of_type("split").is_empty() && k.parts_of_type("merge").is_empty(), "{path}");
    }
}

/// The kernel keeps ROM and RAM words itself.
#[test]
fn the_kernel_keeps_rom_and_ram_words() {
    let mut k = kernel::Kernel::new(example("ttl8/ttl8.ron").netlist().unwrap()).unwrap();
    assert!(k.memory_mut("microcode0").is_some_and(|m| m.iter().any(|&w| w != 0)));
    assert!(k.memory_mut("ram").is_some_and(|m| m.len() == 1 << 15));
    assert!(k.memory_mut("clock").is_none());
    let Some(dls_parts::storage::Held::Words(ram)) = k.held("ram") else { panic!("a RAM holds words") };
    assert!(ram.len() == 1 << 15 && ram.iter().all(Option::is_some));
    assert!(k.held("clock").is_none());
}

/// The kernel finds the parts it runs by their own code, by type.
#[test]
fn the_kernel_finds_parts_by_type() {
    let k = kernel::Kernel::new(example("ttl8/ttl8.ron").netlist().unwrap()).unwrap();
    assert_eq!(k.parts_of_type("text_screen"), ["screen"]);
    assert_eq!(k.parts_of_type("keyboard"), ["keyboard"]);
    let screen = k.component("screen").and_then(|c| c.as_any());
    assert!(screen.is_some_and(|s| s.is::<dls_parts::io::TextScreen>()));
    assert!(k.component("clock").is_none());
    assert_eq!(k.net("data").map(|n| k.net_width(n)), Some(8));
}

/// Every net of a kernel, and how many parts it has computed.
fn kernel_dump<C: kernel::Code>(k: &kernel::Kernel<C>) -> String {
    let mut out: String = k
        .net_names()
        .iter()
        .enumerate()
        .map(|(n, name)| format!("{name} {:#x}\n", k.value(n as u32)))
        .collect();
    out += &format!("evaluations {}\n", k.evaluations());
    out
}

/// A circuit so large that each word of its generated code is a function
/// of its own: counters of gates and flip-flops that start out of step,
/// with latches of cross-coupled gates on them, and more chips and ROMs of
/// a type than are called by it.
fn large_text() -> String {
    let (mut nets, mut parts) = (String::new(), String::new());
    let mut net = |name: &str, width: u32| {
        nets += &format!("\"{name}\": {width}, ");
        name.to_string()
    };
    let mut part = |name: String, kind: &str, pins: &[(&str, &str)]| {
        let pins: Vec<String> = pins.iter().map(|(pin, net)| format!("\"{pin}\": \"{net}\"")).collect();
        parts += &format!("\"{name}\": (kind: {kind}, pins: {{ {} }}),\n", pins.join(", "));
    };
    for name in ["clk", "one", "zero"] {
        net(name, 1);
    }
    part("clock".into(), "Clock(frequency: \"1MHz\")", &[("out", "clk")]);
    part("high".into(), "Constant(value: \"1\")", &[("out", "one")]);
    part("low".into(), "Constant(value: \"0\")", &[("out", "zero")]);
    for c in 0..12usize {
        let mut carry = "one".to_string();
        for b in 0..16 {
            let [q, d, k] = ["q", "d", "k"].map(|n| net(&format!("{n}{c}_{b}"), 1));
            part(format!("sum{c}_{b}"), "Xor()", &[("in0", &q), ("in1", &carry), ("out", &d)]);
            part(format!("carry{c}_{b}"), "And()", &[("in0", &q), ("in1", &carry), ("out", &k)]);
            // Bits 1 and 2 start high, which puts the latch in one state.
            let start =
                format!("DFlipFlop(initial: \"{}\")", ((c * 40503) >> b | (b == 1 || b == 2) as usize) & 1);
            part(format!("bit{c}_{b}"), &start, &[("d", &d), ("clk", "clk"), ("q", &q)]);
            carry = k;
        }
        // Set while both bits are high, reset while both are low.
        let (q1, q2) = (format!("q{c}_1"), format!("q{c}_2"));
        let [both, none, r, s] = ["both", "none", "r", "s"].map(|n| net(&format!("{n}{c}"), 1));
        part(format!("set{c}"), "And()", &[("in0", &q1), ("in1", &q2), ("out", &both)]);
        part(format!("reset{c}"), "Nor()", &[("in0", &q1), ("in1", &q2), ("out", &none)]);
        part(format!("off{c}"), "Nor()", &[("in0", &both), ("in1", &s), ("out", &r)]);
        part(format!("on{c}"), "Nor()", &[("in0", &none), ("in1", &r), ("out", &s)]);
    }
    for i in 0..17usize {
        let [q, out, a, d] =
            [("lq", 15), ("lo", 1), ("a", 4), ("w", 4)].map(|(n, width)| net(&format!("{n}{i}"), width));
        let bit = |b: usize| format!("q{}_{b}", i % 12);
        part(format!("noise{i}"), "Chip(name: \"lfsr\")", &[("clk", &bit(0)), ("q", &q), ("out", &out)]);
        let (a0, a1, a2) = (bit(1), bit(2), bit(3));
        let fields = [("in0", a0.as_str()), ("in1", &a1), ("in2", &a2), ("in3", &out), ("out", &a)];
        part(format!("address{i}"), "Merge(fields: [1, 1, 1, 1])", &fields);
        let rom = "Rom(addr_width: 4, data_width: 4, interface: Bus, \
                   contents: \"3 1 4 1 5 9 2 6 5 3 5 8 9 7 9 3\")";
        let selected = [("a", a.as_str()), ("d", &d), ("ce_n", "zero"), ("oe_n", &bit(4))];
        part(format!("rom{i}"), rom, &selected);
    }
    format!("Circuit(format_version: 2, name: \"large\", nets: {{ {nets} }}, parts: {{ {parts} }})")
}

/// Circuits that never settle: a gate that reads what it drives, once
/// `start` is high, and a flip-flop that sets and resets itself.
const UNSETTLED: [(&str, &str); 2] = [
    (
        "gate",
        r#"Circuit(format_version: 2, name: "gate", nets: { "start": 1, "q": 1 }, parts: {
            "clock": (kind: Clock(frequency: "1MHz"), pins: { "out": "start" }),
            "gate": (kind: Nand(), pins: { "in0": "q", "in1": "start", "out": "q" }),
        })"#,
    ),
    (
        "flip",
        r#"Circuit(format_version: 2, name: "flip", nets: { "zero": 1, "q": 1, "nq": 1 }, parts: {
            "low": (kind: Constant(value: "0"), pins: { "out": "zero" }),
            "flip": (kind: DFlipFlop(initial: "0"), pins: {
                "d": "zero", "clk": "zero", "set": "nq", "reset": "q", "q": "q", "nq": "nq" }),
        })"#,
    ),
];

/// What a run of `file` until 2 ms ends with: [`kernel_dump`], or the
/// error that stopped it.
fn kernel_run(file: &CircuitFile) -> String {
    let run = kernel::Kernel::new(file.netlist().unwrap()).and_then(|mut k| {
        k.run_until(2 * dls_core::MS)?;
        Ok(kernel_dump(&k))
    });
    run.unwrap_or_else(|e| format!("{e}\n"))
}

/// The kernel gives up on a circuit that never settles, and names a part
/// that is why, whether its loop is of gates or goes through a flip-flop.
#[test]
fn the_kernel_stops_at_a_loop_that_oscillates() {
    let error = |i: usize| kernel_run(&CircuitFile::from_ron(UNSETTLED[i].1).unwrap());
    let says = |time: u32, part: &str| {
        format!("the circuit does not settle at {time} ps (a loop oscillates); last computed: {part}\n")
    };
    assert_eq!(error(0), says(500_000, "gate"));
    assert_eq!(error(1), says(0, "flip"));
}

/// What `work` gives for each of `items`, told its number, with a few of them
/// done at a time.
fn several_at_once<T: Sync, R: Send>(items: &[T], work: impl Fn(usize, &T) -> R + Sync) -> Vec<R> {
    let (next, done) = (std::sync::atomic::AtomicUsize::new(0), std::sync::Mutex::new(Vec::new()));
    std::thread::scope(|threads| {
        for _ in 0..4 {
            threads.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(item) = items.get(i) else { break };
                    let result = work(i, item);
                    done.lock().unwrap().push((i, result));
                }
            });
        }
    });
    let mut done = done.into_inner().unwrap();
    done.sort_by_key(|&(i, _)| i);
    done.into_iter().map(|(_, result)| result).collect()
}

/// Writes kernel code for the examples, for circuits of all kinds and for
/// some made up at random into a crate, for both timings, builds it with
/// cargo, runs each, doing things to it from outside, and compares every
/// net, and how many parts were computed, with the kernel's own run.
#[test]
fn generated_kernel_code_runs_as_the_kernel() {
    use kernel::{Kernel, Timing::*};
    let workspace = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap();
    let dir = std::env::temp_dir().join(format!("dls-kernel-code-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("src")).unwrap();
    dls_parts::library::install(&lfsr_noise::PLUGIN).unwrap();
    let examples = [
        "ttl8/ttl8.ron",
        "sap1/sap1.ron",
        "micro6502/micro6502.ron",
        "two_clocks.ron",
        "counter.ron",
        "plugins/lfsr-noise/noise.ron",
        // Parts that ignore a clock's rise, and its fall.
        "mcs4/mcs4.ron",
        "altair8800/altair8800.ron",
        "slice16/slice16.ron",
        // It depends on its parts' delays.
        "eprommint/eprommint.ron",
        "switches_spdt.ron",
        // Contacts in rings, and constants after them.
        "relays.ron",
    ];
    let clock = r#"Circuit(format_version: 2, name: "clock", nets: { "clk": 1 }, parts: {
        "clock": (kind: Clock(frequency: "1MHz"), pins: { "out": "clk" }),
    })"#;
    let texts = [
        // The 6502 computer with two-way bus taps, beside its ROM image,
        // and the buses joined by crossed ones.
        ("taps", micro6502_with_taps_text()),
        ("crossed", crossed_taps_text()),
        // Buses with one wire in common, splitters and mergers, parts that
        // work with numbers, and parts on crossed wires.
        ("shared", shared_wire_text()),
        ("wiring", wiring_text()),
        ("numbers", numbers_text()),
        ("crossed_parts", crossed_parts_text()),
        ("large", large_text()),
        // One that tries how a circuit starts, some with short pulses, some
        // in which it matters what drives first, and one with nothing to
        // compute.
        ("starting", starting_text()),
        ("pulses", delays::PULSES.to_string()),
        // Relays, one of which has contacts beside a switch's.
        ("relays", delays::RELAYS.to_string()),
        ("twice", TWICE.to_string()),
        ("handed", HANDED.to_string()),
        ("late", LATE.to_string()),
        ("clock", clock.to_string()),
        // And ones that stop at a loop that oscillates.
        (UNSETTLED[0].0, UNSETTLED[0].1.to_string()),
        (UNSETTLED[1].0, UNSETTLED[1].1.to_string()),
    ];
    std::fs::copy(workspace.join("examples/micro6502/rom.bin"), dir.join("rom.bin")).unwrap();
    // Each circuit, the timing it is run with, and for how long.
    let mut circuits: Vec<(std::path::PathBuf, Timing, Time)> = Vec::new();
    let both =
        |path: std::path::PathBuf| [Steps, Delays].map(|timing| (path.clone(), timing, 2 * dls_core::MS));
    circuits.extend(examples.iter().flat_map(|path| both(workspace.join("examples").join(path))));
    for (name, text) in texts {
        let path = dir.join(format!("{name}.ron"));
        std::fs::write(&path, text).unwrap();
        circuits.extend(both(path));
    }
    let chips = random::chips(|_| true);
    for seed in 0..18 {
        let text = random::circuit(seed, 40, if seed % 3 == 0 { &[] } else { &chips }, seed >= 12);
        let path = dir.join(format!("random{seed}.ron"));
        std::fs::write(&path, &text).unwrap();
        // A few in steps: that code takes much longer to write (see below).
        let timings: &[Timing] = if seed % 4 == 1 { &[Steps, Delays] } else { &[Delays] };
        circuits.extend(timings.iter().map(|&timing| (path.clone(), timing, 20 * dls_core::US)));
    }

    let dep = |name: &str| {
        format!("{name} = {{ path = {:?} }}\n", workspace.join("crates").join(name).display().to_string())
    };
    let plugin = workspace.join("examples/plugins/lfsr-noise").display().to_string();
    let cargo_toml = format!(
        "[package]\nname = \"kernel-code-test\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n\
         [dependencies]\n{}{}{}{}lfsr-noise = {{ path = {plugin:?} }}\n\n[workspace]\n",
        dep("dls-core"),
        dep("dls-parts"),
        dep("dls-format"),
        dep("dls-compile")
    );
    std::fs::write(dir.join("Cargo.toml"), cargo_toml).unwrap();
    std::fs::write(dir.join("src/random.rs"), include_str!("tests/random.rs")).unwrap();
    // Plays a circuit with its code, then compares it with the simulator.
    let mut main = String::from(
        "use dls_compile::kernel::{self, Code, Kernel};\n\n\
         #[allow(dead_code)]\nmod random;\n\n\
         fn run<C: Code>(file: dls_format::CircuitFile, code: fn() -> C, until: dls_core::Time) {\n\
         \x20   let mut k = match Kernel::with_code(file.netlist().unwrap(), code()) {\n\
         \x20       Ok(k) => k,\n\
         \x20       Err(e) => return println!(\"{e}\"),\n\
         \x20   };\n\
         \x20   print!(\"{}\", random::play(&mut k, &file, 40, until));\n\
         \x20   let mut k = Kernel::with_code(file.netlist().unwrap(), code()).unwrap();\n\
         \x20   match dls_compile::verify(&file, &mut k, until / 2) {\n\
         \x20       Ok(verified) => println!(\"{verified}\"),\n\
         \x20       Err(e) => println!(\"{e}\"),\n\
         \x20   }\n\
         }\n\n",
    );
    // For steps, the circuit is first run to see what it does often: a few
    // seconds each, when this is not optimised.
    let codes = several_at_once(&circuits, |_, (path, timing, _)| {
        let code = kernel::emit_code(CircuitFile::load(path).unwrap().netlist().unwrap(), *timing).unwrap();
        let by_words = code.contains("fn all_g0");
        assert_eq!(by_words, *timing == Steps && path.ends_with("large.ron"), "{}", path.display());
        let hosts = ["twice.ron", "handed.ron", "late.ron"].iter().any(|name| path.ends_with(name));
        assert!(!hosts || code.contains("host.compute("), "{} has a chip that is hosted", path.display());
        code
    });
    let mut runs = String::new();
    for (i, (code, (_, _, until))) in codes.iter().zip(&circuits).enumerate() {
        std::fs::write(dir.join(format!("src/c{i}.rs")), code).unwrap();
        main += &format!("mod c{i};\n");
        runs += &format!("        \"{i}\" => run(file, c{i}::Code::default, {until}),\n");
    }
    main += "\nfn main() {\n    let args: Vec<String> = std::env::args().collect();\n";
    main += "    dls_parts::library::install(&lfsr_noise::PLUGIN).unwrap();\n";
    main += "    let file = dls_format::CircuitFile::load(std::path::Path::new(&args[2])).unwrap();\n";
    main += &format!("    match args[1].as_str() {{\n{runs}        _ => unreachable!(),\n    }}\n}}\n");
    std::fs::write(dir.join("src/main.rs"), main).unwrap();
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
    assert!(status.success(), "the generated code builds");
    let exe = workspace
        .join("target/compiled/debug")
        .join(format!("kernel-code-test{}", std::env::consts::EXE_SUFFIX));
    several_at_once(&circuits, |i, &(ref path, timing, until)| {
        let run = format!("{} ({timing:?})", path.display());
        let out = std::process::Command::new(&exe).arg(i.to_string()).arg(path).output().unwrap();
        assert!(out.status.success(), "{run}: {}", String::from_utf8_lossy(&out.stderr));
        let ran = String::from_utf8(out.stdout).unwrap();
        let file = CircuitFile::load(path).unwrap();
        let own = match Kernel::with_timing(file.netlist().unwrap(), timing) {
            Ok(mut k) => random::play(&mut k, &file, 40, until),
            Err(e) => format!("{e}\n"),
        };
        let first = ran.lines().zip(own.lines()).find(|(ran, own)| ran != own);
        assert!(ran.starts_with(&own), "{run}: (generated, interpreted) {first:?}");
        // And as the simulator does, at every clock edge, but for the made-up
        // ones, whose nets it does not all know, and those that stop.
        let (verified, stops) = (ran[own.len()..].trim_end(), own.contains("does not settle"));
        let name = path.file_stem().unwrap().to_str().unwrap();
        // The gate's loop takes time to go round, if that is its own.
        assert_eq!(stops, name == "flip" || name == "gate" && timing == Steps, "{run}: {own}");
        let depends = ["eprommint", "pulses", "handed"].contains(&name);
        let alike = verified.ends_with(": alike");
        let made_up = name.starts_with("random");
        assert!(alike != (depends && timing == Steps) || made_up || stops, "{run}: {verified}");
    });
    std::fs::remove_dir_all(&dir).ok();
}

/// A compiled program builds in the plugins its circuit uses, from their
/// source, and installs them before it loads the circuit.
#[test]
fn a_program_builds_in_the_plugins_its_circuit_uses() {
    let workspace = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let noise = example("plugins/lfsr-noise/noise.ron");
    let circuit = workspace.join("examples/plugins/lfsr-noise/noise.ron");
    let plugin = std::path::Path::new(lfsr_noise::PLUGIN.path);
    assert!(plugin.join("Cargo.toml").is_file());
    let dependency = format!("lfsr-noise = {{ path = {:?} }}\n", plugin.display().to_string());
    let install = "dls_format::library::install(&lfsr_noise::PLUGIN)";
    let used = crate::plugins_used(&noise.netlist().unwrap());
    assert_eq!(used.len(), 1);
    assert!(std::ptr::eq(used[0], &lfsr_noise::PLUGIN));
    let recorded = dls_format::files::Recorded::default();
    let emit = |file: &CircuitFile, circuit: &std::path::Path| {
        kernel::emit_program(file.netlist().unwrap(), Timing::Steps, circuit, &recorded, &workspace).unwrap()
    };
    let kernel = emit(&noise, &circuit);
    let four_state = emit_crate(&plan(noise.netlist().unwrap()).unwrap(), &circuit, &workspace);
    for files in [kernel, four_state] {
        let file = |name: &str| &files.iter().find(|(path, _)| path == name).unwrap().1;
        assert!(file("Cargo.toml").contains(&dependency), "{}", file("Cargo.toml"));
        let main = file("src/main.rs");
        let (installed, loaded) = (main.find(install).unwrap(), main.find("CircuitFile::load").unwrap());
        assert!(installed < loaded, "{main}");
    }
    // A circuit with no plugin's chips builds none in.
    let counter = example("counter.ron");
    assert!(crate::plugins_used(&counter.netlist().unwrap()).is_empty());
    let circuit = workspace.join("examples/counter.ron");
    let files = emit(&counter, &circuit);
    assert!(!files.iter().any(|(_, text)| text.contains("lfsr") || text.contains("library::install")));
    // One with no joystick does without game pads, and what they need.
    let gamepads = |files: &[(String, String)]| {
        let cargo = &files.iter().find(|(path, _)| path == "Cargo.toml").unwrap().1;
        assert!(cargo.contains("default-features = false"), "{cargo}");
        cargo.contains("default = [\"gamepad\"]")
    };
    assert!(!gamepads(&files));
    // Nor does one with keys only, until a button has one of a pad.
    let folder = std::env::temp_dir().join(format!("dls-pads-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let circuit = folder.join("button.ron");
    for (bound, takes_pads) in [(r#"key: "R""#, false), ("pad: Start", true)] {
        let text = format!(
            r#"Circuit(format_version: 5, name: "button", nets: {{ "b": 1 }},
                parts: {{ "b": (kind: Button, pins: {{ "out": "b" }}) }},
                panel: (parts: {{ "b": (pos: (0, 0), {bound}) }}))"#
        );
        std::fs::write(&circuit, text).unwrap();
        let files = emit(&CircuitFile::load(&circuit).unwrap(), &circuit);
        assert_eq!(gamepads(&files), takes_pads);
    }
    std::fs::remove_dir_all(folder).unwrap();
    let controls = example("controls.ron");
    let circuit = workspace.join("examples/controls.ron");
    for emit in [kernel::emit_program, kernel::emit_web_program] {
        let netlist = controls.netlist().unwrap();
        assert!(gamepads(&emit(netlist, Timing::Steps, &circuit, &recorded, &workspace).unwrap()));
    }
}

/// A circuit compiled for a browser is a crate that builds to WebAssembly
/// and runs on the page written with it, with every file it reads built
/// in.
#[test]
fn a_circuit_compiles_to_a_page_for_a_browser() {
    let workspace = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let circuit = workspace.join("examples/mcs4/mcs4.ron").canonicalize().unwrap();
    let dir = std::env::temp_dir().join(format!("dls-web-{}", std::process::id()));
    let written = crate::program::write(&circuit, &dir, &workspace, crate::Mode::Web, None).unwrap();
    for file in ["Cargo.toml", "src/lib.rs", "src/code.rs", "index.html", "Cargo.lock"] {
        assert!(written.files.iter().any(|f| f == file), "{file} in {:?}", written.files);
    }
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap();
    let cargo = read("Cargo.toml");
    assert!(cargo.contains("crate-type = [\"cdylib\"]"), "{cargo}");
    assert!(cargo.contains("wasm-bindgen = "), "{cargo}");
    assert!(cargo.contains("dls-runtime = "), "{cargo}");
    let lib = read("src/lib.rs");
    assert!(lib.contains("#[wasm_bindgen(start)]"), "{lib}");
    assert!(lib.contains("dls_runtime::start_web"), "{lib}");
    // The circuit and its ROM's image are built in, as there is no disk.
    let image = circuit.with_file_name("program.bin");
    assert!(lib.contains(&format!("include_bytes!({:?})", image.display().to_string())), "{lib}");
    assert!(lib.contains(&format!("include_bytes!({:?})", circuit.display().to_string())), "{lib}");
    let page = read("index.html");
    assert!(page.contains(&format!("import(\"./pkg/{}.js\")", kernel::WEB_MODULE)), "{page}");
    assert!(page.contains(&format!("<canvas id=\"{}\">", "digilogisim")), "{page}");
    assert!(kernel::WEB_BUILD.ends_with(&format!("--out-dir pkg --out-name {}", kernel::WEB_MODULE)));
    std::fs::remove_dir_all(&dir).ok();
}

/// The page's title is the circuit's name, as text.
#[test]
fn a_pages_title_escapes_the_circuits_name() {
    let file = CircuitFile::from_ron(
        r#"Circuit(format_version: 5, name: "A<b> & \"c\"", nets: { "a": 1 },
            parts: { "s": (kind: Input(width: 1), pins: { "out": "a" }) })"#,
    )
    .unwrap();
    let workspace = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let files = kernel::emit_web_program(
        file.netlist().unwrap(),
        Timing::Steps,
        std::path::Path::new("/c/a.ron"),
        &dls_format::files::Recorded::default(),
        &workspace,
    )
    .unwrap();
    let page = &files.iter().find(|(path, _)| path == "index.html").unwrap().1;
    assert!(page.contains("<title>A&lt;b&gt; &amp; &quot;c&quot;</title>"), "{page}");
}

/// Generated code calls a part's own code by its type, with code written
/// for its pins, for a few parts of the type; more, the kernel computes as
/// it does any part with two-state code.
#[test]
fn generated_code_calls_a_few_parts_by_their_type() {
    let code = |n: usize, timing: Timing| {
        let nets: String = (0..n).map(|i| format!("\"q{i}\": 15, ")).collect();
        let parts: String = (0..n)
            .map(|i| {
                format!(
                    "\"l{i}\": (kind: Chip(name: \"lfsr\"), pins: {{ \"clk\": \"clk\", \"q\": \"q{i}\" }}), "
                )
            })
            .collect();
        let text = format!(
            "Circuit(format_version: 3, name: \"lfsrs\", nets: {{ \"clk\": 1, {nets} }}, parts: {{ \
             \"clock\": (kind: Clock(frequency: \"1MHz\"), pins: {{ \"out\": \"clk\" }}), {parts} }})"
        );
        dls_parts::library::install(&lfsr_noise::PLUGIN).unwrap();
        kernel::emit_code(CircuitFile::from_ron(&text).unwrap().netlist().unwrap(), timing).unwrap()
    };
    let called = |code: &str| code.matches(": lfsr_noise::Lfsr,").count();
    for timing in [Timing::Steps, Timing::Delays] {
        assert_eq!(called(&code(kernel::CODEGEN_PARTS, timing)), kernel::CODEGEN_PARTS);
        assert_eq!(called(&code(kernel::CODEGEN_PARTS + 1, timing)), 0);
        let noise = example("plugins/lfsr-noise/noise.ron").netlist().unwrap();
        assert_eq!(called(&kernel::emit_code(noise, timing).unwrap()), 1);
    }
}

/// Code generated for a circuit runs it whatever its memories start with:
/// they only change which of its ways through the circuit are quick.
#[test]
fn kernel_code_does_not_depend_on_what_memories_hold() {
    let fingerprints = |file: &CircuitFile| {
        [Timing::Steps, Timing::Delays].map(|timing| {
            let code = kernel::emit_code(file.netlist().unwrap(), timing).unwrap();
            code.lines().find(|l| l.starts_with("pub const FINGERPRINT")).unwrap().to_string()
        })
    };
    for path in ["micro6502/micro6502.ron", "egl80/egl80.ron", "BE-6502-SER/BE-6502-SER.ron", "sap1/sap1.ron"]
    {
        let mut file = example(path);
        let own = fingerprints(&file);
        assert_ne!(own[0], own[1], "{path}: each timing has code of its own");
        let memories = file.memories().unwrap();
        assert!(!memories.is_empty(), "{path}");
        for memory in memories {
            let image = if memory.slot {
                let tape = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/cosmac_elf/picture.wav");
                dls_format::ImageFile::new("other.wav", std::fs::read(tape).unwrap())
            } else {
                dls_format::ImageFile::new("other.hex", *b"0 1 0 1")
            };
            file.set_image(&memory.name, Some(image)).unwrap();
        }
        assert_eq!(fingerprints(&file), own, "{path}");
    }
}

/// Kernel code generated for another circuit is refused.
#[test]
fn kernel_code_for_another_circuit_is_refused() {
    struct Stale;
    impl kernel::Code for Stale {
        const FINGERPRINT: Option<u64> = Some(0x1234);
        fn values(&self) -> &[u64] {
            &[]
        }
        fn start(&mut self, _: &mut kernel::Host) -> Result<(), u32> {
            unreachable!("refused before it starts")
        }
        fn run(&mut self, _: &mut kernel::Host, _: Option<Time>) -> Result<(), u32> {
            unreachable!("refused before it starts")
        }
        fn wake(&mut self, _: &kernel::Host, _: u32) {}
        fn set_input(&mut self, _: &mut kernel::Host, _: u32, _: u64) {}
    }
    let err = kernel::Kernel::with_code(example("counter.ron").netlist().unwrap(), Stale).err().unwrap();
    assert!(err.to_string().contains("generate it again"), "{err}");
}

/// A toggle flip-flop with two-state code of its own: `q` flips at each
/// rising edge of `clk`.
#[derive(Default)]
struct Toggle {
    clk: u64,
    q: u64,
}

impl dls_core::Component for Toggle {
    fn type_name(&self) -> &'static str {
        "toggle"
    }

    fn pins(&self) -> Vec<dls_core::PinSpec> {
        vec![dls_core::PinSpec::input("clk", 1), dls_core::PinSpec::output("q", 1)]
    }

    fn evaluate(&mut self, _: &mut dls_core::EvalContext<'_>) {
        unreachable!("the kernel runs it two-state")
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn has_bits(&self) -> bool {
        true
    }

    fn eval_bits(&mut self, io: &mut dls_core::BitIo<'_>) {
        let clk = io.input(0);
        self.q ^= clk & !self.clk;
        self.clk = clk;
        io.drive(1, self.q);
    }
}

/// A clock that rises twice in one round (two pulses that gates make from
/// one edge) toggles a part with code of its own twice, back to where it
/// started, though its drives wait for the end of the round.
#[test]
fn the_kernel_keeps_every_drive_of_a_register_computed_twice_in_a_round() {
    let file = CircuitFile::from_ron(
        r#"Circuit(format_version: 2, name: "pulses",
            nets: { "a": 1, "n1": 1, "p1": 1, "d1": 1, "d2": 1, "d3": 1, "n4": 1, "p2": 1, "clk": 1 },
            parts: {
                "in": (kind: Input(), pins: { "out": "a" }),
                "not1": (kind: Not(), pins: { "in": "a", "out": "n1" }),
                "and1": (kind: And(), pins: { "in0": "a", "in1": "n1", "out": "p1" }),
                "buf1": (kind: Buffer(), pins: { "in": "a", "out": "d1" }),
                "buf2": (kind: Buffer(), pins: { "in": "d1", "out": "d2" }),
                "buf3": (kind: Buffer(), pins: { "in": "d2", "out": "d3" }),
                "not4": (kind: Not(), pins: { "in": "d3", "out": "n4" }),
                "and2": (kind: And(), pins: { "in0": "d3", "in1": "n4", "out": "p2" }),
                "or": (kind: Or(), pins: { "in0": "p1", "in1": "p2", "out": "clk" }),
            })"#,
    )
    .unwrap();
    let mut netlist = file.netlist().unwrap();
    let clk = netlist.nets.iter().position(|n| n.name == "clk").unwrap();
    netlist.nets.push(dls_format::NetlistNet { name: "q".into(), width: 1, aliases: vec![], labels: vec![] });
    netlist.parts.push(dls_format::NetlistPart {
        name: "toggle".into(),
        kind: None,
        pins: vec![("clk".into(), clk), ("q".into(), netlist.nets.len() - 1)],
        component: Box::new(Toggle::default()),
        delay: None,
        saved: false,
    });
    let mut k = kernel::Kernel::new(netlist).unwrap();
    k.set_input("in", 1).unwrap();
    assert_eq!(k.value(k.net("q").unwrap()), 0, "toggled twice");
}

/// Keys typed on a keyboard the kernel runs reach the program, wherever
/// in its reads of the keyboard they come.
#[test]
fn keys_typed_into_the_kernel_reach_the_screen() {
    for timing in [Timing::Steps, Timing::Delays] {
        let netlist = example("ttl8/ttl8.ron").netlist().unwrap();
        let mut k = kernel::Kernel::with_timing(netlist, timing).unwrap();
        k.run_until(20 * dls_core::MS).unwrap();
        // The parts a program shows and types on, whatever their types.
        let mut devices = k.devices();
        devices.sort();
        assert_eq!(devices, ["keyboard", "screen"]);
        for (i, &key) in b"abcdefghijklmnopqrstuvwxyz".iter().enumerate() {
            let keyboard = k.component_mut("keyboard").and_then(|c| c.device()).unwrap();
            assert!(keyboard.takes_keys());
            keyboard.key(key);
            k.wake_part("keyboard").unwrap();
            // Each key at another point of the 1 us clock.
            let until = k.now() + 200 * dls_core::US + (i as Time * 10 + 3) * NS;
            k.run_until(until).unwrap();
        }
        let screen = k.component("screen").and_then(|c| c.as_any());
        let text = screen.and_then(|s| s.downcast_ref::<dls_parts::io::TextScreen>()).unwrap().text();
        assert_eq!(text[2].trim_end(), "ABCDEFGHIJKLMNOPQRSTUVWXYZ_", "{timing:?}");
        let picture = k.component_mut("screen").and_then(|c| c.device()).unwrap().picture().unwrap();
        assert!(picture.frames > 0 && picture.pixels.len() == picture.width * picture.height);
    }
}

/// The MCS-4 trainer runs in the kernel by its chips' two-state code, as
/// in the simulator: alike at every clock edge, and a key held on the
/// keypad shows on the digit and the bar.
#[test]
fn the_mcs4_trainer_runs_in_the_kernel() {
    let file = example("mcs4/mcs4.ron");
    let mut k = kernel::Kernel::new(file.netlist().unwrap()).unwrap();
    for chip in ["i4004", "i4001", "i4002", "i4003"] {
        assert!(!k.parts_of_type(chip).is_empty(), "{chip} runs by its own code");
    }
    let verified = verify(&file, &mut k, 200 * dls_core::US).unwrap();
    assert_eq!(verified.mismatches, []);
    assert!(verified.compared > 400, "{verified:?}");

    let mut k = kernel::Kernel::new(file.netlist().unwrap()).unwrap();
    k.run_until(dls_core::MS).unwrap();
    // The key 7, the twelfth on a trainer's keypad.
    k.component_mut("keypad").unwrap().set_external(&dls_core::Value::from_u64(5, 12));
    k.wake_part("keypad").unwrap();
    k.run_until(4 * dls_core::MS).unwrap();
    assert_eq!(k.value(k.net("shown").unwrap()), 7);
    assert_eq!(k.value(k.net("bar").unwrap()), 0b0001111111);
}

/// The 8008 board runs in the kernel as in the simulator: alike at every
/// clock edge, through its start-up interrupt, and its program reads the
/// switches and runs its light.
#[test]
fn the_8008_board_runs_in_the_kernel() {
    let file = example("i8008/i8008.ron");
    let mut k = kernel::Kernel::new(file.netlist().unwrap()).unwrap();
    assert_eq!(k.parts_of_type("i8008"), ["cpu"]);
    let verified = verify(&file, &mut k, 400 * dls_core::US).unwrap();
    assert_eq!(verified.mismatches, []);
    assert!(verified.compared > 500, "{verified:?}");

    let mut k = kernel::Kernel::new(file.netlist().unwrap()).unwrap();
    k.set_input("data_switches", 0x5a).unwrap();
    k.run_until(250 * dls_core::MS).unwrap();
    assert_eq!(k.value(k.net("digits").unwrap()), 0x5a);
    let leds = k.value(k.net("leds").unwrap());
    assert!([0x02, 0x04, 0x08].contains(&leds), "the light moved on: {leds:#x}");
}

/// Slices of the Am2900 family run in the kernel as in the simulator, alike
/// at every clock edge: two Am2901s and an Am2902, with their shifters
/// joined in a ring, go through sixteen microinstructions over and over.
#[test]
fn bit_slices_run_in_the_kernel() {
    let file = CircuitFile::from_ron(
        r#"Circuit(format_version: 2, name: "slices",
            nets: { "clk": 1, "step": 4, "word": 32, "i": 9, "a": 4, "b": 4, "cn": 1, "d0": 4, "d1": 4,
                "low": 1, "y0": 4, "y1": 4, "y": 8, "zero": 1, "ahead": 1, "g": 1, "p": 1, "carry": 1,
                "ram_in": 1, "ram_ends": 1, "q_in": 1, "q_ends": 1, "sign": 1, "ovr": 1 },
            parts: {
                "clock": (kind: Clock(frequency: "2MHz"), pins: { "out": "clk" }),
                "count": (kind: Counter(width: 4, initial: "0"), pins: { "clk": "clk", "q": "step" }),
                // R0 = 0, R1 = 1, Q = b5; five times R0 += R1, R1 += R0;
                // R2 and Q shifted down, R3 and Q up; R0 = R0 - R1, Y = R1.
                "rom": (kind: Rom(addr_width: 4, data_width: 32, contents:
                    "df 420df 2d4001f 2c1 20c1 2c1 20c1 2c1 20c1 2c1 20c1 2c1 20c1 4319 6199 20289"),
                    pins: { "addr": "step", "data": "word" }),
                "fields": (kind: Tap(fields: [9, 4, 4, 1, 4, 4, 6]), pins: { "bus": "word",
                    "f0": "i", "f1": "a", "f2": "b", "f3": "cn", "f4": "d0", "f5": "d1" }),
                "low": (kind: Constant(value: "0"), pins: { "out": "low" }),
                "pull": (kind: PullUp(), pins: { "out": "zero" }),
                "slice0": (kind: Chip(name: "am2901"), pins: {
                    "a": "a", "b": "b", "i": "i", "d": "d0", "cn": "cn", "oe_n": "low", "cp": "clk", "y": "y0",
                    "ram0": "ram_ends", "ram3": "ram_in", "q0": "q_ends", "q3": "q_in", "f_zero": "zero",
                    "g_n": "g", "p_n": "p" }),
                "ahead": (kind: Chip(name: "am2902"), pins: {
                    "Cn": "cn", "~G0": "g", "~P0": "p", "Cn+x": "ahead" }),
                "slice1": (kind: Chip(name: "am2901"), pins: {
                    "a": "a", "b": "b", "i": "i", "d": "d1", "cn": "ahead", "oe_n": "low", "cp": "clk", "y": "y1",
                    "ram0": "ram_in", "ram3": "ram_ends", "q0": "q_in", "q3": "q_ends", "f_zero": "zero",
                    "cn4": "carry", "f3": "sign", "ovr": "ovr" }),
                "y": (kind: Merge(fields: [4, 4]), pins: { "in0": "y0", "in1": "y1", "out": "y" }),
            })"#,
    )
    .unwrap();
    let mut k = kernel::Kernel::new(file.netlist().unwrap()).unwrap();
    assert_eq!(k.parts_of_type("am2901"), ["slice0", "slice1"]);
    let verified = verify(&file, &mut k, 200 * dls_core::US).unwrap();
    assert_eq!(verified.mismatches, []);
    assert!(verified.compared >= 400, "{verified:?}");

    // At step 12 of the first round the sum is the tenth after 0 and 1.
    let mut k = kernel::Kernel::new(file.netlist().unwrap()).unwrap();
    k.run_until(12 * 500 * dls_core::NS + 200 * dls_core::NS).unwrap();
    assert_eq!((k.value(k.net("step").unwrap()), k.value(k.net("y").unwrap())), (12, 89));
}

/// Two Am2903s multiply in the kernel as in the simulator, alike at every
/// clock edge: 5a by 93, both two's complement, over and over.
#[test]
fn a_bit_slice_multiplication_runs_in_the_kernel() {
    let file = CircuitFile::from_ron(
        r#"Circuit(format_version: 2, name: "multiply",
            nets: { "clk": 1, "step": 4, "word": 27, "i": 9, "a": 4, "b": 4, "da0": 4, "da1": 4, "ea_n": 1,
                "last": 1, "cn": 1, "low": 1, "high": 1, "y0": 4, "y1": 4, "y": 8, "z": 1, "write_n": 1,
                "ahead": 1, "carry": 1, "sign": 1, "ovr": 1, "sum": 1, "q": 1, "product": 1 },
            parts: {
                "clock": (kind: Clock(frequency: "1MHz"), pins: { "out": "clk" }),
                "count": (kind: Counter(width: 4, initial: "0"), pins: { "clk": "clk", "q": "step" }),
                // R1 = 5a, R2 = 0, Q = 93; seven steps of the
                // multiplication and the last one, whose carry is Z;
                // Y = R2, Y = Q.
                "rom": (kind: Rom(addr_width: 4, data_width: 27, contents:
                    "2b421ed 20041ed 32600cd 4240 4240 4240 4240 4240 4240 4240 40042c0 4188 189 2188 2188 2188"),
                    pins: { "addr": "step", "data": "word" }),
                "fields": (kind: Tap(fields: [9, 4, 4, 4, 4, 1, 1]), pins: { "bus": "word", "f0": "i",
                    "f1": "a", "f2": "b", "f3": "da0", "f4": "da1", "f5": "ea_n", "f6": "last" }),
                "carry_in": (kind: And(), pins: { "in0": "last", "in1": "z", "out": "cn" }),
                "low": (kind: Constant(value: "0"), pins: { "out": "low" }),
                "high": (kind: Constant(value: "1"), pins: { "out": "high" }),
                "pull": (kind: PullUp(), pins: { "out": "z" }),
                "slice0": (kind: Chip(name: "am2903"), pins: {
                    "a": "a", "b": "b", "i": "i", "da": "da0", "ea_n": "ea_n", "cn": "cn", "cp": "clk",
                    "ien_n": "low", "we_n": "write_n", "oeb_n": "low", "oey_n": "low", "y": "y0", "z": "z",
                    "lss_n": "low", "write_n": "write_n", "cn4": "ahead",
                    "sio0": "product", "sio3": "sum", "qio3": "q" }),
                "slice1": (kind: Chip(name: "am2903"), pins: {
                    "a": "a", "b": "b", "i": "i", "da": "da1", "ea_n": "ea_n", "cn": "ahead", "cp": "clk",
                    "ien_n": "low", "we_n": "write_n", "oeb_n": "low", "oey_n": "low", "y": "y1", "z": "z",
                    "lss_n": "high", "write_n": "low", "cn4": "carry", "g_n": "sign", "p_n": "ovr",
                    "sio0": "sum", "qio0": "q", "qio3": "product" }),
                "y": (kind: Merge(fields: [4, 4]), pins: { "in0": "y0", "in1": "y1", "out": "y" }),
            })"#,
    )
    .unwrap();
    let mut k = kernel::Kernel::new(file.netlist().unwrap()).unwrap();
    assert_eq!(k.parts_of_type("am2903"), ["slice0", "slice1"]);
    let verified = verify(&file, &mut k, 400 * dls_core::US).unwrap();
    assert_eq!(verified.mismatches, []);
    assert!(verified.compared >= 400, "{verified:?}");

    let mut k = kernel::Kernel::new(file.netlist().unwrap()).unwrap();
    let product = [11, 12].map(|step| {
        k.run_until((step * 1000 + 400) * dls_core::NS).unwrap();
        assert_eq!(k.value(k.net("step").unwrap()), step);
        k.value(k.net("y").unwrap()) as u8
    });
    assert_eq!(i16::from_be_bytes(product), 0x5a * (0x93 - 0x100));
}

/// The same multiplication with its operands in Am29705s, which take the
/// place of the slices' own registers, and an Am2904 that gives the slices
/// their carry in, joins their shifters and keeps their flags.
#[test]
fn slices_with_a_register_file_and_a_status_unit_run_in_the_kernel() {
    let file = CircuitFile::from_ron(
        r#"Circuit(format_version: 2, name: "status",
            nets: { "clk": 1, "step": 4, "word": 28, "i": 9, "a": 4, "b": 4, "number": 8, "loads": 1,
                "source": 2, "rest": 11, "control": 13, "c0": 1, "low": 1, "high": 1, "y0": 4, "y1": 4,
                "y": 8, "ya0": 4, "ya1": 4, "ya": 8, "yb0": 4, "yb1": 4, "r": 8, "r0": 4, "r1": 4, "z": 1,
                "write_n": 1, "ahead": 1, "carry": 1, "sign": 1, "ovr": 1, "sum": 1, "q": 1, "sio0": 1,
                "sion": 1, "qio0": 1, "qion": 1, "status": 4, "negative": 1 },
            parts: {
                "clock": (kind: Clock(frequency: "1MHz"), pins: { "out": "clk" }),
                "count": (kind: Counter(width: 4, initial: "0"), pins: { "clk": "clk", "q": "step" }),
                "rom": (kind: Rom(addr_width: 4, data_width: 28, contents:
                    "2b421ed 20041ed 32600cd 4240 4240 4240 4240 4240 4240 4240 80042c0 4188 189 2188 2188 2188"),
                    pins: { "addr": "step", "data": "word" }),
                "fields": (kind: Tap(fields: [9, 4, 4, 8, 1, 2]), pins: { "bus": "word", "f0": "i",
                    "f1": "a", "f2": "b", "f3": "number", "f4": "loads", "f5": "source" }),
                // Q takes in what the sum shifts out; the micro status
                // register takes the flags, and its N is the condition.
                "rest": (kind: Constant(value: "0x19e", width: 11), pins: { "out": "rest" }),
                "control": (kind: Merge(fields: [11, 2]), pins: { "in0": "rest", "in1": "source", "out": "control" }),
                "low": (kind: Constant(value: "0"), pins: { "out": "low" }),
                "high": (kind: Constant(value: "1"), pins: { "out": "high" }),
                "pull": (kind: PullUp(), pins: { "out": "z" }),
                "file0": (kind: Chip(name: "am29705"), pins: {
                    "a": "a", "b": "b", "d": "y0", "we1_n": "clk", "le": "clk", "we2_n": "write_n",
                    "alo_n": "high", "oea_n": "low", "oeb_n": "low", "ya": "ya0", "yb": "yb0" }),
                "file1": (kind: Chip(name: "am29705"), pins: {
                    "a": "a", "b": "b", "d": "y1", "we1_n": "clk", "le": "clk", "we2_n": "write_n",
                    "alo_n": "high", "oea_n": "low", "oeb_n": "low", "ya": "ya1", "yb": "yb1" }),
                "ya": (kind: Merge(fields: [4, 4]), pins: { "in0": "ya0", "in1": "ya1", "out": "ya" }),
                "r": (kind: Mux(width: 8), pins: { "sel": "loads", "in0": "ya", "in1": "number", "out": "r" }),
                "r_bits": (kind: Tap(fields: [4, 4]), pins: { "bus": "r", "f0": "r0", "f1": "r1" }),
                "slice0": (kind: Chip(name: "am2903"), pins: {
                    "i": "i", "da": "r0", "db": "yb0", "ea_n": "high", "cn": "c0", "cp": "clk",
                    "ien_n": "low", "we_n": "high", "oeb_n": "high", "oey_n": "low", "y": "y0", "z": "z",
                    "lss_n": "low", "write_n": "write_n", "cn4": "ahead",
                    "sio0": "sio0", "sio3": "sum", "qio0": "qio0", "qio3": "q" }),
                "slice1": (kind: Chip(name: "am2903"), pins: {
                    "i": "i", "da": "r1", "db": "yb1", "ea_n": "high", "cn": "ahead", "cp": "clk",
                    "ien_n": "low", "we_n": "high", "oeb_n": "high", "oey_n": "low", "y": "y1", "z": "z",
                    "lss_n": "high", "write_n": "low", "cn4": "carry", "g_n": "sign", "p_n": "ovr",
                    "sio0": "sum", "sio3": "sion", "qio0": "q", "qio3": "qion" }),
                "y": (kind: Merge(fields: [4, 4]), pins: { "in0": "y0", "in1": "y1", "out": "y" }),
                "unit": (kind: Chip(name: "am2904"), pins: {
                    "i": "control", "iz": "z", "ic": "carry", "in": "sign", "iovr": "ovr", "ceu_n": "low",
                    "cem_n": "high", "cx": "z", "oey_n": "low", "oect_n": "low", "se_n": "low", "cp": "clk",
                    "y": "status", "sio0": "sio0", "sion": "sion", "qio0": "qio0", "qion": "qion",
                    "ct": "negative", "c0": "c0" }),
            })"#,
    )
    .unwrap();
    let mut k = kernel::Kernel::new(file.netlist().unwrap()).unwrap();
    assert_eq!((k.parts_of_type("am2904").len(), k.parts_of_type("am29705").len()), (1, 2));
    let verified = verify(&file, &mut k, 400 * dls_core::US).unwrap();
    assert_eq!(verified.mismatches, []);
    assert!(verified.compared >= 400, "{verified:?}");

    let mut k = kernel::Kernel::new(file.netlist().unwrap()).unwrap();
    let product = [11, 12].map(|step| {
        k.run_until((step * 1000 + 400) * dls_core::NS).unwrap();
        assert_eq!(k.value(k.net("step").unwrap()), step);
        k.value(k.net("y").unwrap()) as u8
    });
    assert_eq!(i16::from_be_bytes(product), 0x5a * (0x93 - 0x100));
    // The high half's sign, in the register since the last clock pulse.
    assert_eq!(k.value(k.net("negative").unwrap()), 1);
}

/// Two Am2914s take sixteen requests in the kernel as in the simulator:
/// 11 and 5 come together and are read in turn, and then 15, after which no
/// more are let through.
#[test]
fn interrupt_controllers_in_cascade_run_in_the_kernel() {
    let file = CircuitFile::from_ron(
        r#"Circuit(format_version: 2, name: "requests",
            nets: { "clk": 1, "step": 4, "word": 20, "i": 4, "p0": 8, "p1": 8, "low": 1, "high": 1, "s": 3,
                "v": 3, "ir_n": 1, "ripple": 1, "advance": 1, "full": 1, "gs0": 1, "gs1": 1 },
            parts: {
                "clock": (kind: Clock(frequency: "1MHz"), pins: { "out": "clk" }),
                "count": (kind: Counter(width: 4, initial: "0"), pins: { "clk": "clk", "q": "step" }),
                "rom": (kind: Rom(addr_width: 4, data_width: 20, contents:
                    "ffff0 f7dff fffff ffff5 ffff4 fffff ffff9 ffff5 ffff4 ffff6 7ffff fffff ffff5 fffef fffff ffff1"),
                    pins: { "addr": "step", "data": "word" }),
                "fields": (kind: Tap(fields: [4, 8, 8]), pins: { "bus": "word", "f0": "i", "f1": "p0", "f2": "p1" }),
                "low": (kind: Constant(value: "0"), pins: { "out": "low" }),
                "high": (kind: Constant(value: "1"), pins: { "out": "high" }),
                "pull": (kind: PullUp(), pins: { "out": "ir_n" }),
                // The status loaded is 0.
                "status": (kind: PullDown(width: 3), pins: { "out": "s" }),
                "lower": (kind: Chip(name: "am2914"), pins: {
                    "p_n": "p0", "lb": "low", "i": "i", "ie_n": "low", "id_n": "ripple", "gar_n": "low",
                    "ge_n": "low", "cp": "clk", "s": "s", "v": "v", "ir_n": "ir_n", "gas_n": "advance",
                    "gs_n": "gs0" }),
                "higher": (kind: Chip(name: "am2914"), pins: {
                    "p_n": "p1", "lb": "low", "i": "i", "ie_n": "low", "id_n": "full", "gar_n": "advance",
                    "ge_n": "high", "cp": "clk", "s": "s", "v": "v", "ir_n": "ir_n", "rd_n": "ripple",
                    "gs_n": "gs1", "so_n": "full" }),
            })"#,
    )
    .unwrap();
    let mut k = kernel::Kernel::new(file.netlist().unwrap()).unwrap();
    assert_eq!(k.parts_of_type("am2914"), ["higher", "lower"]);
    let verified = verify(&file, &mut k, 400 * dls_core::US).unwrap();
    assert_eq!(verified.mismatches, []);
    assert!(verified.compared >= 400, "{verified:?}");

    let mut k = kernel::Kernel::new(file.netlist().unwrap()).unwrap();
    let mut at = |step: u64, nets: &[&str]| {
        k.run_until((step * 1000 + 400) * dls_core::NS).unwrap();
        assert_eq!(k.value(k.net("step").unwrap()), step);
        nets.iter().map(|net| k.value(k.net(net).unwrap())).collect::<Vec<_>>()
    };
    // The number, and ~RD of the higher chip, which has it.
    assert_eq!(at(3, &["ir_n", "v", "ripple"]), [0, 3, 0]);
    // 5 waits: the status is 12.
    assert_eq!(at(5, &["ir_n", "gs0", "gs1"]), [1, 1, 0]);
    assert_eq!(at(7, &["ir_n", "v", "ripple"]), [0, 5, 1]);
    assert_eq!(at(9, &["ir_n", "s", "gs0", "gs1"]), [1, 6, 0, 1]);
    assert_eq!(at(12, &["ir_n", "v", "ripple"]), [0, 7, 0]);
    assert_eq!(at(14, &["ir_n", "full"]), [1, 0]);
}

/// Microprogram sequencers run in the kernel as in the simulator, alike at
/// every clock edge: an Am2910 with its microprogram, which calls a
/// subroutine in a loop and waits for a condition, and an Am2909 and an
/// Am2911 that count, joined by their carry.
#[test]
fn microprogram_sequencers_run_in_the_kernel() {
    let file = CircuitFile::from_ron(
        r#"Circuit(format_version: 2, name: "sequencers",
            nets: { "clk": 1, "y": 12, "word": 17, "micro": 17, "d": 12, "i": 4, "force": 1, "count": 5,
                "low4": 4, "wait": 1, "low": 1, "high": 1, "full_n": 1, "map_n": 1, "address": 4, "rest": 8,
                "zero4": 4, "s": 2, "y0": 4, "y1": 4, "carry": 1, "out": 1 },
            parts: {
                "clock": (kind: Clock(frequency: "2MHz"), pins: { "out": "clk" }),
                "low": (kind: Constant(value: "0"), pins: { "out": "low" }),
                "high": (kind: Constant(value: "1"), pins: { "out": "high" }),
                "zero4": (kind: Constant(value: "0", width: 4), pins: { "out": "zero4" }),
                "s": (kind: Constant(value: "0", width: 2), pins: { "out": "s" }),
                "timer": (kind: Counter(width: 5, initial: "0"), pins: { "clk": "clk", "q": "count" }),
                "timer_bits": (kind: Tap(fields: [4, 1]), pins: { "bus": "count", "f0": "low4", "f1": "wait" }),
                "fields": (kind: Tap(fields: [12, 4, 1]), pins: {
                    "bus": "micro", "f0": "d", "f1": "i", "f2": "force" }),
                "next": (kind: Tap(fields: [4, 8]), pins: { "bus": "y", "f0": "address", "f1": "rest" }),
                // 0: LDCT 3; 1: CJS 8; 2: RPCT 1; 3: CJP 3 while the timer
                // is low; 4: JMAP 0; 8: CONT; 9: CRTN.
                "rom": (kind: Rom(addr_width: 4, data_width: 17, contents: "c003 11008 9001 3003 2000 0 0 0 e000 1a000"),
                    pins: { "addr": "address", "data": "word" }),
                "pipeline": (kind: Register(width: 17, initial: "0"), pins: {
                    "d": "word", "clk": "clk", "q": "micro" }),
                "controller": (kind: Chip(name: "am2910"), pins: {
                    "i": "i", "d": "d", "cc_n": "wait", "ccen_n": "force", "rld_n": "high", "ci": "high",
                    "oe_n": "low", "cp": "clk", "y": "y", "full_n": "full_n", "map_n": "map_n" }),
                "slice0": (kind: Chip(name: "am2909"), pins: {
                    "s": "s", "or": "zero4", "zero_n": "map_n", "cn": "high", "oe_n": "low", "cp": "clk",
                    "y": "y0", "cn4": "carry" }),
                "slice1": (kind: Chip(name: "am2911"), pins: {
                    "s": "s", "zero_n": "map_n", "cn": "carry", "oe_n": "low", "cp": "clk",
                    "y": "y1", "cn4": "out" }),
            })"#,
    )
    .unwrap();
    let mut k = kernel::Kernel::new(file.netlist().unwrap()).unwrap();
    for (chip, part) in [("am2909", "slice0"), ("am2910", "controller"), ("am2911", "slice1")] {
        assert_eq!(k.parts_of_type(chip), [part]);
    }
    let verified = verify(&file, &mut k, 200 * dls_core::US).unwrap();
    assert_eq!(verified.mismatches, []);
    assert!(verified.compared >= 400, "{verified:?}");
    // The addresses of a round, from the first jump to 0: the subroutine
    // four times, and then the wait.
    let mut k = kernel::Kernel::new(file.netlist().unwrap()).unwrap();
    let mut addresses = Vec::new();
    for n in 0..20 {
        k.run_until((n * 500 + 200) * dls_core::NS).unwrap();
        addresses.push(k.value(k.net("y").unwrap()));
    }
    assert_eq!(addresses[..19], [0, 1, 8, 9, 2, 1, 8, 9, 2, 1, 8, 9, 2, 1, 8, 9, 2, 3, 4], "{addresses:?}");
}

/// A small 8080 circuit runs in the kernel as in the simulator, alike at
/// every clock edge: a ROM, a RAM from 8000 with the stack in it, and a
/// register at 8040 that a subroutine writes a growing number to.
#[test]
fn an_8080_circuit_runs_in_the_kernel() {
    let file = CircuitFile::from_ron(
        r#"Circuit(format_version: 2, name: "i8080",
            nets: { "clk": 1, "phase": 2, "phi1": 1, "phi2": 1, "a": 16, "d": 8, "dbin": 1, "wr_n": 1, "wr": 1,
                "low": 5, "a5": 1, "a6": 1, "rest": 8, "high": 1, "not_high": 1,
                "rom_oe": 1, "ram_oe": 1, "ram_we": 1, "shown": 8 },
            parts: {
                "clock": (kind: Clock(frequency: "8MHz"), pins: { "out": "clk" }),
                "count": (kind: Counter(width: 2, initial: "0"), pins: { "clk": "clk", "q": "phase" }),
                "phases": (kind: Decoder(select: 2), pins: { "in": "phase", "out0": "phi1", "out2": "phi2" }),
                "cpu": (kind: Chip(name: "i8080"), pins: {
                    "d": "d", "phi1": "phi1", "phi2": "phi2", "a": "a", "dbin": "dbin", "wr_n": "wr_n" }),
                "split": (kind: Tap(fields: [5, 1, 1, 8, 1]), pins: {
                    "bus": "a", "f0": "low", "f1": "a5", "f2": "a6", "f3": "rest", "f4": "high" }),
                "not_high": (kind: Not(), pins: { "in": "high", "out": "not_high" }),
                "not_wr": (kind: Not(), pins: { "in": "wr_n", "out": "wr" }),
                "rom_oe": (kind: And(), pins: { "in0": "dbin", "in1": "not_high", "out": "rom_oe" }),
                "ram_oe": (kind: And(), pins: { "in0": "dbin", "in1": "high", "out": "ram_oe" }),
                "ram_we": (kind: And(), pins: { "in0": "wr", "in1": "high", "out": "ram_we" }),
                // LXI SP,8020; MVI B,0; loop: INR B; MOV A,B; CALL 10;
                // JMP loop; 10: STA 8040; LDA 8001; DAA; RET
                "rom": (kind: Rom(addr_width: 5, data_width: 8, contents:
                    "31 20 80 06 00 04 78 cd 10 00 c3 05 00 00 00 00 32 40 80 3a 01 80 27 c9"),
                    pins: { "addr": "low", "data": "d", "oe": "rom_oe" }),
                "ram": (kind: Ram(addr_width: 5, data_width: 8), pins: {
                    "addr": "low", "d": "d", "we": "ram_we", "clk": "phi2", "oe": "ram_oe", "q": "d" }),
                "port": (kind: Register(width: 8, initial: "0"), pins: {
                    "d": "d", "clk": "wr_n", "en": "a6", "q": "shown" }),
            })"#,
    )
    .unwrap();
    let mut k = kernel::Kernel::new(file.netlist().unwrap()).unwrap();
    assert_eq!(k.parts_of_type("i8080"), ["cpu"]);
    let verified = verify(&file, &mut k, 2 * dls_core::MS).unwrap();
    assert_eq!(verified.mismatches, []);
    assert!(verified.compared > 10_000, "{verified:?}");
    // 77 states to a round of the loop, at 2 MHz.
    let shown = k.value(k.net("shown").unwrap());
    assert!((50..=53).contains(&shown), "{shown} rounds in 2 ms");
}

/// A clock that starts high is no edge, whatever order the parts start in:
/// here a decoder, computed before the counter it decodes, clocks a
/// register and a RAM.
#[test]
fn a_clock_that_starts_high_is_no_edge() {
    let file = CircuitFile::from_ron(
        r#"Circuit(format_version: 2, name: "start",
            nets: { "clk": 1, "count": 2, "third": 1, "one": 1, "zero": 1, "reg": 1, "ram": 1 },
            parts: {
                "a_decoder": (kind: Decoder(select: 2), pins: { "in": "count", "out3": "third" }),
                "b_counter": (kind: Counter(width: 2, initial: "3"), pins: { "clk": "clk", "q": "count" }),
                "clock": (kind: Clock(frequency: "1MHz"), pins: { "out": "clk" }),
                "one": (kind: Constant(value: "1"), pins: { "out": "one" }),
                "zero": (kind: Constant(value: "0"), pins: { "out": "zero" }),
                "reg": (kind: Register(width: 1, initial: "0"), pins: { "d": "one", "clk": "third", "q": "reg" }),
                "ram": (kind: Ram(addr_width: 1, data_width: 1, contents: "0 0"), pins: {
                    "addr": "zero", "d": "one", "we": "one", "clk": "third", "q": "ram" }),
            })"#,
    )
    .unwrap();
    let mut k = kernel::Kernel::new(file.netlist().unwrap()).unwrap();
    let shown = |k: &kernel::Kernel| ["reg", "ram"].map(|n| k.value(k.net(n).unwrap()));
    assert_eq!(shown(&k), [0, 0]);
    let verified = verify(&file, &mut k, 10 * dls_core::US).unwrap();
    assert_eq!(verified.mismatches, []);
    assert_eq!(shown(&k), [1, 1], "the counter has come round to 3");
}

/// A small Z80 circuit runs in the kernel as in the simulator, alike at
/// every clock edge: a ROM and a RAM, a timer that interrupts it, and an
/// output port.
#[test]
fn a_z80_circuit_runs_in_the_kernel() {
    let file = CircuitFile::from_ron(
        r#"Circuit(format_version: 2, name: "z80",
            nets: { "clk": 1, "a": 16, "d": 8, "mreq_n": 1, "iorq_n": 1, "rd_n": 1, "wr_n": 1, "rfsh_n": 1,
                "low": 6, "rest": 9, "high": 1, "not_high": 1, "mem": 1, "rd": 1, "wr": 1, "io_wr": 1,
                "rom_oe": 1, "ram_oe": 1, "ram_we": 1, "int_n": 1, "ticks": 10, "tens": 5,
                "t0": 1, "t1": 1, "t2": 1, "t3": 1, "t4": 1, "shown": 8 },
            parts: {
                "clock": (kind: Clock(frequency: "4MHz"), pins: { "out": "clk" }),
                "cpu": (kind: Chip(name: "z80"), pins: {
                    "d": "d", "clk": "clk", "a": "a", "mreq_n": "mreq_n", "iorq_n": "iorq_n", "rd_n": "rd_n",
                    "wr_n": "wr_n", "rfsh_n": "rfsh_n", "int_n": "int_n" }),
                "timer": (kind: Counter(width: 10, initial: "0"), pins: { "clk": "clk", "q": "ticks" }),
                // Low for 32 clocks in 1024.
                "timer_split": (kind: Tap(fields: [5, 5]), pins: { "bus": "ticks", "f1": "tens" }),
                "timed": (kind: Nand(inputs: 5), pins: {
                    "in0": "t0", "in1": "t1", "in2": "t2", "in3": "t3", "in4": "t4", "out": "int_n" }),
                "tens_split": (kind: Tap(fields: [1, 1, 1, 1, 1]), pins: {
                    "bus": "tens", "f0": "t0", "f1": "t1", "f2": "t2", "f3": "t3", "f4": "t4" }),
                "split": (kind: Tap(fields: [6, 9, 1]), pins: { "bus": "a", "f0": "low", "f1": "rest", "f2": "high" }),
                "not_high": (kind: Not(), pins: { "in": "high", "out": "not_high" }),
                "mem": (kind: Not(), pins: { "in": "mreq_n", "out": "mem" }),
                "rd": (kind: Not(), pins: { "in": "rd_n", "out": "rd" }),
                "wr": (kind: Not(), pins: { "in": "wr_n", "out": "wr" }),
                "rom_oe": (kind: And(inputs: 3), pins: { "in0": "mem", "in1": "rd", "in2": "not_high", "out": "rom_oe" }),
                "ram_oe": (kind: And(inputs: 3), pins: { "in0": "mem", "in1": "rd", "in2": "high", "out": "ram_oe" }),
                "ram_we": (kind: And(inputs: 3), pins: { "in0": "mem", "in1": "wr", "in2": "high", "out": "ram_we" }),
                "io_wr": (kind: Nor(), pins: { "in0": "iorq_n", "in1": "wr_n", "out": "io_wr" }),
                // LD SP,8040; LD HL,8000; LD (HL),0; IM 1; EI; loop: HALT;
                // JR loop; 38: INC (HL); LD A,(HL); OUT (0),A; EI; RETI
                "rom": (kind: Rom(addr_width: 6, data_width: 8, contents:
                    "31 40 80 21 00 80 36 00 ed 56 fb 76 18 fd 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 34 7e d3 00 fb ed 4d"),
                    pins: { "addr": "low", "data": "d", "oe": "rom_oe" }),
                "ram": (kind: Ram(addr_width: 6, data_width: 8), pins: {
                    "addr": "low", "d": "d", "we": "ram_we", "clk": "clk", "oe": "ram_oe", "q": "d" }),
                "port": (kind: Register(width: 8, initial: "0"), pins: {
                    "d": "d", "clk": "io_wr", "q": "shown" }),
            })"#,
    )
    .unwrap();
    let mut k = kernel::Kernel::new(file.netlist().unwrap()).unwrap();
    assert_eq!(k.parts_of_type("z80"), ["cpu"]);
    let verified = verify(&file, &mut k, 2 * dls_core::MS).unwrap();
    assert_eq!(verified.mismatches, []);
    assert!(verified.compared > 5_000, "{verified:?}");
    // An interrupt every 256 us.
    assert_eq!(k.value(k.net("shown").unwrap()), 7);
}

/// The Z80's peripheral chips run in the kernel as in the simulator: the
/// stopwatch with its START button held. Two of them interrupt.
#[test]
fn the_z80_stopwatch_runs_in_the_kernel() {
    let mut file = example("z80_stopwatch/z80_stopwatch.ron");
    file.parts.get_mut("start_key").unwrap().kind =
        dls_format::PartKind::Input { width: 1, initial: Some("1".into()) };
    let mut k = kernel::Kernel::new(file.netlist().unwrap()).unwrap();
    let verified = verify(&file, &mut k, 65 * dls_core::MS).unwrap();
    assert_eq!(verified.mismatches, []);
    assert!(verified.compared > 50_000, "{verified:?}");
    let shown = |net: &str| k.value(k.net(net).unwrap());
    // Started, and the beep of 50 ms is over.
    assert_eq!((shown("hunds"), shown("beep_on")), (6, 0));
}

/// The Sprite-80 runs in the kernel as in the simulator, with interrupts
/// from the TMS9918A, which has the title of its game on the screen.
#[test]
fn the_sprite80_runs_in_the_kernel() {
    let file = example("sprite80/sprite80.ron");
    let mut k = kernel::Kernel::new(file.netlist().unwrap()).unwrap();
    let verified = verify(&file, &mut k, 60 * dls_core::MS).unwrap();
    assert_eq!(verified.mismatches, []);
    assert!(verified.compared > 100_000, "{verified:?}");
    let vdp = k.component("vdp").and_then(|c| c.as_any()).unwrap();
    let vdp = vdp.downcast_ref::<dls_parts::io::Tms9918>().unwrap();
    assert_eq!(sprite80_row(vdp, 5), "R O C K F A L L");
}

/// The Sprite-80's game: a shot hits a rock, which the program learns from
/// the TMS9918A's collision flag, and the buttons come in through the AY.
#[test]
fn the_sprite80_plays_its_game() {
    let file = example("sprite80/sprite80.ron");
    let mut sim = Simulator::new(file.build().unwrap());
    let vdp = sim.part("vdp").unwrap();
    let top = |sim: &Simulator| sprite80_row(sim.component(vdp).unwrap().downcast_ref().unwrap(), 0);
    sim.run_until(100 * dls_core::MS, &mut NullObserver).unwrap();
    assert_eq!(top(&sim), "");
    // To the right, always shooting.
    for key in ["fire_key", "right_key"] {
        sim.set_input(sim.part(key).unwrap(), dls_core::Value::from_u64(1, 1)).unwrap();
    }
    sim.run_until(200 * dls_core::MS, &mut NullObserver).unwrap();
    assert_eq!(top(&sim), "SCORE 0000  BEST 0000  SHIPS 3");
    while top(&sim).starts_with("SCORE 0000") && sim.now() < 2 * dls_core::SEC {
        sim.run_for(20 * dls_core::MS, &mut NullObserver).unwrap();
    }
    assert_eq!(top(&sim), "SCORE 0001  BEST 0000  SHIPS 3");
}

/// A row of characters on the Sprite-80's screen, without its stars.
fn sprite80_row(vdp: &dls_parts::io::Tms9918, row: usize) -> String {
    let names = &vdp.memory()[0x1800 + row * 32..][..32];
    let text: String = names.iter().map(|&c| if c < 128 { c as char } else { ' ' }).collect();
    text.trim().to_string()
}

/// The Altair 8800 runs in the kernel as in the simulator, alike at every
/// clock edge, with its RUN key held; and its front panel stops it, looks
/// at memory and changes it there too.
#[test]
fn the_altair_runs_in_the_kernel() {
    let mut file = example("altair8800/altair8800.ron");
    let netlist = file.netlist().unwrap();
    file.parts.get_mut("run_key").unwrap().kind =
        dls_format::PartKind::Input { width: 1, initial: Some("1".into()) };
    let mut k = kernel::Kernel::new(file.netlist().unwrap()).unwrap();
    assert_eq!(k.parts_of_type("i8080"), ["cpu"]);
    let verified = verify(&file, &mut k, dls_core::MS).unwrap();
    assert_eq!(verified.mismatches, []);
    assert!(verified.compared > 5_000, "{verified:?}");

    let mut k = kernel::Kernel::new(netlist).unwrap();
    let mut now = 0;
    let mut press = |k: &mut kernel::Kernel, key: &str| {
        for level in [1, 0] {
            k.set_input(key, level).unwrap();
            now += 20 * dls_core::US;
            k.run_until(now).unwrap();
        }
    };
    let lamps = |k: &kernel::Kernel| (k.value(k.net("addr").unwrap()), k.value(k.net("data").unwrap()));
    for key in ["run_key", "stop_key"] {
        press(&mut k, key);
    }
    assert_eq!(k.value(k.net("m1").unwrap()), 1);
    k.set_input("switches", 0x0100).unwrap();
    press(&mut k, "examine_key");
    assert_eq!(lamps(&k), (0x0100, 0x31));
    k.set_input("switches", 0x005a).unwrap();
    press(&mut k, "deposit_next_key");
    assert_eq!(lamps(&k), (0x0101, 0x5a));
}

/// The computer of Am2900 slices runs in the kernel as in the simulator,
/// alike at every clock edge through the test of its processor, and prints
/// its prime numbers.
#[test]
fn the_bit_slice_computer_runs_in_the_kernel() {
    let mut file = example("slice16/slice16.ron");
    let netlist = |file: &CircuitFile| file.netlist().unwrap();
    for (part, param, value) in [("serial_chip", "clock", "614.4kHz"), ("terminal", "baud", "38400")] {
        let Some(dls_format::PartKind::Chip { params, .. }) = file.parts.get_mut(part).map(|p| &mut p.kind)
        else {
            panic!("no chip {part}")
        };
        params.insert(param.into(), value.into());
    }
    let mut k = kernel::Kernel::new(netlist(&file)).unwrap();
    assert_eq!(k.parts_of_type("am2901").len(), 4);
    for (key, at) in [(1, 20), (0, 40)] {
        k.set_input("run_key", key).unwrap();
        k.run_until(at * dls_core::US).unwrap();
    }
    let mut heard = String::new();
    let shown = k.net("shown").unwrap();
    for ms in 1.. {
        k.run_until(ms * dls_core::MS).unwrap();
        let port = k.component_mut("terminal").unwrap().as_any_mut().unwrap();
        let port = port.downcast_mut::<dls_parts::io::SerialPort>().unwrap();
        heard += &String::from_utf8(port.take_received()).unwrap();
        if k.value(shown) == 15 {
            break;
        }
        assert!(ms < 60, "{heard}");
    }
    assert_eq!(k.value(k.net("run").unwrap()), 1);
    let primes: Vec<u32> = heard.split_whitespace().filter_map(|w| w.parse().ok()).collect();
    assert!(heard.starts_with("SLICE-16\r\n"), "{heard}");
    assert_eq!(primes[..10], [2, 3, 5, 7, 11, 13, 17, 19, 23, 29], "{heard}");

    // EXAMINE goes to the test, at 0200, and RUN starts it: clocks press
    // them, EXAMINE first.
    let mut set = |part: &str, kind| file.parts.get_mut(part).unwrap().kind = kind;
    let clock = |f: &str| dls_format::PartKind::Clock {
        frequency: Some(f.into()),
        period: None,
        duty: None,
        phase: None,
    };
    set("examine_key", clock("10kHz"));
    set("run_key", clock("4kHz"));
    set("switches", dls_format::PartKind::Input { width: 16, initial: Some("0x200".into()) });
    let mut k = kernel::Kernel::new(netlist(&file)).unwrap();
    let verified = verify(&file, &mut k, 3 * dls_core::MS).unwrap();
    assert_eq!(verified.mismatches, []);
    assert!(verified.compared > 2_500, "{verified:?}");
    assert_eq!(k.value(k.net("shown").unwrap()), 0x600d);
}

/// Verification finds the kernel and the simulator alike at every rising
/// clock edge, with one clock and with two.
#[test]
fn verification_finds_the_kernel_as_the_simulator() {
    for (path, until, edges) in
        [("counter.ron", 100 * dls_core::US, 100), ("two_clocks.ron", 100 * dls_core::US, 430)]
    {
        let file = example(path);
        let mut k = kernel::Kernel::new(file.netlist().unwrap()).unwrap();
        let verified = verify(&file, &mut k, until).unwrap();
        assert_eq!(verified.mismatches, [], "{path}");
        assert_eq!(verified.compared + verified.skipped, edges, "{path}");
        assert!(verified.nets >= 4, "{path}");
    }
}

/// Verification stops at the first clock edge where a net differs, and
/// reports every net that does.
#[test]
fn verification_reports_the_nets_that_differ() {
    let path = format!("{}/../../examples/counter.ron", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(path).unwrap();
    let by_two = CircuitFile::from_ron(&text.replace(r#"value: "1""#, r#"value: "2""#)).unwrap();
    let mut k = kernel::Kernel::new(by_two.netlist().unwrap()).unwrap();
    let verified = verify(&example("counter.ron"), &mut k, 100 * dls_core::US).unwrap();
    assert_eq!((verified.compared, verified.skipped), (1, 0));
    let mut found: Vec<_> = verified
        .mismatches
        .iter()
        .map(|m| (m.time, m.net.as_str(), m.compiled, m.interactive.as_str()))
        .collect();
    found.sort();
    assert_eq!(found, [(500 * NS - 1, "next", 2, "0b0001"), (500 * NS - 1, "one", 2, "0b0001")]);
    let text = verified.to_string();
    assert!(text.ends_with("4 nets compared before 1 clock edge: 2 differ before the last"), "{text}");
}

#[test]
fn a_simulator_with_a_block_runs_again_the_same_from_a_snapshot() {
    let file = example("ttl8/ttl8.ron");
    let mut sim = plan(file.netlist().unwrap()).unwrap().simulator();
    let nets: Vec<_> = sim.nets().collect();
    sim.run_until(200 * dls_core::US, &mut NullObserver).unwrap();
    let snapshot = sim.snapshot().unwrap();
    let mut values = Vec::new();
    for k in 1..=20 {
        sim.run_until((200 + 10 * k) * dls_core::US, &mut NullObserver).unwrap();
        values.push(nets.iter().map(|&n| sim.value(n).clone()).collect::<Vec<_>>());
    }
    sim.restore(&snapshot);
    for (k, before) in (1..=20).zip(&values) {
        sim.run_until((200 + 10 * k) * dls_core::US, &mut NullObserver).unwrap();
        let now: Vec<_> = nets.iter().map(|&n| sim.value(n).clone()).collect();
        assert!(&now == before, "differs {k} steps after the snapshot");
    }
}

fn monitor(k: &mut kernel::Kernel) -> &mut dls_parts::io::Monitor {
    k.component_mut("screen").unwrap().as_any_mut().unwrap().downcast_mut().unwrap()
}

/// What a picture of the EGL80 says: its characters are 8 dots square, and
/// their patterns the last 512 bytes of the ROM, from the space on. One in
/// inverse, the cursor, is a `#`.
fn egl80_text(k: &mut kernel::Kernel) -> Vec<String> {
    let rom = std::fs::read(format!("{}/../../examples/egl80/rom.bin", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let frame = monitor(k).frame();
    let dark = |x: usize, y: usize| frame.pixels[y * frame.width + x] & 0xff < 128;
    let character = |row: usize, col: usize| {
        let line = |y| (0..8).fold(0, |b, x| b << 1 | dark(80 + 8 * col + x, 45 + 8 * row + y) as u8);
        let shape: [u8; 8] = std::array::from_fn(line);
        rom[0x1e00..].chunks(8).position(|c| c == shape).map_or('#', |c| (b' ' + c as u8) as char)
    };
    let mut rows: Vec<String> =
        (0..24).map(|r| (0..32).map(|c| character(r, c)).collect::<String>().trim_end().into()).collect();
    rows.truncate(rows.iter().rposition(|r| !r.is_empty()).map_or(0, |r| r + 1));
    rows
}

/// The EGL80 runs in the kernel as in the simulator, alike at every clock
/// edge until the processor is drawing its first picture; and it says
/// hello there, and shows what is typed. It has its 1K of memory alone,
/// which it finds and clears sooner.
#[test]
fn the_egl80_runs_in_the_kernel() {
    use dls_core::MS;
    let mut file = example("egl80/egl80.ron");
    file.parts.get_mut("pack_switch").unwrap().kind =
        dls_format::PartKind::Input { width: 1, initial: Some("0".into()) };
    let mut k = kernel::Kernel::new(file.netlist().unwrap()).unwrap();
    let verified = verify(&file, &mut k, 8 * MS).unwrap();
    assert_eq!(verified.mismatches, []);
    assert!(verified.compared > 20_000, "{verified:?}");

    k.run_until(30 * MS).unwrap();
    let hello = ["EGL80 BASIC", "789 BYTES FREE", "READY"];
    k.component_mut("keyboard").unwrap().device().unwrap().key(b'7');
    k.wake_part("keyboard").unwrap();
    k.run_until(80 * MS).unwrap();
    // The next picture, just drawn.
    let drawn = monitor(&mut k).frames();
    for ms in 81..110 {
        k.run_until(ms * MS).unwrap();
        if monitor(&mut k).frames() > drawn {
            break;
        }
    }
    let text = egl80_text(&mut k);
    assert_eq!(text[..3], hello);
    assert_eq!(text[3..], ["7#"]);
}

/// Types `line` to BASIC on the machine of `BE-6502-SER` or `BE-6502-SD`,
/// and returns what it sends until it has sent `end`, and is ready for the next.
fn type_to_basic(kernel: &mut kernel::Kernel, line: &str, end: &str) -> String {
    use dls_parts::io::SerialPort;
    fn port(k: &mut kernel::Kernel) -> &mut SerialPort {
        k.component_mut("chip6").unwrap().as_any_mut().unwrap().downcast_mut().unwrap()
    }
    port(kernel).send_text(line.as_bytes());
    kernel.wake_part("chip6").unwrap();
    let mut out = String::new();
    for _ in 0..1000 {
        kernel.run_until(kernel.now() + 20 * dls_core::MS).unwrap();
        let received = port(kernel).take_received();
        out += &String::from_utf8_lossy(&received).replace('\r', "");
        if received.is_empty() && port(kernel).text_left() == 0 && out.trim_end().ends_with(end) {
            return out;
        }
    }
    panic!("no {end:?} in {out:?}");
}

/// TAB(, SPC( and the comma in PRINT print spaces, as a terminal does not
/// know the Commodore 64's codes to move the cursor.
#[test]
#[ignore = "slow without optimization; run with --release"]
fn basic_prints_in_columns() {
    for path in ["BE-6502-SER/BE-6502-SER.ron", "BE-6502-SD/BE-6502-SD.ron"] {
        let mut kernel = kernel::Kernel::new(example(path).netlist().unwrap()).unwrap();
        type_to_basic(&mut kernel, "", "READY.");
        let printed = type_to_basic(
            &mut kernel,
            "PRINT TAB(5)\"A\";TAB(9)\"B\";SPC(3)\"C\":PRINT 1,2:PRINT \"XYZ\";POS(0)\n",
            "READY.",
        );
        assert!(printed.contains("\n     A   B   C\n 1         2 \nXYZ 3 \n"), "{path}: {printed:?}");
    }
}

/// GET takes a key, or nothing if there is none; keys typed while a program
/// runs wait for it, or for the next line; and Control-C stops an INPUT
/// as it does a program that runs.
#[test]
#[ignore = "slow without optimization; run with --release"]
fn basic_takes_keys() {
    fn check(path: &str) {
        let mut kernel = kernel::Kernel::new(example(path).netlist().unwrap()).unwrap();
        // What it shows, without empty lines.
        let mut typed = |line: &str, end: &str| {
            let shown = type_to_basic(&mut kernel, line, end);
            shown.lines().map(str::trim_end).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n")
        };
        typed("", "READY.");
        typed("5 PRINT \"GO\"\n", "GO\"");
        typed("10 GET A$:IF A$=\"\" THEN 10\n", "THEN 10");
        typed("20 PRINT \"<\";A$;\">\";:IF A$<>\"Q\" THEN 10\n", "THEN 10");
        typed("RUN\n", "GO");
        assert_eq!(typed("a", "<A>"), "<A>", "{path}");
        assert_eq!(typed("7", "<7>"), "<7>", "{path}");
        assert_eq!(typed("Q", "READY."), "<Q>\nREADY.", "{path}");
        typed("RUN\n", "GO");
        assert_eq!(typed("\x03", "READY."), "BREAK IN 10\nREADY.", "{path}");

        // Typed ahead: the first two are for GET, the rest is a command.
        typed("5 PRINT \"WAIT\":FOR I=1 TO 900:NEXT\n", "NEXT");
        typed("RUN\n", "WAIT");
        let shown = typed("XQ?6*7\n", "42 \n\nREADY.");
        assert!(shown.contains("<X><Q>"), "{path}: {shown}");

        typed("NEW\n", "READY.");
        typed("10 GOSUB 20\n", "20");
        typed("20 INPUT \"NAME\";N$:GOTO 20\n", "GOTO 20");
        typed("RUN\n", "NAME?");
        typed("ADA\n", "NAME?");
        assert_eq!(typed("BO\x03", "READY."), "BO\nBREAK IN 20\nREADY.", "{path}");
        assert_eq!(typed("PRINT N$\n", "READY."), "PRINT N$\nADA\nREADY.", "{path}");
        assert!(typed("CONT\n", "READY.").contains("CAN'T CONTINUE"), "{path}");
        // At READY, it drops the line.
        assert_eq!(typed("PRINT 5\x03", "READY."), "PRINT 5\nBREAK\nREADY.", "{path}");
        assert_eq!(typed("PRINT 6\n", "READY."), "PRINT 6\n 6\nREADY.", "{path}");
    }
    std::thread::scope(|threads| {
        threads.spawn(|| check("BE-6502-SER/BE-6502-SER.ron"));
        threads.spawn(|| check("BE-6502-SD/BE-6502-SD.ron"));
    });
}

/// The BASIC of the 6502 computer with an SD card lists, loads and saves
/// programs, and says what is wrong with a card. A program it saves is on
/// the card as a PC would look for it.
#[test]
#[ignore = "slow without optimization; run with --release"]
fn basic_loads_from_the_sd_card_and_saves_to_it() {
    use dls_parts::io::SdCard;
    let file = example("BE-6502-SD/BE-6502-SD.ron");
    let mut kernel = kernel::Kernel::new(file.netlist().unwrap()).unwrap();
    let ready = |kernel: &mut kernel::Kernel, line: &str| type_to_basic(kernel, line, "READY.");
    ready(&mut kernel, "");

    let listed = ready(&mut kernel, "LOAD \"$\"\n");
    assert!(listed.contains("HELLO.PRG    120\n"), "{listed}");
    ready(&mut kernel, "LOAD \"HELLO\"\n");
    ready(&mut kernel, "SAVE \"COPY\"\n");
    let same = ready(&mut kernel, "VERIFY \"COPY\"\n");
    assert!(same.contains("\nOK\n"), "{same}");

    // The volume starts with 1 block, 2 FATs of 18, and the directory.
    let slot = |kernel: &mut kernel::Kernel, change: &dyn Fn(&mut SdCard)| {
        change(kernel.component_mut("card").unwrap().as_any_mut().unwrap().downcast_mut().unwrap());
        kernel.wake_part("card").unwrap();
    };
    use dls_parts::storage::{Held, Medium};
    let Some(Held::Medium(Medium::Card(card))) = kernel.held("card") else { panic!("no card") };
    assert_eq!(card.read(1), card.read(19), "the FATs differ");
    let program = |name: &[u8; 11]| {
        let root = card.read(37);
        let entry = root.chunks(32).find(|e| e.starts_with(name)).expect("in the directory");
        assert_eq!(entry[28..], [120, 0, 0, 0]);
        let cluster = u32::from(u16::from_le_bytes([entry[26], entry[27]]));
        card.read(69 + cluster - 2)[..120].to_vec()
    };
    assert_eq!(program(b"COPY    PRG"), program(b"HELLO   PRG"));

    slot(&mut kernel, &|slot| slot.card_mut().unwrap().write_protected = true);
    let refused = ready(&mut kernel, "SAVE \"MORE\"\n");
    assert!(refused.contains("?WRITE PROTECT  ERROR"), "{refused}");
    slot(&mut kernel, &|slot| drop(slot.put(None)));
    let refused = ready(&mut kernel, "LOAD \"HELLO\"\n");
    assert!(refused.contains("?NO CARD  ERROR"), "{refused}");
    slot(&mut kernel, &|slot| {
        drop(slot.put(Some(dls_parts::io::sd_card::Card::new([].into(), 1 << 20, true).unwrap())))
    });
    let refused = ready(&mut kernel, "LOAD \"HELLO\"\n");
    assert!(refused.contains("?CARD FORMAT  ERROR"), "{refused}");
}

/// The programs in `docs/guide/basic-6502.md` print what it says. One is a
/// `basic` block, and the `text` block after it what `RUN` shows, with what
/// is typed to an `INPUT` after its question mark.
#[test]
#[ignore = "slow without optimization; run with --release"]
fn basic_manual_is_right() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/guide/basic-6502.md");
    let manual = std::fs::read_to_string(path).unwrap().replace("\r\n", "\n");
    let programs: Vec<&str> = manual.split("```basic\n").skip(1).collect();
    assert!(programs.len() > 5);
    let trimmed = |text: &str| text.lines().map(str::trim_end).collect::<Vec<_>>().join("\n");
    std::thread::scope(|scope| {
        for text in programs {
            scope.spawn(move || {
                let (program, rest) = text.split_once("```").unwrap();
                let output = rest.split_once("```text\n").unwrap().1.split_once("```").unwrap().0;
                let file = example("BE-6502-SER/BE-6502-SER.ron");
                let mut kernel = kernel::Kernel::new(file.netlist().unwrap()).unwrap();
                type_to_basic(&mut kernel, "", "READY.");
                for line in program.lines() {
                    type_to_basic(&mut kernel, &format!("{line}\n"), line);
                }
                // Up to each question, and then to the end.
                let mut shown = String::new();
                let mut typed = "RUN\n".to_string();
                for line in output.lines() {
                    if let Some((question, answer)) = line.split_once("? ") {
                        shown += &type_to_basic(&mut kernel, &typed, &format!("{question}?"));
                        typed = format!("{answer}\n");
                    }
                }
                shown += &type_to_basic(&mut kernel, &typed, "READY.");
                let shown = trimmed(shown.trim_end().strip_suffix("READY.").unwrap());
                assert_eq!(shown.trim(), format!("RUN\n{}", trimmed(output)), "{program}");
            });
        }
    });
}

/// A program moves the head of a floppy disk drive, writes a sector and
/// reads it back the same in the kernel as in the simulator.
#[test]
fn the_kernel_runs_a_floppy_disk_drive_as_the_simulator() {
    use dls_core::{MS, US, Value};
    const TEXT: &str = r#"Circuit(format_version: 5, name: "floppy",
        nets: { "e": 1, "w": 1, "rw": 1, "rs": 2, "out": 8, "d": 8, "inte": 1, "int": 1, "to": 10, "from": 4 },
        parts: {
            "strobe": (kind: Input(), pins: { "out": "e" }),
            "write": (kind: Input(), pins: { "out": "w" }),
            "port": (kind: Input(width: 2), pins: { "out": "rs" }),
            "data": (kind: Input(width: 8), pins: { "out": "out" }),
            "on": (kind: Constant(value: "1"), pins: { "out": "inte" }),
            "not": (kind: Not(), pins: { "in": "w", "out": "rw" }),
            "buffer": (kind: TriState(width: 8), pins: { "in": "out", "en": "w", "out": "d" }),
            "pull": (kind: PullUp(), pins: { "out": "int" }),
            "controller": (kind: Chip(name: "88-DCDD"), pins: { "d": "d", "rs": "rs", "rw": "rw", "e": "e",
                "inte": "inte", "int_n": "int", "to_drives": "to", "from_drives": "from" }),
            "a": (kind: Chip(name: "FD-400"), pins: { "to_drives": "to", "from_drives": "from" }),
            "b": (kind: Chip(name: "FD-400", params: { "address": "1" }),
                pins: { "to_drives": "to", "from_drives": "from" }),
        })"#;
    struct Both {
        sim: Simulator,
        kernel: kernel::Kernel,
        now: Time,
    }
    impl Both {
        fn set(&mut self, name: &str, width: u32, value: u64) {
            let id = self.sim.part(name).unwrap();
            self.sim.set_input(id, Value::from_u64(width, value)).unwrap();
            self.kernel.set_input(name, value).unwrap();
        }
        fn run(&mut self, time: Time) {
            self.now += time;
            self.sim.run_until(self.now, &mut NullObserver).unwrap();
            self.kernel.run_until(self.now).unwrap();
        }
        /// What both read; what is between is not compared, as the kernel
        /// has no delays, so that signals change a little earlier.
        fn cycle(&mut self, port: u64, write: Option<u8>) -> u8 {
            self.set("port", 2, port);
            self.set("write", 1, write.is_some().into());
            self.set("data", 8, write.unwrap_or(0).into());
            self.run(500 * NS);
            self.set("strobe", 1, 1);
            self.run(500 * NS);
            let d = self.kernel.value(self.kernel.net("d").unwrap());
            let simulated = self.sim.value(self.sim.net("d").unwrap()).to_u64();
            assert_eq!(Some(d), simulated, "read from port {port} at {} ps", self.now);
            self.set("strobe", 1, 0);
            self.run(US);
            d as u8
        }
        /// Reads `port` until its bits `mask` are `is`.
        fn wait(&mut self, port: u64, mask: u8, is: u8) {
            let end = self.now + 400 * MS;
            while self.cycle(port, None) & mask != is {
                assert!(self.now < end, "port {port} never has {is:#x}");
            }
        }
    }
    let file = CircuitFile::from_ron(TEXT).unwrap();
    let mut both = Both {
        sim: Simulator::new(file.build().unwrap()),
        kernel: kernel::Kernel::new(file.netlist().unwrap()).unwrap(),
        now: 0,
    };
    both.run(US);
    both.cycle(0, Some(1));
    both.cycle(1, Some(0x14));
    both.wait(0, 4, 0);
    both.wait(0, 2, 0);
    both.cycle(1, Some(1));
    both.wait(0, 4, 0);
    let bytes: Vec<u8> = (0..137).map(|i| if i == 0 { 0x81 } else { (i * 3) as u8 }).collect();
    both.wait(1, 0xff, 0xc0 | 5 << 1);
    both.cycle(1, Some(0x80));
    for &b in bytes.iter().chain(&[0]) {
        both.wait(0, 1, 0);
        both.cycle(2, Some(b));
    }
    both.wait(1, 0xff, 0xc0 | 5 << 1);
    for &b in &bytes {
        both.wait(0, 0x80, 0);
        assert_eq!(both.cycle(2, None), b);
    }
    use dls_parts::storage::{Held, Medium};
    let id = both.sim.part("b").unwrap();
    let simulated = both.sim.component(id).and_then(dls_parts::storage::held).unwrap();
    assert_eq!(both.kernel.held("b"), Some(simulated));
    let Some(Held::Medium(Medium::Disk(disk))) = both.kernel.held("b") else { panic!("no disk") };
    assert_eq!(disk.written().keys().copied().collect::<Vec<_>>(), [32 + 5], "track 1, sector 5");
    assert_eq!(disk.sector(32 + 5)[..], bytes);
}

/// The Altair with floppy disks starts CP/M from drive A with its boot ROM,
/// and lists the files on the disk, twice for a text of two lines.
#[test]
#[ignore = "slow without optimization; run with --release"]
fn the_altair_starts_cpm_from_a_disk() {
    use dls_parts::io::SerialPort;
    let mut file = example("altair_cpm/altair_cpm.ron");
    // The serial line four times as fast as the example's, to save time.
    for (part, param, value) in [("sio_chip", "clock", "614.4kHz"), ("terminal", "baud", "38400")] {
        let dls_format::PartKind::Chip { params, .. } = &mut file.parts.get_mut(part).unwrap().kind else {
            panic!("{part}")
        };
        params.insert(param.into(), value.into());
    }
    let mut k = kernel::Kernel::new(file.netlist().unwrap()).unwrap();
    for (key, level) in [("examine_key", 1), ("examine_key", 0), ("run_key", 1), ("run_key", 0)] {
        k.set_input(key, level).unwrap();
        k.run_until(k.now() + 20 * dls_core::US).unwrap();
    }
    // Types `text`, and runs until the prompt: what is on the terminal.
    let mut converse = |text: &str, most: Time| {
        let end = k.now() + most;
        let mut heard = String::new();
        let port = k.component_mut("terminal").unwrap().as_any_mut().unwrap();
        port.downcast_mut::<SerialPort>().unwrap().send_text(text.as_bytes());
        k.wake_part("terminal").unwrap();
        let mut left = text.len();
        while left > 0 || !heard.ends_with("\nA>") {
            assert!(k.now() < end, "no prompt after {text:?} in {heard:?}");
            k.run_until(k.now() + 2 * dls_core::MS).unwrap();
            let port = k.component_mut("terminal").unwrap().as_any_mut().unwrap();
            let port = port.downcast_mut::<SerialPort>().unwrap();
            left = port.text_left();
            heard.extend(port.take_received().iter().filter(|&&c| c != b'\r').map(|&c| c as char));
        }
        heard
    };
    assert_eq!(converse("", 3 * dls_core::SEC), "\n63K CP/M 2.2 for the Altair 8800\n\nA>");
    // CP/M listens only at its prompt: the next line waits for that.
    let list = "DIR *.ASM\nA: DUMP     ASM : FORMAT   ASM : HELLO    ASM\nA>";
    assert_eq!(converse("DIR *.ASM\rDIR *.ASM\r", 2 * dls_core::SEC), format!("{list}{list}"));
}
