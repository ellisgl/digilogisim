use super::*;
use crate::{Input, Pull};
use dls_core::{Circuit, Component, NS, NetId, NullObserver, PartId, Simulator};

/// The numbers on each line of a file of vectors.
fn vectors(text: &str) -> impl Iterator<Item = Vec<u64>> {
    text.lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| line.split(' ').map(|n| u64::from_str_radix(n, 16).unwrap()).collect())
}

/// A circuit under test, whose inputs are set by the name of their net.
struct Board {
    circuit: Circuit,
    inputs: Vec<(String, PartId, u32)>,
}

impl Board {
    fn new() -> Board {
        Board { circuit: Circuit::new("board"), inputs: Vec::new() }
    }

    fn net(&mut self, name: &str, width: u32) -> NetId {
        self.circuit.add_net(name, width).unwrap()
    }

    /// A net that the test sets.
    fn input(&mut self, name: &str, width: u32) -> NetId {
        let net = self.net(name, width);
        let input = Input::new(Value::zero(width));
        let part = self.circuit.add_part(format!("set {name}"), Box::new(input), &[("out", net)]).unwrap();
        self.inputs.push((name.into(), part, width));
        net
    }

    fn part(&mut self, name: &str, part: impl Component, pins: &[(&str, NetId)]) {
        self.circuit.add_part(name, Box::new(part), pins).unwrap();
    }

    fn run(self) -> Running {
        Running { sim: Simulator::new(self.circuit), inputs: self.inputs }
    }
}

struct Running {
    sim: Simulator,
    inputs: Vec<(String, PartId, u32)>,
}

impl Running {
    fn set_value(&mut self, name: &str, value: Value) {
        let part = self.inputs.iter().find(|i| i.0 == name).unwrap().1;
        self.sim.set_input(part, value).unwrap();
    }

    fn set(&mut self, name: &str, value: u64) {
        let width = self.inputs.iter().find(|i| i.0 == name).unwrap().2;
        self.set_value(name, Value::from_u64(width, value));
    }

    /// Lets the circuit settle.
    fn settle(&mut self) {
        self.sim.run_for(400 * NS, &mut NullObserver).unwrap();
    }

    fn get(&self, net: &str) -> String {
        self.sim.value(self.sim.net(net).unwrap()).to_binary_string().to_lowercase()
    }

    fn number(&self, net: &str) -> u64 {
        let value = self.sim.value(self.sim.net(net).unwrap());
        value.to_u64().unwrap_or_else(|| panic!("{net} is {}", value.to_binary_string()))
    }
}

/// The ALU for every function and input.
#[test]
fn the_am2901s_alu_agrees_with_the_model() {
    let text = include_str!("vectors/am2901_alu.txt");
    let lines: Vec<&str> = text.lines().filter(|l| !l.starts_with('#')).collect();
    assert_eq!(lines.len(), 16);
    for (n, line) in lines.iter().enumerate() {
        assert_eq!(line.len(), 512);
        for rs in 0..256 {
            let expected = u16::from_str_radix(&line[2 * rs..2 * rs + 2], 16).unwrap();
            let zero = ((expected & 0xf == 0) as u16) << 8;
            let found = am2901::alu(n as u16 >> 1, rs as u16 & 0xf, rs as u16 >> 4, n as u16 & 1);
            assert_eq!(found, expected | zero, "function {}, S and R {rs:02x}, Cn {}", n >> 1, n & 1);
        }
    }
}

const ENDS: [&str; 4] = ["ram0", "ram3", "q0", "q3"];

/// Sets the ends of the shifters that the chips do not drive, and lets go
/// of the rest.
fn set_ends(b: &mut Running, given: u64, driven: u64) {
    for (n, pin) in ENDS.iter().enumerate() {
        let level = if driven >> n & 1 == 1 { Value::z(1) } else { Value::from_u64(1, given >> n & 1) };
        b.set_value(pin, level);
    }
}

fn check_ends(b: &Running, driven: u64, levels: u64, line: usize) {
    for (n, pin) in ENDS.iter().enumerate() {
        if driven >> n & 1 == 1 {
            assert_eq!(b.number(pin), levels >> n & 1, "{pin}, line {line}");
        }
    }
}

#[test]
fn an_am2901_agrees_with_the_model() {
    let mut b = Board::new();
    let mut pins = Vec::new();
    for (name, width) in [("a", 4), ("b", 4), ("i", 9), ("d", 4), ("cn", 1), ("oe_n", 1), ("cp", 1)] {
        pins.push((name, b.input(name, width)));
    }
    for name in ENDS {
        pins.push((name, b.input(name, 1)));
    }
    let flags = ["cn4", "ovr", "p_n", "g_n", "f_zero"];
    for name in flags {
        pins.push((name, b.net(name, 1)));
    }
    let zero = pins.last().unwrap().1;
    b.part("pull", Pull::up(1), &[("out", zero)]);
    pins.extend([("y", b.net("y", 4)), ("f3", b.net("f3", 1))]);
    b.part("chip", Am2901::new(), &pins);
    let mut b = b.run();
    let mut lines = 0;
    for (n, v) in vectors(include_str!("vectors/am2901.txt")).enumerate() {
        let [i, a, reg, d, cn, given, y, f, expected, driven, ends] = v[..] else { panic!("line {n}") };
        for (pin, value) in [("cp", 0), ("i", i), ("a", a), ("b", reg), ("d", d), ("cn", cn)] {
            b.set(pin, value);
        }
        b.set("oe_n", 0);
        set_ends(&mut b, given, driven);
        b.settle();
        assert_eq!((b.number("y"), b.number("f3")), (y, f >> 3), "Y and F3, line {n}: {v:x?}");
        for (bit, flag) in flags.iter().enumerate() {
            assert_eq!(b.number(flag), expected >> bit & 1, "{flag}, line {n}: {v:x?}");
        }
        check_ends(&b, driven, ends, n);
        b.set("oe_n", 1);
        b.settle();
        assert_eq!(b.get("y"), "zzzz", "Y disabled");
        b.set("cp", 1);
        b.settle();
        lines += 1;
    }
    assert_eq!(lines, 2028);
}

/// Four slices, the carry from one to the next or by an Am2902.
fn sixteen_bits(look_ahead: bool) -> Running {
    let mut b = Board::new();
    let shared = [("a", 4), ("b", 4), ("i", 9), ("cp", 1)].map(|(name, width)| (name, b.input(name, width)));
    let cn = b.input("cn", 1);
    let zero = b.net("f_zero", 1);
    b.part("pull", Pull::up(1), &[("out", zero)]);
    let ends = ENDS.map(|name| b.input(name, 1));
    let carries: Vec<NetId> = (0..4).map(|n| b.net(&format!("cn4 {n}"), 1)).collect();
    let ahead: Vec<NetId> = (0..3).map(|n| b.net(&format!("ahead {n}"), 1)).collect();
    let links = |b: &mut Board, name: &str| -> Vec<NetId> {
        (0..3).map(|n| b.net(&format!("{name} {n}"), 1)).collect()
    };
    let (ram, q) = (links(&mut b, "ram"), links(&mut b, "q"));
    let mut package = vec![("Cn", cn), ("Cn+x", ahead[0]), ("Cn+y", ahead[1]), ("Cn+z", ahead[2])];
    for n in 0..4 {
        let [g, p] = ["g", "p"].map(|name| b.net(&format!("{name}_n {n}"), 1));
        package.extend([(["~G0", "~G1", "~G2", "~G3"][n], g), (["~P0", "~P1", "~P2", "~P3"][n], p)]);
        let mut pins = shared.to_vec();
        let carry = match n {
            0 => cn,
            _ if look_ahead => ahead[n - 1],
            _ => carries[n - 1],
        };
        let below = |links: &[NetId], end| if n == 0 { end } else { links[n - 1] };
        let above = |links: &[NetId], end| if n == 3 { end } else { links[n] };
        let (d, y) = (b.input(&format!("d {n}"), 4), b.net(&format!("y {n}"), 4));
        let (sign, ovr) = (b.net(&format!("f3 {n}"), 1), b.net(&format!("ovr {n}"), 1));
        let oe_n = b.input(&format!("oe_n {n}"), 1);
        pins.extend([("cn", carry), ("cn4", carries[n]), ("g_n", g), ("p_n", p), ("f_zero", zero)]);
        pins.extend([("ram0", below(&ram, ends[0])), ("ram3", above(&ram, ends[1]))]);
        pins.extend([("q0", below(&q, ends[2])), ("q3", above(&q, ends[3]))]);
        pins.extend([("d", d), ("y", y), ("f3", sign), ("ovr", ovr), ("oe_n", oe_n)]);
        b.part(&format!("slice {n}"), Am2901::new(), &pins);
    }
    if look_ahead {
        let def = crate::dip::all().find(|d| d.name == "am2902").unwrap();
        b.part("ahead", crate::dip::DipChip::new(def, &def.families()[0]), &package);
    }
    b.run()
}

#[test]
fn four_am2901s_agree_with_the_model() {
    for look_ahead in [false, true] {
        let mut b = sixteen_bits(look_ahead);
        let mut lines = 0;
        for (n, v) in vectors(include_str!("vectors/am2901_cascade.txt")).enumerate() {
            let [i, a, reg, d, cn, given, y, flags, driven, ends] = v[..] else { panic!("line {n}") };
            for (pin, value) in [("cp", 0), ("i", i), ("a", a), ("b", reg), ("cn", cn)] {
                b.set(pin, value);
            }
            for slice in 0..4 {
                b.set(&format!("d {slice}"), d >> (4 * slice));
            }
            set_ends(&mut b, given, driven);
            b.settle();
            let at = format!("line {n}, look-ahead {look_ahead}: {v:x?}");
            let found = (0..4).fold(0, |all, slice| all | b.number(&format!("y {slice}")) << (4 * slice));
            assert_eq!(found, y, "Y, {at}");
            let found = ["cn4 3", "ovr 3", "f3 3", "f_zero"].map(|flag| b.number(flag));
            assert_eq!(found, [0, 1, 2, 3].map(|bit| flags >> bit & 1), "Cn+16 OVR F15 F=0, {at}");
            check_ends(&b, driven, ends, n);
            b.set("cp", 1);
            b.settle();
            lines += 1;
        }
        assert_eq!(lines, 1028);
    }
}

fn random(mut seed: u64) -> impl FnMut(u64) -> u64 {
    move |below| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 20) % below
    }
}

/// The code for compiled circuits does as the simulator's, open inputs and
/// all.
#[test]
fn the_am2901_does_the_same_compiled() {
    let mut r = random(2901);
    let compared = crate::bench::check_two_state(
        &mut Am2901::new(),
        &mut Am2901::new(),
        20_000,
        100 * NS,
        |step, values, floating, out| {
            let cp = 6;
            values[cp] = step as u64 & 1;
            if step & 1 == 1 {
                return;
            }
            for pin in (0..11).filter(|&pin| pin != cp) {
                values[pin] = r(512);
                floating[pin] = if r(8) == 0 { r(512) } else { 0 };
            }
            // The shift pins that the chip may drive are left to it, as
            // it was last: the clock is low, and the next step has them.
            for pin in 7..11 {
                if out[pin].1 & 1 == 1 {
                    values[pin] = out[pin].0;
                    floating[pin] = 0;
                }
            }
        },
    );
    assert!(compared > 100_000, "{compared}");
}

/// Checks that what a chip says it knows while some of its inputs are
/// unknown, its clock among them, is so whatever they really are, and that
/// it does know a good part of it. `input` gives the inputs their numbers,
/// from the step and one at random; the pins are (name, width). For the
/// first `load` of every 300 steps they are all known, so that there is
/// something for the chip to know.
fn check_unknown<T: Component>(
    make: fn() -> T,
    inputs: &[(&'static str, u32)],
    outputs: &[(&'static str, u32)],
    load: u64,
    input: impl Fn(u64, &str, u64) -> u64,
) {
    let mut boards = [0, 1, 2].map(|_| {
        let mut b = Board::new();
        let mut pins: Vec<_> = inputs.iter().map(|&(name, width)| (name, b.input(name, width))).collect();
        pins.extend(outputs.iter().map(|&(name, width)| (name, b.net(name, width))));
        // Other pins are open.
        b.part("chip", make(), &pins);
        b.run()
    });
    let mut r = random(7);
    let mut found = [0, 0];
    for step in 0..12_000 {
        for &(name, width) in inputs {
            if name != "cp" && step & 1 == 1 {
                continue;
            }
            let value = if name == "cp" { step & 1 } else { input(step, name, r(1 << width)) };
            let unknown = if step % 300 < load || r(12) != 0 { 0 } else { 1 << r(width as u64) };
            // As it is, and with the unknown bit low, and high.
            let values = [
                Value::from_planes_u64(width, value | unknown, unknown),
                Value::from_u64(width, value & !unknown),
                Value::from_u64(width, value | unknown),
            ];
            for (b, value) in boards.iter_mut().zip(values) {
                b.set_value(name, value);
            }
        }
        for b in &mut boards {
            b.settle();
        }
        for (name, _) in outputs {
            let [maybe, low, high] = [0, 1, 2].map(|n| boards[n].get(name));
            for (bit, known) in maybe.chars().enumerate() {
                found[(known == 'x') as usize] += 1;
                if known != 'x' {
                    let is = [&low, &high].map(|text| text.as_bytes()[bit] as char);
                    assert_eq!(is, [known; 2], "{name} after step {step}: {maybe}, {low} or {high}");
                }
            }
        }
    }
    let all = found[0] + found[1];
    assert!(found[0] > all / 4 && found[1] > all / 24, "{found:?} known and unknown");
}

#[test]
fn what_an_am2901_knows_is_right() {
    // Every register is loaded, and then the instructions are random.
    check_unknown(
        Am2901::new,
        &[("a", 4), ("b", 4), ("i", 9), ("d", 4), ("cn", 1), ("oe_n", 1), ("cp", 1)],
        &[("y", 4), ("f3", 1), ("cn4", 1), ("ovr", 1), ("p_n", 1), ("g_n", 1), ("f_zero", 1)],
        64,
        |step, name, random| match name {
            "i" if step % 300 < 64 => 0o337,
            "b" if step % 300 < 64 => step >> 1 & 0xf,
            _ => random,
        },
    );
}

/// A register less itself is 0 even if nobody knows what it holds, and so
/// a program can clear its registers.
#[test]
fn an_unknown_register_can_be_cleared() {
    let mut b = Board::new();
    let widths = [("a", 4), ("b", 4), ("i", 9), ("d", 4), ("cn", 1), ("cp", 1)];
    let mut pins: Vec<_> = widths.iter().map(|&(name, width)| (name, b.input(name, width))).collect();
    let low = b.input("oe_n", 1);
    pins.extend([("oe_n", low), ("y", b.net("y", 4))]);
    b.part("chip", Am2901::new(), &pins);
    let mut b = b.run();
    let clock = |b: &mut Running, i: u64| {
        b.set("cp", 0);
        b.set("i", i);
        b.settle();
        b.set("cp", 1);
        b.settle();
    };
    b.set("a", 5);
    b.set("b", 5);
    b.set_value("d", Value::x(4));
    clock(&mut b, 0o337); // RAMF, OR, DZ
    b.set("i", 0o134); // NOP, OR, ZA
    b.settle();
    assert_eq!(b.get("y"), "xxxx");
    b.set("cn", 1);
    clock(&mut b, 0o311); // RAMF, SUBR, AB
    b.set("i", 0o134);
    b.settle();
    assert_eq!(b.get("y"), "0000");
}

/// One or more sequencer slices side by side, against the model.
fn check_slices(chip: fn() -> Am2909, text: &str, slices: usize) {
    let joined = chip().type_name() == "am2911";
    let mut b = Board::new();
    let controls = ["fe_n", "pup", "re_n", "zero_n", "cn"];
    let mut shared = vec![("s", b.input("s", 2)), ("cp", b.input("cp", 1)), ("oe_n", b.input("oe_n", 1))];
    shared.extend(controls[..4].iter().map(|&name| (name, b.input(name, 1))));
    let mut carry = b.input("cn", 1);
    for n in 0..slices {
        let mut pins = shared.clone();
        pins.push(("cn", carry));
        carry = b.net(&format!("cn4 {n}"), 1);
        pins.push(("cn4", carry));
        pins.push(("y", b.net(&format!("y {n}"), 4)));
        for name in ["d", "r", "or"] {
            let net = b.input(&format!("{name} {n}"), 4);
            if name == "d" || !joined {
                pins.push((name, net));
            }
        }
        b.part(&format!("slice {n}"), chip(), &pins);
    }
    let mut b = b.run();
    let mut lines = 0;
    for (line, v) in vectors(text).enumerate() {
        let [s, given, r, d, or, y, out] = v[..] else { panic!("line {line}") };
        b.set("cp", 0);
        b.set("s", s);
        b.set("oe_n", 0);
        for (bit, name) in controls.iter().enumerate() {
            b.set(name, given >> bit & 1);
        }
        for n in 0..slices {
            for (name, value) in [("r", r), ("d", d), ("or", or)] {
                b.set(&format!("{name} {n}"), value >> (4 * n));
            }
        }
        b.settle();
        let found = (0..slices).fold(0, |all, n| all | b.number(&format!("y {n}")) << (4 * n));
        assert_eq!((found, b.number(&format!("cn4 {}", slices - 1))), (y, out), "line {line}: {v:x?}");
        b.set("oe_n", 1);
        b.settle();
        assert_eq!(b.get("y 0"), "zzzz");
        b.set("cp", 1);
        b.settle();
        lines += 1;
    }
    assert!(lines >= 1000, "{lines}");
}

#[test]
fn sequencer_slices_agree_with_the_model() {
    check_slices(Am2909::new, include_str!("vectors/am2909.txt"), 1);
    check_slices(Am2909::am2911, include_str!("vectors/am2911.txt"), 1);
    check_slices(Am2909::new, include_str!("vectors/am2909_cascade.txt"), 3);
    check_slices(Am2909::am2911, include_str!("vectors/am2911_cascade.txt"), 3);
}

/// The code for compiled circuits against the simulator's, for a chip
/// without two-way pins, with inputs at random, now and then open.
fn check_compiled<T: Component>(make: fn() -> T) {
    let pins = make().pins();
    let mut r = random(2900);
    let compared = crate::bench::check_two_state(
        &mut make(),
        &mut make(),
        20_000,
        100 * NS,
        |step, values, floating, _| {
            for (n, pin) in pins.iter().enumerate().filter(|(_, pin)| pin.is_input()) {
                if pin.name == "cp" {
                    values[n] = step as u64 & 1;
                } else if step & 1 == 0 {
                    values[n] = r(1 << pin.width);
                    floating[n] = if r(8) == 0 { r(1 << pin.width) } else { 0 };
                }
            }
        },
    );
    assert!(compared > 50_000, "{compared}");
}

#[test]
fn sequencer_slices_do_the_same_compiled() {
    check_compiled(Am2909::new);
    check_compiled(Am2909::am2911);
}

#[test]
fn what_a_sequencer_slice_knows_is_right() {
    let common = [
        ("s", 2),
        ("fe_n", 1),
        ("pup", 1),
        ("re_n", 1),
        ("d", 4),
        ("zero_n", 1),
        ("oe_n", 1),
        ("cn", 1),
        ("cp", 1),
    ];
    let input = |_, _: &str, random| random;
    let outputs = [("y", 4), ("cn4", 1)];
    check_unknown(Am2909::am2911, &common, &outputs, 64, input);
    check_unknown(Am2909::new, &[&common[..], &[("r", 4), ("or", 4)]].concat(), &outputs, 64, input);
}

/// Every instruction, with the stack from empty to full and the count of a
/// loop at 0 and not.
#[test]
fn an_am2910_agrees_with_the_model() {
    let texts = [(9, include_str!("vectors/am2910_9.txt")), (5, include_str!("vectors/am2910_5.txt"))];
    for (depth, text) in texts {
        let mut b = Board::new();
        let controls = ["cc_n", "ccen_n", "rld_n", "ci"];
        let flags = ["full_n", "pl_n", "map_n", "vect_n"];
        let mut pins = vec![("i", b.input("i", 4)), ("d", b.input("d", 12)), ("y", b.net("y", 12))];
        pins.extend(controls.iter().chain(&["cp", "oe_n"]).map(|&name| (name, b.input(name, 1))));
        pins.extend(flags.map(|name| (name, b.net(name, 1))));
        b.part("chip", Am2910::new(depth).unwrap(), &pins);
        let mut b = b.run();
        let (mut lines, mut full) = (0, 0);
        for (line, v) in vectors(text).enumerate() {
            let [i, given, d, y, expected] = v[..] else { panic!("line {line}") };
            for (name, value) in [("cp", 0), ("oe_n", 0), ("i", i), ("d", d)] {
                b.set(name, value);
            }
            for (bit, name) in controls.iter().enumerate() {
                b.set(name, given >> bit & 1);
            }
            b.settle();
            assert_eq!(b.number("y"), y, "Y, {depth} words, line {line}: {v:x?}");
            let found = flags.map(|name| b.number(name));
            assert_eq!(found, [0, 1, 2, 3].map(|bit| expected >> bit & 1), "{flags:?}, line {line}: {v:x?}");
            b.set("oe_n", 1);
            b.settle();
            assert_eq!(b.get("y"), "z".repeat(12));
            b.set("cp", 1);
            b.settle();
            lines += 1;
            full += (expected & 1 == 0) as usize;
        }
        assert_eq!(lines, 3000);
        assert!(full > 100, "the stack was full {full} times");
    }
    assert!(Am2910::new(6).is_err());
}

#[test]
fn an_am2910_does_the_same_compiled() {
    check_compiled(|| Am2910::new(9).unwrap());
    check_compiled(|| Am2910::new(5).unwrap());
}

#[test]
fn what_an_am2910_knows_is_right() {
    let pins =
        [("i", 4), ("cc_n", 1), ("ccen_n", 1), ("rld_n", 1), ("ci", 1), ("oe_n", 1), ("cp", 1), ("d", 12)];
    let outputs = [("y", 12), ("full_n", 1), ("pl_n", 1), ("map_n", 1), ("vect_n", 1)];
    check_unknown(
        || Am2910::new(5).unwrap(),
        &pins,
        &outputs,
        40,
        |step, name, random| match name {
            // Start each time from an empty stack.
            "i" if step % 300 < 4 => 0,
            // Loops of a few rounds, half of the time.
            "d" if random & 0x800 == 0 => random & 3,
            _ => random,
        },
    );
}

const SHIFTS: [&str; 4] = ["sio0", "sio3", "qio0", "qio3"];

/// The level for a pin that goes both ways: let go while the chip drives it.
fn unless(driven: bool, width: u32, value: u64) -> Value {
    if driven { Value::z(width) } else { Value::from_u64(width, value) }
}

#[test]
fn an_am2903_agrees_with_the_model() {
    let mut b = Board::new();
    let widths = [("i", 9), ("a", 4), ("b", 4), ("da", 4), ("db", 4), ("y", 4), ("cn", 1), ("cp", 1)];
    let controls = ["ien_n", "we_n", "ea_n", "oeb_n", "oey_n", "cn", "lss_n", "write_n", "z"];
    let mut pins: Vec<_> = widths.iter().map(|&(name, width)| (name, b.input(name, width))).collect();
    let others = controls.iter().filter(|&&name| name != "cn").chain(&SHIFTS);
    pins.extend(others.map(|&name| (name, b.input(name, 1))));
    let z = pins.iter().find(|p| p.0 == "z").unwrap().1;
    b.part("pull", Pull::up(1), &[("out", z)]);
    pins.extend(["cn4", "g_n", "p_n"].map(|name| (name, b.net(name, 1))));
    b.part("chip", Am2903::new(), &pins);
    let mut b = b.run();
    let mut lines = 0;
    for (n, v) in vectors(include_str!("vectors/am2903.txt")).enumerate() {
        let [i, given, words, ends, y, db, flags, driven, levels] = v[..] else { panic!("line {n}") };
        let control = |name| given >> controls.iter().position(|c| *c == name).unwrap() & 1;
        let word = |n: u32| words >> (16 - 4 * n) & 0xf;
        b.set("cp", 0);
        b.set("i", i);
        for (n, name) in ["a", "b", "da"].iter().enumerate() {
            b.set(name, word(n as u32));
        }
        for name in ["ien_n", "we_n", "ea_n", "oeb_n", "oey_n", "cn", "lss_n"] {
            b.set(name, control(name));
        }
        b.set_value("db", unless(control("oeb_n") == 0, 4, word(3)));
        b.set_value("y", unless(control("oey_n") == 0, 4, word(4)));
        b.set_value("write_n", unless(control("lss_n") == 0, 1, control("write_n")));
        b.set_value("z", unless(control("z") == 1, 1, 0));
        for (n, pin) in SHIFTS.iter().enumerate() {
            b.set_value(pin, unless(driven >> n & 1 == 1, 1, ends >> n & 1));
        }
        b.settle();
        let at = format!("line {n}: {v:x?}");
        assert_eq!((b.number("y"), b.number("db")), (y, db), "Y and DB, {at}");
        let found = ["cn4", "g_n", "p_n", "z", "write_n"].map(|flag| b.number(flag));
        assert_eq!(found, [0, 1, 2, 3, 4].map(|bit| flags >> bit & 1), "flags, {at}");
        for (n, pin) in SHIFTS.iter().enumerate().filter(|(n, _)| driven >> n & 1 == 1) {
            assert_eq!(b.number(pin), levels >> n & 1, "{pin}, {at}");
        }
        b.set("cp", 1);
        b.settle();
        lines += 1;
    }
    assert!(lines >= 2036, "{lines}");
}

/// Four slices, on random instructions and on whole multiplications,
/// divisions, normalizations and sign changes.
#[test]
fn four_am2903s_agree_with_the_model() {
    let mut b = Board::new();
    let widths = [("i", 9), ("a", 4), ("b", 4), ("ien_n", 1), ("ea_n", 1), ("oeb_n", 1), ("oey_n", 1)];
    let mut shared: Vec<_> = widths.iter().map(|&(name, width)| (name, b.input(name, width))).collect();
    let (z, write_n) = (b.input("z", 1), b.net("write_n", 1));
    b.part("pull", Pull::up(1), &[("out", z)]);
    shared.extend([("cp", b.input("cp", 1)), ("z", z), ("we_n", write_n)]);
    let (low, high) = (b.input("low", 1), b.input("high", 1));
    let ends = SHIFTS.map(|name| b.input(name, 1));
    let links = [0, 1].map(|n| (0..3).map(|k| b.net(&format!("link {n} {k}"), 1)).collect::<Vec<_>>());
    let mut carry = b.input("cn", 1);
    for n in 0..4 {
        let mut pins = shared.clone();
        pins.push(("cn", carry));
        carry = b.net(&format!("cn4 {n}"), 1);
        pins.push(("cn4", carry));
        for name in ["da", "db", "y"] {
            pins.push((name, b.input(&format!("{name} {n}"), 4)));
        }
        for name in ["g_n", "p_n"] {
            pins.push((name, b.net(&format!("{name} {n}"), 1)));
        }
        for (k, links) in links.iter().enumerate() {
            pins.push((SHIFTS[2 * k], if n == 0 { ends[2 * k] } else { links[n - 1] }));
            pins.push((SHIFTS[2 * k + 1], if n == 3 { ends[2 * k + 1] } else { links[n] }));
        }
        pins.push(("lss_n", if n == 0 { low } else { high }));
        pins.push(("write_n", [write_n, high, high, low][n]));
        b.part(&format!("slice {n}"), Am2903::new(), &pins);
    }
    let mut b = b.run();
    b.set("low", 0);
    b.set("high", 1);
    let mut lines = 0;
    for (n, v) in vectors(include_str!("vectors/am2903_cascade.txt")).enumerate() {
        let [i, given, ab, da, db, y_in, _, y, flags, levels] = v[..] else { panic!("line {n}") };
        let at = format!("line {n}: {v:x?}");
        let control = |bit: u32| given >> bit & 1;
        b.set("cp", 0);
        b.set("i", i);
        b.set("a", ab >> 4);
        b.set("b", ab & 0xf);
        for (bit, name) in ["ien_n", "ea_n", "oeb_n", "oey_n"].iter().enumerate() {
            b.set(name, control(bit as u32));
        }
        for slice in 0..4 {
            let digit = |word: u64| word >> (4 * slice);
            b.set(&format!("da {slice}"), digit(da));
            b.set_value(&format!("db {slice}"), unless(control(2) == 0, 4, digit(db)));
            b.set_value(&format!("y {slice}"), unless(control(3) == 0, 4, digit(y_in)));
        }
        b.set_value("z", unless(control(5) == 1, 1, 0));
        // What the model has on the ends that the chips leave to others,
        // and the carry in that it takes from Z.
        b.set("cn", if control(6) == 1 { flags >> 3 & 1 } else { control(4) });
        for pin in SHIFTS {
            b.set_value(pin, Value::z(1));
        }
        b.settle();
        for (bit, pin) in SHIFTS.iter().enumerate() {
            if b.get(pin) == "z" {
                b.set(pin, levels >> bit & 1);
            }
        }
        b.settle();
        let found = (0..4).fold(0, |all, slice| all | b.number(&format!("y {slice}")) << (4 * slice));
        assert_eq!(found, y, "Y, {at}");
        let found = ["cn4 3", "g_n 3", "p_n 3", "z", "write_n"].map(|flag| b.number(flag));
        assert_eq!(found, [0, 1, 2, 3, 4].map(|bit| flags >> bit & 1), "Cn+16 N OVR Z ~WRITE, {at}");
        assert_eq!(SHIFTS.map(|pin| b.number(pin)), [0, 1, 2, 3].map(|bit| levels >> bit & 1), "{at}");
        b.set("cp", 1);
        b.settle();
        lines += 1;
    }
    assert!(lines >= 1216, "{lines}");
}

/// The code for compiled circuits does as the simulator's, whatever is on
/// the pins that go both ways.
#[test]
fn the_am2903_does_the_same_compiled() {
    let pins = Am2903::new().pins();
    let mut r = random(2903);
    let compared = crate::bench::check_two_state(
        &mut Am2903::new(),
        &mut Am2903::new(),
        40_000,
        100 * NS,
        |step, values, floating, _| {
            let special = r(3) == 0;
            for (n, pin) in pins.iter().enumerate().filter(|(_, pin)| pin.is_input()) {
                if pin.name == "cp" {
                    values[n] = step as u64 & 1;
                } else if step & 1 == 0 {
                    values[n] = r(1 << pin.width);
                    floating[n] = if r(8) == 0 { r(1 << pin.width) } else { 0 };
                    if pin.name == "i" && special {
                        (values[n], floating[n]) = (values[n] & 0x1e0, 0);
                    }
                }
            }
        },
    );
    assert!(compared > 400_000, "{compared}");
}

#[test]
fn what_an_am2903_knows_is_right() {
    let common = [
        ("i", 9),
        ("a", 4),
        ("b", 4),
        ("da", 4),
        ("cn", 1),
        ("ien_n", 1),
        ("we_n", 1),
        ("ea_n", 1),
        ("oeb_n", 1),
        ("oey_n", 1),
        ("lss_n", 1),
        ("cp", 1),
    ];
    let outputs = [("cn4", 1), ("g_n", 1), ("p_n", 1), ("z", 1)];
    let input = |step: u64, name: &str, random| match name {
        // F, which is DA, into every register; then what may be special.
        "i" if step % 300 < 64 => 0x1ed,
        "i" if random & 0x200 == 0 && random & 3 == 0 => random & 0x1e0,
        "b" if step % 300 < 64 => step >> 1 & 0xf,
        "ea_n" if step % 300 < 64 => 1,
        "ien_n" | "we_n" | "cn" if step % 300 < 64 => 0,
        _ => random,
    };
    // With the shift pins and DB and Y outputs, and then with them inputs.
    let shifts = SHIFTS.map(|name| (name, 1));
    let words = [("db", 4), ("y", 4)];
    for (name, place) in [("lss_n", 0), ("lss_n", 1), ("write_n", 0)] {
        let place = |step, pin: &str, random| match pin {
            "lss_n" if name == "write_n" => 1,
            "write_n" => 0,
            _ if pin == name => place,
            // Y is what goes into the registers.
            "oeb_n" | "oey_n" => (step % 300 >= 64) as u64 & random,
            _ => input(step, pin, random),
        };
        let mut pins = common.to_vec();
        if name == "write_n" {
            pins.push(("write_n", 1));
        }
        check_unknown(Am2903::new, &pins, &[&outputs[..], &shifts, &words].concat(), 64, place);
        let given = |step, pin: &str, random| match pin {
            "oeb_n" | "oey_n" => 1,
            _ => place(step, pin, random),
        };
        check_unknown(Am2903::new, &[&pins[..], &words].concat(), &outputs, 64, given);
    }
}

const LINKS: [&str; 4] = ["sio0", "sion", "qio0", "qion"];

#[test]
fn an_am2904_agrees_with_the_model() {
    let mut b = Board::new();
    let flags = ["iz", "ic", "in", "iovr"];
    let controls = ["ceu_n", "cem_n", "ez_n", "ec_n", "en_n", "eovr_n", "cx", "oey_n", "oect_n", "se_n"];
    let mut pins = vec![("i", b.input("i", 13)), ("y", b.input("y", 4)), ("cp", b.input("cp", 1))];
    let singles = flags.iter().chain(&controls).chain(&LINKS);
    pins.extend(singles.map(|&name| (name, b.input(name, 1))));
    pins.extend(["ct", "c0"].map(|name| (name, b.net(name, 1))));
    b.part("chip", Am2904::new(), &pins);
    let mut b = b.run();
    let mut lines = 0;
    for (n, v) in vectors(include_str!("vectors/am2904.txt")).enumerate() {
        let [i, status, given, y_in, ends, y, out, driven, levels] = v[..] else { panic!("line {n}") };
        let at = format!("line {n}: {v:x?}");
        b.set("cp", 0);
        b.set("i", i);
        for (names, bits) in [(&flags[..], status), (&controls[..], given)] {
            for (bit, name) in names.iter().enumerate() {
                b.set(name, bits >> bit & 1);
            }
        }
        b.set_value("y", unless(y < 0x10, 4, y_in));
        for (n, pin) in LINKS.iter().enumerate() {
            b.set_value(pin, unless(driven >> n & 1 == 1, 1, ends >> n & 1));
        }
        b.settle();
        // If the chip drove what the test does, the two would often clash.
        assert_eq!(b.number("y"), if y < 0x10 { y } else { y_in }, "Y, {at}");
        assert_eq!(b.number("c0"), out >> 1, "C0, {at}");
        let ct = if given >> 8 & 1 == 1 { "z".into() } else { (out & 1).to_string() };
        assert_eq!(b.get("ct"), ct, "CT, {at}");
        for (n, pin) in LINKS.iter().enumerate() {
            let expected = if driven >> n & 1 == 1 { levels } else { ends };
            assert_eq!(b.number(pin), expected >> n & 1, "{pin}, {at}");
        }
        b.set("cp", 1);
        b.settle();
        lines += 1;
    }
    assert!(lines >= 3000, "{lines}");
}

/// The code for compiled circuits against the simulator's, with anything
/// on the pins that go both ways.
#[test]
fn an_am2904_does_the_same_compiled() {
    check_compiled(Am2904::new);
}

#[test]
fn what_an_am2904_knows_is_right() {
    let common = [
        ("i", 13),
        ("iz", 1),
        ("ic", 1),
        ("in", 1),
        ("iovr", 1),
        ("ceu_n", 1),
        ("cem_n", 1),
        ("ez_n", 1),
        ("ec_n", 1),
        ("en_n", 1),
        ("eovr_n", 1),
        ("cx", 1),
        ("oey_n", 1),
        ("oect_n", 1),
        ("se_n", 1),
        ("cp", 1),
    ];
    let outputs = [("ct", 1), ("c0", 1)];
    // Both registers are cleared first; then shifts one way, whose other
    // ends are inputs, and the other way.
    for (way, ends) in [(0, ["sio0", "qio0"]), (1 << 10, ["sion", "qion"])] {
        let input = |step: u64, name: &str, random| match name {
            "i" if step % 300 < 4 => 3 | way,
            "i" => random & !(1 << 10) | way,
            "ceu_n" | "cem_n" | "ez_n" | "ec_n" | "en_n" | "eovr_n" if step % 300 < 4 => 0,
            "se_n" if step % 300 < 4 => 1,
            _ => random,
        };
        let ends = ends.map(|name| (name, 1));
        let others = LINKS.map(|name| (name, 1)).into_iter().filter(|pin| !ends.contains(pin));
        let outputs: Vec<_> = outputs.into_iter().chain([("y", 4)]).chain(others).collect();
        check_unknown(Am2904::new, &[&common[..], &ends].concat(), &outputs, 4, input);
        // Y as an input, for the machine status register.
        let given = |step, name: &str, random| if name == "oey_n" { 1 } else { input(step, name, random) };
        check_unknown(Am2904::new, &[&common[..], &[("y", 4)]].concat(), &outputs[..2], 4, given);
    }
}

const FILE: [(&str, u32); 9] = [
    ("a", 4),
    ("b", 4),
    ("d", 4),
    ("we1_n", 1),
    ("we2_n", 1),
    ("le", 1),
    ("alo_n", 1),
    ("oea_n", 1),
    ("oeb_n", 1),
];

#[test]
fn an_am29705_agrees_with_the_model() {
    let mut b = Board::new();
    let mut pins: Vec<_> = FILE.iter().map(|&(name, width)| (name, b.input(name, width))).collect();
    pins.extend(["ya", "yb"].map(|name| (name, b.net(name, 4))));
    b.part("chip", Am29705::new(), &pins);
    let mut b = b.run();
    b.set("we1_n", 1);
    let mut lines = 0;
    for (n, v) in vectors(include_str!("vectors/am29705.txt")).enumerate() {
        let [address, reg, d, controls, ya, yb] = v[..] else { panic!("line {n}") };
        let control = |bit: u32| controls >> bit & 1;
        // As the model has it: no word is written and no latch is open
        // while the addresses change, and a word is written before a latch
        // opens.
        for (name, level) in [("we1_n", 1), ("le", 0)] {
            b.set(name, level);
            b.settle();
        }
        for (name, value) in [("a", address), ("b", reg), ("d", d), ("we2_n", control(1))] {
            b.set(name, value);
        }
        for (name, bit) in [("alo_n", 3), ("oea_n", 4), ("oeb_n", 5)] {
            b.set(name, control(bit));
        }
        b.settle();
        for (name, bit) in [("we1_n", 0), ("le", 2)] {
            b.set(name, control(bit));
            b.settle();
        }
        for (name, y) in [("ya", ya), ("yb", yb)] {
            let expected = if y < 0x10 { format!("{y:04b}") } else { "zzzz".into() };
            assert_eq!(b.get(name), expected, "{name}, line {n}: {v:x?}");
        }
        lines += 1;
    }
    assert!(lines >= 3000, "{lines}");
}

/// With the clock on ~WE1 and LE, the words read keep still while one of
/// them is written, even if all the inputs change at once.
#[test]
fn an_am29705_is_a_clocked_register_file() {
    let mut b = Board::new();
    let clk = b.input("clk", 1);
    let mut pins = vec![("we1_n", clk), ("le", clk)];
    for (name, width) in FILE.into_iter().filter(|pin| !["we1_n", "le"].contains(&pin.0)) {
        pins.push((name, b.input(name, width)));
    }
    pins.extend(["ya", "yb"].map(|name| (name, b.net(name, 4))));
    b.part("chip", Am29705::new(), &pins);
    let mut b = b.run();
    b.set("alo_n", 1);
    let mut r = random(29705);
    let mut words = [0; 16];
    for _ in 0..500 {
        let [a, reg, d, off] = [r(16), r(16), r(16), r(2)];
        for (name, value) in [("clk", 1), ("a", a), ("b", reg), ("we2_n", off)] {
            b.set(name, value);
        }
        b.settle();
        let read = [words[a as usize], words[reg as usize]];
        assert_eq!([b.number("ya"), b.number("yb")], read);
        b.set("d", d);
        b.set("clk", 0);
        b.settle();
        assert_eq!([b.number("ya"), b.number("yb")], read);
        if off == 0 {
            words[reg as usize] = d;
        }
    }
}

#[test]
fn an_am29705_does_the_same_compiled() {
    check_compiled(Am29705::new);
}

#[test]
fn what_an_am29705_knows_is_right() {
    check_unknown(Am29705::new, &FILE, &[("ya", 4), ("yb", 4)], 2, |_, _, random| random);
}

const CONTROLLER: [(&str, u32); 8] =
    [("lb", 1), ("p_n", 8), ("i", 4), ("ie_n", 1), ("id_n", 1), ("gar_n", 1), ("ge_n", 1), ("cp", 1)];

#[test]
fn an_am2914_agrees_with_the_model() {
    let mut b = Board::new();
    let mut pins: Vec<_> = CONTROLLER.iter().map(|&(name, width)| (name, b.input(name, width))).collect();
    pins.extend([("m", b.input("m", 8)), ("s", b.input("s", 3)), ("v", b.net("v", 3))]);
    let outputs = ["ir_n", "rd_n", "pd", "gas_n", "gs_n", "so_n"];
    pins.extend(outputs.map(|name| (name, b.net(name, 1))));
    let ir_n = pins[pins.len() - outputs.len()].1;
    b.part("pull", Pull::up(1), &[("out", ir_n)]);
    b.part("chip", Am2914::new(), &pins);
    let mut b = b.run();
    let mut lines = 0;
    for (n, line) in vectors(include_str!("vectors/am2914.txt")).enumerate() {
        let [i, given, p_n, m_in, s_in, m, s, v, out] = line[..] else { panic!("line {n}") };
        let at = format!("line {n}: {line:x?}");
        b.set("cp", 0);
        for (bit, name) in ["lb", "ie_n", "id_n", "gar_n", "ge_n"].into_iter().enumerate() {
            b.set(name, given >> bit & 1);
        }
        b.set("i", i);
        b.set("p_n", p_n);
        b.set_value("m", unless(m < 0x100, 8, m_in));
        b.set_value("s", unless(s < 0x10, 3, s_in));
        b.settle();
        // A request that is over before the clock counts too, if it is to be
        // remembered, and unless the instruction clears it.
        if given & 1 == 0 && (i > 4 || given & 2 != 0) && n & 1 == 0 {
            b.set("p_n", 0xff);
            b.settle();
        }
        assert_eq!(b.number("m"), if m < 0x100 { m } else { m_in }, "M, {at}");
        assert_eq!(b.number("s"), if s < 0x10 { s } else { s_in }, "S, {at}");
        let number = if v < 0x10 { format!("{v:03b}") } else { "zzz".into() };
        assert_eq!(b.get("v"), number, "V, {at}");
        for (bit, name) in outputs.into_iter().enumerate() {
            assert_eq!(b.number(name), out >> bit & 1, "{name}, {at}");
        }
        b.set("cp", 1);
        b.settle();
        lines += 1;
    }
    assert!(lines >= 3000, "{lines}");
}

/// Three chips for 24 requests, the lower ones disabled by one another or by
/// an Am2902.
fn requests(look_ahead: bool) -> Running {
    let mut b = Board::new();
    let shared = [("i", 4), ("ie_n", 1), ("cp", 1), ("lb", 1), ("s", 3)];
    let mut shared: Vec<_> = shared.iter().map(|&(name, width)| (name, b.input(name, width))).collect();
    shared.extend([("v", b.net("v", 3)), ("ir_n", b.net("ir_n", 1))]);
    let ir_n = shared.last().unwrap().1;
    b.part("pull", Pull::up(1), &[("out", ir_n)]);
    let singles =
        |b: &mut Board, name: &str| [0, 1, 2].map(|chip: usize| b.net(&format!("{name} {chip}"), 1));
    let [rd_n, pd, gas_n, gs_n, so_n, id_n] =
        ["rd_n", "pd", "gas_n", "gs_n", "so_n", "id_n"].map(|name| singles(&mut b, name));
    let low = b.net("low", 1);
    b.part("low", Input::new(Value::zero(1)), &[("out", low)]);
    for chip in 0..3 {
        let mut pins = shared.clone();
        for (name, width) in [("p_n", 8), ("m", 8), ("ge_n", 1)] {
            pins.push((name, b.input(&format!("{name} {chip}"), width)));
        }
        let disable = match chip {
            2 => so_n[2],
            _ if look_ahead => id_n[chip],
            _ => rd_n[chip + 1],
        };
        pins.extend([("id_n", disable), ("gar_n", if chip == 0 { low } else { gas_n[chip - 1] })]);
        pins.extend([("rd_n", rd_n[chip]), ("pd", pd[chip]), ("gas_n", gas_n[chip])]);
        pins.extend([("gs_n", gs_n[chip]), ("so_n", so_n[chip])]);
        b.part(&format!("chip {chip}"), Am2914::new(), &pins);
    }
    if look_ahead {
        let def = crate::dip::all().find(|d| d.name == "am2902").unwrap();
        // The other inputs are open, which is 1.
        let pins = [("Cn", so_n[2]), ("~P0", pd[2]), ("~P1", pd[1]), ("Cn+x", id_n[1]), ("Cn+y", id_n[0])];
        b.part("ahead", crate::dip::DipChip::new(def, &def.families()[0]), &pins);
    }
    b.run()
}

#[test]
fn three_am2914s_agree_with_the_model() {
    for look_ahead in [false, true] {
        let mut b = requests(look_ahead);
        let mut lines = 0;
        for (n, line) in vectors(include_str!("vectors/am2914_cascade.txt")).enumerate() {
            let [i, ie_n, p_n, m, group, s_in, s, v, out] = line[..] else { panic!("line {n}") };
            let at = format!("line {n}, look-ahead {look_ahead}: {line:x?}");
            let reads_mask = ie_n == 0 && matches!(i, 3 | 7);
            for (name, value) in [("cp", 0), ("i", i), ("ie_n", ie_n)] {
                b.set(name, value);
            }
            b.set_value("s", unless(s < 0x10, 3, s_in));
            for chip in 0..3 {
                b.set(&format!("p_n {chip}"), p_n >> (8 * chip) & 0xff);
                b.set_value(&format!("m {chip}"), unless(reads_mask, 8, m >> (8 * chip) & 0xff));
                b.set(&format!("ge_n {chip}"), (chip != group) as u64);
            }
            b.settle();
            assert_eq!(b.number("s"), if s < 0x10 { s } else { s_in }, "S, {at}");
            let number = if v < 0x10 { format!("{v:03b}") } else { "zzz".into() };
            assert_eq!(b.get("v"), number, "V, {at}");
            let names = ["ir_n", "rd_n 0", "rd_n 1", "rd_n 2", "gs_n 0", "gs_n 1", "gs_n 2", "so_n 2"];
            for (bit, name) in names.into_iter().enumerate() {
                assert_eq!(b.number(name), out >> bit & 1, "{name}, {at}");
            }
            b.set("cp", 1);
            b.settle();
            lines += 1;
        }
        assert!(lines >= 2000, "{lines}");
    }
}

/// With `lb` 0 a pulse between two clocks is remembered, and with 1 it is
/// not; and a chip that was never cleared knows its state, whatever the
/// first moment was like.
#[test]
fn an_am2914_remembers_a_pulse() {
    for lb in [0, 1] {
        let mut b = Board::new();
        let mut pins: Vec<_> = CONTROLLER.iter().map(|&(name, width)| (name, b.input(name, width))).collect();
        pins.extend([("v", b.net("v", 3)), ("ir_n", b.net("ir_n", 1))]);
        b.part("chip", Am2914::new(), &pins);
        let mut b = b.run();
        for (name, value) in [("p_n", 0xff), ("lb", lb), ("i", 15), ("id_n", 1)] {
            b.set(name, value);
        }
        let clock = |b: &mut Running| {
            for level in [0, 1] {
                b.set("cp", level);
                b.settle();
            }
        };
        // The inputs were 0, requests, when it started.
        b.set("lb", 1);
        clock(&mut b);
        b.set("lb", lb);
        clock(&mut b);
        assert_eq!(b.get("ir_n"), "z");
        for p_n in [0xdf, 0xff] {
            b.set("p_n", p_n);
            b.settle();
        }
        clock(&mut b);
        assert_eq!(b.get("ir_n"), if lb == 0 { "0" } else { "z" });
        b.set("i", 5);
        b.settle();
        assert_eq!(b.get("v"), if lb == 0 { "101" } else { "zzz" });
    }
}

#[test]
fn an_am2914_does_the_same_compiled() {
    check_compiled(Am2914::new);
}

#[test]
fn what_an_am2914_knows_is_right() {
    let outputs = [("v", 3), ("ir_n", 1), ("rd_n", 1), ("pd", 1), ("gas_n", 1), ("gs_n", 1), ("so_n", 1)];
    let buses = [("m", 8), ("s", 3)];
    // It is cleared first.
    let input = |step: u64, name: &str, random| match name {
        "i" | "ie_n" if step % 300 < 4 => 0,
        // Few requests at once, and most instructions enabled.
        "p_n" => random | (step * 37) & 0xff,
        "ie_n" => random & step >> 1,
        _ => random,
    };
    check_unknown(Am2914::new, &CONTROLLER, &[&outputs[..], &buses].concat(), 4, input);
    // `m` and `s` as inputs, without the instructions that drive them.
    let given = |step, name: &str, random| match (name, input(step, name, random)) {
        ("i", 3 | 6 | 7) => 14,
        (_, value) => value,
    };
    check_unknown(Am2914::new, &[&CONTROLLER[..], &buses].concat(), &outputs, 4, given);
}
