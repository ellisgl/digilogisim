use super::*;
use dls_core::{MS, NetId, NullObserver, SimConfig, Simulator, US};

fn example(name: &str) -> String {
    let path = format!("{}/../../examples/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// Every circuit file under `examples/`, including subdirectories, but
/// for those of `examples/plugins`: they need their plugins, whose crates
/// test them.
fn example_files() -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() && !path.ends_with("examples/plugins") {
                walk(&path, out);
            } else if path.extension().is_some_and(|e| e == "ron") {
                out.push(path);
            }
        }
    }
    let mut out = Vec::new();
    walk(Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples")), &mut out);
    out.sort();
    out
}

#[test]
fn all_examples_load_and_build() {
    let files = example_files();
    for path in &files {
        let file = CircuitFile::load(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        file.build().unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    }
    assert!(files.len() >= 5);
    assert!(files.iter().any(|f| f.ends_with("sap1/sap1.ron")));
}

/// Every change on every net, as (time, net, value).
#[derive(Default)]
struct Log(Vec<(dls_core::Time, dls_core::NetId, dls_core::Value)>);

impl dls_core::Observer for Log {
    fn net_changed(&mut self, time: dls_core::Time, net: dls_core::NetId, value: &dls_core::Value) {
        self.0.push((time, net, value.clone()));
    }
}

#[test]
fn every_example_runs_again_the_same_from_a_snapshot() {
    for path in example_files() {
        let name = path.display();
        let file = CircuitFile::load(&path).unwrap();
        let mut sim = Simulator::new(file.build().unwrap());
        let nets: Vec<_> = sim.nets().collect();
        for &net in &nets {
            sim.watch(net);
        }
        sim.run_until(100 * US, &mut NullObserver).unwrap();
        let snapshot = sim.snapshot().unwrap_or_else(|part| panic!("{name}: {part} cannot be copied"));
        let mut first = Log::default();
        sim.run_until(300 * US, &mut first).unwrap();
        let values: Vec<_> = nets.iter().map(|&n| sim.value(n).clone()).collect();

        sim.restore(&snapshot);
        assert_eq!(sim.now(), 100 * US, "{name}");
        let mut again = Log::default();
        sim.run_until(300 * US, &mut again).unwrap();
        assert!(first.0 == again.0, "{name}: the run from the snapshot differs");
        assert!(nets.iter().zip(&values).all(|(&n, v)| sim.value(n) == v), "{name}");
    }
}

#[test]
fn round_trip_is_stable() {
    for name in ["half_adder.ron", "counter.ron", "two_clocks.ron", "tristate_bus.ron"] {
        let file = CircuitFile::from_ron(&example(name)).unwrap();
        let text = file.to_ron();
        let again = CircuitFile::from_ron(&text).unwrap();
        assert_eq!(file, again, "{name}");
        assert_eq!(text, again.to_ron(), "{name}: saving twice gives the same text");
    }
}

#[test]
fn switch_styles_round_trip() {
    let file = CircuitFile::from_ron(&example("switches.ron")).unwrap();
    let panel = &file.parts["switch_register"];
    assert_eq!(panel.style, Some(SwitchStyle::Paddle));
    assert_eq!(file.parts["address"].color.as_deref(), Some("blue"));
    assert_eq!(file.parts["data"].style, None);
    let text = file.to_ron();
    assert!(text.contains("style: Paddle,"), "{text}");
    assert_eq!(CircuitFile::from_ron(&text).unwrap(), file);
}

#[test]
fn hand_drawn_wires_round_trip() {
    let text = r#"Circuit(format_version: 3, name: "w", nets: { "a": 1 }, parts: {
        "sw": (kind: Input(width: 1), pins: { "out": "a" }, pos: (0, 0)),
        "led": (kind: Led, pins: { "in": "a" }, pos: (10, 4)),
    }, wires: {
        "led.in": (via: [(4, 1), (6, 5)], corners: Round),
    })"#;
    let file = CircuitFile::from_ron(text).unwrap();
    let wire = &file.wires["led.in"];
    assert_eq!(wire.via, Some(vec![(4, 1), (6, 5)]));
    assert_eq!(wire.corners, Corners::Round);
    let saved = file.to_ron();
    assert_eq!(CircuitFile::from_ron(&saved).unwrap(), file);
    // Only a style: routed automatically, with beveled corners.
    let file =
        CircuitFile::from_ron(&text.replace("via: [(4, 1), (6, 5)], corners: Round", "corners: Bevel"))
            .unwrap();
    assert_eq!(file.wires["led.in"], Wire { via: None, corners: Corners::Bevel });
    assert!(!CircuitFile::new("x").to_ron().contains("wires"), "no wires, no field");
}

#[test]
fn values_are_written_in_any_format() {
    use dls_core::Value;
    let texts = |width, n| NumberFormat::ALL.map(|f| f.text(&Value::from_u64(width, n)));
    assert_eq!(texts(4, 10), ["0b1010", "0b1010", "0xA", "10", "-6"]);
    assert_eq!(texts(8, 0x80), ["0x80", "0b10000000", "0x80", "128", "-128"]);
    assert_eq!(texts(5, 7), ["0x07", "0b00111", "0x07", "7", "7"]);
    assert_eq!(texts(1, 1), ["1"; 5], "one bit has no format");
    assert_eq!(texts(64, u64::MAX)[3..], ["18446744073709551615", "-1"]);
    // What is not known is written bit by bit, and what is wide, as far as
    // it goes.
    let x = Value::parse("0b1x", 2).unwrap();
    assert!(NumberFormat::ALL.iter().all(|f| f.text(&x) == x.to_string()));
    let ones = |width| Value::parse(&format!("0b{}", "1".repeat(width as usize)), width).unwrap();
    assert_eq!(NumberFormat::Signed.text(&ones(128)), "-1");
    assert_eq!(NumberFormat::Decimal.text(&ones(132)), format!("0x{}", "F".repeat(33)));
    // The longest text fits the room a probe has for it.
    for width in [2, 3, 4, 5, 8, 16, 31, 32, 64, 100, 128, 130] {
        let sign = Value::parse(&format!("0b1{}", "0".repeat(width as usize - 1)), width).unwrap();
        for f in NumberFormat::ALL {
            let longest = f.text(&ones(width)).len().max(f.text(&sign).len());
            assert_eq!(f.longest(width), longest, "{f:?}, {width} bits");
        }
    }
    let probe = r#"(kind: Probe(width: 8, format: Signed), pins: {})"#;
    let text = format!(r#"Circuit(format_version: 4, name: "p", nets: {{}}, parts: {{ "p": {probe} }})"#);
    let file = CircuitFile::from_ron(&text).unwrap();
    assert!(file.to_ron().contains("format: Signed"));
    assert!(!file.to_ron().replace("format: Signed", "").contains("format: "));
}

#[test]
fn drawings_round_trip() {
    let text = r##"Circuit(format_version: 3, name: "d", nets: {}, parts: {}, drawings: [
        (shape: Text(text: "ALU\nflags", size: 2.0), pos: (1, 2)),
        (shape: Rect(size: (8, 5), filled: true), pos: (0, 0), color: "#203040"),
        (shape: Ellipse(size: (4, 4)), pos: (10, 0)),
        (shape: Line(to: (6, -2)), pos: (3, 9), color: "red"),
        (shape: Text(text: "0 1", fixed_width: true), pos: (1, 9)),
    ], panel: (parts: {}, drawings: [(shape: Line(to: (0, 5)), pos: (2, 2))]))"##;
    let file = CircuitFile::from_ron(text).unwrap();
    assert_eq!(file.drawings.len(), 5);
    assert_eq!(
        file.drawings[0].shape,
        Shape::Text { text: "ALU\nflags".into(), size: Some(2.0), fixed_width: false }
    );
    assert_eq!(file.drawings[0].bounds(), ((1.0, 2.0), (1.0 + 5.0 * 2.0 * 0.6, 6.0)));
    assert_eq!(file.drawings[3].bounds(), ((3.0, 7.0), (9.0, 9.0)));
    assert!(matches!(file.drawings[4].shape, Shape::Text { fixed_width: true, .. }));
    assert_eq!(file.to_ron().matches("fixed_width").count(), 1, "only where it is set");
    assert_eq!(file.panel.as_ref().unwrap().drawings[0].shape, Shape::Line { to: (0, 5) });
    assert_eq!(CircuitFile::from_ron(&file.to_ron()).unwrap(), file);
    assert!(!CircuitFile::new("x").to_ron().contains("drawings"), "no drawings, no field");
}

#[test]
fn front_panels_round_trip_and_name_real_parts() {
    let file = CircuitFile::from_ron(&example("front_panel.ron")).unwrap();
    let panel = file.panel.as_ref().unwrap();
    assert_eq!(panel.color.as_deref(), Some("navy"));
    assert_eq!(panel.parts["lights"].pos, (4, 4));
    assert_eq!(panel.parts["lights"].label.as_deref(), Some("ACCUMULATOR"));
    assert_eq!(
        panel.drawings[0],
        Drawing {
            shape: Shape::Text { text: "digilogisim 12".into(), size: Some(1.5), fixed_width: false },
            pos: (4, 0),
            color: None
        }
    );
    assert_eq!(CircuitFile::from_ron(&file.to_ron()).unwrap(), file);
    // A label is below its part unless the file says otherwise, and the
    // side it is on is written down only when it is not.
    assert_eq!(panel.parts["lights"].label_at, LabelAt::Below);
    assert!(!file.to_ron().contains("label_at"));
    let mut moved = file.clone();
    moved.panel.as_mut().unwrap().parts.get_mut("lights").unwrap().label_at = LabelAt::Right;
    let ron = moved.to_ron();
    assert!(ron.contains("label_at: Right"));
    assert_eq!(CircuitFile::from_ron(&ron).unwrap(), moved);
    // So with the keys that work its parts.
    assert!(
        !ron.contains("key:")
            && !ron.contains("keys:")
            && !ron.contains("pad:")
            && !ron.contains("show_keys")
    );
    let panel = moved.panel.as_mut().unwrap();
    panel.show_keys = true;
    let part = panel.parts.get_mut("lights").unwrap();
    (part.key, part.pad) = (Some("Space".into()), Some(PadButton::Start));
    part.keys = [(0, "A".into()), (11, "Left".into())].into();
    let ron = moved.to_ron();
    for text in [r#"key: "Space""#, "pad: Start", "keys: {", r#"11: "Left""#, "show_keys: true"] {
        assert!(ron.contains(text), "{text} in {ron}");
    }
    assert_eq!(CircuitFile::from_ron(&ron).unwrap(), moved);
    // Labels, from before drawings, become text drawings.
    // (Lines end in CR LF where git checks files out so, as on Windows.)
    let old = example("front_panel.ron").replace("\r\n", "\n").replace(
        r#"drawings: [
            (shape: Text(text: "digilogisim 12", size: 1.5), pos: (4, 0)),
        ],"#,
        r#"labels: [(text: "digilogisim 12", pos: (4, 0), size: 1.5)],"#,
    );
    assert!(old.contains("labels"));
    let migrated = CircuitFile::from_ron(&old).unwrap();
    assert!(migrated.panel.as_ref().unwrap().labels.is_empty());
    assert_eq!(migrated, file);
    assert!(!migrated.to_ron().contains("labels"));

    let text = example("front_panel.ron").replace("\"carry_light\": (pos", "\"carry_lamp\": (pos");
    match CircuitFile::from_ron(&text) {
        Err(LoadError::Part { part, .. }) => assert_eq!(part, "carry_lamp"),
        other => panic!("expected a bad panel part, got {other:?}"),
    }
}

#[test]
fn a_65c02_greets_and_echoes_through_a_6551() {
    let circuit = CircuitFile::from_ron(&example("acia_echo.ron")).unwrap().build().unwrap();
    let mut sim = Simulator::new(circuit);
    let terminal = sim.part("terminal").unwrap();
    fn port(sim: &mut Simulator, id: dls_core::PartId) -> &mut dls_parts::io::SerialPort {
        sim.component_mut(id).and_then(|c| c.downcast_mut::<dls_parts::io::SerialPort>()).unwrap()
    }
    // 52 characters at 9600 baud: about 54 ms.
    sim.run_until(70 * MS, &mut NullObserver).unwrap();
    let text = String::from_utf8(port(&mut sim, terminal).take_received()).unwrap();
    assert_eq!(text, "Hello from the 6551! Type, and I echo in capitals.\r\n");
    port(&mut sim, terminal).send(b"abc!");
    sim.wake(terminal);
    sim.run_until(80 * MS, &mut NullObserver).unwrap();
    assert_eq!(port(&mut sim, terminal).take_received(), b"ABC!");
}

/// The 6551 echo system again, with the 65C02 and the 6551 drawn as
/// packages: the address and data buses run a net per bit.
#[test]
fn packaged_chips_run_a_pin_per_bit() {
    let echo = CircuitFile::from_ron(&example("acia_echo.ron")).unwrap();
    let PartKind::Rom { contents: Some(ref contents), .. } = echo.parts["rom"].kind else {
        panic!("the ROM")
    };
    let bits = |prefix: &str, n: usize| -> Vec<String> { (0..n).map(|i| format!("{prefix}{i}")).collect() };
    let pin_map = |pins: &[String], nets: &[String]| -> String {
        pins.iter().zip(nets).map(|(p, n)| format!("\"{p}\": \"{n}\", ")).collect()
    };
    let (a, d) = (bits("a", 16), bits("d", 8));
    let mut nets: String = a.iter().chain(&d).map(|n| format!("\"{n}\": 1, ")).collect();
    nets.push_str("\"clk\": 1, \"rw\": 1, \"rom_addr\": 12, \"rom_data\": 8, \"io_sel\": 1, \"rom_oe\": 1, \"txd\": 1, \"rxd\": 1");
    let text = format!(
        r#"Circuit(format_version: 2, name: "packaged", nets: {{ {nets} }}, parts: {{
            "clock": (kind: Clock(frequency: "1MHz"), pins: {{ "out": "clk" }}),
            "cpu": (kind: Chip(name: "65C02"), package: true,
                pins: {{ "clk": "clk", "rw": "rw", {cpu_a}{cpu_d} }}),
            "rom_a": (kind: Merge(fields: [1,1,1,1,1,1,1,1,1,1,1,1]), pins: {{ {merge}"out": "rom_addr" }}),
            "rom_d": (kind: Split(fields: [1,1,1,1,1,1,1,1]), pins: {{ "in": "rom_data", {split} }}),
            "io_decode": (kind: Not(), pins: {{ "in": "a15", "out": "io_sel" }}),
            "rom_enable": (kind: And(), pins: {{ "in0": "a15", "in1": "clk", "out": "rom_oe" }}),
            "rom": (kind: Rom(addr_width: 12, data_width: 8, contents: "{contents}"),
                pins: {{ "addr": "rom_addr", "oe": "rom_oe", "data": "rom_data" }}),
            "acia": (kind: Chip(name: "6551"), package: true,
                pins: {{ "phi2": "clk", "cs0": "io_sel", "rs0": "a0", "rs1": "a1", "rw": "rw", {acia_d}"txd": "txd", "rxd": "rxd" }}),
            "terminal": (kind: Chip(name: "serial", params: {{ "baud": "9600" }}), pins: {{ "rx": "txd", "tx": "rxd" }}),
        }})"#,
        cpu_a = pin_map(&bits("addr", 16), &a),
        cpu_d = pin_map(&bits("data", 8), &d),
        merge = pin_map(&bits("in", 12), &a[..12]),
        split = pin_map(&bits("out", 8), &d),
        acia_d = pin_map(&d, &d),
    );
    let circuit = CircuitFile::from_ron(&text).unwrap().build().unwrap();
    let mut sim = Simulator::new(circuit);
    assert!(sim.net("cpu:data").is_some(), "the hidden bus");
    let terminal = sim.part("terminal").unwrap();
    fn port(sim: &mut Simulator, id: dls_core::PartId) -> &mut dls_parts::io::SerialPort {
        sim.component_mut(id).and_then(|c| c.downcast_mut::<dls_parts::io::SerialPort>()).unwrap()
    }
    sim.run_until(70 * MS, &mut NullObserver).unwrap();
    let text = String::from_utf8(port(&mut sim, terminal).take_received()).unwrap();
    assert_eq!(text, "Hello from the 6551! Type, and I echo in capitals.\r\n");
    port(&mut sim, terminal).send(b"abc!");
    sim.wake(terminal);
    sim.run_until(80 * MS, &mut NullObserver).unwrap();
    assert_eq!(port(&mut sim, terminal).take_received(), b"ABC!");
    assert!(sim.diagnostics().is_empty(), "{:?}", sim.diagnostics());
}

/// A 28C256 takes its contents as a ROM does, as a block or drawn as its
/// package; so does a 62256.
#[test]
fn memory_chips_read_their_contents() {
    let read = |chip: &str, package: bool| -> u64 {
        // Address 2 on a0..a14, the chip selected and its output enabled.
        let mut nets = String::from(r#""lo": 1, "hi": 1, "d": 8, "addr": 15, "#);
        let mut pins = String::new();
        for i in 0..15 {
            pins.push_str(&format!(r#""a{i}": "{}", "#, if i == 1 { "hi" } else { "lo" }));
        }
        if package {
            for i in 0..8 {
                nets.push_str(&format!(r#""d{i}": 1, "#));
                pins.push_str(&format!(r#""d{i}": "d{i}", "#));
            }
        } else {
            pins = r#""a": "addr", "d": "d", "#.into();
        }
        let text = format!(
            r#"Circuit(format_version: 5, name: "m", nets: {{ {nets} }}, parts: {{
                "lo": (kind: Constant(value: "0"), pins: {{ "out": "lo" }}),
                "hi": (kind: Constant(value: "1"), pins: {{ "out": "hi" }}),
                "addr": (kind: Constant(width: 15, value: "2"), pins: {{ "out": "addr" }}),
                "mem": (kind: Chip(name: "{chip}", params: {{ "contents": "ea 4c 5a" }}), package: {package},
                    pins: {{ {pins}"ce_n": "lo", "oe_n": "lo" }}),
            }})"#
        );
        let mut sim = Simulator::new(CircuitFile::from_ron(&text).unwrap().build().unwrap());
        sim.run_until(US, &mut NullObserver).unwrap();
        if package {
            (0..8).map(|i| sim.value(sim.net(&format!("d{i}")).unwrap()).to_u64().unwrap() << i).sum()
        } else {
            sim.value(sim.net("d").unwrap()).to_u64().unwrap()
        }
    };
    for chip in ["28C256", "62256"] {
        assert_eq!(read(chip, false), 0x5a, "{chip}");
        assert_eq!(read(chip, true), 0x5a, "{chip} as its package");
    }
}

#[test]
fn a_netlist_lists_parts_with_their_kinds_and_wired_nets() {
    let file = CircuitFile::from_ron(&example("acia_echo.ron")).unwrap();
    let n = file.netlist().unwrap();
    assert_eq!(n.parts.len(), file.parts.len());
    let cpu = n.parts.iter().find(|p| p.name == "cpu").unwrap();
    assert!(matches!(&cpu.kind, Some(PartKind::Chip { name, .. }) if name == "65C02"));
    let (_, data) = cpu.pins.iter().find(|(p, _)| p == "data").unwrap();
    assert_eq!((n.nets[*data].name.as_str(), n.nets[*data].width), ("data", 8));
    assert_eq!(cpu.component.type_name(), "65c02");

    let mut packaged = file.clone();
    packaged.parts.get_mut("acia").unwrap().package = true;
    let acia = packaged.parts.get_mut("acia").unwrap();
    acia.pins.clear();
    acia.pins.insert("d0".into(), "txd".into());
    let n = packaged.netlist().unwrap();
    assert!(n.parts.iter().any(|p| p.name == "acia:d" && p.kind.is_none()), "the data bus tap");
}

#[test]
fn a_package_pin_must_exist() {
    let err = load_err(&minimal(r#""v": (kind: Chip(name: "6522"), package: true, pins: { "pq3": "a" })"#));
    assert!(err.contains("no pin \"pq3\""), "{err}");
    let err = load_err(&minimal(r#""v": (kind: Chip(name: "6522"), package: true, pins: { "pa3": "b" })"#));
    assert!(err.contains("4-bit net"), "{err}");
}

#[test]
fn saved_form_is_readable() {
    let file = CircuitFile::from_ron(&example("half_adder.ron")).unwrap();
    let text = file.to_ron();
    assert!(text.starts_with("Circuit(\n"), "{text}");
    assert!(text.contains("\"and\": (\n            kind: And(),"), "{text}");
    assert!(text.contains(r#"delay: "8ns/12ns""#), "{text}");
    assert!(!text.contains("Some("), "implicit Some: {text}");
    assert!(!text.contains('\r'), "same line endings on every platform");
}

#[test]
fn counter_example_runs() {
    let circuit = CircuitFile::from_ron(&example("counter.ron")).unwrap().build().unwrap();
    let mut sim = Simulator::new(circuit);
    sim.run_until(20 * US, &mut NullObserver).unwrap();
    let count = sim.net("count").unwrap();
    assert_eq!(sim.value(count).to_u64(), Some(4)); // 20 edges, mod 16
}

#[test]
fn delays_from_file() {
    let circuit = CircuitFile::from_ron(&example("half_adder.ron")).unwrap().build().unwrap();
    let and = circuit.part("and").unwrap();
    let d = circuit.part_delay(and);
    assert_eq!((d.rise, d.fall), (8_000, 12_000));
}

fn minimal(parts: &str) -> String {
    format!(r#"Circuit(format_version: 1, name: "t", nets: {{ "a": 1, "b": 4 }}, parts: {{ {parts} }})"#)
}

fn load_err(text: &str) -> String {
    match CircuitFile::from_ron(text).and_then(|f| f.build().map(|_| ())) {
        Ok(()) => panic!("expected an error"),
        Err(e) => e.to_string(),
    }
}

#[test]
fn version_1_files_load_and_save_as_current() {
    let v1 = minimal(r#""x": (kind: Not(), pins: { "in": "a" })"#);
    assert!(v1.contains("format_version: 1"));
    let file = CircuitFile::from_ron(&v1).unwrap();
    assert_eq!(file.format_version, FORMAT_VERSION);
    assert!(file.to_ron().contains(&format!("format_version: {FORMAT_VERSION}")));
    assert_eq!(file.parts["x"].pos, None);
}

#[test]
fn layout_fields() {
    let text = minimal(r#""x": (kind: Not(), pos: (3, -2), rotation: 90)"#);
    let file = CircuitFile::from_ron(&text).unwrap();
    assert_eq!((file.parts["x"].pos, file.parts["x"].rotation), (Some((3, -2)), 90));
    let saved = file.to_ron();
    assert!(saved.contains("pos: (3, -2)") && saved.contains("rotation: 90"), "{saved}");
    assert!(
        !CircuitFile::from_ron(&saved.replace("rotation: 90", "rotation: 0"))
            .unwrap()
            .to_ron()
            .contains("rotation")
    );

    let bad = minimal(r#""x": (kind: Not(), rotation: 45)"#);
    assert!(load_err(&bad).contains("rotation must be 0, 90, 180 or 270"));
}

#[test]
fn indicator_and_button_parts() {
    let text = r#"Circuit(format_version: 2, name: "t", nets: { "a": 1, "b": 4 }, parts: {
        "btn": (kind: Button, pins: { "out": "a" }),
        "led": (kind: Led, pins: { "in": "a" }),
        "probe": (kind: Probe(width: 4), pins: { "in": "b" }),
    })"#;
    let file = CircuitFile::from_ron(text).unwrap();
    let mut sim = Simulator::new(file.build().unwrap());
    let btn = sim.part("btn").unwrap();
    sim.set_input(btn, dls_core::Value::from_u64(1, 1)).unwrap();
    sim.run_until(US, &mut NullObserver).unwrap();
    assert_eq!(sim.value(sim.net("a").unwrap()).to_u64(), Some(1));
    assert_eq!(CircuitFile::from_ron(&file.to_ron()).unwrap(), file);
}

#[test]
fn supply_symbols_are_a_constant_1_and_0() {
    let text = r#"Circuit(format_version: 5, name: "t", nets: { "high": 1, "low": 1 }, parts: {
        "vcc1": (kind: Vcc, pins: { "out": "high" }),
        "gnd1": (kind: Gnd, pins: { "out": "low" }),
    })"#;
    let file = CircuitFile::from_ron(text).unwrap();
    let mut sim = Simulator::new(file.build().unwrap());
    sim.run_until(US, &mut NullObserver).unwrap();
    let level = |net| sim.value(sim.net(net).unwrap()).to_u64();
    assert_eq!((level("high"), level("low")), (Some(1), Some(0)));
    assert_eq!(CircuitFile::from_ron(&file.to_ron()).unwrap(), file);
    assert_eq!(LabelPlace::default_for(&PartKind::Vcc), LabelPlace::Hidden);
    assert_eq!(LabelPlace::default_for(&PartKind::Gnd), LabelPlace::Hidden);
}

/// A button written bare, as before format version 3, reads as one with
/// no fields, wherever the line breaks; text in strings stays as written.
#[test]
fn a_bare_button_reads_as_a_button_with_no_fields() {
    let text = "Circuit(format_version: 2, name: \"t\", description: \"kind: Button,\",
        nets: { \"a\": 1, \"b\": 1, \"c\": 1 },
        parts: {
            \"one\": (kind: Button, pins: { \"out\": \"a\" }),
            \"two\": (kind: Button
                , pins: { \"out\": \"b\" }),
            \"low\": (kind: Button(active_low: true), pins: { \"out\": \"c\" }),
        })";
    let file = CircuitFile::from_ron(text).unwrap();
    assert_eq!(file.description, "kind: Button,");
    assert_eq!(file.parts["one"].kind, PartKind::Button { active_low: false });
    assert_eq!(file.parts["two"].kind, PartKind::Button { active_low: false });
    assert_eq!(file.parts["low"].kind, PartKind::Button { active_low: true });
    // Saved, each has its parentheses.
    let saved = file.to_ron();
    let plain: Result<CircuitFile, _> = crate::ron_options().from_str(&saved);
    assert!(plain.is_ok(), "{saved}");
    assert_eq!(CircuitFile::from_ron(&saved).unwrap(), file);
    // Released, an active-low button gives 1.
    let mut sim = Simulator::new(file.build().unwrap());
    sim.run_until(US, &mut NullObserver).unwrap();
    let value = |sim: &Simulator, net| sim.value(sim.net(net).unwrap()).to_u64();
    assert_eq!((value(&sim, "a"), value(&sim, "c")), (Some(0), Some(1)));
    // Other parts still need their parentheses.
    let bad = text.replace("kind: Button(active_low: true)", "kind: Not");
    assert!(CircuitFile::from_ron(&bad).is_err());
}

#[test]
fn version_checks() {
    let newer = minimal("").replace("format_version: 1", "format_version: 99");
    assert!(load_err(&newer).contains("newer than this build"), "{}", load_err(&newer));
    let zero = minimal("").replace("format_version: 1", "format_version: 0");
    assert!(load_err(&zero).contains("version 0"));
}

#[test]
fn helpful_errors() {
    let cases = [
        (minimal(r#""x": (kind: Not(), pins: { "in": "nope" })"#), "unknown net \"nope\""),
        (
            minimal(r#""x": (kind: Not(), pins: { "input": "a" })"#),
            "has no pin \"input\"; its pins are: in, out",
        ),
        (minimal(r#""x": (kind: Not(), pins: { "in": "b" })"#), "is 1 bit(s) wide but net \"b\" is 4"),
        (minimal(r#""x": (kind: Constant(value: "5"))"#), "does not fit in 1 bit"),
        (minimal(r#""x": (kind: Clock())"#), "exactly one of `frequency` or `period`"),
        (minimal(r#""x": (kind: Not(), delay: "10 parsecs")"#), "unknown unit"),
        (minimal(r#""x": (kind: Nope())"#), "Nope"),
        (minimal(r#""x": (kind: Not(), colour: "red")"#), "colour"),
    ];
    for (text, expected) in cases {
        let err = load_err(&text);
        assert!(err.contains(expected), "expected {expected:?} in: {err}");
    }
}

#[test]
fn flip_flops_load_and_check_their_initial_state() {
    let text = r#"Circuit(
        format_version: 2,
        name: "ff",
        nets: {},
        parts: {
            "a": (kind: DFlipFlop(initial: "1")),
            "b": (kind: JkFlipFlop()),
            "c": (kind: TFlipFlop()),
            "d": (kind: DLatch),
            "e": (kind: SrLatch),
        },
    )"#;
    let file = CircuitFile::from_ron(text).unwrap();
    file.build().unwrap();
    let bad = PartKind::DFlipFlop { initial: Some("2".into()) };
    assert!(bad.instantiate().err().unwrap().contains("\"0\" or \"1\""));
}

#[test]
fn combinational_parts_load() {
    let text = r#"Circuit(
        format_version: 2,
        name: "parts",
        nets: { "bus": 8, "lo": 4, "hi": 4 },
        parts: {
            "split": (kind: Split(fields: [4, 4]), pins: { "in": "bus", "out0": "lo", "out1": "hi" }),
            "merge": (kind: Merge(fields: [4, 4]), pins: { "in0": "lo", "in1": "hi", "out": "bus" }),
            "mux": (kind: Mux(width: 4, select: 2)),
            "dec": (kind: Decoder(select: 3)),
            "cmp": (kind: Comparator(width: 8)),
            "signed": (kind: Comparator(width: 8, signed: true)),
            "mul": (kind: Multiplier(width: 8)),
            "div": (kind: Divider(width: 8, signed: true)),
            "shift": (kind: Shifter(width: 8)),
            "rotate": (kind: Shifter(width: 8, shift: RotateRight)),
            "alu": (kind: Alu(width: 8)),
            "noise": (kind: Random(width: 8, seed: 5)),
            "sr": (kind: ShiftRegister(length: 8, initial: "0x5a")),
            "pc": (kind: Counter(width: 4, initial: "0")),
        },
    )"#;
    let file = CircuitFile::from_ron(text).unwrap();
    file.build().unwrap();
    assert_eq!(CircuitFile::from_ron(&file.to_ron()).unwrap(), file);
    assert!(PartKind::Split { fields: vec![] }.instantiate().is_err());
    assert!(PartKind::Mux { width: 1, select: 0 }.instantiate().is_err());
    let shift = |width, length| PartKind::ShiftRegister { width, length, initial: Some("0".into()) };
    assert!(shift(1, 0).instantiate().is_err() && shift(4096, u32::MAX).instantiate().is_err());
}

#[test]
fn memories_load_inline_contents_and_image_files() {
    let dir = std::env::temp_dir().join(format!("dls-image-test-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("roms")).unwrap();
    std::fs::write(dir.join("roms/prog.hex"), "v2.0 raw\n1e 2f\n").unwrap();
    std::fs::write(dir.join("roms/data.bin"), [0x34, 0x12]).unwrap();
    let circuit = r#"Circuit(
        format_version: 2,
        name: "mem",
        nets: {},
        parts: {
            "inline": (kind: Rom(addr_width: 4, data_width: 8, contents: "01 02 3*ff")),
            "hex": (kind: Rom(addr_width: 4, data_width: 8, image: "roms/prog.hex")),
            "bin": (kind: Ram(addr_width: 2, data_width: 16, image: "roms/data.bin")),
        },
    )"#;
    std::fs::write(dir.join("mem.ron"), circuit).unwrap();
    let file = CircuitFile::load(dir.join("mem.ron")).unwrap();
    file.build().expect("images found next to the circuit file");

    // Errors name the part and the problem.
    let mut bad = file.clone();
    bad.parts.get_mut("hex").unwrap().kind = PartKind::Rom {
        addr_width: 4,
        data_width: 8,
        contents: None,
        image: Some("missing.hex".into()),
        byte_order: Default::default(),
        interface: Default::default(),
        write_time: None,
    };
    let err = bad.build().err().unwrap().to_string();
    assert!(err.contains("hex") && err.contains("missing.hex"), "{err}");
    let both = PartKind::Rom {
        addr_width: 1,
        data_width: 8,
        contents: Some("1".into()),
        image: Some("x".into()),
        byte_order: Default::default(),
        interface: Default::default(),
        write_time: None,
    };
    assert!(both.instantiate().err().unwrap().contains("not both"));
    // Without a directory, image files are not read (enough for pins).
    assert_eq!(bad.parts["hex"].kind.instantiate_in(None).unwrap().pins().len(), 3);
    std::fs::remove_dir_all(&dir).ok();
}

/// The word at address 0 of each of `file`'s memories, which drive the
/// nets `out` and `cpu/out`.
fn first_words(file: &CircuitFile, nets: &[&str]) -> Vec<Option<u64>> {
    let mut sim = dls_core::Simulator::new(file.build().unwrap());
    sim.run_for(dls_core::US, &mut dls_core::NullObserver).unwrap();
    nets.iter().map(|n| sim.value(sim.net(n).unwrap()).to_u64()).collect()
}

#[test]
fn a_memory_can_start_with_another_image() {
    let dir = std::env::temp_dir().join(format!("dls-set-image-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("own.bin"), [0x11, 0x22]).unwrap();
    std::fs::write(
        dir.join("cpu.ron"),
        r#"Circuit(format_version: 5, name: "cpu", nets: { "a": 1, "out": 8 }, parts: {
            "zero": (kind: Constant(width: 1, value: "0"), pins: { "out": "a" }),
            "rom": (kind: Rom(addr_width: 1, data_width: 8, contents: "33"), pins: { "addr": "a", "data": "out" }),
            "q": (kind: Port(dir: Out, width: 8), pins: { "in": "out" }),
        })"#,
    )
    .unwrap();
    // A plain ROM, one drawn as its package, and one in a subcircuit.
    std::fs::write(
        dir.join("top.ron"),
        r#"Circuit(format_version: 5, name: "top", nets: { "a": 1, "out": 8, "sub": 8, "low": 1, "d0": 1 }, parts: {
            "zero": (kind: Constant(width: 1, value: "0"), pins: { "out": "a" }),
            "low": (kind: Constant(width: 1, value: "0"), pins: { "out": "low" }),
            "rom": (kind: Rom(addr_width: 1, data_width: 8, image: "own.bin"), pins: { "addr": "a", "data": "out" }),
            "chip": (kind: Chip(name: "28C256", params: { "image": "own.bin" }), package: true, pins: {
                "a0": "low", "a1": "low", "a2": "low", "a3": "low", "a4": "low", "a5": "low", "a6": "low",
                "a7": "low", "a8": "low", "a9": "low", "a10": "low", "a11": "low", "a12": "low", "a13": "low",
                "a14": "low", "ce_n": "low", "oe_n": "low", "d0": "d0",
            }),
            "ram": (kind: Ram(addr_width: 1, data_width: 8)),
            "cpu": (kind: Subcircuit(path: "cpu.ron"), pins: { "q": "sub" }),
        })"#,
    )
    .unwrap();
    let mut file = CircuitFile::load(dir.join("top.ron")).unwrap();
    let memories: Vec<_> =
        file.memories().unwrap().into_iter().map(|m| (m.name, m.part, m.starts_with)).collect();
    let own = || StartsWith::Image("own.bin".into());
    assert_eq!(
        memories,
        [
            ("chip".to_string(), "28C256".to_string(), own()),
            ("cpu/rom".into(), "ROM".into(), StartsWith::Contents),
            ("ram".into(), "RAM".into(), StartsWith::Nothing),
            ("rom".into(), "ROM".into(), own()),
        ]
    );
    let nets = ["out", "sub", "d0"];
    assert_eq!(first_words(&file, &nets), [Some(0x11), Some(0x33), Some(1)]);

    file.set_image("rom", Some(ImageFile::new("a.bin", [0x44]))).unwrap();
    file.set_image("cpu/rom", Some(ImageFile::new("a.hex", *b"55 66"))).unwrap();
    file.set_image("chip", Some(ImageFile::new("a.bin", [0x80]))).unwrap();
    assert_eq!(first_words(&file, &nets), [Some(0x44), Some(0x55), Some(0)]);

    // An image that cannot be used leaves the one before it.
    let mut fails = |name: &str, image: ImageFile, why: &str| {
        let e = file.set_image(name, Some(image)).unwrap_err();
        assert!(e.contains(why), "{e}");
    };
    fails("rom", ImageFile::new("big.bin", [0; 3]), "the memory holds 2");
    fails("rom", ImageFile::new("a.rom", [0xff]), "ends in .bin");
    fails("rom", ImageFile::new("a.hex", *b"123"), "does not fit in 8 bits");
    fails("nothing", ImageFile::new("a.bin", [0]), "it has chip, cpu/rom, ram, rom");
    assert_eq!(first_words(&file, &nets), [Some(0x44), Some(0x55), Some(0)]);

    // As a program's option.
    std::fs::write(dir.join("other.bin"), [0x77]).unwrap();
    let other = dir.join("other.bin").display().to_string();
    let e = file.set_image_option(&other).unwrap_err();
    assert!(e.contains("say which memory") && e.contains("cpu/rom"), "{e}");
    file.set_image_option(&format!("rom={other}")).unwrap();
    assert_eq!(first_words(&file, &nets), [Some(0x77), Some(0x55), Some(0)]);
    let mut cpu = CircuitFile::load(dir.join("cpu.ron")).unwrap();
    cpu.set_image_option(&other).expect("its only memory");
    assert_eq!(first_words(&cpu, &["out"]), [Some(0x77)]);
    assert!(cpu.set_image_option("rom=missing.bin").unwrap_err().contains("cannot read image missing.bin"));

    file.set_image("rom", None).unwrap();
    assert_eq!(first_words(&file, &nets), [Some(0x11), Some(0x55), Some(0)]);
    std::fs::remove_dir_all(&dir).ok();
}

/// The byte order is the memory's, so it goes for any image put in it.
#[test]
fn a_memory_takes_bytes_high_first_if_it_says_so() {
    let text = |order: &str| {
        format!(
            r#"Circuit(format_version: 4, name: "m", nets: {{ "a": 1, "on": 1, "q": 16 }}, parts: {{
                "a": (kind: Input(width: 1), pins: {{ "out": "a" }}),
                "on": (kind: Constant(width: 1, value: "1"), pins: {{ "out": "on" }}),
                "rom": (kind: Rom(addr_width: 1, data_width: 16{order}), pins: {{ "addr": "a", "oe": "on", "data": "q" }}),
            }}, tests: [Table(name: "t", inputs: ["a"], outputs: ["q"], rows: ["0 0x1234", "1 0x5678"])])"#
        )
    };
    let mut file = CircuitFile::from_ron(&text(", byte_order: HighFirst")).unwrap();
    assert_eq!(CircuitFile::from_ron(&file.to_ron()).unwrap(), file);
    file.set_image("rom", Some(ImageFile::new("a.bin", [0x12, 0x34, 0x56, 0x78]))).unwrap();
    assert!(file.run_tests()[0].passed(), "{}", file.run_tests()[0]);
    // Low first is the default, and is not written.
    let mut file = CircuitFile::from_ron(&text("")).unwrap();
    assert!(!file.to_ron().contains("byte_order"));
    file.set_image("rom", Some(ImageFile::new("a.bin", [0x34, 0x12, 0x78, 0x56]))).unwrap();
    assert!(file.run_tests()[0].passed(), "{}", file.run_tests()[0]);
}

#[test]
fn memories_with_the_bus_interface_have_chip_pins() {
    let pins = |text: &str| -> Vec<String> {
        let kind: PartKind = ron::from_str(text).unwrap();
        kind.instantiate().unwrap().pins().iter().map(|p| p.name.to_string()).collect()
    };
    assert_eq!(pins("Ram(addr_width: 4, data_width: 8, interface: Bus)"), ["a", "d", "ce_n", "oe_n", "we_n"]);
    assert_eq!(pins("Rom(addr_width: 4, data_width: 8, interface: Bus)"), ["a", "d", "ce_n", "oe_n"]);
    assert_eq!(
        pins(r#"Rom(addr_width: 4, data_width: 8, interface: Bus, write_time: Some("10ms"))"#),
        ["a", "d", "ce_n", "oe_n", "we_n"]
    );
    // The basic interface is the default, and is not written.
    let basic: PartKind = ron::from_str("Ram(addr_width: 4, data_width: 8)").unwrap();
    assert_eq!(basic.instantiate().unwrap().pins()[0].name, "addr");
    assert!(!ron::to_string(&basic).unwrap().contains("interface"));
    let writable: PartKind =
        ron::from_str(r#"Rom(addr_width: 4, data_width: 8, write_time: Some("10ms"))"#).unwrap();
    assert!(writable.instantiate().err().unwrap().contains("bus interface"));
}

#[test]
fn subcircuits_flatten_with_instance_paths() {
    use dls_core::{NullObserver, Simulator, Value};
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/adder4.ron");
    let file = CircuitFile::load(path).unwrap();
    // Ports were read when the file was loaded.
    let PartKind::Subcircuit { ports, .. } = &file.parts["fa0"].kind else { panic!() };
    let names: Vec<&str> = ports.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["a", "b", "cin", "cout", "sum"]);

    let mut sim = Simulator::new(file.build().unwrap());
    assert!(sim.net("fa3/g").is_some(), "inside nets are named by instance path");
    assert!(sim.part("fa1/x2").is_some());
    assert_eq!(sim.net("fa0/a"), sim.net("a0"), "port nets join the outside net, keeping both names");
    let (a, b, sum, cout) =
        (sim.part("a").unwrap(), sim.part("b").unwrap(), sim.net("sum").unwrap(), sim.net("cout").unwrap());
    for (x, y) in [(0, 0), (3, 5), (15, 1), (11, 6), (15, 15)] {
        sim.set_input(a, Value::from_u64(4, x)).unwrap();
        sim.set_input(b, Value::from_u64(4, y)).unwrap();
        sim.run_for(dls_core::US, &mut NullObserver).unwrap();
        let total = sim.value(sum).to_u64().unwrap() + 16 * sim.value(cout).to_u64().unwrap();
        assert_eq!(total, x + y, "{x} + {y}");
    }
}

#[test]
fn subcircuit_errors_name_the_instance() {
    let dir = std::env::temp_dir().join(format!("dls-sub-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let write = |name: &str, parts: &str, nets: &str| {
        let text =
            format!("Circuit(format_version: 2, name: \"{name}\", nets: {{ {nets} }}, parts: {{ {parts} }})");
        std::fs::write(dir.join(format!("{name}.ron")), text).unwrap();
    };
    write("child", r#""p": (kind: Port(dir: In, width: 4), pins: { "out": "x" })"#, r#""x": 4"#);
    write("loop_a", r#""b": (kind: Subcircuit(path: "loop_b.ron"))"#, "");
    write("loop_b", r#""a": (kind: Subcircuit(path: "loop_a.ron"))"#, "");
    let err = |parts: &str, nets: &str| {
        write("top", parts, nets);
        CircuitFile::load(dir.join("top.ron")).unwrap().build().err().unwrap().to_string()
    };
    let e = err(r#""c": (kind: Subcircuit(path: "child.ron"), pins: { "q": "n" })"#, r#""n": 4"#);
    assert!(e.contains("\"c\"") && e.contains("no port named \"q\""), "{e}");
    let e = err(r#""c": (kind: Subcircuit(path: "child.ron"), pins: { "p": "n" })"#, r#""n": 1"#);
    assert!(e.contains("4") && e.contains("1-bit"), "{e}");
    let e = err(r#""l": (kind: Subcircuit(path: "loop_a.ron"))"#, "");
    assert!(e.contains("contains itself"), "{e}");
    let e = err(r#""m": (kind: Subcircuit(path: "missing.ron"))"#, "");
    assert!(e.contains("\"m\"") && e.contains("missing.ron"), "{e}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn tunnels_join_nets_with_the_same_label() {
    use dls_core::{NullObserver, Simulator, Value};
    let text = r#"Circuit(
        format_version: 2,
        name: "tunnels",
        nets: { "x": 4, "y": 4, "z": 1 },
        parts: {
            "src": (kind: Input(width: 4), pins: { "out": "x" }),
            "t1": (kind: Tunnel(label: "data", width: 4), pins: { "p": "x" }),
            "t2": (kind: Tunnel(label: "data", width: 4), pins: { "p": "y" }),
            "show": (kind: Probe(width: 4), pins: { "in": "y" }),
            "lonely": (kind: Tunnel(label: "other"), pins: { "p": "z" }),
        },
    )"#;
    let file = CircuitFile::from_ron(text).unwrap();
    let mut sim = Simulator::new(file.build().unwrap());
    assert_eq!(sim.net("x"), sim.net("y"), "one net, found by either name");
    sim.set_input(sim.part("src").unwrap(), Value::from_u64(4, 9)).unwrap();
    sim.run_for(dls_core::US, &mut NullObserver).unwrap();
    assert_eq!(sim.value(sim.net("y").unwrap()).to_u64(), Some(9));
    assert!(sim.part("t1").is_none(), "tunnels are not parts");

    let mut bad = file.clone();
    bad.parts.get_mut("t2").unwrap().kind = PartKind::Tunnel { label: "data".into(), width: 1 };
    bad.nets.insert("y".into(), 1);
    bad.parts.remove("show");
    let e = bad.build().err().unwrap().to_string();
    assert!(e.contains("tunnel \"data\""), "{e}");
}

#[test]
fn example_tests_pass() {
    let mut count = 0;
    for path in example_files() {
        let file = CircuitFile::load(&path).unwrap();
        for report in file.run_tests() {
            assert!(report.passed(), "{}: {report}", path.display());
            assert!(report.checks > 0, "{}: {report}", path.display());
            count += 1;
        }
    }
    assert!(count >= 4);
}

fn with_tests(tests: &str) -> CircuitFile {
    let text = example("half_adder.ron");
    let at = text.rfind(')').unwrap();
    CircuitFile::from_ron(&format!("{}    tests: [{tests}],\n)", &text[..at])).unwrap()
}

#[test]
fn table_failures_name_the_row() {
    let file = with_tests(
        r#"Table(name: "t", inputs: ["in_a", "in_b"], outputs: ["sum", "carry"],
            rows: ["0 0 0 0", "1 1 1 -", "1 0 1 0"])"#,
    );
    let report = file.run_tests().remove(0);
    assert_eq!((report.checks, report.failures), (5, 1), "{report}");
    assert!(report.messages[0].contains("row 2 (1 1): sum = 0, expected 1"), "{report}");
}

#[test]
fn bad_tests_stop_with_a_reason() {
    let cases = [
        (
            r#"Table(name: "t", inputs: ["in_a"], outputs: [], rows: ["0 1"])"#,
            "row 1: 2 values for 1 columns",
        ),
        (r#"Script(name: "t", steps: [Set({ "nope": "1" })])"#, "step 1: no input part named \"nope\""),
        (r#"Script(name: "t", steps: [Set({ "xor": "1" })])"#, "\"xor\" is a xor, not an input part"),
        (r#"Script(name: "t", steps: [Expect({ "zz": "1" })])"#, "no part or net named \"zz\""),
        (
            r#"Script(name: "t", steps: [Until(name: "sum", value: "1", within: "1us")])"#,
            "still not 1 after 1us",
        ),
    ];
    for (test, msg) in cases {
        let report = with_tests(test).run_tests().remove(0);
        assert!(!report.passed(), "{test}");
        assert!(report.messages[0].contains(msg), "{test}: {report}");
    }
}

/// A test that checks no value does not pass, and says so.
#[test]
fn tests_that_check_nothing_fail() {
    let table = "the table has no output value";
    let script = "the script has no `Expect` or `Until`";
    let cases = [
        (r#"Table(name: "t", inputs: ["in_a"], outputs: ["sum"], rows: [])"#, table),
        (r#"Table(name: "t", inputs: ["in_a"], outputs: [], rows: ["1"])"#, table),
        (r#"Table(name: "t", inputs: ["in_a"], outputs: ["sum"], rows: ["0 -", "1 -"])"#, table),
        (r#"Script(name: "t", steps: [])"#, script),
        (r#"Script(name: "t", steps: [Set({ "in_a": "1" }), Run("1us")])"#, script),
        (r#"Script(name: "t", steps: [Expect({ "sum": "-" })])"#, script),
    ];
    for (test, msg) in cases {
        let report = with_tests(test).run_tests().remove(0);
        assert_eq!((report.checks, report.failures), (0, 1), "{test}");
        assert!(report.messages[0].contains(msg), "{test}: {report}");
    }
    // One value is enough.
    let one = with_tests(r#"Table(name: "t", inputs: ["in_a"], outputs: ["sum"], rows: ["0 -", "1 1"])"#);
    assert!(one.run_tests()[0].passed());
}

#[test]
fn tests_round_trip() {
    let file = CircuitFile::from_ron(&example("full_adder.ron")).unwrap();
    assert_eq!(file.tests.len(), 1);
    assert_eq!(CircuitFile::from_ron(&file.to_ron()).unwrap(), file);
}

#[test]
fn recorded_table_matches_the_hand_written_one() {
    let mut file =
        CircuitFile::load(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/full_adder.ron")).unwrap();
    let recorded = file.record_truth_table("recorded").unwrap();
    let TestCase::Table { inputs, outputs, rows, .. } = &recorded else { panic!() };
    assert_eq!(inputs, &["a", "b", "cin"]);
    assert_eq!(outputs, &["cout", "sum"]);
    assert_eq!(rows[3], "0 1 1 | 1 0");
    assert_eq!(TestCase::from_ron(&recorded.to_ron()).unwrap(), recorded);
    file.tests = vec![recorded];
    assert!(file.run_tests()[0].passed());

    let alu = CircuitFile::load(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/alu.ron")).unwrap();
    let err = alu.record_truth_table("t").unwrap_err();
    assert!(err.contains("10 are the most for a table"), "{err}");
}

/// A push button with contacts reads and writes back, and a truth table
/// leaves it out, as it does a plain button.
#[test]
fn a_double_throw_button() {
    let text = r#"Circuit(format_version: 3, name: "t", nets: { "c": 1, "a": 1, "b": 1, "s": 1, "led": 1 },
        parts: {
            "push": (kind: Throw(momentary: true, to_b: true), pins: { "c": "c", "a": "a", "b": "b" }),
            "switch": (kind: Throw(), pins: { "c": "s", "a": "a", "b": "b" }),
            "led": (kind: Led, pins: { "in": "c" }),
        })"#;
    let file = CircuitFile::from_ron(text).unwrap();
    let kind = PartKind::Throw { poles: 1, width: 1, to_b: true, momentary: true };
    assert_eq!(file.parts["push"].kind, kind);
    assert_eq!(CircuitFile::from_ron(&file.to_ron()).unwrap(), file);
    file.build().unwrap();
    let TestCase::Table { inputs, .. } = file.record_truth_table("t").unwrap() else { panic!() };
    assert_eq!(inputs, ["switch"]);
}

#[test]
fn tunnel_labels_name_their_nets() {
    let file =
        CircuitFile::load(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/sap1/sap1.ron")).unwrap();
    let sim = Simulator::new(file.build().unwrap());
    let bus = sim.net("BUS").expect("the label names the bus");
    assert_eq!(sim.net("bus_pull_out"), Some(bus));
    assert_eq!(sim.net_width(bus), 8);
    // The tunnel example's "data" label finds the net its tunnels join.
    let file =
        CircuitFile::load(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/tunnel_bus.ron")).unwrap();
    let sim = Simulator::new(file.build().unwrap());
    assert_eq!(sim.net("data"), sim.net("src"));
}

#[test]
fn parameters_set_each_instance() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/params/registers.ron");
    let file = CircuitFile::load(path).unwrap();
    let PartKind::Subcircuit { ports, .. } = &file.parts["big"].kind else { panic!() };
    assert!(ports.iter().any(|p| p.name == "q" && p.width == 16), "{ports:?}");
    let sim = Simulator::new(file.build().unwrap());
    assert_eq!(sim.net_width(sim.net("small/q").unwrap()), 4);
    assert_eq!(sim.net_width(sim.net("big_out").unwrap()), 16);
}

#[test]
fn bad_parameters_are_reported() {
    let child = example("params/register.ron");
    let bad_target = |target: &str| {
        let text = child.replace("\"reg.width\",", &format!("\"reg.width\", \"{target}\","));
        CircuitFile::from_ron(&text).unwrap_err().to_string()
    };
    assert!(bad_target("nope.width").contains("no part named \"nope\""));
    assert!(bad_target("clk.select").contains("a Port part has no select"));
    assert!(bad_target("reg.colour").contains("not \"colour\""));
    assert!(bad_target("nets.zz").contains("no net named \"zz\""));

    let file = CircuitFile::from_ron(&child).unwrap();
    let values = |k: &str, v: &str| BTreeMap::from([(k.to_string(), v.to_string())]);
    assert!(file.with_params(&values("depth", "2")).unwrap_err().contains("no parameter named \"depth\""));
    assert!(file.with_params(&values("width", "wide")).unwrap_err().contains("expected a number"));
    let wide = file.with_params(&values("width", "32")).unwrap();
    assert_eq!(wide.nets["q"], 32);
    assert_eq!(file.nets["q"], 8, "the original is unchanged");
}

#[test]
fn chips_come_from_the_library() {
    let text = r#"Circuit(
        format_version: 2,
        name: "cpu",
        nets: { "clk": 1, "addr": 16 },
        parts: {
            "clock": (kind: Clock(frequency: "1MHz"), pins: { "out": "clk" }),
            "cpu": (kind: Chip(name: "6502"), pins: { "clk": "clk", "addr": "addr" }),
        },
    )"#;
    let file = CircuitFile::from_ron(text).unwrap();
    assert_eq!(CircuitFile::from_ron(&file.to_ron()).unwrap(), file, "round trip");
    let mut sim = Simulator::new(file.build().unwrap());
    sim.run_for(10 * US, &mut NullObserver).unwrap();
    assert!(sim.value(sim.net("addr").unwrap()).is_known(), "the processor drives its address bus");

    let bad = text.replace("\"6502\"", "\"6809\"");
    let err = CircuitFile::from_ron(&bad).unwrap().build().err().unwrap().to_string();
    assert!(err.contains("no chip called \"6809\" (a plugin's chip needs its plugin, built into"), "{err}");
    let bad = text.replace("Chip(name: \"6502\")", "Chip(name: \"6502\", params: { \"speed\": \"2\" })");
    let err = CircuitFile::from_ron(&bad).unwrap().build().err().unwrap().to_string();
    assert!(err.contains("no parameters"), "{err}");
}

#[test]
fn an_instance_can_use_the_behavioral_form() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/params/registers.ron");
    let file = CircuitFile::load(&path).unwrap();
    let sim = Simulator::new(file.build().unwrap());
    let big = sim.part("big").expect("the behavioral instance is one part named after it");
    assert_eq!(sim.part_type(big), "register");
    assert!(sim.part("small/reg").is_some(), "the gate-level instance keeps its parts");

    // The behavioral part's pins must match the ports.
    let text = std::fs::read_to_string(path.with_file_name("register.ron")).unwrap();
    let bad = text.replace(r#"pins: { "load": "en" }"#, "");
    let err = CircuitFile::from_ron(&bad).err().unwrap().to_string();
    assert!(err.contains(r#"port "load" has no pin "load""#), "{err}");
    let bad = text.replace(r#"Register(width: 8"#, "Register(width: 4");
    let err = CircuitFile::from_ron(&bad).err().unwrap().to_string();
    assert!(err.contains("does not match"), "{err}");
}

#[test]
fn the_test_pattern_reaches_the_monitor() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/video/test_pattern.ron");
    let mut sim = Simulator::new(CircuitFile::load(&path).unwrap().build().unwrap());
    sim.run_for(3 * 20 * dls_core::MS, &mut NullObserver).unwrap();
    let screen = sim.part("screen").unwrap();
    let monitor = sim.component(screen).unwrap().downcast_ref::<dls_parts::io::Monitor>().unwrap();
    assert!(monitor.frames() >= 2, "{} frames", monitor.frames());
    let f = monitor.frame();
    // A checkerboard: 8 us squares are 32 pixels across, 8 lines down.
    let at = |x: usize, y: usize| f.pixels[y * f.width + x];
    let (x, y) = (40, 40);
    assert_ne!(at(x, y), at(x + 32, y), "neighbours across differ");
    assert_ne!(at(x, y), at(x, y + 8), "neighbours down differ");
    assert_eq!(at(x, y), at(x + 32, y + 8), "diagonals match");
}

#[test]
fn the_6502_computer_runs_its_rom() {
    use dls_parts::io::{Keyboard, TextScreen};
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/micro6502/micro6502.ron");
    let mut sim = Simulator::new(CircuitFile::load(&path).unwrap().build().unwrap());
    sim.run_for(40 * dls_core::MS, &mut NullObserver).unwrap();
    let screen_id = sim.part("screen").unwrap();
    let text =
        |sim: &Simulator| sim.component(screen_id).unwrap().downcast_ref::<TextScreen>().unwrap().text();
    assert!(text(&sim)[0].contains("DIGILOGISIM 6502 MICROCOMPUTER"), "{:#?}", text(&sim));
    // Type a word and Enter.
    let kb = sim.part("keyboard").unwrap();
    for c in b"hello\r" {
        sim.component_mut(kb).unwrap().downcast_mut::<Keyboard>().unwrap().press(*c);
    }
    sim.wake(kb);
    sim.run_for(150 * dls_core::MS, &mut NullObserver).unwrap();
    let lines = text(&sim);
    assert!(lines[3].starts_with("HELLO"), "{lines:#?}");
    // The status line counts frames: about 60 a second.
    let status = &lines[24];
    let count = u32::from_str_radix(&status[36..40], 16).unwrap();
    assert!((9..=12).contains(&count), "{count} frames in 190 ms: {status:?}");
    assert!(sim.diagnostics().is_empty(), "{:?}", sim.diagnostics());
}

/// TTL-8: a CPU of 7400-series chips runs its program: the title, then
/// the keys typed.
#[test]
fn the_ttl_computer_runs_its_program() {
    use dls_parts::io::{Keyboard, TextScreen};
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/ttl8/ttl8.ron");
    let mut sim = Simulator::new(CircuitFile::load(&path).unwrap().build().unwrap());
    sim.run_for(20 * dls_core::MS, &mut NullObserver).unwrap();
    let screen_id = sim.part("screen").unwrap();
    let text =
        |sim: &Simulator| sim.component(screen_id).unwrap().downcast_ref::<TextScreen>().unwrap().text();
    let lines = text(&sim);
    assert_eq!(lines[0].trim(), "TTL-8: A COMPUTER OF 7400 CHIPS", "{lines:#?}");
    assert_eq!(lines[1], "-".repeat(40));
    assert_eq!(lines[2].trim_end(), "_");
    let kb = sim.part("keyboard").unwrap();
    for c in b"hello\rworld" {
        sim.component_mut(kb).unwrap().downcast_mut::<Keyboard>().unwrap().press(*c);
    }
    sim.wake(kb);
    sim.run_for(20 * dls_core::MS, &mut NullObserver).unwrap();
    let lines = text(&sim);
    assert_eq!(lines[2].trim_end(), "HELLO", "{lines:#?}");
    assert_eq!(lines[3].trim_end(), "WORLD_", "{lines:#?}");
    assert!(sim.diagnostics().is_empty(), "{:?}", sim.diagnostics());
}

/// A tunnel shows its label, which joins it to its net, and not its
/// name, unless its file says where; other parts have their names above.
#[test]
fn a_tunnel_hides_its_name_unless_told() {
    let tunnel = PartKind::Tunnel { label: "clk".into(), width: 1 };
    assert_eq!(LabelPlace::default_for(&tunnel), LabelPlace::Hidden);
    assert_eq!(LabelPlace::default_for(&PartKind::Led {}), LabelPlace::Above);
}

#[test]
fn a_part_kind_is_written_on_one_line() {
    assert_eq!(PartKind::Input { width: 4, initial: None }.to_ron(), "Input(width: 4)");
    let chip =
        PartKind::Chip { name: "555".into(), params: [("mode".to_string(), "astable".to_string())].into() };
    assert_eq!(chip.to_ron(), r#"Chip(name: "555", params: {"mode": "astable"})"#);
    assert_eq!(PartKind::Split { fields: vec![4, 4] }.to_ron(), "Split(fields: [4, 4])");
}

/// A bus tap becomes a split where its bus is driven, a merge where its
/// fields are, and goes both ways where both are; the circuit file and
/// the circuit built from it agree on which.
#[test]
fn bus_taps_go_the_way_their_nets_are_driven() {
    let text = r#"Circuit(
        format_version: 4,
        name: "taps",
        nets: { "bus": 8, "lo": 4, "hi": 4, "l2": 4, "h2": 4, "bus2": 8, "x": 8, "y": 8, "ylo": 4, "yhi": 4,
                "both": 8, "blo": 4, "bhi": 4, "bval": 8, "ben": 1 },
        parts: {
            "src": (kind: Input(width: 8, initial: "0xa5"), pins: { "out": "bus" }),
            "split": (kind: Tap(fields: [4, 4]), pins: { "bus": "bus", "f0": "lo", "f1": "hi" }),
            "l_in": (kind: Input(width: 4, initial: "0x3"), pins: { "out": "l2" }),
            "h_in": (kind: Input(width: 4, initial: "0xc"), pins: { "out": "h2" }),
            "join": (kind: Tap(fields: [4, 4]), pins: { "bus": "bus2", "f0": "l2", "f1": "h2" }),
            "x_in": (kind: Input(width: 8, initial: "0x5a"), pins: { "out": "x" }),
            "to": (kind: Tunnel(label: "data", width: 8), pins: { "p": "x" }),
            "from": (kind: Tunnel(label: "data", width: 8), pins: { "p": "y" }),
            "far": (kind: Tap(fields: [4, 4]), pins: { "bus": "y", "f0": "ylo", "f1": "yhi" }),
            "b_val": (kind: Input(width: 8, initial: "0x9c"), pins: { "out": "bval" }),
            "b_en": (kind: Input(), pins: { "out": "ben" }),
            "b_bus": (kind: TriState(width: 8), pins: { "in": "bval", "en": "ben", "out": "both" }),
            "b_lo": (kind: Input(width: 4), pins: { "out": "blo" }),
            "two_way": (kind: Tap(fields: [4, 4]), pins: { "bus": "both", "f0": "blo", "f1": "bhi" }),
        },
    )"#;
    let file = CircuitFile::from_ron(text).unwrap();
    let flows = file.tap_flows();
    let expect = [
        ("far", TapFlow::Split),
        ("join", TapFlow::Merge),
        ("split", TapFlow::Split),
        ("two_way", TapFlow::Both),
    ];
    assert_eq!(flows.into_iter().collect::<Vec<_>>(), expect.map(|(n, f)| (n.to_string(), f)));
    let netlist = file.netlist().unwrap();
    let kind = |name: &str| netlist.parts.iter().find(|p| p.name == name).unwrap().kind.clone();
    assert_eq!(kind("split"), Some(PartKind::Split { fields: vec![4, 4] }));
    assert_eq!(kind("join"), Some(PartKind::Merge { fields: vec![4, 4] }));
    assert_eq!(kind("far"), Some(PartKind::Split { fields: vec![4, 4] }));
    assert_eq!(kind("two_way"), None, "a part passing signals both ways");

    let mut sim = Simulator::new(file.build().unwrap());
    let value = |sim: &Simulator, net: &str| sim.value(sim.net(net).unwrap()).to_string();
    sim.run_for(US, &mut NullObserver).unwrap();
    assert_eq!((value(&sim, "lo"), value(&sim, "hi")), ("0b0101".into(), "0b1010".into()));
    assert_eq!(value(&sim, "bus2"), "0b11000011");
    assert_eq!((value(&sim, "ylo"), value(&sim, "yhi")), ("0b1010".into(), "0b0101".into()));
    // Both ways: a field drives its bits of the bus, then the bus drives
    // the fields.
    let (b_en, b_lo) = (sim.part("b_en").unwrap(), sim.part("b_lo").unwrap());
    sim.set_input(b_lo, dls_core::Value::from_u64(4, 0x6)).unwrap();
    sim.run_for(US, &mut NullObserver).unwrap();
    assert_eq!(value(&sim, "both"), "0bZZZZ0110");
    sim.set_input(b_lo, dls_core::Value::z(4)).unwrap();
    sim.set_input(b_en, dls_core::Value::from_u64(1, 1)).unwrap();
    sim.run_for(US, &mut NullObserver).unwrap();
    assert_eq!((value(&sim, "blo"), value(&sim, "bhi")), ("0b1100".into(), "0b1001".into()));
    assert!(sim.diagnostics().is_empty(), "{:?}", sim.diagnostics());
}

/// The COSMAC ELF example, run: the picture its program draws reaches the
/// television pixel for pixel as memory.bin has it, and nothing on its bus
/// ever fights.
#[test]
fn the_cosmac_elf_draws_its_picture() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/cosmac_elf");
    let file = CircuitFile::load(format!("{dir}/cosmac_elf.ron")).unwrap();
    let mut sim = Simulator::new(file.build().unwrap());
    let run = sim.part("run_switch").unwrap();
    sim.set_input(run, dls_core::Value::from_u64(1, 1)).unwrap();
    // Four fields of 262 lines of 14 machine cycles of 8 clocks.
    sim.run_for(4 * 262 * 14 * 8 * 567_975, &mut NullObserver).unwrap();
    assert!(sim.diagnostics().is_empty(), "{:?}", sim.diagnostics());

    let tv = sim.part("tv").unwrap();
    let monitor = sim.component(tv).unwrap().downcast_ref::<dls_parts::io::monitor::Monitor>().unwrap();
    let f = monitor.frame();
    let lit = |x: usize, y: usize| f.pixels[y * f.width + x] != 0;

    // The picture's frame marks its edges: find them, then read each of
    // its 64 x 128 pixels at the middle of where it falls.
    let rows: Vec<usize> = (0..f.height).filter(|&y| (0..f.width).any(|x| lit(x, y))).collect();
    let columns: Vec<usize> = (0..f.width).filter(|&x| (0..f.height).any(|y| lit(x, y))).collect();
    assert_eq!(rows.len(), 128, "the picture is 128 lines");
    let (top, left) = (rows[0], columns[0] as f64);
    let cell = (columns.last().unwrap() + 1 - columns[0]) as f64 / 64.0;

    let memory = std::fs::read(format!("{dir}/memory.bin")).unwrap();
    for line in 0..128 {
        let shown: String = (0..64)
            .map(|px| if lit((left + cell * (px as f64 + 0.5)) as usize, top + line) { '#' } else { '.' })
            .collect();
        let stored: String = (0..64)
            .map(|px| if memory[0x400 + line * 8 + px / 8] >> (7 - px % 8) & 1 == 1 { '#' } else { '.' })
            .collect();
        assert_eq!(shown, stored, "line {line}");
    }
}

/// The Altair 8800 example's monitor, started from the front panel and
/// typed to at the terminal: it stores a program, shows it, and runs it.
/// The serial line is four times as fast as the example's, to save time.
#[test]
fn the_altairs_monitor_stores_shows_and_runs() {
    use dls_core::US;
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/altair8800");
    let mut file = CircuitFile::load(format!("{dir}/altair8800.ron")).unwrap();
    for (part, param, value) in [("sio_chip", "clock", "614.4kHz"), ("terminal", "baud", "38400")] {
        let PartKind::Chip { params, .. } = &mut file.parts.get_mut(part).unwrap().kind else {
            panic!("{part}")
        };
        params.insert(param.into(), value.into());
    }
    let mut sim = Simulator::new(file.build().unwrap());
    fn set(sim: &mut Simulator, part: &str, width: u32, value: u64) {
        let part = sim.part(part).unwrap();
        sim.set_input(part, dls_core::Value::from_u64(width, value)).unwrap();
        sim.run_for(20 * US, &mut NullObserver).unwrap();
    }
    // Types `text`, and runs until the terminal has heard `end`: what it
    // has heard.
    fn converse(sim: &mut Simulator, text: &str, end: &str) -> String {
        let id = sim.part("terminal").unwrap();
        let mut heard = String::new();
        let mut typed = text.bytes();
        for _ in 0..200 {
            let port = sim.component_mut(id).unwrap().downcast_mut::<dls_parts::io::SerialPort>().unwrap();
            heard.extend(port.take_received().iter().map(|&c| c as char));
            if let Some(at) = heard.find(end) {
                return heard[..at + end.len()].to_string();
            }
            port.send(&typed.by_ref().take(1).collect::<Vec<_>>());
            sim.wake(id);
            sim.run_for(600 * US, &mut NullObserver).unwrap();
        }
        panic!("no {end:?} in {heard:?}");
    }
    fn start(sim: &mut Simulator) {
        for key in ["stop_key", "examine_key", "run_key"] {
            set(sim, key, 1, 1);
            set(sim, key, 1, 0);
        }
    }
    set(&mut sim, "switches", 16, 0x0100);
    start(&mut sim);
    assert_eq!(converse(&mut sim, "", "."), "\r\nALTAIR 8800 MONITOR\r\n.");
    // MVI A,'!'; OUT 11; HLT
    assert_eq!(converse(&mut sim, "s 1000 3e 21 d3 11 76\r", "."), "S 1000 3E 21 D3 11 76\r\r\n.");
    assert_eq!(converse(&mut sim, "x", "."), "X?\r\n.");
    // Eight lines of sixteen bytes: one will do.
    let shown = converse(&mut sim, "d 1000\r", " 76 00 00 00 00 00 00 00 00 00 00 00");
    assert_eq!(shown, "D 1000\r\r\n1000 3E 21 D3 11 76 00 00 00 00 00 00 00 00 00 00 00");
    start(&mut sim);
    // The panel cuts the list off, in the middle of a character.
    converse(&mut sim, "", "MONITOR\r\n.");
    assert_eq!(converse(&mut sim, "g 1000\r", "!"), "G 1000\r!");
    assert!(sim.diagnostics().is_empty(), "{:?}", sim.diagnostics());
}

/// A run that stops itself every so often has every net where stepping has
/// it, at the same time, whatever it left for later in between.
#[test]
fn runs_that_stop_are_where_steps_are() {
    let mut stops = 0;
    for path in example_files() {
        let file = CircuitFile::load(&path).unwrap();
        let [mut run, mut stepped] = [(); 2].map(|()| Simulator::new(file.build().unwrap()));
        let end = 50 * dls_core::US;
        for steps in (1..).step_by(37).take(20) {
            let mut left = steps;
            let done = run.run_while(end, &mut NullObserver, |_| {
                left -= 1;
                left > 0
            });
            let done = done.unwrap();
            for _ in 0..steps - left {
                assert!(stepped.step(&mut NullObserver).unwrap());
            }
            if done {
                assert_eq!(run.now(), end, "{}", path.display());
                assert!(stepped.next_event_time().is_none_or(|t| t > end), "{}", path.display());
            } else {
                assert_eq!(run.now(), stepped.now(), "{}", path.display());
                stops += 1;
            }
            for net in run.nets() {
                assert_eq!(run.value(net), stepped.value(net), "{}: {}", path.display(), run.net_name(net));
            }
            if done {
                break;
            }
        }
    }
    assert!(stops > 100, "{stops}");
}

/// Two runs of a circuit report the same changes in the same order, also
/// within a timestamp, so that their VCD files are the same. An order that
/// came from a hash map would differ even within a process.
#[test]
fn every_example_reports_its_changes_in_the_same_order() {
    for path in example_files() {
        let file = CircuitFile::load(&path).unwrap();
        let [first, again] = [(); 2].map(|()| {
            let mut sim = Simulator::new(file.build().unwrap());
            for net in sim.nets().collect::<Vec<_>>() {
                sim.watch(net);
            }
            let mut log = Log::default();
            sim.run_until(100 * US, &mut log).unwrap();
            log.0
        });
        assert!(first == again, "{}: the runs differ", path.display());
    }
}

/// Leaving a part alone when only a rising-edge clock of its fell
/// (`SimConfig::skip_falls`) changes nothing: every net of every example
/// is the same as when every part is computed on both edges. Pin by pin,
/// as chips that take words are never told of a fall.
#[test]
fn skipping_falling_clocks_changes_no_example() {
    let mut skipped = 0;
    for path in example_files() {
        let mut file = CircuitFile::load(&path).unwrap();
        file.resolve_subcircuits();
        let mut sims = [true, false].map(|skip| {
            let config = SimConfig { skip_falls: skip, word_pins: false, ..SimConfig::default() };
            Simulator::with_config(file.build().unwrap(), config)
        });
        let nets: Vec<NetId> = sims[0].nets().collect();
        for step in 1..=100 {
            let t = step * 10 * US;
            for sim in &mut sims {
                sim.run_until(t, &mut NullObserver).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            }
            for &net in &nets {
                let name = sims[0].net_name(net);
                let other = sims[1].net(name).unwrap();
                assert_eq!(
                    sims[0].value(net),
                    sims[1].value(other),
                    "{}: net {name} at {t} ps",
                    path.display()
                );
            }
        }
        assert_eq!(sims[1].stats().falls_skipped, 0);
        skipped += sims[0].stats().falls_skipped;
    }
    assert!(skipped > 0, "some example skips a falling clock");
}

/// Letting a part look only at the nets that changed since its last
/// evaluation (`SimConfig::net_history`) changes nothing: every net of
/// every example is the same as when every part looks at all of its nets
/// each time, and the same parts are evaluated. Pin by pin, as it is the
/// chips that ask, and those that take words need not.
#[test]
fn looking_only_at_changed_nets_changes_no_example() {
    for path in example_files() {
        let mut file = CircuitFile::load(&path).unwrap();
        file.resolve_subcircuits();
        let mut sims = [true, false].map(|net_history| {
            let config = SimConfig { net_history, word_pins: false, ..SimConfig::default() };
            Simulator::with_config(file.build().unwrap(), config)
        });
        let nets: Vec<NetId> = sims[0].nets().collect();
        for step in 1..=100 {
            let t = step * 10 * US;
            for sim in &mut sims {
                sim.run_until(t, &mut NullObserver).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            }
            for &net in &nets {
                let name = sims[0].net_name(net);
                let other = sims[1].net(name).unwrap();
                assert_eq!(
                    sims[0].value(net),
                    sims[1].value(other),
                    "{}: net {name} at {t} ps",
                    path.display()
                );
            }
        }
        let [on, off] = sims.map(|sim| sim.stats());
        assert_eq!(
            (on.evaluations, on.net_changes),
            (off.evaluations, off.net_changes),
            "{}: evaluations and net changes",
            path.display()
        );
    }
}

/// Resolving a net with many drivers from a running count of what they
/// drive (`SimConfig::tally_drivers`) changes nothing: every net of every
/// example is the same as when each net is resolved from its drivers, and
/// the same parts are evaluated. Pin by pin, as chips that take words have
/// a driver for many pins.
#[test]
fn tallying_drivers_changes_no_example() {
    for path in example_files() {
        let mut file = CircuitFile::load(&path).unwrap();
        file.resolve_subcircuits();
        let mut sims = [true, false].map(|tally_drivers| {
            let config = SimConfig { tally_drivers, word_pins: false, ..SimConfig::default() };
            Simulator::with_config(file.build().unwrap(), config)
        });
        let nets: Vec<NetId> = sims[0].nets().collect();
        for step in 1..=100 {
            let t = step * 10 * US;
            for sim in &mut sims {
                sim.run_until(t, &mut NullObserver).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            }
            for &net in &nets {
                assert_eq!(
                    sims[0].value(net),
                    sims[1].value(net),
                    "{}: net {} at {t} ps",
                    path.display(),
                    sims[0].net_name(net)
                );
            }
        }
        let [on, off] = sims.map(|sim| sim.stats());
        assert_eq!(
            (on.evaluations, on.net_changes),
            (off.evaluations, off.net_changes),
            "{}: evaluations and net changes",
            path.display()
        );
    }
}

/// Having chips take their pins as words (`SimConfig::word_pins`) changes
/// nothing: every net of every example is the same as when they read and
/// drive pin by pin, and so is the contention.
#[test]
fn chips_taking_words_changes_no_example() {
    let mut fewer = false;
    for path in example_files() {
        let mut file = CircuitFile::load(&path).unwrap();
        file.resolve_subcircuits();
        let mut sims = [true, false].map(|word_pins| {
            Simulator::with_config(file.build().unwrap(), SimConfig { word_pins, ..SimConfig::default() })
        });
        let nets: Vec<NetId> = sims[0].nets().collect();
        for step in 1..=100 {
            let t = step * 10 * US;
            for sim in &mut sims {
                sim.run_until(t, &mut NullObserver).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            }
            for &net in &nets {
                assert_eq!(
                    sims[0].value(net),
                    sims[1].value(net),
                    "{}: net {} at {t} ps",
                    path.display(),
                    sims[0].net_name(net)
                );
            }
        }
        assert_eq!(sims[0].diagnostics(), sims[1].diagnostics(), "{}", path.display());
        fewer |= sims[0].stats().events < sims[1].stats().events;
    }
    assert!(fewer, "some example has chips that take words");
}

/// Keeping the nets that two-way bus taps join as one net
/// (`SimConfig::join_taps`) changes nothing: every net of every example
/// is the same as when every tap is simulated as a part.
#[test]
fn joining_taps_changes_no_example() {
    let mut fewer = false;
    for path in example_files() {
        let mut file = CircuitFile::load(&path).unwrap();
        file.resolve_subcircuits();
        let mut sims = [true, false].map(|join_taps| {
            Simulator::with_config(file.build().unwrap(), SimConfig { join_taps, ..SimConfig::default() })
        });
        let nets: Vec<NetId> = sims[0].nets().collect();
        for step in 1..=100 {
            let t = step * 10 * US;
            for sim in &mut sims {
                sim.run_until(t, &mut NullObserver).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            }
            for &net in &nets {
                let name = sims[0].net_name(net);
                let other = sims[1].net(name).unwrap();
                assert_eq!(
                    sims[0].value(net),
                    sims[1].value(other),
                    "{}: net {name} at {t} ps",
                    path.display()
                );
            }
        }
        fewer |= sims[0].stats().evaluations < sims[1].stats().evaluations;
    }
    assert!(fewer, "some example has taps left out");
}

/// `saved` and `write_protected` are read, written and handed on for the
/// memories they mean something to, and what such a memory holds can be
/// replaced before the circuit is built.
#[test]
fn a_memory_can_be_kept_and_write_protected() {
    let text = r#"Circuit(format_version: 5, name: "kept", nets: { "a": 1, "q": 8, "d": 8, "e": 8, "scl": 1 }, parts: {
        "a": (kind: Input(), pins: { "out": "a" }),
        "eeprom": (kind: Chip(name: "24C02", params: { "contents": "1 2" }), pins: { "scl": "scl" }, saved: true),
        "rtc": (kind: Chip(name: "DS1307"), pins: { "scl": "scl" }, saved: true),
        "ram": (kind: Ram(addr_width: 1, data_width: 8), pins: { "addr": "a", "q": "q" }, saved: true),
        "chip": (kind: Chip(name: "28C256", params: { "contents": "7" }), pins: { "d": "d" },
            saved: true, write_protected: true),
        "rom": (kind: Rom(addr_width: 1, data_width: 8), pins: { "addr": "a", "data": "e" }, saved: true),
    })"#;
    let file = CircuitFile::from_ron(text).unwrap();
    let again = CircuitFile::from_ron(&file.to_ron()).unwrap();
    assert!(again.parts["ram"].saved && !again.parts["ram"].write_protected);
    assert!(again.parts["chip"].write_protected);
    assert_eq!(file.to_ron().matches("saved").count(), 5, "only written where it is set");

    let mut netlist = file.netlist().unwrap();
    let saved: Vec<&str> = netlist.parts.iter().filter(|p| p.saved).map(|p| p.name.as_str()).collect();
    assert_eq!(saved, ["chip", "eeprom", "ram", "rtc"], "a ROM that cannot be written has nothing to keep");
    for part in &mut netlist.parts {
        match part.name.as_str() {
            "ram" => storage::set_contents(part.component.as_any_mut().unwrap(), &[0x42, 0x43]).unwrap(),
            "eeprom" => {
                let chip = part.component.as_any_mut().unwrap();
                assert_eq!(storage::contents(chip).unwrap()[..3], [Some(1), Some(2), Some(0xff)]);
                storage::set_contents(chip, &[5]).unwrap();
                assert_eq!(storage::contents(chip).unwrap()[..2], [Some(5), Some(2)]);
            }
            // Eight registers and 56 bytes of RAM.
            "rtc" => assert_eq!(storage::contents(part.component.as_any().unwrap()).unwrap().len(), 64),
            "chip" => assert_eq!(storage::write_protected(part.component.as_any().unwrap()), Some(true)),
            _ => {}
        }
    }
    let mut sim = Simulator::new(netlist.build().unwrap());
    sim.run_until(US, &mut NullObserver).unwrap();
    assert_eq!(sim.value(sim.net("q").unwrap()).to_u64(), Some(0x42));
}

#[test]
fn ports_in_a_stated_order() {
    let text = r#"(
        format_version: 5, name: "order", nets: {}, port_order: ["z", "b"],
        parts: {
            "a": (kind: Port(dir: In, width: 1)),
            "b": (kind: Port(dir: In, width: 1)),
            "c": (kind: Port(dir: Out, width: 1)),
            "z": (kind: Port(dir: In, width: 1)),
        })"#;
    let mut file = CircuitFile::from_ron(text).unwrap();
    let names = |f: &CircuitFile| crate::ports_of(f).into_iter().map(|p| p.name).collect::<Vec<_>>();
    assert_eq!(names(&file), ["z", "b", "a", "c"], "those not listed come last, by name");
    assert_eq!(CircuitFile::from_ron(&file.to_ron()).unwrap().port_order, ["z", "b"]);
    file.port_order.clear();
    assert_eq!(names(&file), ["a", "b", "c", "z"]);
    assert!(!file.to_ron().contains("port_order"), "only written where it is set");
}

/// A table pulses clocks after its other inputs, and takes over a clock
/// that would run by itself.
#[test]
fn a_test_works_the_clock() {
    let text = r#"(
        format_version: 5, name: "toggle", nets: { "c": 1, "d": 1, "q": 1 },
        parts: {
            "clk": (kind: Clock(frequency: "1MHz"), pins: { "out": "c" }),
            "d": (kind: Port(dir: In, width: 1), pins: { "out": "d" }),
            "ff": (kind: DFlipFlop(initial: "0"), pins: { "clk": "c", "d": "d", "q": "q" }),
            "q": (kind: Port(dir: Out, width: 1), pins: { "in": "q" }),
        },
        tests: [
            Table(name: "table", inputs: ["clk", "d"], outputs: ["q"],
                rows: ["0 1 | 0", "C 1 | 1", "0 0 | 1", "C 0 | 0"]),
            Script(name: "script", steps: [Set({ "clk": "0", "d": "1" }), Expect({ "q": "0" }),
                Run("10us"), Expect({ "q": "0" }), Pulse("clk"), Expect({ "q": "1" })]),
            Script(name: "it runs", steps: [Set({ "d": "1" }), Until(name: "q", value: "1", within: "2us")]),
        ])"#;
    for report in CircuitFile::from_ron(text).unwrap().run_tests() {
        assert!(report.passed(), "{report}");
    }
}

#[test]
fn a_truth_table_is_only_for_outputs_that_follow_from_the_inputs() {
    let table = |nets: &str, parts: &str| {
        let text = format!("Circuit(format_version: 5, name: \"t\", nets: {{{nets}}}, parts: {{{parts}}})");
        CircuitFile::from_ron(&text).unwrap().truth_table()
    };
    let good = table(
        r#""a": 2, "b": 1, "y": 2"#,
        r#""a": (kind: Input(width: 2), pins: { "out": "a" }), "b": (kind: Input(), pins: { "out": "b" }),
           "t": (kind: TriState(width: 2), pins: { "in": "a", "en": "b", "out": "y" }),
           "y": (kind: Probe(width: 2), pins: { "in": "y" })"#,
    )
    .unwrap();
    assert_eq!(good.rows.len(), 8);
    assert_eq!(good.inputs_of(5), [2, 1]);
    assert_eq!(good.row_of([Some(2), Some(1)].into_iter()), Some(5));
    assert_eq!(good.row_of([Some(2), None].into_iter()), None);
    assert_eq!(good.cells(5), (vec!["0x2".to_string(), "1".into()], vec!["0x2".to_string()]));
    assert!(good.cells(4).1[0].to_lowercase().contains('z'), "{:?}", good.cells(4));

    let flip_flop = table(
        r#""d": 1, "c": 1, "q": 1"#,
        r#""d": (kind: Input(), pins: { "out": "d" }), "c": (kind: Input(), pins: { "out": "c" }),
           "ff": (kind: DFlipFlop(), pins: { "d": "d", "clk": "c", "q": "q" }),
           "q": (kind: Led, pins: { "in": "q" })"#,
    );
    assert!(flip_flop.unwrap_err().starts_with("ff has a memory"));
    let latch = table(
        r#""s": 1, "r": 1, "q": 1, "p": 1"#,
        r#""s": (kind: Input(), pins: { "out": "s" }), "r": (kind: Input(), pins: { "out": "r" }),
           "g1": (kind: Nor(), pins: { "in0": "r", "in1": "p", "out": "q" }),
           "g2": (kind: Nor(), pins: { "in0": "s", "in1": "q", "out": "p" }),
           "q": (kind: Led, pins: { "in": "q" })"#,
    );
    assert!(latch.unwrap_err().contains("the circuit remembers"));
    let wide = table(
        r#""a": 12"#,
        r#""a": (kind: Input(width: 12), pins: { "out": "a" }), "y": (kind: Probe(width: 12), pins: { "in": "a" })"#,
    );
    assert!(wide.unwrap_err().contains("12 bits"));
}
