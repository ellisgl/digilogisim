//! The test parts, built as a WASM module and loaded, run as they do
//! built in.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use dls_core::sim::host::PartHost;
use dls_core::{Component, Value};
use dls_parts::library;

/// The test parts built as a module and loaded, once for all the tests.
fn loaded() -> &'static library::Plugin {
    static MODULE: OnceLock<PathBuf> = OnceLock::new();
    let module = MODULE.get_or_init(|| {
        let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("plugin-modules");
        let status = Command::new(env!("CARGO"))
            .args([
                "build",
                "-q",
                "-p",
                "test-parts",
                "--target",
                "wasm32-unknown-unknown",
                "--features",
                "wasm",
            ])
            .arg("--target-dir")
            .arg(&target)
            .status()
            .expect("cargo runs");
        assert!(status.success(), "the test parts build as a module");
        target.join("wasm32-unknown-unknown/debug/test_parts.wasm")
    });
    dls_plugin_host::load_file(module).unwrap()
}

/// The chip `name` of the module, with `params`.
fn chip(name: &str, params: &[(&str, &str)]) -> Box<dyn Component> {
    loaded();
    let params: BTreeMap<String, String> =
        params.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect();
    library::chip(name).unwrap().build(&params).unwrap()
}

/// Numbers that look random, the same each run.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// A value of `width` bits, some of them `X` or `Z` one time in four.
    fn value(&mut self, width: u32) -> Value {
        let words = width.div_ceil(64) as usize;
        let val: Vec<u64> = (0..words).map(|_| self.next()).collect();
        let unknown = self.next() & 3 == 0;
        let mask: Vec<u64> = (0..words).map(|_| if unknown { self.next() } else { 0 }).collect();
        Value::from_plane_words(width, &val, &mask)
    }
}

#[test]
fn a_part_with_pass_pins_runs_in_a_module_as_built_in() {
    for width in [1, 8, 70] {
        let mut part = chip("relay", &[("width", &width.to_string())]);
        let mut native = test_parts::Relay { width };
        let pins = part.pins();
        assert_eq!(pins, native.pins());
        let (mut host, mut native_host) = (PartHost::new(&pins), PartHost::new(&pins));
        let mut random = Random(0x2545f4914f6cdd1d + width as u64);
        let mut closed = 0;
        for step in 0..200 {
            let on = random.value(1);
            let nets = [random.value(width), random.value(width)];
            let others = [1, 2].map(|_| (random.value(width), random.value(width)));
            for h in [&mut host, &mut native_host] {
                h.set_input(0, on.clone());
                for (i, (net, (strong, weak))) in nets.iter().zip(&others).enumerate() {
                    h.set_input(1 + i, net.clone());
                    h.set_others(1 + i, strong.clone(), weak.clone());
                }
            }
            let now = 10 * step;
            let drives = host.evaluate(part.as_mut(), now, false).to_vec();
            assert_eq!(drives, native_host.evaluate(&mut native, now, false), "step {step}");
            assert_eq!(host.weak(), native_host.weak());
            assert_eq!(host.delays(), native_host.delays());
            // Each side carries the other's others, strong then weak.
            assert_eq!(host.weak(), [false, true, false, true]);
            if on == Value::from_u64(1, 1) {
                closed += 1;
                let (a, b) = (&others[0], &others[1]);
                let expected = [(2, a.0.clone()), (2, a.1.clone()), (1, b.0.clone()), (1, b.1.clone())];
                assert_eq!(drives, expected);
            }
        }
        assert!(closed > 20, "closed {closed} times");
    }
}

/// What `part` shows, to keep: its size, pixels, number and aspect.
fn shown(part: &mut dyn Component) -> (usize, usize, Vec<u32>, u64, f32) {
    let picture = part.device().unwrap().picture().unwrap();
    (picture.width, picture.height, picture.pixels.to_vec(), picture.frames, picture.aspect)
}

#[test]
fn a_device_in_a_module_shows_its_picture_and_takes_keys() {
    use test_parts::Console;
    let mut part = chip("console", &[("width", "4")]);
    let mut native = Console::new(4);
    let pins = part.pins();
    let (mut host, mut native_host) = (PartHost::new(&pins), PartHost::new(&pins));
    assert!(chip("relay", &[]).device().is_none(), "a relay is not a device");
    assert!(part.device().unwrap().takes_keys());
    assert_eq!(shown(part.as_mut()), (4, 1, vec![Console::UNKNOWN; 4], 0, 4.0));

    // The picture follows the part, and is the one the part built in has.
    for (step, d) in [0b0101, 0b0101, 0b0011].into_iter().enumerate() {
        host.set_input(0, Value::from_u64(4, d));
        native_host.set_input(0, Value::from_u64(4, d));
        let drives = host.evaluate(part.as_mut(), step as u64, false).to_vec();
        assert_eq!(drives, native_host.evaluate(&mut native, step as u64, false));
        assert_eq!(shown(part.as_mut()), shown(&mut native), "step {step}");
    }
    let (lit, dark) = (Console::LIT, Console::DARK);
    assert_eq!(shown(part.as_mut()), (4, 1, vec![lit, lit, dark, dark], 2, 4.0));

    // A key typed reaches the part with its next evaluation.
    part.device().unwrap().key(b'k');
    assert_eq!(host.evaluate(part.as_mut(), 10, false), [(1, Value::from_u64(8, b'k'.into()))]);
    assert_eq!(host.evaluate(part.as_mut(), 11, false), [(1, Value::from_u64(8, b'k'.into()))]);

    // A copy has the picture, and a key typed but not yet taken.
    part.device().unwrap().key(b'z');
    let mut copy = part.snapshot().unwrap();
    assert_eq!(shown(copy.as_mut()), shown(part.as_mut()));
    let mut copy_host = PartHost::new(&pins);
    copy_host.set_input(0, Value::from_u64(4, 0b1111));
    assert_eq!(copy_host.evaluate(copy.as_mut(), 12, false), [(1, Value::from_u64(8, b'z'.into()))]);
    assert_eq!(shown(copy.as_mut()), (4, 1, vec![lit; 4], 3, 4.0));
    assert_eq!(shown(part.as_mut()).3, 2, "the part itself is as it was");
    assert_eq!(host.evaluate(part.as_mut(), 12, false), [(1, Value::from_u64(8, b'z'.into()))]);
}

/// A circuit of two relays of the module: one from a driven net to one
/// pulled down, the other from a net pulled up to one with nothing on it.
const RELAYS: &str = r#"Circuit(
    format_version: 3,
    name: "relays",
    nets: { "on": 1, "driven": 4, "pulled": 4, "up": 4, "free": 4 },
    parts: {
        "on": (kind: Input(), pins: { "out": "on" }),
        "five": (kind: Constant(width: 4, value: "5"), pins: { "out": "driven" }),
        "down": (kind: PullDown(width: 4), pins: { "out": "pulled" }),
        "strong": (
            kind: Chip(name: "relay", params: { "width": "4" }),
            pins: { "on": "on", "a": "driven", "b": "pulled" },
        ),
        "pull_up": (kind: PullUp(width: 4), pins: { "out": "up" }),
        "weak": (
            kind: Chip(name: "relay", params: { "width": "4" }),
            pins: { "on": "on", "a": "up", "b": "free" },
        ),
    },
    tests: [
        Script(
            name: "a closed relay passes what each side carries to the other",
            steps: [
                Expect({ "driven": "5", "pulled": "0", "up": "0xF", "free": "z" }),
                Set({ "on": "1" }),
                Expect({ "driven": "5", "pulled": "5", "up": "0xF", "free": "0xF" }),
                Set({ "on": "0" }),
                Expect({ "driven": "5", "pulled": "0", "up": "0xF", "free": "z" }),
            ],
        ),
    ],
)"#;

#[test]
fn relays_of_a_module_pass_signals_in_a_circuit() {
    loaded();
    let file = dls_format::CircuitFile::from_ron(RELAYS).unwrap();
    let reports = file.run_tests();
    assert_eq!(reports.len(), 1);
    for report in reports {
        assert!(report.passed(), "{report}");
        assert_eq!(report.checks, 12);
    }
}
