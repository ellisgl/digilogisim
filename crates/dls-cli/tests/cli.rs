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
