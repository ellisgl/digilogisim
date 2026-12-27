//! Imports circuits drawn here as Logisim and Logisim-evolution would save
//! them, and runs what comes of them.

use std::fmt::Write;

use dls_format::{CircuitFile, PartKind, Shape};
use dls_import::{ImportError, import};

mod common;

use common::{bring, kinds, scratch, script, table};

type Settings<'a> = &'a [(&'a str, &'a str)];

/// A circuit. Places are in units of Logisim's, whose grid is of 10. Its
/// wires go straight from one end to the other, across if need be.
#[derive(Default)]
struct Circ {
    name: String,
    inside: String,
}

fn settings(list: Settings<'_>) -> String {
    list.iter().fold(String::new(), |mut text, (name, value)| {
        if value.contains('\n') {
            write!(text, "<a name=\"{name}\">{value}</a>").unwrap();
        } else {
            write!(text, "<a name=\"{name}\" val=\"{value}\"/>").unwrap();
        }
        text
    })
}

impl Circ {
    fn new(name: &str) -> Circ {
        Circ { name: name.into(), inside: String::new() }
    }

    fn raw(mut self, text: &str) -> Circ {
        self.inside += text;
        self
    }

    /// A component of the library called `lib`; none for a circuit of the
    /// same file.
    fn part(self, lib: &str, kind: &str, at: (i32, i32), list: Settings<'_>) -> Circ {
        let lib = if lib.is_empty() { String::new() } else { format!("lib=\"{lib}\" ") };
        let text =
            format!("<comp {lib}loc=\"({},{})\" name=\"{kind}\">{}</comp>", at.0, at.1, settings(list));
        self.raw(&text)
    }

    fn wire(self, a: (i32, i32), b: (i32, i32)) -> Circ {
        self.raw(&format!("<wire from=\"({},{})\" to=\"({},{})\"/>", a.0, a.1, b.0, b.1))
    }

    /// An input well to the left of `to`, wired to it.
    fn input(self, name: &str, width: &str, to: (i32, i32)) -> Circ {
        let at = (to.0 - 900, 7 * to.1 + 3 * to.0 + 400);
        self.part("0", "Pin", at, &[("label", name), ("width", width), ("tristate", "false")]).wire(at, to)
    }

    /// An output well to the right of `from`, wired to it.
    fn output(self, name: &str, width: &str, from: (i32, i32)) -> Circ {
        let at = (from.0 + 900, 7 * from.1 + 3 * from.0 + 400);
        let list = [("label", name), ("width", width), ("output", "true"), ("facing", "west")];
        self.part("0", "Pin", at, &list).wire(from, at)
    }
}

/// A project written by a version of Logisim. `libraries` are the
/// descriptions of more than the usual ones, called `x0`, `x1`...
fn project(version: &str, libraries: &[&str], circuits: &[Circ]) -> String {
    let mut text = format!("<?xml version=\"1.0\"?>\n<project source=\"{version}\" version=\"1.0\">");
    for (i, name) in ["Wiring", "Gates", "Plexers", "Arithmetic", "Memory", "I/O", "Base"].iter().enumerate()
    {
        write!(text, "<lib desc=\"#{name}\" name=\"{i}\"/>").unwrap();
    }
    for (i, desc) in libraries.iter().enumerate() {
        write!(text, "<lib desc=\"{desc}\" name=\"x{i}\"/>").unwrap();
    }
    write!(text, "<main name=\"{}\"/>", circuits[0].name).unwrap();
    for c in circuits {
        write!(text, "<circuit name=\"{}\">{}</circuit>", c.name, c.inside).unwrap();
    }
    text + "</project>"
}

const ORIGINAL: &str = "2.7.1";
const EVOLUTION: &str = "3.9.0";
/// Logisim-evolution before it was drawn anew.
const EARLY: &str = "2.15.0";

/// Imports one circuit that nothing has to be said about.
fn clean(test: &str, version: &str, circuit: Circ) -> CircuitFile {
    let (imported, circuit) = bring(test, &[("p.circ", project(version, &[], &[circuit]))]);
    assert_eq!(imported.notes, [], "{test}");
    circuit
}

fn main() -> Circ {
    Circ::new("main")
}

#[test]
fn gates_facing_every_way() {
    // The output is at its place; the first input is the upper or left one.
    let ways = [
        ("east", [(-50, -20), (-50, 0), (-50, 20)]),
        ("south", [(-20, -50), (0, -50), (20, -50)]),
        ("west", [(50, -20), (50, 0), (50, 20)]),
        ("north", [(-20, 50), (0, 50), (20, 50)]),
    ];
    for (facing, at) in ways {
        // Only the first is inverted, a square further out.
        let mut first = at[0];
        match facing {
            "east" => first.0 -= 10,
            "south" => first.1 -= 10,
            "west" => first.0 += 10,
            _ => first.1 += 10,
        }
        let list = [("facing", facing), ("inputs", "3"), ("negate0", "true"), ("size", "50")];
        let circuit = main()
            .part("1", "AND Gate", (0, 0), &list)
            .input("a", "1", first)
            .input("b", "1", at[1])
            .input("c", "1", at[2])
            .output("y", "1", (0, 0));
        let circuit = clean(&format!("gate_{facing}"), EVOLUTION, circuit);
        table(&circuit, "a b c", "y", &["0 1 1 | 1", "1 1 1 | 0", "0 0 1 | 0", "0 1 0 | 0"]);
    }
}

/// A gate, its size and number of inputs, what it gives when all are 1, and
/// where they are.
type Look<'a> = (&'a str, &'a str, &'a str, &'a str, &'a [(i32, i32)]);

#[test]
fn gate_shapes() {
    // How far apart the inputs are goes by the size and the number.
    #[rustfmt::skip]
    let shapes: [Look; 8] = [
        ("AND Gate", "30", "2", "1", &[(-30, -10), (-30, 10)]),
        ("NAND Gate", "50", "2", "0", &[(-60, -20), (-60, 20)]),
        ("AND Gate", "70", "3", "1", &[(-70, -30), (-70, 0), (-70, 30)]),
        ("AND Gate", "50", "4", "1", &[(-50, -20), (-50, -10), (-50, 10), (-50, 20)]),
        ("AND Gate", "70", "4", "1", &[(-70, -30), (-70, -10), (-70, 10), (-70, 30)]),
        ("NAND Gate", "50", "5", "0", &[(-60, -20), (-60, -10), (-60, 0), (-60, 10), (-60, 20)]),
        ("AND Gate", "30", "6", "1", &[(-30, -30), (-30, -20), (-30, -10), (-30, 10), (-30, 20), (-30, 30)]),
        ("XNOR Gate", "50", "2", "1", &[(-70, -20), (-70, 20)]),
    ];
    for (n, (kind, size, inputs, all, at)) in shapes.into_iter().enumerate() {
        let list = [("size", size), ("inputs", inputs)];
        let mut circuit = main().part("1", kind, (0, 0), &list).output("y", "1", (0, 0));
        let mut names = String::new();
        for (i, at) in at.iter().enumerate() {
            circuit = circuit.input(&format!("i{i}"), "1", *at);
            names += &format!("i{i} ");
        }
        let circuit = clean(&format!("shape_{n}"), ORIGINAL, circuit);
        let ones = "1 ".repeat(at.len());
        table(&circuit, &names, "y", &[&format!("{ones}| {all}")]);
        let one = ones.replacen('1', "0", 1);
        table(&circuit, &names, "y", &[&format!("{one}| {}", if all == "1" { 0 } else { 1 })]);
    }
}

#[test]
fn gates_leave_out_open_inputs() {
    // It has five inputs unless it says otherwise.
    let open = main()
        .part("1", "AND Gate", (0, 0), &[])
        .input("a", "1", (-50, -20))
        .input("b", "1", (-50, 20))
        .output("y", "1", (0, 0));
    let open = clean("open", ORIGINAL, open);
    table(&open, "a b", "y", &["1 1 | 1", "1 0 | 0"]);
    assert!(matches!(kinds(&open)[..], [PartKind::And { inputs: 2, width: 1 }]));
}

#[test]
fn xor_of_several() {
    let xor = |list: Settings<'_>, kind: &str, x: i32| {
        main()
            .part("1", kind, (0, 0), &[&[("inputs", "3"), ("width", "2")], list].concat())
            .input("a", "2", (x, -20))
            .input("b", "2", (x, 0))
            .input("c", "2", (x, 20))
            .output("y", "2", (0, 0))
    };
    let rows = ["0 0 0 | 0", "1 2 0 | 3", "1 1 0 | 0", "1 1 1 | 0", "3 1 1 | 2"];
    table(&clean("xor_one", EVOLUTION, xor(&[], "XOR Gate", -60)), "a b c", "y", &rows);
    let rows = ["0 0 0 | 3", "1 2 0 | 0", "1 1 1 | 3"];
    table(&clean("xnor_one", EVOLUTION, xor(&[], "XNOR Gate", -70)), "a b c", "y", &rows);
    let rows = ["0 0 0 | 0", "1 1 0 | 0", "1 1 1 | 1"];
    table(&clean("xor_odd", EVOLUTION, xor(&[("xor", "odd")], "XOR Gate", -60)), "a b c", "y", &rows);
    table(&clean("parity", EVOLUTION, xor(&[], "Odd Parity", -60)), "a b c", "y", &rows);
}

#[test]
fn open_outputs() {
    // Two gates that only pull down, and a resistor that pulls up.
    let gate = [("inputs", "2"), ("size", "30"), ("out", "0Z")];
    let wired = main()
        .part("1", "AND Gate", (0, 0), &gate)
        .part("1", "AND Gate", (0, 100), &gate)
        .wire((0, 0), (0, 100))
        .part("0", "Pull Resistor", (0, 100), &[("pull", "1"), ("facing", "north")])
        .input("a", "1", (-30, -10))
        .input("b", "1", (-30, 10))
        .input("c", "1", (-30, 90))
        .input("d", "1", (-30, 110))
        .output("y", "1", (0, 0));
    let wired = clean("wired_and", EVOLUTION, wired);
    table(&wired, "a b c d", "y", &["1 1 1 1 | 1", "1 1 0 1 | 0", "0 1 1 1 | 0"]);

    // The resistor is as wide as what it is on.
    let bus = main()
        .part("1", "Controlled Buffer", (0, 0), &[("width", "8")])
        .part("0", "Pull Resistor", (0, 0), &[])
        .input("in", "8", (-20, 0))
        .input("en", "1", (-10, 10))
        .output("y", "8", (0, 0));
    table(&clean("pulled_bus", ORIGINAL, bus), "in en", "y", &["0xA5 1 | 0xA5", "0xA5 0 | 0"]);
}

/// They let through only one way, and the newer one only the value that a
/// real one does well.
#[test]
fn transistors() {
    let one = |list: Settings<'_>, width: &str, gate: (i32, i32)| {
        main()
            .part("0", "Transistor", (0, 0), &[&[("width", width)], list].concat())
            .input("in", width, (-40, 0))
            .input("gate", "1", gate)
            .output("y", width, (0, 0))
    };
    let n = one(&[("type", "n")], "4", (-20, -20));
    table(&clean("nmos", ORIGINAL, n), "in gate", "y", &["9 1 | 9", "9 0 | Z"]);
    let p = one(&[("gate", "br")], "4", (-20, 20));
    table(&clean("pmos", ORIGINAL, p), "in gate", "y", &["9 0 | 9", "9 1 | Z"]);
    let n = one(&[("type", "n"), ("selloc", "bl")], "1", (-20, 20));
    table(&clean("nmos_new", EVOLUTION, n), "in gate", "y", &["0 1 | 0", "1 1 | Z", "0 0 | Z", "1 0 | Z"]);
    let p = one(&[], "1", (-20, -20));
    table(&clean("pmos_new", EVOLUTION, p), "in gate", "y", &["0 0 | Z", "1 0 | 1", "0 1 | Z", "1 1 | Z"]);

    let p = one(&[], "4", (-20, -20));
    table(&clean("pmos_early", EARLY, p), "in gate", "y", &["9 0 | 9", "9 1 | Z"]);

    // Turned, the gate stays at the top, or for one that is upright, at
    // the left in the old and at the right in the new.
    for (version, facing, input, gate) in [
        (ORIGINAL, "west", (40, 0), (20, -20)),
        (ORIGINAL, "north", (0, 40), (-20, 20)),
        (ORIGINAL, "south", (0, -40), (-20, -20)),
        (EVOLUTION, "west", (40, 0), (20, -20)),
        (EVOLUTION, "north", (0, 40), (20, 20)),
        (EVOLUTION, "south", (0, -40), (20, -20)),
    ] {
        let gates = main()
            .part("0", "Transmission Gate", (0, 0), &[("facing", facing)])
            .input("in", "1", input)
            .input("p", "1", gate)
            .input("n", "1", if facing == "west" { (gate.0, -gate.1) } else { (-gate.0, gate.1) })
            .output("y", "1", (0, 0));
        let name = format!("pass_{version}_{facing}");
        table(&clean(&name, version, gates), "in p n", "y", &["1 0 1 | 1", "0 0 1 | 0", "1 1 0 | Z"]);
    }
}

#[test]
fn wires_join_at_their_ends() {
    // An end or a pin in the middle of a wire is on it; wires that cross
    // are not joined.
    let wires = main()
        .part("0", "Pin", (0, 0), &[("label", "a")])
        .part("0", "Pin", (20, -20), &[("label", "b"), ("facing", "south")])
        .wire((0, 0), (100, 0))
        .wire((20, -20), (20, 100))
        .wire((50, 0), (50, 200))
        .part("0", "Pin", (50, 200), &[("label", "x"), ("output", "true"), ("facing", "north")])
        .part("0", "Pin", (80, 0), &[("label", "y"), ("output", "true"), ("facing", "west")])
        .part("0", "Pin", (20, 60), &[("label", "z"), ("output", "true"), ("facing", "west")]);
    let wires = clean("wires", ORIGINAL, wires);
    table(&wires, "a b", "x y z", &["0 1 | 0 0 1", "1 0 | 1 1 0"]);
}

#[test]
fn splitters() {
    // The first end is the uppermost or, facing south, the rightmost.
    let split = |list: Settings<'_>, ends: &[(&str, &str, (i32, i32))]| {
        let mut c = main().part("0", "Splitter", (0, 0), list).input("in", "8", (0, 0));
        for (name, width, at) in ends {
            c = c.output(name, width, *at);
        }
        c
    };
    let halves = [("incoming", "8"), ("bit1", "0"), ("bit2", "0"), ("bit3", "0")];
    let halves = [&halves[..], &[("bit4", "1"), ("bit5", "1"), ("bit6", "1"), ("bit7", "1")]].concat();
    let ways = [
        ("east", "left", (20, -20), (20, -10)),
        ("east", "right", (20, 10), (20, 20)),
        ("east", "center", (20, -10), (20, 0)),
        ("west", "left", (-20, 10), (-20, 20)),
        ("west", "right", (-20, -20), (-20, -10)),
        ("south", "left", (20, 20), (10, 20)),
        ("south", "right", (-10, 20), (-20, 20)),
        ("north", "left", (-10, -20), (-20, -20)),
        ("north", "right", (20, -20), (10, -20)),
    ];
    for (facing, appear, low, high) in ways {
        let list = [&halves[..], &[("facing", facing), ("appear", appear)]].concat();
        let circuit = split(&list, &[("low", "4", low), ("high", "4", high)]);
        let circuit = clean(&format!("split_{facing}_{appear}"), EVOLUTION, circuit);
        table(&circuit, "in", "low high", &["0xA5 | 0x5 0xA"]);
        assert!(matches!(kinds(&circuit)[..], [PartKind::Tap { .. }]), "one bus tap");
    }

    // An end may take bits from here and there, and some go nowhere.
    let list = [("incoming", "8"), ("bit1", "none"), ("bit2", "0"), ("bit3", "1"), ("bit4", "0")];
    let list = [&list[..], &[("bit5", "1"), ("bit6", "none"), ("bit7", "1")]].concat();
    let mixed = split(&list, &[("a", "3", (20, -20)), ("b", "3", (20, -10))]);
    let mixed = clean("split_mixed", ORIGINAL, mixed);
    table(&mixed, "in", "a b", &["0b00010101 | 7 0", "0b10101000 | 0 7", "0b10110100 | 6 6", "0x42 | 0 0"]);

    // An end without bits is as good as none: what it touches, here what
    // enables a multiplexer, is not connected.
    let list = [("facing", "north"), ("incoming", "3"), ("fanout", "3"), ("bit1", "2")];
    let picks = main()
        .part("0", "Splitter", (0, 0), &list)
        .input("s", "3", (0, 0))
        .output("low", "1", (-10, -20))
        .part("2", "Multiplexer", (-10, -40), &[("select", "2")])
        .input("a", "1", (-50, -60))
        .input("b", "1", (-50, -50))
        .input("c", "1", (-50, -40))
        .input("d", "1", (-50, -30))
        .output("y", "1", (-10, -40));
    let picks = clean("split_none", ORIGINAL, picks);
    table(
        &picks,
        "s a b c d",
        "low y",
        &["0 1 0 0 0 | 0 1", "3 0 1 0 0 | 1 1", "4 0 0 1 0 | 0 1", "7 1 1 1 0 | 1 0"],
    );

    // The other way: the ends drive the bus.
    let join = main()
        .part("0", "Splitter", (0, 0), &[("facing", "west"), ("incoming", "2")])
        .input("a", "1", (-20, 10))
        .input("b", "1", (-20, 20))
        .output("y", "2", (0, 0));
    table(&clean("join", ORIGINAL, join), "a b", "y", &["1 0 | 1", "0 1 | 2"]);
}

#[test]
fn tunnels_and_constants() {
    let tunnels = main()
        .input("a", "4", (0, 0))
        .part("0", "Tunnel", (0, 0), &[("label", "bus"), ("width", "4")])
        .part("0", "Tunnel", (200, 0), &[("label", "bus"), ("width", "4"), ("facing", "east")])
        .part("0", "Constant", (160, 20), &[("width", "4"), ("value", "0x3")])
        .part("3", "Adder", (240, 10), &[("width", "4")])
        .wire((160, 20), (200, 20))
        .part("0", "Power", (300, 0), &[("width", "4")])
        .part("0", "Ground", (400, 0), &[])
        .output("sum", "4", (240, 10))
        .output("ones", "4", (300, 0))
        .output("zero", "1", (400, 0));
    let tunnels = clean("tunnels", ORIGINAL, tunnels);
    table(&tunnels, "a", "sum ones zero", &["5 | 8 0xF 0", "0xF | 2 0xF 0"]);
}

#[test]
fn arithmetic() {
    let two = |kind: &str, list: Settings<'_>| {
        main().part("3", kind, (0, 0), list).input("a", "4", (-40, -10)).input("b", "4", (-40, 10))
    };
    let four = [("width", "4")];
    let sub = two("Subtractor", &four).input("bi", "1", (-20, -20)).output("y", "4", (0, 0)).output(
        "bo",
        "1",
        (-20, 20),
    );
    let rows = ["7 2 0 | 5 0", "2 7 0 | 0xB 1", "7 2 1 | 4 0", "3 3 1 | 0xF 1"];
    table(&clean("sub", ORIGINAL, sub), "a b bi", "y bo", &rows);
    let sub = two("Subtractor", &four).output("y", "4", (0, 0));
    table(&clean("sub_plain", ORIGINAL, sub), "a b", "y", &["7 2 | 5", "2 7 | 0xB"]);

    let compare = |list: Settings<'_>| {
        two("Comparator", list).output("gt", "1", (0, -10)).output("eq", "1", (0, 0)).output(
            "lt",
            "1",
            (0, 10),
        )
    };
    let signed = clean("cmp_signed", ORIGINAL, compare(&four));
    table(&signed, "a b", "gt eq lt", &["0xF 1 | 0 0 1", "1 0xF | 1 0 0", "9 9 | 0 1 0"]);
    let unsigned = compare(&[("width", "4"), ("mode", "unsigned")]);
    table(&clean("cmp", ORIGINAL, unsigned), "a b", "gt eq lt", &["0xF 1 | 1 0 0"]);

    let negate = main().part("3", "Negator", (0, 0), &[("width", "4")]).input("a", "4", (-40, 0)).output(
        "y",
        "4",
        (0, 0),
    );
    table(&clean("negate", ORIGINAL, negate), "a", "y", &["1 | 0xF", "0 | 0"]);

    let extend = |list: Settings<'_>, to: &str| {
        main()
            .part("0", "Bit Extender", (0, 0), &[&[("in_width", "4"), ("out_width", to)], list].concat())
            .input("a", "4", (-40, 0))
            .output("y", to, (0, 0))
    };
    let rows = ["0x9 | 0xF9", "0x5 | 0x05"];
    table(&clean("extend", ORIGINAL, extend(&[("type", "sign")], "8")), "a", "y", &rows);
    // What it is unless the file says differs between the two.
    table(&clean("extend_new", EVOLUTION, extend(&[], "8")), "a", "y", &rows);
    table(&clean("extend_old", ORIGINAL, extend(&[], "8")), "a", "y", &["0x9 | 0x09"]);
    let zeros = extend(&[("type", "zero")], "8");
    table(&clean("extend_zero", ORIGINAL, zeros), "a", "y", &["0x9 | 0x09"]);
    let given = extend(&[("type", "input")], "8").input("fill", "1", (-20, -20));
    table(&clean("extend_in", ORIGINAL, given), "a fill", "y", &["9 0 | 0x09", "9 1 | 0xF9"]);
    table(&clean("cut", ORIGINAL, extend(&[], "2")), "a", "y", &["0xE | 2"]);
}

#[test]
fn plexers() {
    let mux = |list: Settings<'_>| {
        main()
            .part("2", "Multiplexer", (0, 0), &[&[("width", "4")], list].concat())
            .input("a", "4", (-30, -10))
            .input("b", "4", (-30, 10))
            .output("y", "4", (0, 0))
    };
    let plain = mux(&[("enable", "false")]).input("s", "1", (-20, 20));
    table(&clean("mux", ORIGINAL, plain), "a b s", "y", &["3 5 0 | 3", "3 5 1 | 5"]);
    let above = mux(&[("enable", "false"), ("selloc", "tr")]).input("s", "1", (-20, -20));
    table(&clean("mux_above", EVOLUTION, above), "a b s", "y", &["3 5 1 | 5"]);
    let floats = mux(&[]).input("s", "1", (-20, 20)).input("en", "1", (-10, 20));
    table(&clean("mux_open", ORIGINAL, floats), "a b s en", "y", &["3 5 1 1 | 5", "3 5 1 0 | Z"]);
    let zero = mux(&[("enable", "true")]).input("s", "1", (-20, 20)).input("en", "1", (-10, 20));
    table(&clean("mux_zero", EVOLUTION, zero), "a b s en", "y", &["3 5 1 1 | 5", "3 5 1 0 | 0"]);

    // Four ways, facing south.
    let mut four = main()
        .part("2", "Multiplexer", (0, 0), &[("facing", "south"), ("select", "2"), ("enable", "false")])
        .input("s", "2", (-20, -20))
        .output("y", "1", (0, 0));
    for i in 0..4 {
        four = four.input(&format!("i{i}"), "1", (10 * i - 20, -40));
    }
    let rows = ["1 0 0 0 0 | 1", "0 1 0 0 1 | 1", "0 0 1 0 2 | 1", "0 0 0 1 3 | 1", "1 1 1 0 3 | 0"];
    table(&clean("mux_south", ORIGINAL, four), "i0 i1 i2 i3 s", "y", &rows);

    let demux = main()
        .part("2", "Demultiplexer", (0, 0), &[("width", "4"), ("enable", "false")])
        .input("d", "4", (0, 0))
        .input("s", "1", (20, 20))
        .output("a", "4", (30, -10))
        .output("b", "4", (30, 10));
    table(&clean("demux", ORIGINAL, demux), "d s", "a b", &["9 0 | 9 0", "9 1 | 0 9"]);

    let decoder = |list: Settings<'_>| {
        let mut c = main().part("2", "Decoder", (0, 0), &[&[("select", "2")], list].concat());
        for i in 0..4 {
            c = c.output(&format!("o{i}"), "1", (20, 10 * i - 40));
        }
        c.input("s", "2", (0, 0))
    };
    let rows = ["0 | 1 0 0 0", "2 | 0 0 1 0"];
    table(&clean("decoder", ORIGINAL, decoder(&[])), "s", "o0 o1 o2 o3", &rows);
    let enabled = decoder(&[]).input("en", "1", (-10, 0));
    let rows = ["2 1 | 0 0 1 0", "2 0 | 0 0 0 0"];
    table(&clean("decoder_en", EVOLUTION, enabled), "s en", "o0 o1 o2 o3", &rows);
    let open = decoder(&[("tristate", "true")]);
    table(&clean("decoder_open", ORIGINAL, open), "s", "o0 o1 o2 o3", &["1 | Z 1 Z Z"]);

    let mut encoder = main()
        .part("2", "Priority Encoder", (0, 0), &[("select", "2")])
        .input("en", "1", (-20, 30))
        .output("n", "2", (0, 0))
        .output("any", "1", (0, 10))
        .output("none", "1", (-20, -20));
    for i in 0..4 {
        encoder = encoder.input(&format!("i{i}"), "1", (-40, 10 * i - 10));
    }
    let rows = ["1 1 1 0 0 | 1 1 0", "1 0 1 0 1 | 3 1 0", "1 0 0 0 0 | - 0 1", "0 1 0 0 0 | 0 0 0"];
    table(&clean("encoder", EVOLUTION, encoder), "en i0 i1 i2 i3", "n any none", &rows);

    // Three groups of three bits, the last with only two.
    let bits = main()
        .part("2", "BitSelector", (0, 0), &[("group", "3")])
        .input("d", "8", (-30, 0))
        .input("s", "2", (-10, 10))
        .output("y", "3", (0, 0));
    let rows = ["0b10110101 0 | 5", "0b10110101 1 | 6", "0b10110101 2 | 2", "0xFF 3 | 0"];
    table(&clean("bits", ORIGINAL, bits), "d s", "y", &rows);
}

#[test]
fn products_and_quotients() {
    let two = |kind: &str, list: Settings<'_>| {
        main()
            .part("3", kind, (0, 0), &[&[("width", "4")], list].concat())
            .input("a", "4", (-40, -10))
            .input("b", "4", (-40, 10))
            .output("y", "4", (0, 0))
            .output("more", "4", (-20, 20))
    };
    let signed = [("mode", "twosComplement")];
    let mul = clean("mul", ORIGINAL, two("Multiplier", &[]).input("add", "4", (-20, -20)));
    table(&mul, "a b add", "y more", &["7 5 0 | 3 2", "15 15 15 | 0 15"]);
    assert!(matches!(kinds(&mul)[..], [PartKind::Multiplier { width: 4, signed: false }]));
    let mul = clean("mul_signed", EVOLUTION, two("Multiplier", &signed));
    table(&mul, "a b", "y more", &["0xE 3 | 0xA 0xF", "0xE 0xF | 2 0"]);

    let div = clean("div", ORIGINAL, two("Divider", &[]).input("up", "4", (-20, -20)));
    table(&div, "up a b", "y more", &["0 13 4 | 3 1", "2 3 5 | 7 0", "0 9 0 | 9 0"]);
    let div = clean("div_signed", EVOLUTION, two("Divider", &signed));
    table(&div, "a b", "y more", &["0xD 2 | 0xF 0xF", "7 0xE | 0xD 1"]);

    let shift = |list: Settings<'_>| {
        main()
            .part("3", "Shifter", (0, 0), &[&[("width", "6")], list].concat())
            .input("a", "6", (-40, -10))
            .input("by", "3", (-40, 10))
            .output("y", "6", (0, 0))
    };
    for (kind, by_2, by_7) in [
        ("ll", "0b100100", "0"),
        ("lr", "0b001010", "0"),
        ("ar", "0b111010", "0b111111"),
        ("rl", "0b100110", "0b010011"),
        ("rr", "0b011010", "0b110100"),
    ] {
        let circuit = clean(&format!("shift_{kind}"), ORIGINAL, shift(&[("shift", kind)]));
        table(&circuit, "a by", "y", &[&format!("0b101001 2 | {by_2}"), &format!("0b101001 7 | {by_7}")]);
    }
}

#[test]
fn flip_flops() {
    let d = |list: Settings<'_>| {
        main()
            .part("4", "D Flip-Flop", (0, 0), list)
            .input("D", "1", (-40, 20))
            .input("C", "1", (-40, 0))
            .output("Q", "1", (0, 0))
            .output("nQ", "1", (0, 20))
    };
    let plain = clean("dff", ORIGINAL, d(&[]));
    script(&plain, "Q?0 nQ?1 D=1 Q?0 ^C Q?1 nQ?0 D=0 Q?1 ^C Q?0");
    assert!(matches!(kinds(&plain)[..], [PartKind::DFlipFlop { .. }]));
    let falling = clean("dff_falling", ORIGINAL, d(&[("trigger", "falling")]));
    script(&falling, "C=1 D=1 Q?0 C=0 Q?1 D=0 C=1 Q?1 C=0 Q?0");
    let full = d(&[]).input("clr", "1", (-10, 30)).input("en", "1", (-20, 30)).input("set", "1", (-30, 30));
    let full = clean("dff_full", ORIGINAL, full);
    script(&full, "set=1 Q?1 set=0 Q?1 clr=1 Q?0 clr=0 D=1 ^C Q?0 en=1 ^C Q?1 en=0 D=0 ^C Q?1");

    // One that follows its input while the clock is 1.
    let latch = d(&[("trigger", "high")]).input("clr", "1", (-10, 30));
    let latch = clean("latch", ORIGINAL, latch);
    script(
        &latch,
        "Q?0 D=1 Q?0 C=1 Q?1 D=0 Q?0 D=1 C=0 Q?1 D=0 Q?1 clr=1 Q?0 clr=0 Q?0 D=1 C=1 Q?1 clr=1 Q?0",
    );

    // As Logisim-evolution draws them.
    let new = main()
        .part("4", "J-K Flip-Flop", (0, 0), &[("appearance", "logisim_evolution")])
        .input("J", "1", (-10, 10))
        .input("K", "1", (-10, 30))
        .input("C", "1", (-10, 50))
        .input("clr", "1", (20, 60))
        .output("Q", "1", (50, 10))
        .output("nQ", "1", (50, 50));
    let new = clean("jk", EVOLUTION, new);
    script(&new, "Q?0 J=1 ^C Q?1 K=1 ^C Q?0 ^C Q?1 clr=1 Q?0 nQ?1");
    let toggle = main()
        .part("4", "T Flip-Flop", (0, 0), &[])
        .input("T", "1", (-40, 20))
        .input("C", "1", (-40, 0))
        .input("en", "1", (-20, 30))
        .output("Q", "1", (0, 0));
    script(&clean("tff", ORIGINAL, toggle), "T=1 ^C Q?0 en=1 ^C Q?1 ^C Q?0 T=0 ^C Q?0");
}

#[test]
fn shift_registers() {
    let old = |list: Settings<'_>| {
        main()
            .part("4", "Shift Register", (0, 0), &[&[("length", "3")], list].concat())
            .input("d", "1", (0, 0))
            .input("C", "1", (0, 10))
    };
    let serial = old(&[("parallel", "false")]).output("y", "1", (30, 0));
    let serial = clean("shift_serial", ORIGINAL, serial);
    script(&serial, "y?0 d=1 ^C d=0 ^C y?0 ^C y?1 ^C y?0");
    assert!(matches!(kinds(&serial)[..], [PartKind::ShiftRegister { width: 1, length: 3, .. }]));

    // Its first stage is the first of the parallel pins.
    let all = old(&[("trigger", "falling")])
        .input("shift", "1", (0, -10))
        .input("clr", "1", (10, 20))
        .input("ld", "1", (10, -20))
        .input("d0", "1", (20, -20))
        .input("d1", "1", (30, -20))
        .input("d2", "1", (40, -20))
        .output("q0", "1", (20, 20))
        .output("q2", "1", (40, 20))
        .output("y", "1", (50, 0));
    let all = clean("shift_parallel", ORIGINAL, all);
    script(
        &all,
        "C=1 d=1 shift=1 C=0 q0?1 q2?0 shift=0 C=1 C=0 q0?1 ld=1 d0=0 d1=1 d2=0 C=1 q0?1 C=0 q0?0 q2?0 \
         ld=0 shift=1 C=1 C=0 q0?1 q2?1 y?1 clr=1 q0?0 y?0",
    );

    // Logisim-evolution leaves out the last pin, which is the output.
    let new = main()
        .part("4", "Shift Register", (0, 0), &[("length", "2"), ("width", "4")])
        .input("d", "4", (0, 80))
        .input("C", "1", (0, 50))
        .input("ld", "1", (0, 30))
        .input("d0", "4", (0, 90))
        .input("d1", "4", (0, 110))
        .output("q0", "4", (120, 90))
        .output("y", "4", (120, 110));
    let new = clean("shift_new", EVOLUTION, new);
    script(&new, "d=5 ^C q0?5 y?0 ^C y?5 ld=1 d0=1 d1=2 ^C q0?1 y?2");
}

#[test]
fn random_numbers() {
    let random = |list: Settings<'_>| {
        main()
            .part("4", "Random", (0, 0), &[&[("width", "16"), ("appearance", "classic")], list].concat())
            .input("C", "1", (10, 40))
            .input("en", "1", (0, 30))
            .input("clr", "1", (30, 40))
            .output("Q", "16", (40, 20))
    };
    let circuit = clean("random", EVOLUTION, random(&[("seed", "18")]));
    assert!(matches!(kinds(&circuit)[..], [PartKind::Random { width: 16, seed: 18 }]));
}

#[test]
fn dot_matrices() {
    let list = |input: &'static str| [("matrixcols", "3"), ("matrixrows", "2"), ("inputtype", input)];
    let made = |name: &str, circuit: Circ| -> Vec<String> {
        let circuit = clean(name, ORIGINAL, circuit);
        let matrix = circuit.parts.values().find(|p| matches!(p.kind, PartKind::Chip { .. })).unwrap();
        let PartKind::Chip { name, params } = &matrix.kind else { unreachable!() };
        assert_eq!(name, "led_matrix");
        let get = |p: &str| params[p].clone();
        let mut text = vec![["cols", "rows", "wiring", "order", "color"].map(get).join(" ")];
        // Each pin, and the port that its wire goes to.
        text.extend(matrix.pins.iter().map(|(pin, net)| {
            let mut ports = circuit.parts.iter().filter(|(_, p)| matches!(p.kind, PartKind::Port { .. }));
            let port = ports.find(|(_, p)| p.pins.values().any(|n| n == net)).unwrap();
            format!("{pin} {}", port.0)
        }));
        text
    };
    let rows = main()
        .part("5", "DotMatrix", (0, 0), &[&list("row")[..], &[("color", "#f00000")]].concat())
        .input("top", "3", (0, 0))
        .input("low", "3", (0, 10));
    assert_eq!(made("matrix_rows", rows), ["3 2 rows msb red", "r0 top", "r1 low"]);
    let columns = main()
        .part("5", "DotMatrix", (0, 0), &[&list("column")[..], &[("selloc", "tr")]].concat())
        .input("left", "2", (0, -20))
        .input("right", "2", (20, -20));
    assert_eq!(made("matrix_columns", columns), ["3 2 columns msb green", "c0 left", "c2 right"]);
    let select = main().part("5", "DotMatrix", (0, 0), &list("select")).input("cols", "3", (0, 0)).input(
        "rows",
        "2",
        (0, 10),
    );
    assert_eq!(made("matrix_select", select), ["3 2 crossed msb green", "col cols", "row rows"]);
}

#[test]
fn registers() {
    let old = |list: Settings<'_>| {
        main()
            .part("4", "Register", (0, 0), &[&[("width", "4")], list].concat())
            .input("D", "4", (-30, 0))
            .input("C", "1", (-20, 20))
            .output("Q", "4", (0, 0))
    };
    let plain = clean("reg", ORIGINAL, old(&[]));
    script(&plain, "Q?0 D=9 Q?0 ^C Q?9");
    let full = clean("reg_full", ORIGINAL, old(&[]).input("clr", "1", (-10, 20)).input("en", "1", (-30, 10)));
    script(&full, "D=9 ^C Q?0 en=1 ^C Q?9 clr=1 Q?0");
    let level = old(&[("trigger", "low")]).input("clr", "1", (-10, 20)).input("en", "1", (-30, 10));
    let level = clean("reg_level", ORIGINAL, level);
    script(&level, "C=1 D=9 en=1 Q?0 C=0 Q?9 D=5 Q?5 C=1 Q?5 D=2 Q?5 en=0 C=0 Q?5 C=1 clr=1 Q?0 clr=0 Q?0");
    let new = main()
        .part("4", "Register", (0, 0), &[("width", "4")])
        .input("D", "4", (0, 30))
        .input("C", "1", (0, 70))
        .input("en", "1", (0, 50))
        .input("clr", "1", (30, 90))
        .output("Q", "4", (60, 30));
    script(&clean("reg_new", EVOLUTION, new), "D=9 ^C Q?0 en=1 ^C Q?9 clr=1 Q?0");
}

#[test]
fn counters() {
    let old = |version: &str, name: &str, list: Settings<'_>, pins: &[(&str, &str, (i32, i32))]| {
        let list = [&[("width", "4"), ("appearance", "classic")], list].concat();
        let mut c =
            main().part("4", "Counter", (0, 0), &list).input("C", "1", (-20, 20)).output("Q", "4", (0, 0));
        for (name, width, at) in pins {
            c = if *name == "carry" { c.output(name, width, *at) } else { c.input(name, width, *at) };
        }
        clean(name, version, c)
    };
    let (d, ld, en) = (("D", "4", (-30, 0)), ("ld", "1", (-30, -10)), ("en", "1", (-30, 10)));
    let (carry, up, clr) = (("carry", "1", (0, 10)), ("up", "1", (-20, -20)), ("clr", "1", (-10, 20)));

    let plain = old(ORIGINAL, "count", &[("max", "0xf")], &[clr, carry]);
    script(&plain, "Q?0 ^C ^C Q?2 clr=1 Q?0");
    assert!(matches!(kinds(&plain)[..], [PartKind::Counter { .. }]));

    // The original's: with both load and enable it counts down.
    let four = old(ORIGINAL, "count_old", &[("max", "0xf")], &[d, ld, en, carry]);
    script(
        &four,
        "D=0xE ld=1 ^C Q?0xE ld=0 ^C Q?0xE en=1 carry?0 ^C Q?0xF carry?1 ^C Q?0 ld=1 carry?1 ^C Q?0xF ^C Q?0xE",
    );

    // The later one's: load goes before enable, and `up` says which way.
    let new = old(EVOLUTION, "count_new", &[("max", "0x9")], &[d, ld, en, up, carry]);
    script(
        &new,
        "D=8 ld=1 en=1 up=1 ^C Q?8 ld=0 ^C Q?9 carry?1 ^C Q?0 carry?0 up=0 carry?1 ^C Q?9 ^C Q?8 en=0 ^C Q?8 ld=1 D=3 ^C Q?3",
    );
    let stay = old(EVOLUTION, "count_stay", &[("max", "0x2"), ("ongoal", "stay")], &[]);
    script(&stay, "^C ^C Q?2 ^C Q?2");
    let more = old(EVOLUTION, "count_more", &[("max", "0x2"), ("ongoal", "continue")], &[]);
    script(&more, "^C ^C Q?2 ^C Q?3");
    let load = old(EVOLUTION, "count_load", &[("max", "0x2"), ("ongoal", "load")], &[d]);
    script(&load, "D=1 ^C ^C Q?2 ^C Q?1 ^C Q?2");
}

const WORDS: &str = "addr/data: 4 8\n1 2 2*a ff\n";

#[test]
fn memories_of_the_original() {
    let rom = main()
        .part("4", "ROM", (0, 0), &[("addrWidth", "4"), ("contents", WORDS)])
        .input("A", "4", (-140, 0))
        .input("cs", "1", (-90, 40))
        .output("D", "8", (0, 0));
    let rows = ["0 1 | 1", "1 1 | 2", "3 1 | 0xA", "4 1 | 0xFF", "9 1 | 0", "4 0 | Z"];
    table(&clean("rom", ORIGINAL, rom), "A cs", "D", &rows);

    let ram = |list: Settings<'_>| {
        main()
            .part("4", "RAM", (0, 0), &[&[("addrWidth", "4")], list].concat())
            .input("A", "4", (-140, 0))
            .input("oe", "1", (-50, 40))
            .output("D", "8", (0, 0))
    };
    let separate = ram(&[("bus", "separate")])
        .input("Din", "8", (-140, 20))
        .input("we", "1", (-110, 40))
        .input("C", "1", (-70, 40))
        .input("cs", "1", (-90, 40));
    let separate = clean("ram_separate", ORIGINAL, separate);
    script(&separate, "cs=1 oe=1 D?0 A=3 Din=7 ^C D?0 we=1 ^C D?7 A=2 D?0 A=3 D?7 cs=0 D?Z");

    // One bus: it writes when it is not read.
    let one = |ram: Circ| {
        ram.part("1", "Controlled Buffer", (100, 0), &[("width", "8"), ("facing", "west")])
            .wire((0, 0), (100, 0))
            .input("Din", "8", (120, 0))
            .input("drive", "1", (110, -10))
    };
    let clocked = clean("ram_one_bus", ORIGINAL, one(ram(&[])).input("C", "1", (-70, 40)));
    script(&clocked, "oe=1 A=3 D?0 oe=0 Din=7 drive=1 ^C drive=0 oe=1 D?7 A=4 D?0");
    let at_once = clean("ram_no_clock", ORIGINAL, one(ram(&[("bus", "asynch")])));
    script(&at_once, "oe=1 A=3 D?0 drive=1 Din=7 oe=0 oe=1 drive=0 D?7 A=4 D?0");
}

#[test]
fn memories_of_evolution() {
    let ram = |list: Settings<'_>, clock: i32, data: i32| {
        main()
            .part("4", "RAM", (0, 0), &[&[("addrWidth", "4"), ("contents", WORDS)], list].concat())
            .input("A", "4", (0, 10))
            .input("we", "1", (0, 50))
            .input("C", "1", (0, clock))
            .input("Din", "8", (0, data))
            .output("D", "8", (240, data))
    };
    // What is read appears at the clock's edge.
    let clocked = clean("ram_clocked", EVOLUTION, ram(&[], 70, 90));
    script(&clocked, "A=1 D?0 ^C D?2 A=4 D?2 ^C D?0xFF we=1 Din=7 D?0xFF ^C D?7 we=0 A=1 ^C D?2");
    let before = clean("ram_before", EVOLUTION, ram(&[("read", "war")], 70, 90));
    script(&before, "A=4 we=1 Din=7 ^C D?0xFF ^C D?7");
    let at_once = clean("ram_async", EVOLUTION, ram(&[("asyncread", "true")], 70, 90));
    script(&at_once, "D?1 A=4 D?0xFF we=1 Din=7 ^C D?7");
    let line = clean("ram_line", EVOLUTION, ram(&[("enables", "line")], 70, 90));
    script(&line, "D?1 A=4 D?0xFF we=1 Din=7 ^C D?7");

    // One bus both ways.
    let bus = main()
        .part("4", "RAM", (0, 0), &[("addrWidth", "4"), ("databus", "bidir"), ("asyncread", "true")])
        .input("A", "4", (0, 10))
        .input("we", "1", (0, 50))
        .input("oe", "1", (0, 60))
        .input("C", "1", (0, 70))
        .part("1", "Controlled Buffer", (340, 90), &[("width", "8"), ("facing", "west")])
        .wire((240, 90), (340, 90))
        .input("Din", "8", (360, 90))
        .input("drive", "1", (350, 80))
        .output("D", "8", (240, 90));
    let bus = clean("ram_bidir", EVOLUTION, bus);
    script(&bus, "D?Z oe=1 D?0 oe=0 drive=1 Din=7 we=1 ^C we=0 drive=0 oe=1 D?7");

    // The early ones have that unless they say otherwise, and take over what
    // they read with their output off as well.
    let early = main()
        .part("4", "RAM", (0, 0), &[("addrWidth", "4"), ("contents", WORDS)])
        .input("A", "4", (0, 10))
        .input("we", "1", (0, 50))
        .input("oe", "1", (0, 60))
        .input("C", "1", (0, 70))
        .part("1", "Controlled Buffer", (340, 90), &[("width", "8"), ("facing", "west")])
        .wire((250, 90), (340, 90))
        .input("Din", "8", (360, 90))
        .input("drive", "1", (350, 80))
        .output("D", "8", (250, 90));
    let early = clean("ram_early", EARLY, early);
    script(&early, "A=1 ^C D?Z oe=1 D?2 A=4 D?2 oe=0 drive=1 Din=7 we=1 ^C we=0 drive=0 oe=1 D?7");
    let apart = clean("ram_early_apart", EARLY, ram(&[("databus", "bibus")], 70, 90));
    script(&apart, "A=1 D?0 ^C D?2 we=1 Din=7 ^C D?7");

    // Bytes that are written by themselves; the last is the uppermost.
    let bytes = main()
        .part(
            "4",
            "RAM",
            (0, 0),
            &[("addrWidth", "4"), ("dataWidth", "16"), ("byteenables", "byteEnables"), ("asyncread", "true")],
        )
        .input("A", "4", (0, 10))
        .input("we", "1", (0, 50))
        .input("high", "1", (0, 70))
        .input("low", "1", (0, 80))
        .input("C", "1", (0, 90))
        .input("Din", "16", (0, 110))
        .output("D", "16", (240, 110));
    let bytes = clean("ram_bytes", EVOLUTION, bytes);
    script(
        &bytes,
        "we=1 low=1 Din=0x1234 ^C D?0x0034 low=0 high=1 Din=0x5678 ^C D?0x5634 we=0 Din=0 ^C D?0x5634",
    );
}

#[test]
fn lamps_and_switches() {
    let (imported, circuit) = bring(
        "lamps",
        &[(
            "p.circ",
            project(
                EVOLUTION,
                &[],
                &[main()
                    .part("5", "Button", (0, 0), &[("label", "go")])
                    .part("5", "LED", (100, 0), &[("label", "on")])
                    .wire((0, 0), (100, 0))
                    .part("5", "LED", (200, 0), &[("label", "off"), ("active", "false")])
                    .wire((0, 0), (200, 0))
                    .part("0", "Clock", (0, 100), &[("highDuration", "3")])
                    .output("tick", "1", (0, 100))
                    .part("6", "Text", (0, 200), &[("text", "A lamp"), ("halign", "left")])],
            ),
        )],
    );
    let notes: Vec<&str> = imported.notes.iter().map(|n| n.text.as_str()).collect();
    assert!(matches!(notes[..], [n] if n.starts_with("its clock runs at 250Hz")), "{notes:?}");
    let kind = |name: &str| &circuit.parts[name].kind;
    assert!(matches!(kind("go"), PartKind::Button { active_low: false }));
    assert!(matches!(kind("on"), PartKind::Led));
    let PartKind::Chip { name, params } = kind("off") else { panic!("{:?}", kind("off")) };
    assert_eq!((name.as_str(), params["common"].as_str()), ("rgb_led", "anode"), "lit while it is 0");
    assert!(matches!(kind("clock_1"), PartKind::Clock { duty: Some(d), .. } if *d == 0.75));
    assert!(
        matches!(&circuit.drawings[..], [d] if matches!(&d.shape, Shape::Text { text, .. } if text == "A lamp"))
    );
}

/// `y = a and not b`, with its pins on three sides.
fn inner(look: &str) -> Circ {
    let pin = |label: &'static str, facing: &'static str| [("label", label), ("facing", facing)];
    Circ::new("inner")
        .raw(look)
        .part("0", "Pin", (0, -10), &pin("a", "east"))
        .part("0", "Pin", (-100, 200), &pin("b", "north"))
        .part("0", "Pin", (0, 500), &pin("set", "north"))
        .part("0", "Pin", (300, 0), &[("label", "y"), ("facing", "west"), ("output", "true")])
        .part("1", "AND Gate", (100, 0), &[("inputs", "3"), ("size", "30"), ("negate1", "true")])
        .wire((0, -10), (70, -10))
        .wire((-100, 200), (60, 0))
        .wire((0, 500), (70, 10))
        .wire((100, 0), (300, 0))
}

#[test]
fn open_inputs_behind_inverters() {
    // A flip-flop's `set` that is inverted before it gets to the gate.
    let inner = Circ::new("inner")
        .part("0", "Pin", (0, 0), &[("label", "a")])
        .part("0", "Pin", (0, 100), &[("label", "set")])
        .part("1", "NOT Gate", (30, 100), &[])
        .part("1", "Buffer", (100, 100), &[])
        .part("0", "Pin", (300, 0), &[("label", "y"), ("facing", "west"), ("output", "true")])
        .part("1", "NAND Gate", (200, 0), &[("inputs", "2"), ("size", "30")])
        .wire((0, 0), (160, -10))
        .wire((30, 100), (80, 100))
        .wire((100, 100), (160, 10))
        .wire((200, 0), (300, 0));
    let outer = main().part("", "inner", (0, 0), &[]).input("a", "1", (-30, 0)).output("y", "1", (0, 0));
    let (imported, circuit) = bring("inverted", &[("p.circ", project(ORIGINAL, &[], &[outer, inner]))]);
    let texts: Vec<&str> = imported.notes.iter().map(|n| n.text.as_str()).collect();
    assert!(matches!(texts[..], [t] if t.ends_with("set of a inner")), "{texts:?}");
    table(&circuit, "a", "y", &["1 | 0", "0 | 1"]);
}

#[test]
fn open_inputs_that_count_as_0() {
    // Before 4.0, unless the pin may float: the AND gate then does not
    // mind.
    let y = |name: &str, version: &str, list: Settings<'_>| {
        let inner = Circ::new("inner")
            .part("0", "Pin", (0, 0), &[("label", "a")])
            .part("0", "Pin", (0, 100), &[&[("label", "b")], list].concat())
            .part("0", "Pin", (300, 0), &[("label", "y"), ("facing", "west"), ("output", "true")])
            .part("1", "AND Gate", (200, 0), &[("inputs", "2"), ("size", "30")])
            .wire((0, 0), (170, -10))
            .wire((0, 100), (170, 10))
            .wire((200, 0), (300, 0));
        let outer = main().part("", "inner", (0, 0), &[]).input("a", "1", (-30, 0)).output("y", "1", (0, 0));
        let (imported, circuit) = bring(name, &[("p.circ", project(version, &[], &[outer, inner]))]);
        (imported.notes.len(), circuit)
    };
    for version in [EARLY, EVOLUTION] {
        let (notes, circuit) = y("open_0", version, &[]);
        assert_eq!(notes, 0, "it is what Logisim does");
        table(&circuit, "a", "y", &["1 | 0", "0 | 0"]);
    }
    for (version, list) in [(EVOLUTION, &[("tristate", "true")][..]), (ORIGINAL, &[]), ("4.0.0", &[])] {
        let (notes, circuit) = y("open_1", version, list);
        assert_eq!(notes, 1);
        table(&circuit, "a", "y", &["1 | 1", "0 | 0"]);
    }
}

#[test]
fn circuits_in_circuits() {
    let outer = |a: (i32, i32), b: (i32, i32), list: Settings<'_>| {
        main().part("", "inner", (0, 0), list).input("a", "1", a).input("b", "1", b).output("y", "1", (0, 0))
    };
    let custom = "<appear><rect x=\"50\" y=\"50\" width=\"60\" height=\"40\"/>\
         <circ-port height=\"8\" pin=\"0,-10\" width=\"8\" x=\"46\" y=\"56\"/>\
         <circ-port height=\"8\" pin=\"-100,200\" width=\"8\" x=\"46\" y=\"76\"/>\
         <circ-port height=\"8\" pin=\"0,500\" width=\"8\" x=\"76\" y=\"86\"/>\
         <circ-port height=\"10\" pin=\"300,0\" width=\"10\" x=\"105\" y=\"55\"/>\
         <circ-anchor facing=\"east\" height=\"6\" width=\"6\" x=\"107\" y=\"57\"/></appear>";
    let is = |look: &'static str| format!("<a name=\"appearance\" val=\"{look}\"/>");
    let ways = [
        // Its pins on the sides that they face away from.
        ("classic", ORIGINAL, String::new(), (-30, 0), (-20, 20), "east"),
        ("turned", ORIGINAL, String::new(), (0, -30), (-20, -20), "south"),
        ("custom", ORIGINAL, custom.to_string(), (-60, 0), (-60, 20), "east"),
        // A box with the inputs on the left, by their height.
        ("boxed", "4.0.0", is("logisim_evolution"), (-100, 0), (-100, 10), "east"),
        ("named", "4.0.0", is("evolution"), (-80, 0), (-80, 20), "east"),
    ];
    for (name, version, look, a, b, facing) in ways {
        let text = project(version, &[], &[outer(a, b, &[("facing", facing)]), inner(&look)]);
        let (imported, circuit) = bring(&format!("inner_{name}"), &[("p.circ", text)]);
        // The third input is open, and the gate would not mind.
        let texts: Vec<&str> = imported.notes.iter().map(|n| n.text.as_str()).collect();
        assert!(matches!(texts[..], [t] if t.contains("held") && t.ends_with("set of a inner")), "{texts:?}");
        assert_eq!(imported.main, "main.ron");
        assert_eq!(imported.files.len(), 3, "and the gate");
        table(&circuit, "a b", "y", &["1 0 | 1", "1 1 | 0", "0 0 | 0"]);
    }
}

#[test]
fn circuits_of_libraries() {
    let user = main()
        .part("x0", "inner", (0, 0), &[])
        .input("a", "1", (-30, 0))
        .input("b", "1", (-20, 20))
        .input("set", "1", (-10, 20))
        .output("y", "1", (0, 0));
    let library = project(ORIGINAL, &[], &[inner(""), Circ::new("other")]);
    let text = project(ORIGINAL, &["file#parts\\lib.circ"], &[user]);
    let (imported, circuit) =
        bring("library", &[("p.circ", text.clone()), ("parts/lib.circ", library.clone())]);
    assert_eq!(imported.notes, []);
    table(&circuit, "a b set", "y", &["1 0 1 | 1", "1 0 0 | 0", "1 1 1 | 0"]);
    assert!(!imported.files.contains_key("other.ron"), "only what is used");

    // One that is elsewhere than the file says is still found.
    let (imported, _) = bring("library_moved", &[("p.circ", text.clone()), ("deep/er/lib.circ", library)]);
    assert_eq!(imported.notes, []);

    // Without it, the part keeps the pins that the wires show.
    let (imported, circuit) = bring("library_lost", &[("p.circ", text)]);
    assert!(imported.notes[0].broken && imported.notes[0].text.contains("lib.circ was not found"));
    let PartKind::Subcircuit { ports, .. } = &circuit.parts["inner_1"].kind else { panic!() };
    assert_eq!(ports.len(), 4);
}

#[test]
fn what_we_lack_keeps_its_pins() {
    let lacks = main()
        .part("0", "Transistor", (0, 0), &[("width", "4")])
        .input("a", "4", (-40, 0))
        .input("b", "1", (-20, -20))
        .output("y", "4", (0, 0))
        .part("x0", "Thing", (0, 500), &[]);
    let text = project(EVOLUTION, &["jar#thing.jar#Thing"], &[lacks]);
    let (imported, circuit) = bring("lacks", &[("p.circ", text)]);
    let texts: Vec<&str> = imported.notes.iter().map(|n| n.text.as_str()).collect();
    assert_eq!(
        texts,
        [
            "a Thing (it is of a library of Java code) has no part here: left out",
            "a Transistor (one of several bits) has no part here: an empty subcircuit with its pins",
        ]
    );
    assert!(imported.notes.iter().all(|n| n.broken));
    let part = &circuit.parts["transistor_1"];
    assert!(["in", "gate", "out"].iter().all(|p| part.pins.contains_key(*p)));
}

#[test]
fn circuits_that_use_themselves() {
    let round = |name: &str, other: &str| Circ::new(name).part("", other, (0, 0), &[]);
    let text = project(ORIGINAL, &[], &[round("a", "b"), round("b", "a"), round("c", "c")]);
    let (imported, _) = bring("round", &[("p.circ", text)]);
    assert_eq!(imported.files.len(), 3);
    assert!(imported.notes.iter().any(|n| n.text.contains("contains itself")));
}

#[test]
fn files_that_are_no_projects() {
    let dir = scratch("no_project");
    for (name, text) in [("a", "nonsense"), ("b", "<circuit/>"), ("c", "<project source=\"2.7.1\"/>")] {
        let path = dir.join(name).with_extension("circ");
        std::fs::write(&path, text).unwrap();
        assert!(matches!(import(&path, &[]), Err(ImportError::Format { .. })), "{name}");
    }
}
