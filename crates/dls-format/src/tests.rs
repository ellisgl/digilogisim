use super::*;
use dls_core::{NullObserver, Simulator, US};

fn example(name: &str) -> String {
    let path = format!("{}/../../examples/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

#[test]
fn all_examples_load_and_build() {
    let dir = format!("{}/../../examples", env!("CARGO_MANIFEST_DIR"));
    let mut count = 0;
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "ron") {
            let file = CircuitFile::load(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            file.build().unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            count += 1;
        }
    }
    assert!(count >= 5);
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
            "alu": (kind: Alu(width: 8)),
            "pc": (kind: Counter(width: 4, initial: "0")),
        },
    )"#;
    let file = CircuitFile::from_ron(text).unwrap();
    file.build().unwrap();
    assert_eq!(CircuitFile::from_ron(&file.to_ron()).unwrap(), file);
    assert!(PartKind::Split { fields: vec![] }.instantiate().is_err());
    assert!(PartKind::Mux { width: 1, select: 0 }.instantiate().is_err());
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
    bad.parts.get_mut("hex").unwrap().kind =
        PartKind::Rom { addr_width: 4, data_width: 8, contents: None, image: Some("missing.hex".into()) };
    let err = bad.build().err().unwrap().to_string();
    assert!(err.contains("hex") && err.contains("missing.hex"), "{err}");
    let both =
        PartKind::Rom { addr_width: 1, data_width: 8, contents: Some("1".into()), image: Some("x".into()) };
    assert!(both.instantiate().err().unwrap().contains("not both"));
    // Without a directory, image files are not read (enough for pins).
    assert_eq!(bad.parts["hex"].kind.instantiate_in(None).unwrap().pins().len(), 3);
    std::fs::remove_dir_all(&dir).ok();
}
