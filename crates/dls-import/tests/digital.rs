//! Imports circuits drawn here as Digital would save them, and runs what
//! comes of them.

use dls_format::{CircuitFile, PartKind, Shape, TestCase};
use dls_import::{ImportError, import};
use std::fmt::Write;

mod common;

use common::{bring, kinds, scratch, script, table};

/// A circuit of Digital's. Places are in cells of its grid.
#[derive(Default)]
struct Dig {
    settings: String,
    elements: String,
    wires: String,
}

/// Settings as the XML has them; the kind of value goes by the name.
fn entries(settings: &[(&str, &str)]) -> String {
    let mut text = String::new();
    for (name, value) in settings {
        let value = match *name {
            "rotation" => format!("<rotation rotation=\"{value}\"/>"),
            "Testdata" => format!("<testData><dataString>{value}</dataString></testData>"),
            "InDefault" => format!("<value v=\"{value}\" z=\"false\"/>"),
            "Value" => format!("<long>{value}</long>"),
            "inverterConfig" => {
                let names: String = value.split(' ').map(|v| format!("<string>{v}</string>")).collect();
                format!("<inverterConfig>{names}</inverterConfig>")
            }
            _ => format!("<string>{value}</string>"),
        };
        write!(text, "<entry><string>{name}</string>{value}</entry>").unwrap();
    }
    text
}

impl Dig {
    fn new() -> Dig {
        Dig::default()
    }

    fn setting(mut self, name: &str, value: &str) -> Dig {
        self.settings += &entries(&[(name, value)]);
        self
    }

    fn part(mut self, kind: &str, (x, y): (i32, i32), settings: &[(&str, &str)]) -> Dig {
        write!(
            self.elements,
            "<visualElement><elementName>{kind}</elementName><elementAttributes>{}</elementAttributes>\
             <pos x=\"{}\" y=\"{}\"/></visualElement>",
            entries(settings),
            x * 20,
            y * 20
        )
        .unwrap();
        self
    }

    fn wire(mut self, a: (i32, i32), b: (i32, i32)) -> Dig {
        write!(
            self.wires,
            "<wire><p1 x=\"{}\" y=\"{}\"/><p2 x=\"{}\" y=\"{}\"/></wire>",
            a.0 * 20,
            a.1 * 20,
            b.0 * 20,
            b.1 * 20
        )
        .unwrap();
        self
    }

    /// An input well to the left of `to`, wired to it.
    fn input(self, name: &str, bits: &str, to: (i32, i32)) -> Dig {
        let at = (to.0 - 30, to.1 * 3);
        self.part("In", at, &[("Label", name), ("Bits", bits)]).wire(at, to)
    }

    /// An output well to the right of `from`, wired to it.
    fn output(self, name: &str, bits: &str, from: (i32, i32)) -> Dig {
        let at = (from.0 + 30, from.1 * 3);
        self.part("Out", at, &[("Label", name), ("Bits", bits)]).wire(from, at)
    }

    fn xml(&self) -> String {
        format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<circuit><version>1</version>\
             <attributes>{}</attributes><visualElements>{}</visualElements><wires>{}</wires></circuit>",
            self.settings, self.elements, self.wires
        )
    }
}

/// Imports one circuit that nothing has to be said about.
fn clean(test: &str, dig: &Dig) -> CircuitFile {
    let (imported, circuit) = bring(test, &[("main.dig", dig.xml())]);
    assert_eq!(imported.notes, [], "{test}");
    circuit
}

#[test]
fn gates_and_wires() {
    let gate = |settings: &[(&str, &str)], second: (i32, i32)| {
        Dig::new().part("And", (0, 0), settings).input("A", "1", (0, 0)).input("B", "1", second).output(
            "Y",
            "1",
            (3, 1),
        )
    };
    let and = clean("and", &gate(&[], (0, 2)));
    table(&and, "A B", "Y", &["0 0 | 0", "0 1 | 0", "1 0 | 0", "1 1 | 1"]);
    assert!(matches!(kinds(&and)[..], [PartKind::And { inputs: 2, width: 1 }]));

    // An inverted input is a cell further out, and makes it a circuit.
    let inverted = clean("and_not", &gate(&[("inverterConfig", "In_2")], (-1, 2)));
    table(&inverted, "A B", "Y", &["0 0 | 0", "0 1 | 0", "1 0 | 1", "1 1 | 0"]);
    assert!(matches!(kinds(&inverted)[..], [PartKind::Subcircuit { .. }]));

    // Wires that cross, or that pass a pin, do not meet it.
    let crossing = gate(&[], (0, 2)).part("Const", (-10, -1), &[("Value", "0")]).wire((-10, -1), (0, 10));
    table(&clean("crossing", &crossing), "A B", "Y", &["1 1 | 1"]);
}

/// Where the pins are in each of the eight ways to turn a part.
#[test]
fn turned_and_mirrored() {
    #[rustfmt::skip]
    let ways = [
        ("0", "false", (0, 1), (3, 0), (3, 2)),
        ("1", "false", (1, 0), (0, -3), (2, -3)),
        ("2", "false", (0, -1), (-3, 0), (-3, -2)),
        ("3", "false", (-1, 0), (0, 3), (-2, 3)),
        ("0", "true", (0, -1), (3, 0), (3, -2)),
        ("1", "true", (-1, 0), (0, -3), (-2, -3)),
        ("2", "true", (0, 1), (-3, 0), (-3, 2)),
        ("3", "true", (1, 0), (0, 3), (2, 3)),
    ];
    for (rotation, mirror, b, gt, lt) in ways {
        let dig = Dig::new()
            .part("Comparator", (0, 0), &[("rotation", rotation), ("mirror", mirror), ("Bits", "4")])
            .input("a", "4", (0, 0))
            .input("b", "4", b)
            .output("gt", "1", gt)
            .output("lt", "1", lt);
        let circuit = clean(&format!("turned_{rotation}_{mirror}"), &dig);
        table(&circuit, "a b", "gt lt", &["9 3 | 1 0", "3 9 | 0 1", "5 5 | 0 0"]);
    }
}

#[test]
fn splitters() {
    let split = |ins: &str, outs: &str| {
        Dig::new().part("Splitter", (0, 0), &[("Input Splitting", ins), ("Output Splitting", outs)])
    };
    let apart =
        split("8", "4,4").input("in", "8", (0, 0)).output("low", "4", (1, 0)).output("high", "4", (1, 1));
    let apart = clean("split", &apart);
    table(&apart, "in", "low high", &["0xA5 | 0x5 0xA"]);
    assert!(matches!(kinds(&apart)[..], [PartKind::Tap { .. }]), "one bus tap");

    let join =
        split("4,4", "8").input("low", "4", (0, 0)).input("high", "4", (0, 1)).output("out", "8", (1, 0));
    table(&clean("join", &join), "low high", "out", &["0x5 0xA | 0xA5"]);

    // By way of a bus of all the bits; `2*3` is three pins of two bits.
    let both = split("2*3", "3,3")
        .input("a", "2", (0, 0))
        .input("b", "2", (0, 1))
        .input("c", "2", (0, 2))
        .output("x", "3", (1, 0))
        .output("y", "3", (1, 1));
    table(&clean("resplit", &both), "a b c", "x y", &["0b01 0b10 0b11 | 0b001 0b111"]);

    let twice =
        split("8", "0-3,2-5").input("in", "8", (0, 0)).output("x", "4", (1, 0)).output("y", "4", (1, 1));
    table(&clean("overlap", &twice), "in", "x y", &["0b00110110 | 0b0110 0b1101"]);
}

#[test]
fn tunnels_join_and_take_their_width() {
    let dig = Dig::new()
        .input("in", "8", (0, 0))
        .part("Tunnel", (0, 0), &[("NetName", "bus")])
        .part("Tunnel", (0, 20), &[("NetName", "bus")])
        .part("Not", (0, 20), &[("Bits", "8")])
        .output("out", "8", (2, 20));
    let circuit = clean("tunnels", &dig);
    table(&circuit, "in", "out", &["0x0F | 0xF0"]);
    let widths: Vec<_> = kinds(&circuit)
        .into_iter()
        .filter_map(|k| if let PartKind::Tunnel { width, .. } = k { Some(*width) } else { None })
        .collect();
    assert_eq!(widths, [8, 8]);
}

#[test]
fn arithmetic() {
    let two = |kind: &str, settings: &[(&str, &str)]| {
        Dig::new().part(kind, (0, 0), settings).input("a", "4", (0, 0)).input("b", "4", (0, 1))
    };
    let sub = two("Sub", &[("Bits", "4")]).input("c", "1", (0, 2)).output("s", "4", (3, 0)).output(
        "borrow",
        "1",
        (3, 1),
    );
    let rows = ["7 5 0 | 2 0", "7 5 1 | 1 0", "5 7 0 | 0xE 1", "5 5 1 | 0xF 1"];
    table(&clean("sub", &sub), "a b c", "s borrow", &rows);

    let signed = two("Comparator", &[("Bits", "4"), ("Signed", "true")])
        .output("gt", "1", (3, 0))
        .output("eq", "1", (3, 1))
        .output("lt", "1", (3, 2));
    let rows = ["1 0xF | 1 0 0", "0xF 1 | 0 0 1", "0xE 0xF | 0 0 1", "8 8 | 0 1 0"];
    table(&clean("signed", &signed), "a b", "gt eq lt", &rows);

    let at_two = |kind: &str, by: &str, settings: &[(&str, &str)]| {
        Dig::new().part(kind, (0, 0), &[&[("Bits", "4")], settings].concat()).input("a", "4", (0, 0)).input(
            "b",
            by,
            (0, 2),
        )
    };
    let mul = at_two("Mul", "4", &[]).output("y", "8", (3, 1));
    table(&clean("mul", &mul), "a b", "y", &["15 15 | 225", "3 0 | 0"]);
    let mul = at_two("Mul", "4", &[("Signed", "true")]).output("y", "8", (3, 1));
    table(&clean("mul_signed", &mul), "a b", "y", &["15 15 | 1", "0xE 3 | 0xFA"]);
    for (name, settings, rows) in [
        ("div", vec![], ["13 4 | 3 1", "9 0 | 9 0", "15 15 | 1 0", "0 3 | 0 0"]),
        // -7 = -4 * 2 + 1 = 4 * -2 + 1, and 7 = -3 * -2 + 1.
        (
            "div_signed",
            vec![("Signed", "true")],
            ["9 2 | 0xC 1", "9 0xE | 4 1", "7 0xE | 0xD 1", "0xA 3 | 0xE 0"],
        ),
        (
            "div_plain",
            vec![("Signed", "true"), ("remainderPositive", "false")],
            ["9 2 | 0xD 0xF", "9 0xE | 3 0xF", "7 0xE | 0xD 1", "0xA 3 | 0xE 0"],
        ),
    ] {
        let div = two("Div", &[&[("Bits", "4")], &settings[..]].concat());
        let div = div.output("q", "4", (3, 0)).output("r", "4", (3, 1));
        table(&clean(name, &div), "a b", "q r", &rows);
    }
    let right = ("direction", "right");
    for (name, settings, rows) in [
        ("shl", vec![], ["9 0 | 9", "9 1 | 2", "9 4 | 0", "9 7 | 0"]),
        ("shr", vec![right], ["9 0 | 9", "9 1 | 4", "9 4 | 0", "9 7 | 0"]),
        (
            "sar",
            vec![right, ("barrelShifterMode", "arithmetic")],
            ["9 1 | 12", "5 1 | 2", "9 4 | 15", "9 7 | 15"],
        ),
        ("rol", vec![("barrelShifterMode", "rotate")], ["9 0 | 9", "9 1 | 3", "9 4 | 9", "9 7 | 12"]),
        ("ror", vec![right, ("barrelShifterMode", "rotate")], ["9 0 | 9", "9 1 | 12", "9 4 | 9", "9 7 | 3"]),
    ] {
        let shift = at_two("BarrelShifter", "3", &settings).output("y", "4", (3, 1));
        table(&clean(name, &shift), "a b", "y", &rows);
    }
    let odd = [("Bits", "5"), right];
    let odd = Dig::new().part("BarrelShifter", (0, 0), &odd).input("a", "5", (0, 0)).input("b", "3", (0, 2));
    let odd = clean("shift_5", &odd.output("y", "5", (3, 1)));
    table(&odd, "a b", "y", &["0x1F 3 | 3", "0x1F 5 | 0"]);
    assert!(matches!(kinds(&odd)[..], [PartKind::Shifter { width: 5, .. }]));

    let one = |kind: &str, settings: &[(&str, &str)], out: &str| {
        Dig::new().part(kind, (0, 0), settings).input("in", "4", (0, 0)).output("out", out, (3, 0))
    };
    let neg = one("Neg", &[("Bits", "4")], "4");
    table(&clean("neg", &neg), "in", "out", &["0 | 0", "1 | 0xF", "8 | 8"]);
    let extend = one("BitExtender", &[("inputBits", "4"), ("outputBits", "8")], "8");
    table(&clean("extend", &extend), "in", "out", &["7 | 0x07", "9 | 0xF9"]);
}

#[test]
fn clocked_parts() {
    // The clear of its counter waits for the clock.
    let counter = Dig::new()
        .part("Counter", (0, 0), &[("Bits", "2")])
        .input("en", "1", (0, 0))
        .input("C", "1", (0, 1))
        .input("clr", "1", (0, 2))
        .output("out", "2", (3, 0))
        .output("ovf", "1", (3, 1));
    let steps = "clr=0 en=1 C=0 out?0 ^C ^C out?2 ovf?0 ^C out?3 ovf?1 ^C out?0 ^C clr=1 out?1 ^C out?0 clr=0 en=0 ^C out?0";
    script(&clean("counter", &counter), steps);

    let register = Dig::new()
        .part("Register", (0, 0), &[("Bits", "4")])
        .input("D", "4", (0, 0))
        .input("C", "1", (0, 1))
        .input("en", "1", (0, 2))
        .output("Q", "4", (3, 1));
    script(&clean("register", &register), "C=0 D=9 en=0 Q?0 ^C Q?0 en=1 Q?0 ^C Q?9 D=3 Q?9");

    // Up and down between 0 and 5, and loaded.
    let preset = Dig::new()
        .part("CounterPreset", (0, 0), &[("Bits", "3"), ("maxValue", "5")])
        .input("en", "1", (0, 0))
        .input("C", "1", (0, 1))
        .input("dir", "1", (0, 2))
        .input("in", "3", (0, 3))
        .input("ld", "1", (0, 4))
        .input("clr", "1", (0, 5))
        .output("out", "3", (3, 0))
        .output("ovf", "1", (3, 1));
    let steps = "C=0 en=1 dir=0 in=4 ld=1 clr=0 ^C out?4 ld=0 ^C out?5 ovf?1 ^C out?0 ovf?0 dir=1 ovf?1 ^C out?5 clr=1 ^C out?0";
    script(&clean("preset", &preset), steps);

    let flip = Dig::new()
        .part("T_FF", (0, 0), &[("withEnable", "false"), ("Default", "1")])
        .input("C", "1", (0, 0))
        .output("Q", "1", (3, 0))
        .output("not Q", "1", (3, 1));
    script(&clean("t_ff", &flip), "C=0 Q?1 not_Q?0 ^C Q?0 not_Q?1 ^C Q?1");
}

#[test]
fn memories() {
    let rom = Dig::new()
        .part("ROM", (0, 0), &[("AddrBits", "3"), ("Bits", "8"), ("Data", "1f,3*2,\nab")])
        .input("A", "3", (0, 0))
        .input("sel", "1", (0, 2))
        .output("D", "8", (3, 1));
    let rows = ["0 1 | 0x1F", "1 1 | 2", "3 1 | 2", "4 1 | 0xAB", "5 1 | 0", "7 1 | 0"];
    table(&clean("rom", &rom), "A sel", "D", &rows);

    let ram = Dig::new()
        .part("RAMDualPort", (0, 0), &[("AddrBits", "3"), ("Bits", "8")])
        .input("A", "3", (0, 0))
        .input("Din", "8", (0, 1))
        .input("str", "1", (0, 2))
        .input("C", "1", (0, 3))
        .input("ld", "1", (0, 4))
        .output("D", "8", (3, 2));
    script(&clean("ram", &ram), "C=0 ld=1 A=5 Din=7 str=1 D?0 ^C D?7 A=4 str=0 D?0 ^C D?0 A=5 D?7");
}

/// Its pins keep the order they had, and what it uses is found below the
/// circuit's directory.
/// Relays and switches: what A meets, with the coil on or off and with the
/// switch closed or open.
#[test]
fn contacts() {
    let relay = |kind: &str, settings: &[(&str, &str)]| {
        Dig::new()
            .part(kind, (0, 0), settings)
            .input("P", "1", (0, -2))
            .input("Q", "1", (2, -2))
            .input("A", "1", (0, 0))
            .part("PullDown", (2, 0), &[])
            .output("B", "1", (2, 0))
    };
    let rows = ["0 0 1 | 0", "0 1 1 | 1", "1 0 1 | 1", "1 1 1 | 0", "1 0 0 | 0", "z 1 1 | 0"];
    let open = clean("relay", &relay("Relay", &[]));
    table(&open, "P Q A", "B", &rows);
    assert!(kinds(&open).iter().any(|k| matches!(k, PartKind::Relay { poles: 1, width: 1 })));
    let closed = clean("relay_closed", &relay("Relay", &[("relayNormallyClosed", "true")]));
    table(&closed, "P Q A", "B", &["0 0 1 | 1", "0 1 1 | 0", "1 1 1 | 1", "1 1 0 | 0"]);

    // The second pole of two, with double throw.
    let throws = |kind: &str, settings: &[(&str, &str)]| {
        Dig::new()
            .part(kind, (0, 0), settings)
            .input("A", "4", (0, 2))
            .part("PullDown", (2, 2), &[("Bits", "4")])
            .part("PullDown", (2, 3), &[("Bits", "4")])
            .output("B", "4", (2, 2))
            .output("C", "4", (2, 3))
    };
    let two = [("poles", "2"), ("Bits", "4")];
    let relay = throws("RelayDT", &two).input("P", "1", (0, -2)).input("Q", "1", (2, -2));
    table(&clean("relay_dt", &relay), "P Q A", "B C", &["0 0 9 | 0 9", "1 0 9 | 9 0", "1 1 5 | 0 5"]);
    table(&clean("switch_dt", &throws("SwitchDT", &two)), "A", "B C", &["9 | 0 9"]);
    let settings = [two[0], two[1], ("Closed", "true")];
    table(&clean("switch_dt_closed", &throws("SwitchDT", &settings)), "A", "B C", &["9 | 9 0"]);
}

#[test]
fn circuits_in_circuits() {
    let inner = Dig::new()
        .part("In", (0, 6), &[("Label", "z")])
        .part("In", (0, 0), &[("Label", "a")])
        .part("Not", (4, 0), &[])
        .wire((0, 0), (4, 0))
        .part("Out", (9, 0), &[("Label", "same")])
        .wire((0, 6), (9, 0))
        .part("Out", (9, 6), &[("Label", "other")])
        .wire((6, 0), (9, 6));
    // z is the first input, and `same` the first output.
    let outer = Dig::new()
        .part("inner.dig", (0, 0), &[])
        .input("p", "1", (0, 0))
        .input("q", "1", (0, 1))
        .output("x", "1", (3, 0))
        .output("y", "1", (3, 1));
    let (imported, circuit) = bring("nested", &[("main.dig", outer.xml()), ("lib/inner.dig", inner.xml())]);
    assert_eq!(imported.notes, []);
    assert_eq!(imported.files.keys().collect::<Vec<_>>(), ["inner.ron", "main.ron"]);
    table(&circuit, "p q", "x y", &["0 0 | 0 1", "1 0 | 1 1", "0 1 | 0 0", "1 1 | 1 0"]);
    let ports = dls_format::ports_of(&imported.files["inner.ron"]);
    assert_eq!(ports.iter().map(|p| &p.name[..]).collect::<Vec<_>>(), ["z", "a", "same", "other"]);
}

/// As in a browser, where the files are those that the user picked.
#[test]
fn circuits_not_on_disk() {
    let inner = Dig::new().input("a", "1", (0, 0)).output("b", "1", (0, 0));
    let outer = Dig::new().part("inner.dig", (0, 0), &[]).input("p", "1", (0, 0)).output("x", "1", (3, 0));
    let dir = std::path::Path::new("/not/on/disk");
    dls_format::files::add(dir.join("outer.dig"), outer.xml().into_bytes());
    let main = dir.join("outer.dig");
    assert_eq!(import(&main, &[]).unwrap().notes.len(), 1, "the inner one is not there yet");
    dls_format::files::add(dir.join("inner.dig"), inner.xml().into_bytes());
    let imported = import(&main, &[]).unwrap();
    assert_eq!(imported.notes, []);
    assert_eq!(imported.files.keys().collect::<Vec<_>>(), ["inner.ron", "outer.ron"]);
}

#[test]
fn what_we_lack_keeps_its_pins() {
    let dig = Dig::new()
        .part("BarrelShifter", (0, 0), &[("Bits", "4"), ("barrelSigned", "true")])
        .input("a", "4", (0, 0))
        .input("b", "4", (0, 2))
        .output("out", "4", (3, 1))
        .part("gone.dig", (0, 40), &[])
        .part("Testcase", (0, 60), &[("Label", "t"), ("Testdata", "a b other\n1 1 1")]);
    let (imported, circuit) = bring("lacking", &[("main.dig", dig.xml())]);
    let notes: Vec<(bool, &str)> = imported.notes.iter().map(|n| (n.broken, &n.text[..])).collect();
    assert_eq!(notes.len(), 3, "{notes:?}");
    assert!(notes.iter().any(|(broken, t)| *broken
        && t.starts_with("a BarrelShifter (one that shifts either way) has no part here")));
    assert!(notes.iter().any(|(broken, t)| *broken && t.contains("gone") && t.contains("not found")));
    let left_out = "its test \"t\" was not imported: \"other\" in it is no port, probe or LED here";
    assert!(notes.contains(&(false, left_out)), "{notes:?}");
    let [PartKind::Subcircuit { ports, .. }] = &kinds(&circuit)[..] else { panic!("{:?}", kinds(&circuit)) };
    let ports: Vec<_> = ports.iter().map(|p| (&p.name[..], p.width, p.dir)).collect();
    use dls_format::PortDir::{In, Out};
    assert_eq!(ports, [("in", 4, In), ("shift", 4, In), ("out", 4, Out)]);
}

/// Only a program in it could keep such a circuit from going on for ever.
#[test]
fn a_circuit_that_uses_itself() {
    let dig = Dig::new().part("main.dig", (0, 0), &[]).input("a", "1", (0, 0));
    let (imported, circuit) = bring("itself", &[("main.dig", dig.xml())]);
    assert!(imported.notes.iter().any(|n| n.broken && n.text.contains("contains itself")));
    circuit.netlist().unwrap();
}

#[test]
fn clocks() {
    let clock = |settings: &[(&str, &str)]| {
        Dig::new().part("Clock", (0, 0), settings).part("Out", (5, 0), &[("Label", "o")]).wire((0, 0), (5, 0))
    };
    let own = clean("own_clock", &clock(&[("Label", "C"), ("runRealTime", "true"), ("Frequency", "50")]));
    let PartKind::Clock { frequency, .. } = &own.parts["C"].kind else { panic!() };
    assert_eq!(frequency.as_deref(), Some("50Hz"));

    // Digital waits for its parts however fast a clock is.
    let fast = clock(&[("Label", "C"), ("runRealTime", "true"), ("Frequency", "2147483647")]);
    let (imported, fast) = bring("fast_clock", &[("main.dig", fast.xml())]);
    let PartKind::Clock { frequency, .. } = &fast.parts["C"].kind else { panic!() };
    assert_eq!(frequency.as_deref(), Some("1000000Hz"));
    assert!(!imported.notes[0].broken && imported.notes[0].text.contains("runs at 1MHz here"));

    let (imported, by_hand) = bring("hand_clock", &[("main.dig", clock(&[("Label", "C")]).xml())]);
    assert!(matches!(by_hand.parts["C"].kind, PartKind::Port { .. }));
    assert!(!imported.notes[0].broken && imported.notes[0].text.contains("worked by hand"));
}

/// A value that occurs twice is written once, and texts may come with
/// translations.
#[test]
fn as_it_is_written() {
    let text = r#"<?xml version="1.0" encoding="utf-8"?>
<circuit>
  <version>1</version>
  <attributes>
    <entry><string>Description</string><string>Turns it round.{{de Dreht es um.}}</string></entry>
  </attributes>
  <visualElements>
    <visualElement>
      <elementName>In</elementName>
      <elementAttributes>
        <entry><string>Label</string><string>in &amp; on</string></entry>
        <entry><string>Bits</string><int>4</int></entry>
      </elementAttributes>
      <pos x="0" y="0"/>
    </visualElement>
    <visualElement>
      <elementName>Not</elementName>
      <elementAttributes>
        <entry><string>Bits</string><int>4</int></entry>
      </elementAttributes>
      <pos x="100" y="0"/>
    </visualElement>
    <visualElement>
      <elementName>Out</elementName>
      <elementAttributes reference="../../visualElement/elementAttributes"/>
      <pos x="200" y="0"/>
    </visualElement>
    <visualElement>
      <elementName>Text</elementName>
      <elementAttributes>
        <entry><string>Description</string><string>A note</string></entry>
      </elementAttributes>
      <pos x="0" y="-100"/>
    </visualElement>
  </visualElements>
  <wires>
    <wire><p1 x="0" y="0"/><p2 x="100" y="0"/></wire>
    <wire><p1 x="140" y="0"/><p2 x="200" y="0"/></wire>
  </wires>
</circuit>"#;
    let (imported, circuit) = bring("written", &[("main.dig", text.into())]);
    assert_eq!(imported.notes, []);
    assert_eq!(circuit.description, "Turns it round.");
    table(&circuit, "in_on", "in_on_2", &["0x3 | 0xC"]);
    assert!(
        matches!(&circuit.drawings[..], [d] if matches!(&d.shape, Shape::Text { text, .. } if text == "A note"))
    );
}

/// Parts of ours that are larger than Digital's are moved apart.
#[test]
fn parts_do_not_overlap() {
    let mut dig = Dig::new().setting("Label", "row");
    for i in 0..5 {
        dig = dig.part("Counter", (i * 4, 0), &[("Bits", "16")]);
    }
    let circuit = clean("row", &dig);
    let mut boxes: Vec<(i32, i32)> = circuit
        .parts
        .values()
        .map(|p| {
            let symbol = dls_format::symbol::symbol_of(p);
            let x = p.pos.unwrap().0;
            (x, x + symbol.size.x)
        })
        .collect();
    boxes.sort();
    assert_eq!(boxes.len(), 5);
    assert!(boxes.windows(2).all(|w| w[0].1 <= w[1].0), "{boxes:?}");
}

#[test]
fn files_that_are_no_circuits() {
    let dir = scratch("wrong");
    let of = |name: &str, text: &str| {
        let path = dir.join(name);
        std::fs::write(&path, text).unwrap();
        import(&path, &[]).unwrap_err()
    };
    assert!(matches!(of("a.dig", "no xml"), ImportError::Format { .. }));
    assert!(matches!(of("b.dig", "<project/>"), ImportError::Format { .. }));
    assert!(matches!(of("c.txt", "<circuit/>"), ImportError::Unknown(_)));
    assert!(matches!(import(&dir.join("d.dig"), &[]), Err(ImportError::Io { .. })));
}

/// A test comes along, with its loops worked out, and works a clock that
/// runs by itself.
#[test]
fn tests_come_along() {
    let counts = "n en C clr full # their order does not matter\n0 X 0 0 0\nrepeat(4) (n+1) 1 C 0 X\n4 0 C 0 0\n0 1 C 1 0";
    let dig = {
        Dig::new()
            .part("Clock", (-9, 1), &[("Label", "C"), ("runRealTime", "true")])
            .wire((-9, 1), (0, 1))
            .part("Counter", (0, 0), &[("Bits", "4")])
            .input("en", "1", (0, 0))
            .input("clr", "1", (0, 2))
            .output("n", "4", (3, 0))
            .part("LED", (3, 1), &[("Label", "full")])
            .part("Testcase", (0, 30), &[("Label", "counts"), ("Testdata", counts)])
    };
    let (imported, circuit) = bring("tests", &[("main.dig", dig.xml())]);
    assert_eq!(imported.notes, []);
    let [TestCase::Table { name, inputs, outputs, rows }] = &circuit.tests[..] else { panic!() };
    assert_eq!(
        (&name[..], inputs.join(" "), outputs.join(" ")),
        ("counts", "en C clr".into(), "n full".into())
    );
    let expected = [
        "0 0 0 | 0 0",
        "1 0 0 | 0 0",
        "1 C 0 | 1 -",
        "1 C 0 | 2 -",
        "1 C 0 | 3 -",
        "1 C 0 | 4 -",
        "0 C 0 | 4 0",
        "1 C 1 | 0 0",
    ];
    assert_eq!(rows[..], expected);
    let reports = circuit.run_tests();
    assert!(reports[0].passed(), "{}", reports[0]);
}

/// A pin that is driven from both sides is set, and read as `_out`.
#[test]
fn a_port_that_goes_both_ways() {
    let test = "en io io_out\n1 z 5\n0 9 9\n0 z z";
    let dig = Dig::new()
        .part("Driver", (0, 0), &[("Bits", "4")])
        .part("Const", (-1, 0), &[("Value", "5"), ("Bits", "4")])
        .input("en", "1", (0, -1))
        .part("In", (9, 0), &[("Label", "io"), ("Bits", "4"), ("isHighZ", "true")])
        .wire((1, 0), (9, 0))
        .part("Testcase", (0, 30), &[("Testdata", test)]);
    let (_, circuit) = bring("both_ways", &[("main.dig", dig.xml())]);
    let reports = circuit.run_tests();
    assert!(reports.len() == 1 && reports[0].passed(), "{reports:?}\n{}", circuit.to_ron());
}

/// Inputs that a test does not name are at their defaults in it.
#[test]
fn inputs_left_out_of_a_test() {
    let dig = Dig::new()
        .part("And", (0, 0), &[])
        .input("a", "1", (0, 0))
        .part("In", (-9, 2), &[("Label", "b"), ("InDefault", "1")])
        .wire((-9, 2), (0, 2))
        .output("y", "1", (3, 1))
        .part("Testcase", (0, 30), &[("Testdata", "a y\n0 0\n1 1")]);
    let (imported, circuit) = bring("defaults", &[("main.dig", dig.xml())]);
    assert!(imported.notes.len() == 1 && imported.notes[0].text.ends_with("do here: b"));
    let report = &circuit.run_tests()[0];
    assert!(report.passed(), "{report}");
}
