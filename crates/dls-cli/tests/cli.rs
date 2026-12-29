//! End-to-end tests of the `dls` binary on the example circuits.

use std::process::{Command, Output};

fn dls(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_dls"))
        .args(args)
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
        .output()
        .expect("run dls")
}

fn text(out: &Output) -> (String, String) {
    (String::from_utf8_lossy(&out.stdout).into_owned(), String::from_utf8_lossy(&out.stderr).into_owned())
}

#[test]
fn run_half_adder_with_trace() {
    let out = dls(&[
        "run",
        "examples/half_adder.ron",
        "--until",
        "100ns",
        "--set",
        "in_a=1",
        "--set",
        "in_b=1@50ns",
        "--trace",
    ]);
    let (stdout, stderr) = text(&out);
    assert!(out.status.success(), "{stderr}");
    assert!(stdout.contains("        58ns  carry = 1"), "{stdout}");
    assert!(stdout.contains("  sum    0"), "{stdout}");
}

#[test]
fn check_reports_loops() {
    let out = dls(&["check", "examples/ring_oscillator.ron"]);
    let (stdout, stderr) = text(&out);
    assert!(out.status.success());
    assert!(stderr.contains("combinational loop through 5 part(s)"), "{stderr}");
    assert!(stdout.contains("1 combinational loop(s)"), "{stdout}");

    let out = dls(&["check", "examples/counter.ron"]);
    assert!(text(&out).0.contains("0 combinational loop(s)"));
}

#[test]
fn oscillation_stops_the_run() {
    let out = dls(&["run", "examples/ring_oscillator.ron", "--until", "1ms", "--set", "enable=1@100ns"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(text(&out).1.contains("the circuit is oscillating"));

    let out = dls(&[
        "run",
        "examples/ring_oscillator.ron",
        "--until",
        "1ms",
        "--set",
        "enable=1@100ns",
        "--osc-limit",
        "off",
    ]);
    assert!(out.status.success(), "{}", text(&out).1);
}

#[test]
fn writes_vcd() {
    let dir = std::env::temp_dir().join(format!("dls-cli-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("counter.vcd");
    let out = dls(&["run", "examples/counter.ron", "--until", "5us", "--vcd", path.to_str().unwrap()]);
    assert!(out.status.success(), "{}", text(&out).1);
    let vcd = std::fs::read_to_string(&path).unwrap();
    std::fs::remove_dir_all(&dir).ok();
    assert!(vcd.contains("$var wire 4 \" count [3:0] $end"), "{vcd}");
    assert!(vcd.contains("#5000000"), "final timestamp");
}

#[test]
fn helpful_errors() {
    let cases: [(&[&str], &str); 4] = [
        (&["run", "examples/half_adder.ron", "--until", "1us", "--set", "xor=1"], "is a xor, not an input"),
        (&["run", "examples/half_adder.ron", "--until", "1us", "--set", "nope=1"], "no part named \"nope\""),
        (&["run", "examples/half_adder.ron", "--until", "1 fortnight"], "--until"),
        (&["run", "no/such/file.ron", "--until", "1us"], "cannot read"),
    ];
    for (args, expected) in cases {
        let out = dls(args);
        assert!(!out.status.success());
        let stderr = text(&out).1;
        assert!(stderr.contains(expected), "expected {expected:?} in {stderr}");
    }
}

#[test]
fn test_runs_stored_tests() {
    let out =
        dls(&["test", "examples/full_adder.ron", "examples/ripple_counter.ron", "examples/half_adder.ron"]);
    let (stdout, stderr) = text(&out);
    assert!(out.status.success(), "{stdout}{stderr}");
    assert!(stdout.contains("  ok      truth table (16 checks)"), "{stdout}");
    assert!(stdout.contains("examples/half_adder.ron: no tests"), "{stdout}");
    assert!(stdout.contains("2 passed, 0 failed"), "{stdout}");
}

#[test]
fn test_fails_on_a_wrong_value() {
    let dir = std::env::temp_dir().join(format!("dls-cli-test-fail-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/full_adder.ron"))
        .unwrap();
    let path = dir.join("bad.ron");
    std::fs::write(&path, src.replace("\"1 1 1 | 1 1\"", "\"1 1 1 | 0 1\"")).unwrap();
    let out = dls(&["test", path.to_str().unwrap()]);
    std::fs::remove_dir_all(&dir).ok();
    let (stdout, _) = text(&out);
    assert_eq!(out.status.code(), Some(1));
    assert!(stdout.contains("FAILED  truth table (1 failed, 16 checks)"), "{stdout}");
    assert!(stdout.contains("row 8 (1 1 1): sum = 1, expected 0"), "{stdout}");
}

#[test]
fn compile_writes_a_crate() {
    for (i, (mode, code)) in
        [(None, "src/code.rs"), (Some("--four-state"), "src/gates.rs")].into_iter().enumerate()
    {
        let dir = std::env::temp_dir().join(format!("dls-cli-compile-{}-{i}", std::process::id()));
        let mut args = vec!["compile", "examples/counter.ron", "--out", dir.to_str().unwrap()];
        args.extend(mode);
        let out = dls(&args);
        let (stdout, stderr) = text(&out);
        assert!(out.status.success(), "{stderr}");
        assert!(stdout.contains("written to"), "{stdout}");
        for file in ["Cargo.toml", "Cargo.lock", "src/main.rs", code] {
            assert!(dir.join(file).is_file(), "{mode:?}: {file} written");
        }
        if mode.is_none() {
            // The circuit file, built in.
            let main = std::fs::read_to_string(dir.join("src/main.rs")).unwrap();
            assert!(main.contains("include_bytes!(") && main.contains("counter.ron"), "{main}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }
}

/// A folder that has not got the source is refused, and `--crates` named.
#[test]
fn compile_needs_the_source() {
    let out = dls(&["compile", "examples/counter.ron", "--out", "unused", "--crates", "examples"]);
    let (_, stderr) = text(&out);
    assert!(!out.status.success());
    assert!(
        stderr.contains("has no crates/dls-compile; give the source directory with --crates"),
        "{stderr}"
    );
}

/// A downloaded `dls` has its source beside it, and builds against that.
#[test]
fn compile_finds_the_source_beside_the_program() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("dls-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("source/crates/dls-compile")).unwrap();
    let manifest = concat!("[workspace.package]\nversion = \"", env!("CARGO_PKG_VERSION"), "\"\n");
    std::fs::write(dir.join("source/Cargo.toml"), manifest).unwrap();
    // A link and not a copy: Linux does not start a file that a process
    // just being started by another test may still have open for writing.
    let program = dir.join("dls").with_extension(std::env::consts::EXE_EXTENSION);
    std::fs::hard_link(env!("CARGO_BIN_EXE_dls"), &program).unwrap();
    let circuit = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/counter.ron");
    let out = Command::new(&program)
        .args(["compile", circuit, "--out", dir.join("counter").to_str().unwrap()])
        .output()
        .unwrap();
    let (_, stderr) = text(&out);
    assert!(out.status.success(), "{stderr}");
    let manifest = std::fs::read_to_string(dir.join("counter/Cargo.toml")).unwrap();
    let runtime = dir.canonicalize().unwrap().join("source").join("crates").join("dls-runtime");
    assert!(manifest.contains(&format!("{:?}", runtime.display().to_string())), "{manifest}");
    std::fs::remove_dir_all(&dir).ok();
}

/// A compiled circuit has the timing it needs, or the one asked for.
#[test]
fn compile_gives_a_circuit_the_timing_it_needs() {
    let dir = std::env::temp_dir().join(format!("dls-cli-timing-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let circuit = dir.join("pulses.ron");
    // At each rise of the clock a pulse of 5 ns, which does not get through
    // the buffer.
    let text = r#"Circuit(format_version: 5, name: "pulses",
        nets: { "clk": 1, "late": 1, "pulse": 1, "clean": 1, "count": 4 },
        parts: {
            "clock": (kind: Clock(frequency: "10kHz"), pins: { "out": "clk" }),
            "not": (kind: Not(), pins: { "in": "clk", "out": "late" }, delay: "5ns"),
            "and": (kind: And(), pins: { "in0": "clk", "in1": "late", "out": "pulse" }),
            "buffer": (kind: Buffer(), pins: { "in": "pulse", "out": "clean" }, delay: "20ns"),
            "counter": (kind: Counter(width: 4, initial: "0"), pins: { "clk": "clean", "q": "count" }),
        })"#;
    std::fs::write(&circuit, text).unwrap();
    let out_dir = dir.join("program");
    let compile = |options: &[&str]| {
        let args = ["compile", circuit.to_str().unwrap(), "--out", out_dir.to_str().unwrap()];
        let out = dls(&[&args, options].concat());
        let (stdout, stderr) = self::text(&out);
        assert!(out.status.success(), "{stderr}");
        let code = std::fs::read_to_string(out_dir.join("src/code.rs")).unwrap();
        (code.contains("Timing::Delays"), stdout)
    };
    let why = "with each part's own delay, which it needs: in steps it goes wrong (count at ";
    let (delays, said) = compile(&[]);
    assert!(delays && said.contains(why), "{said}");
    let (delays, said) = compile(&["--timing", "steps"]);
    assert!(!delays && !said.contains(why), "{said}");
    let (delays, said) = compile(&["--timing", "delays"]);
    assert!(delays && !said.contains(why), "{said}");
    std::fs::remove_dir_all(&dir).ok();
}

/// The LFSR example plugin, built as a WASM module.
fn lfsr_module() -> std::path::PathBuf {
    let target = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("plugin-modules");
    let status = Command::new(env!("CARGO"))
        .args(["build", "-q", "-p", "lfsr-noise", "--target", "wasm32-unknown-unknown", "--features", "wasm"])
        .arg("--target-dir")
        .arg(&target)
        .status()
        .expect("cargo runs");
    assert!(
        status.success(),
        "the LFSR plugin builds as a module (rustup target add wasm32-unknown-unknown)"
    );
    target.join("wasm32-unknown-unknown/debug/lfsr_noise.wasm")
}

#[test]
fn plugins_are_loaded_from_modules() {
    let circuit = "examples/plugins/lfsr-noise/noise.ron";
    let out = dls(&["test", circuit]);
    assert!(!out.status.success());
    assert!(text(&out).0.contains("built into the program or loaded as a module"), "{:?}", text(&out));

    let module = lfsr_module();
    let module = module.to_str().unwrap();
    let out = dls(&["--plugin", module, "test", circuit]);
    let (stdout, stderr) = text(&out);
    assert!(out.status.success(), "{stdout}{stderr}");
    assert!(stdout.contains("2 passed"), "{stdout}");

    let out = dls(&["compile", circuit, "--out", "unused", "--plugin", module]);
    assert!(!out.status.success());
    assert!(text(&out).1.contains("was loaded from a WASM module"), "{:?}", text(&out));

    let out = dls(&["--plugin", "Cargo.toml", "check", circuit]);
    assert!(!out.status.success());
    assert!(text(&out).1.contains("Cargo.toml: not a WASM module"), "{:?}", text(&out));
}

#[test]
fn import_a_circuit_of_digital() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("import");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let element = |kind: &str, label: &str, x: i32| {
        format!(
            "<visualElement><elementName>{kind}</elementName><elementAttributes><entry>\
             <string>Label</string><string>{label}</string></entry></elementAttributes>\
             <pos x=\"{x}\" y=\"0\"/></visualElement>"
        )
    };
    let wire = |a: i32, b: i32| format!("<wire><p1 x=\"{a}\" y=\"0\"/><p2 x=\"{b}\" y=\"0\"/></wire>");
    let dig = format!(
        "<circuit><visualElements>{}{}{}{}</visualElements><wires>{}{}</wires></circuit>",
        element("In", "a", 0),
        element("Not", "", 100),
        element("Out", "y", 200),
        element("Testcase", "", 300),
        wire(0, 100),
        wire(140, 200)
    );
    let source = dir.join("inverter.dig");
    std::fs::write(&source, dig).unwrap();
    let (source, out) = (source.to_str().unwrap(), dir.join("out"));
    let args = ["import", source, "--out", out.to_str().unwrap()];

    let first = dls(&args);
    let (stdout, stderr) = text(&first);
    assert!(first.status.success(), "{stderr}");
    assert!(
        stdout.contains("note: inverter.ron: its test \"test\" was not imported: it is empty"),
        "{stdout}"
    );
    let made = out.join("inverter.ron");
    assert!(stdout.contains(&format!("wrote {}", made.display())), "{stdout}");
    assert!(dls(&["check", made.to_str().unwrap()]).status.success());

    std::fs::write(&made, "mine").unwrap();
    let second = dls(&args);
    assert!(!second.status.success());
    assert!(text(&second).1.contains("is there already"), "{:?}", text(&second));
    assert_eq!(std::fs::read_to_string(&made).unwrap(), "mine");
    assert!(dls(&[&args[..], &["--force"]].concat()).status.success());
    assert_ne!(std::fs::read_to_string(&made).unwrap(), "mine");
}

#[test]
fn import_a_project_of_logisim() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("import_circ");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("not.circ");
    std::fs::write(
        &source,
        r##"<project source="2.7.1"><lib desc="#Wiring" name="0"/><lib desc="#Gates" name="1"/><main name="top"/>
        <circuit name="spare"/><circuit name="top">
        <comp lib="0" loc="(0,0)" name="Pin"><a name="label" val="a"/></comp>
        <comp lib="1" loc="(80,0)" name="NOT Gate"/>
        <comp lib="0" loc="(120,0)" name="Pin"><a name="output" val="true"/><a name="label" val="y"/></comp>
        <wire from="(0,0)" to="(50,0)"/><wire from="(80,0)" to="(120,0)"/></circuit></project>"##,
    )
    .unwrap();
    // Without --out, in a directory called as the file is.
    let out = dls(&["import", source.to_str().unwrap()]);
    let (stdout, stderr) = text(&out);
    assert!(out.status.success(), "{stderr}");
    let made = dir.join("not").join("top.ron");
    assert_eq!(stdout.trim(), format!("wrote {} and 1 more circuit", made.display()));
    assert!(dls(&["check", made.to_str().unwrap()]).status.success());
}
