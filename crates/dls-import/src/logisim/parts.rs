//! What each of Logisim's components is among our parts.

use std::collections::{BTreeMap, BTreeSet};

use dls_format::{MemoryInterface, PartKind, Shift};

use super::read::{Component, Settings};
use super::shape;
use crate::recipe::{Made, Recipe, add, chip, constant, contents, ram, source};

/// What is known about a component's surroundings.
pub struct Around<'a> {
    /// The version of the file.
    pub version: (u32, u32),
    /// All of its pins.
    pub pins: &'a BTreeSet<String>,
    /// The pins that are connected to anything.
    pub used: &'a BTreeSet<String>,
    /// The pins that are always all 0 or all 1.
    pub fixed: &'a BTreeMap<String, bool>,
}

impl Around<'_> {
    fn is_used(&self, pin: &str) -> bool {
        self.used.contains(pin)
    }

    /// An enable pin that can be 0: one left open is 1.
    fn enable(&self, r: &mut Recipe, pin: &str) -> Option<String> {
        (self.is_used(pin) && self.fixed.get(pin) != Some(&true)).then(|| r.input(pin, 1))
    }

    /// A pin that acts when it is 1, and can be.
    fn action(&self, r: &mut Recipe, pin: &str) -> Option<String> {
        (self.is_used(pin) && self.fixed.get(pin) != Some(&false)).then(|| r.input(pin, 1))
    }

    /// An input that is 0 if nothing is connected to it.
    fn or_zero(&self, r: &mut Recipe, pin: &str, width: u32) -> String {
        if self.is_used(pin) { r.input(pin, width) } else { r.constant(0, width) }
    }
}

/// Something to tell about a part, and whether it keeps the circuit from
/// working.
pub type Remarks = Vec<(bool, String)>;

/// What an input of a component does nothing at, if there is such a value:
/// the one that Logisim takes it for when it is not connected.
pub fn idle(c: &Component, pin: &str, original: bool) -> Option<bool> {
    let negated = || pin.strip_prefix("in").is_some_and(|n| c.settings.is(&format!("negate{n}"), false));
    match (c.kind.as_str(), pin) {
        (_, "out") => None,
        ("AND Gate" | "NAND Gate", _) => Some(!negated()),
        ("OR Gate" | "NOR Gate" | "XOR Gate" | "XNOR Gate" | "Odd Parity" | "Even Parity", _) => {
            Some(negated())
        }
        ("Controlled Buffer" | "Controlled Inverter", "en") => Some(false),
        ("RAM", "we") => Some(original),
        // Without its upper half, a dividend may be less than 0.
        ("Divider", "c_in") => None,
        (_, "set" | "reset" | "clr" | "ld" | "c_in" | "T" | "J" | "K" | "S" | "R") => Some(false),
        (_, "en" | "cs" | "oe" | "up" | "shift") => Some(true),
        _ => None,
    }
}

/// Whether the signal is inverted for one of these settings.
fn is_low(s: &Settings) -> bool {
    matches!(s.text("trigger"), "falling" | "low")
}

pub fn make(c: &Component, around: &Around<'_>, notes: &mut Remarks) -> Made {
    let s = &c.settings;
    let original = around.version < (2, 8);
    let kind = c.kind.trim_end_matches(" Gate").to_lowercase().replace([' ', '-'], "_");
    let usual_width = match c.kind.as_str() {
        "Adder" | "Subtractor" | "Multiplier" | "Divider" | "Negator" | "Comparator" | "Shifter"
        | "Register" | "Counter" | "Random" | "BitSelector" => 8,
        _ => 1,
    };
    let mut width = s.width("width", usual_width);
    let select = s.width("select", 1).min(8);
    let mut r = Recipe::new(&kind, BTreeSet::new());
    match c.kind.as_str() {
        "AND Gate" | "OR Gate" | "NAND Gate" | "NOR Gate" | "XOR Gate" | "XNOR Gate" | "Odd Parity"
        | "Even Parity" => return gate(c, around, &kind, width),
        "NOT Gate" => {
            let (i, o) = (r.input("in", width), r.output("out", width));
            r.add("not", PartKind::Not { width }, &[("in", &i), ("out", &o)]);
        }
        "Buffer" => {
            let (i, o) = (r.input("in", width), r.output("out", width));
            r.add("buffer", PartKind::Buffer { width }, &[("in", &i), ("out", &o)]);
        }
        "Controlled Buffer" | "Controlled Inverter" => {
            let mut i = r.input("in", width);
            let (en, o) = (r.input("en", 1), r.output("out", width));
            if c.kind == "Controlled Inverter" {
                i = r.invert(&i, width);
            }
            r.add("driver", PartKind::TriState { width }, &[("in", &i), ("en", &en), ("out", &o)]);
        }

        // Both let through only one way.
        "Transistor" => {
            let (i, gate, o) = (r.input("in", width), r.input("gate", 1), r.output("out", width));
            let is_p = s.text_or("type", "p") == "p";
            let on = if is_p { r.invert(&gate, 1) } else { gate };
            if around.version < (3, 0) {
                let pins = [("in", &*i), ("en", &on), ("out", &o)];
                r.add("driver", PartKind::TriState { width }, &pins);
            } else if width == 1 {
                // A P one passes only a 1, and an N one only a 0.
                let passed = if is_p { i } else { r.invert(&i, 1) };
                let en = and(&mut r, &on, &passed);
                let value = r.constant(u64::from(is_p), 1);
                r.add("driver", PartKind::TriState { width: 1 }, &[("in", &value), ("en", &en), ("out", &o)]);
            } else {
                return Made::Missing(Some("one of several bits"));
            }
        }
        "Transmission Gate" => {
            let (i, p, n) = (r.input("in", width), r.input_not("p", 1), r.input("n", 1));
            let (en, o) = (and(&mut r, &p, &n), r.output("out", width));
            r.add("driver", PartKind::TriState { width }, &[("in", &i), ("en", &en), ("out", &o)]);
        }

        "Constant" => source(&mut r, constant(s.number("value", 1) as u64, width), width),
        "Ground" => source(&mut r, constant(0, width), width),
        "Power" => source(&mut r, constant(u64::MAX, width), width),
        "Pull Resistor" => match s.text_or("pull", "0") {
            "0" => source(&mut r, PartKind::PullDown { width }, width),
            "1" => source(&mut r, PartKind::PullUp { width }, width),
            _ => return Made::Missing(Some("one that pulls to an error")),
        },
        "Power-On Reset" => {
            source(&mut r, constant(0, 1), 1);
            notes.push((false, "gives no reset when the circuit starts: it is a constant".into()));
        }
        "Button" => source(&mut r, PartKind::Button { active_low: s.text("press") == "passive" }, 1),
        "Probe" => {
            r.input("pin", width);
            r.add("probe", PartKind::Probe { width, format: Default::default() }, &[("in", "pin")]);
        }
        "LED" => {
            r.input("pin", 1);
            if s.is("active", true) {
                r.add("led", PartKind::Led, &[("in", "pin")]);
            } else {
                // One part, for an inverter and an LED would be in a circuit
                // of their own, where nobody sees it.
                let mut led = chip("rgb_led");
                if let PartKind::Chip { params, .. } = &mut led {
                    params.insert("common".into(), "anode".into());
                }
                r.add("led", led, &[("r", "pin")]);
            }
        }
        "Hex Digit Display" => {
            r.input("d", 4);
            r.add("digit", PartKind::Probe { width: 4, format: Default::default() }, &[("in", "d")]);
            let point = if around.is_used("dp") { ", without the point" } else { "" };
            notes.push((false, format!("shows its value as a probe does{point}")));
        }
        "7-Segment Display" => {
            let segments = ["a", "b", "c", "d", "e", "f", "g", "dp"];
            for pin in segments {
                r.input(pin, 1);
            }
            let mut digit = chip("7seg");
            if let (PartKind::Chip { params, .. }, false) = (&mut digit, s.is("active", true)) {
                params.insert("common".into(), "anode".into());
            }
            r.add("digit", digit, &segments.map(|p| (p, p)));
        }

        "DotMatrix" => {
            let (cols, rows) = shape::matrix_size(s);
            let (wiring, pins) = match s.text_or("inputtype", "column") {
                "select" => (
                    "crossed",
                    vec![("cols".to_string(), "col".to_string(), cols), ("rows".into(), "row".into(), rows)],
                ),
                "row" => ("rows", (0..rows).map(|i| (format!("row{i}"), format!("r{i}"), cols)).collect()),
                _ => ("columns", (0..cols).map(|i| (format!("col{i}"), format!("c{i}"), rows)).collect()),
            };
            let mut matrix = chip("led_matrix");
            if let PartKind::Chip { params, .. } = &mut matrix {
                let color = lamp(s.text_or("color", "#00ff00"));
                let (cols, rows) = (cols.to_string(), rows.to_string());
                // Its LEDs are as far apart as they were.
                let given = [
                    ("cols", &*cols),
                    ("rows", &rows),
                    ("wiring", wiring),
                    ("order", "msb"),
                    ("color", color),
                    ("size", "2"),
                ];
                params.extend(given.map(|(name, value)| (name.to_string(), value.to_string())));
            }
            let pins: Vec<(String, String)> = pins
                .into_iter()
                .filter(|(pin, ..)| around.is_used(pin))
                .map(|(pin, ours, width)| (ours, r.input(&pin, width)))
                .collect();
            add_all(&mut r, "matrix", matrix, &pins);
            return Made::Recipe(r);
        }

        "Multiplexer" => {
            let enable = shape::has_enable(c, around.version);
            r.input("sel", select);
            let mut pins = vec![("sel".to_string(), "sel".to_string())];
            pins.extend((0..1 << select).map(|i| (format!("in{i}"), r.input(&format!("in{i}"), width))));
            let en = if enable { around.enable(&mut r, "en") } else { None };
            r.output("out", width);
            pins.push(("out".into(), if en.is_some() { "chosen" } else { "out" }.into()));
            add_all(&mut r, "mux", PartKind::Mux { width, select }, &pins);
            if let Some(en) = en {
                gated(&mut r, "chosen", &en, "out", width, floats(s, original));
            }
        }
        "Demultiplexer" | "Decoder" => {
            width = if c.kind == "Decoder" { 1 } else { width };
            r.input("sel", select);
            let data = (c.kind == "Demultiplexer").then(|| r.input("in", width));
            let enable = shape::has_enable(c, around.version);
            let en = if enable { around.enable(&mut r, "en") } else { None };
            let open = s.is("tristate", false);
            if en.is_some() && floats(s, original) != open {
                let (now, then) = if open { ("open", "0") } else { ("0", "open") };
                notes.push((false, format!("has outputs that are {now} when it is not enabled, not {then}")));
            }
            let outs: Vec<String> = (0..1 << select).map(|i| r.output(&format!("out{i}"), width)).collect();
            let mut pins = vec![("in".to_string(), "sel".to_string())];
            let is_plain = !open && width == 1;
            let picks = match (&data, en) {
                (Some(data), Some(en)) if is_plain => Some(and(&mut r, &en, data)),
                (Some(data), None) if is_plain => Some(data.clone()),
                (_, en) => en,
            };
            pins.extend(picks.map(|p| ("en".into(), p)));
            for (i, out) in outs.iter().enumerate() {
                let pick = if is_plain { out.clone() } else { format!("pick{i}") };
                if !is_plain {
                    let data = data.clone().unwrap_or_else(|| r.constant(1, 1));
                    gated(&mut r, &data, &pick, out, width, open);
                }
                pins.push((format!("out{i}"), pick));
            }
            add_all(&mut r, "decoder", PartKind::Decoder { select }, &pins);
        }
        "Priority Encoder" => {
            let select = s.width("select", 3).min(6);
            let inputs: Vec<String> = (0..1 << select).map(|i| r.input(&format!("in{i}"), 1)).collect();
            let en = around.enable(&mut r, "en");
            r.output("out", select);
            let (group, none) = (around.is_used("group"), around.is_used("en_out"));
            let mut pins: Vec<(String, String)> =
                (0..).zip(inputs).map(|(i, n)| (format!("in{i}"), n)).collect();
            pins.push(("out".into(), if en.is_some() { "first" } else { "out" }.into()));
            if group {
                r.output("group", 1);
            }
            let valid = if group && en.is_none() { "group" } else { "valid" };
            if group || none {
                pins.push(("valid".into(), valid.into()));
            }
            add_all(&mut r, "encoder", PartKind::Encoder { select }, &pins);
            if none {
                r.output("en_out", 1);
                let idle = r.invert(valid, 1);
                let all = [idle].into_iter().chain(en.clone()).collect::<Vec<_>>();
                join_gate(&mut r, |inputs, width| PartKind::And { inputs, width }, &all, "en_out", 1);
            }
            if let Some(en) = en {
                gated(&mut r, "first", &en, "out", select, floats(s, original));
                if group {
                    let pins = [("in0", valid), ("in1", &en), ("out", "group")];
                    r.add("and", PartKind::And { inputs: 2, width: 1 }, &pins);
                }
            }
            r.name = format!("encoder{}", 1 << select);
            return Made::Recipe(r);
        }
        "BitSelector" | "Bit Selector" => {
            let group = s.width("group", 1).min(width);
            let (groups, select) = shape::groups(s);
            r.input("in", width);
            r.input("sel", select);
            r.output("out", group);
            let mut fields: Vec<(String, u32)> = Vec::new();
            for i in 0..groups {
                fields.push((format!("group{i}"), group.min(width - i * group)));
            }
            let named: Vec<(&str, u32)> = fields.iter().map(|(n, w)| (n.as_str(), *w)).collect();
            r.tap("in", &named, false);
            let mut zero = None;
            let mut pins = vec![("sel".to_string(), "sel".to_string()), ("out".into(), "out".into())];
            for i in 0..1 << select {
                let net = match fields.get(i) {
                    Some((name, w)) if *w == group => name.clone(),
                    Some((name, w)) => {
                        let rest = r.constant(0, group - w);
                        r.join(&[(name, *w), (&rest, group - w)])
                    }
                    None => zero.get_or_insert_with(|| r.constant(0, group)).clone(),
                };
                pins.push((format!("in{i}"), net));
            }
            add_all(&mut r, "mux", PartKind::Mux { width: group, select }, &pins);
        }
        "Splitter" => return splitter(s, around, r),
        "Bit Extender" => return extender(s, original, r),

        "Adder" => {
            let mut pins = vec![("a", r.input("a", width)), ("b", r.input("b", width))];
            pins.extend(around.action(&mut r, "c_in").map(|n| ("cin", n)));
            pins.extend([("sum", r.output("out", width)), ("cout", r.output("c_out", 1))]);
            add(&mut r, "adder", PartKind::Adder { width }, &pins);
        }
        "Subtractor" => {
            // a - b - borrow = a + not b + not borrow; a borrow is no carry.
            let (a, b) = (r.input("a", width), r.input_not("b", width));
            let borrow = around.action(&mut r, "c_in");
            let ci = match borrow {
                Some(n) => r.invert(&n, 1),
                None => r.constant(1, 1),
            };
            r.output("out", width);
            let mut pins = vec![("a", a), ("b", b), ("cin", ci), ("sum", "out".into())];
            if around.is_used("c_out") {
                r.output("c_out", 1);
                pins.push(("cout", "carry".into()));
                r.add("not", PartKind::Not { width: 1 }, &[("in", "carry"), ("out", "c_out")]);
            }
            add(&mut r, "adder", PartKind::Adder { width }, &pins);
        }
        "Negator" => {
            let a = r.input_not("in", width);
            let o = r.output("out", width);
            let (zero, one) = (r.constant(0, width), r.constant(1, 1));
            let pins = [("a", &*a), ("b", &zero), ("cin", &one), ("sum", &o)];
            r.add("adder", PartKind::Adder { width }, &pins);
        }
        "Comparator" => {
            let (a, b) = (r.input("a", width), r.input("b", width));
            let signed = s.text("mode") != "unsigned";
            let (gt, eq, lt) = (r.output("gt", 1), r.output("eq", 1), r.output("lt", 1));
            let pins = [("a", &*a), ("b", &b), ("lt", &lt), ("eq", &eq), ("gt", &gt)];
            r.add("comparator", PartKind::Comparator { width, signed }, &pins);
        }

        "D Flip-Flop" | "T Flip-Flop" | "J-K Flip-Flop" | "S-R Flip-Flop" => {
            return flip_flop(c, around, r, notes);
        }
        "Multiplier" | "Divider" => {
            let signed = match s.text_or("mode", "unsigned") {
                "unsigned" => false,
                "twosComplement" => true,
                _ => return Made::Missing(Some("one of a signed and an unsigned number")),
            };
            let mut pins = vec![("a", r.input("a", width)), ("b", r.input("b", width))];
            let (low, high) = (r.output("out", width), r.output("c_out", width));
            let more = around.is_used("c_in").then(|| r.input("c_in", width));
            if c.kind == "Multiplier" {
                pins.extend(more.map(|n| ("add", n)));
                pins.extend([("low", low), ("high", high)]);
                add(&mut r, "multiplier", PartKind::Multiplier { width, signed }, &pins);
            } else {
                pins.extend(more.map(|n| ("high", n)));
                pins.extend([("q", low), ("r", high)]);
                add(&mut r, "divider", PartKind::Divider { width, signed }, &pins);
            }
        }
        "Shifter" => {
            let shift = match s.text_or("shift", "ll") {
                "lr" => Shift::Right,
                "ar" => Shift::Arithmetic,
                "rl" => Shift::RotateLeft,
                "rr" => Shift::RotateRight,
                _ => Shift::Left,
            };
            let (i, by) = (r.input("in", width), r.input("by", shape::bits_for(width)));
            let o = r.output("out", width);
            r.add("shifter", PartKind::Shifter { width, shift }, &[("in", &i), ("by", &by), ("out", &o)]);
        }
        "Random" => {
            let mut pins = vec![("clk", clock(&mut r, s, around))];
            pins.extend(around.enable(&mut r, "en").map(|n| ("en", n)));
            pins.extend(around.action(&mut r, "clr").map(|n| ("clr", n)));
            pins.push(("q", r.output("Q", width)));
            let seed = s.number("seed", 0) as u64;
            add(&mut r, "random", PartKind::Random { width, seed }, &pins);
        }
        "Shift Register" => {
            let length = s.number("length", 8).clamp(1, 64) as u32;
            let mut pins = vec![("clk", clock(&mut r, s, around))];
            if around.is_used("in") {
                pins.push(("in", r.input("in", width)));
            }
            pins.extend(around.enable(&mut r, "shift").map(|n| ("shift", n)));
            pins.extend(around.action(&mut r, "clr").map(|n| ("clr", n)));
            // The stages with a wire at them, the first lowest.
            let used = |name: &str| -> Vec<(String, u32)> {
                let pins = (0..length).map(|i| format!("{name}{i}"));
                pins.map(|pin| (if around.is_used(&pin) { pin } else { String::new() }, width)).collect()
            };
            if let Some(load) = around.action(&mut r, "ld") {
                let stages = used("D");
                for (pin, _) in stages.iter().filter(|(pin, _)| !pin.is_empty()) {
                    r.input(pin, width);
                }
                let stages: Vec<(&str, u32)> = stages.iter().map(|(n, w)| (n.as_str(), *w)).collect();
                pins.extend([("load", load), ("d", r.join(&stages))]);
            }
            let stages = used("Q");
            for (pin, _) in stages.iter().filter(|(pin, _)| !pin.is_empty()) {
                r.output(pin, width);
            }
            if around.is_used("out") {
                pins.push(("out", r.output("out", width)));
            }
            let parallel = stages.iter().any(|(pin, _)| !pin.is_empty());
            if parallel {
                pins.push(("q", "stages".into()));
            }
            let kind = PartKind::ShiftRegister { width, length, initial: Some("0".into()) };
            add(&mut r, "shift", kind, &pins);
            if parallel {
                let stages: Vec<(&str, u32)> = stages.iter().map(|(n, w)| (n.as_str(), *w)).collect();
                r.tap("stages", &stages, false);
            }
        }
        "Register" => {
            let d = r.input("D", width);
            let clock = clock(&mut r, s, around);
            let (en, clear) = (around.enable(&mut r, "en"), around.action(&mut r, "clr"));
            r.output("Q", width);
            if shape::is_level(s) {
                let open = match en {
                    Some(en) => and(&mut r, &clock, &en),
                    None => clock,
                };
                let mut pins = vec![("q", "kept".to_string())];
                pins.extend(clear.clone().map(|n| ("clr", n)));
                let reg = PartKind::Register { width, initial: Some("0".into()) };
                kept(&mut r, reg, pins, &d, &open, clear.as_slice(), width);
            } else {
                let mut pins = vec![("d", d), ("clk", clock)];
                pins.extend(en.map(|n| ("en", n)));
                pins.extend(clear.map(|n| ("clr", n)));
                pins.push(("q", "Q".into()));
                add(&mut r, "reg", PartKind::Register { width, initial: Some("0".into()) }, &pins);
            }
        }
        "Counter" => {
            if shape::is_level(s) {
                return Made::Missing(Some("one that counts at a level"));
            }
            counter(s, around, original, width, &mut r);
        }

        "ROM" => {
            let (addr_width, width) = (s.width("addrWidth", 8), s.width("dataWidth", 8));
            if addr_width > 24 {
                return Made::Missing(Some("one of more than 16 Mi words"));
            }
            let kind = PartKind::Rom {
                addr_width,
                data_width: width,
                contents: Some(contents(words(s), addr_width, width, 0)),
                image: None,
                byte_order: Default::default(),
                interface: MemoryInterface::Basic,
                write_time: None,
            };
            let mut pins = vec![("addr", r.input("A", addr_width))];
            pins.extend(chosen(&mut r, s, around).map(|n| ("oe", n)));
            pins.push(("data", r.output("D", width)));
            add(&mut r, "rom", kind, &pins);
            return Made::Recipe(r);
        }
        "RAM" => return memory(s, around, r, notes),
        _ => return Made::Missing(None),
    }
    if width > 1 {
        r.name = format!("{}_{width}bit", r.name);
    }
    Made::Recipe(r)
}

/// Our lamp color that is the nearest to `#rrggbb`, whatever follows.
fn lamp(color: &str) -> &'static str {
    let digits = color.trim_start_matches('#').get(..6).unwrap_or("");
    let wanted = u32::from_str_radix(digits, 16).unwrap_or(0xff00);
    let far = |name: &&str| {
        let ours = dls_format::parts_lamp_color(name).unwrap_or(0);
        [0, 8, 16].map(|at| (wanted >> at & 0xff).abs_diff(ours >> at & 0xff).pow(2)).iter().sum::<u32>()
    };
    ["red", "green", "yellow", "amber", "blue", "white"].into_iter().min_by_key(far).unwrap_or("red")
}

/// Whether what is not enabled leaves its outputs open.
fn floats(s: &Settings, original: bool) -> bool {
    s.text_or("disabled", if original { "Z" } else { "0" }) == "Z"
}

fn add_all(r: &mut Recipe, name: &str, kind: PartKind, pins: &[(String, String)]) {
    let pins: Vec<(&str, &str)> = pins.iter().map(|(p, n)| (p.as_str(), n.as_str())).collect();
    r.add(name, kind, &pins);
}

/// The net that is 1 if both are.
fn and(r: &mut Recipe, a: &str, b: &str) -> String {
    let out = format!("{a}_and_{b}");
    r.add("and", PartKind::And { inputs: 2, width: 1 }, &[("in0", a), ("in1", b), ("out", &out)]);
    out
}

/// A gate of a kind with all of `nets` as its inputs, or a buffer.
fn join_gate(r: &mut Recipe, kind: fn(usize, u32) -> PartKind, nets: &[String], out: &str, width: u32) {
    if let [net] = nets {
        r.add("buffer", PartKind::Buffer { width }, &[("in", net), ("out", out)]);
        return;
    }
    let mut pins: Vec<(String, String)> =
        nets.iter().enumerate().map(|(i, n)| (format!("in{i}"), n.clone())).collect();
    pins.push(("out".into(), out.into()));
    add_all(r, "gate", kind(nets.len(), width), &pins);
}

/// `net` on `out` while `en` is 1; otherwise it is open or 0.
fn gated(r: &mut Recipe, net: &str, en: &str, out: &str, width: u32, open: bool) {
    if open {
        r.add("driver", PartKind::TriState { width }, &[("in", net), ("en", en), ("out", out)]);
    } else if width == 1 {
        r.add("and", PartKind::And { inputs: 2, width }, &[("in0", net), ("in1", en), ("out", out)]);
    } else {
        let zero = r.constant(0, width);
        let pins = [("in0", &*zero), ("in1", net), ("sel", en), ("out", out)];
        r.add("mux", PartKind::Mux { width, select: 1 }, &pins);
    }
}

/// A gate leaves out the inputs that nothing is connected to.
fn gate(c: &Component, around: &Around<'_>, kind: &str, width: u32) -> Made {
    let s = &c.settings;
    let n = shape::gate_inputs(s, around.version < (2, 8));
    let mut inputs: Vec<usize> = (0..n).filter(|i| around.is_used(&format!("in{i}"))).collect();
    if inputs.is_empty() {
        inputs = (0..n).collect();
    }
    // The first input is the uppermost or leftmost whichever way it faces;
    // ours turns with the gate.
    if matches!(s.facing("east"), 1 | 2) {
        inputs.reverse();
    }
    let negated = (0..n).filter(|i| s.is(&format!("negate{i}"), false)).map(|i| format!("in{i}")).collect();
    let mut r = Recipe::new(format!("{kind}{}", inputs.len()), negated);
    if width > 1 {
        r.name = format!("{}_{width}bit", r.name);
    }
    let mut nets: Vec<String> = inputs.iter().map(|i| r.input(&format!("in{i}"), width)).collect();
    r.output("out", width);
    let is_parity = c.kind.ends_with("Parity");
    let inverts = matches!(c.kind.as_str(), "NAND Gate" | "NOR Gate" | "XNOR Gate" | "Even Parity");
    let is_xor = is_parity || c.kind.starts_with('X');
    let open = match s.text_or("out", "01") {
        "01" => None,
        _ if width > 1 => return Made::Missing(Some("one of several bits that leaves its output open")),
        text => Some(text == "0Z"),
    };
    let out = if open.is_some() { "value" } else { "out" };
    if is_xor && !is_parity && s.text("xor") != "odd" && nets.len() > 2 {
        // 1 if exactly one of its inputs is.
        let last = nets.pop().unwrap_or_default();
        let mut any = nets[0].clone();
        let mut several = Vec::new();
        for (i, net) in nets[1..].iter().chain([&last]).enumerate() {
            let (more, both) = (format!("any{i}"), format!("both{i}"));
            let pins = |out| [("in0", any.as_str()), ("in1", net.as_str()), ("out", out)];
            r.add("and", PartKind::And { inputs: 2, width }, &pins(&both));
            r.add("or", PartKind::Or { inputs: 2, width }, &pins(&more));
            several.push(both);
            any = more;
        }
        join_gate(&mut r, |inputs, width| PartKind::Nor { inputs, width }, &several, "single", width);
        let last =
            if inverts { PartKind::Nand { inputs: 2, width } } else { PartKind::And { inputs: 2, width } };
        r.add("out", last, &[("in0", &any), ("in1", "single"), ("out", out)]);
    } else if let ([net], true) = (&nets[..], inverts) {
        r.add("not", PartKind::Not { width }, &[("in", net), ("out", out)]);
    } else {
        let kind: fn(usize, u32) -> PartKind = match (c.kind.as_str(), inverts) {
            ("AND Gate", _) => |inputs, width| PartKind::And { inputs, width },
            ("NAND Gate", _) => |inputs, width| PartKind::Nand { inputs, width },
            ("OR Gate", _) => |inputs, width| PartKind::Or { inputs, width },
            ("NOR Gate", _) => |inputs, width| PartKind::Nor { inputs, width },
            (_, false) => |inputs, width| PartKind::Xor { inputs, width },
            (_, true) => |inputs, width| PartKind::Xnor { inputs, width },
        };
        join_gate(&mut r, kind, &nets, out, width);
    }
    if let Some(low) = open {
        // It only gives the one value that it drives.
        let drives = if low { r.invert(out, 1) } else { out.to_string() };
        let value = r.constant(u64::from(!low), 1);
        r.add("driver", PartKind::TriState { width: 1 }, &[("in", &value), ("en", &drives), ("out", "out")]);
    }
    Made::Recipe(r)
}

/// One bus tap if every end takes bits that lie side by side; otherwise
/// those of an end are first joined.
fn splitter(s: &Settings, around: &Around<'_>, mut r: Recipe) -> Made {
    let width = s.width("incoming", 2);
    let ends = s.number("fanout", 2).clamp(1, 64) as usize;
    let mut runs: Vec<(Option<usize>, u32)> = Vec::new();
    for bit in 0..width as usize {
        let end = shape::end_of(s, bit).filter(|&e| e < ends);
        match runs.last_mut() {
            Some((last, n)) if *last == end => *n += 1,
            _ => runs.push((end, 1)),
        }
    }
    r.input("whole", width);
    let mut names = Vec::new();
    let mut joins = Vec::new();
    for end in 0..ends {
        let bits: Vec<u32> = runs.iter().filter(|r| r.0 == Some(end)).map(|r| r.1).collect();
        let name = format!("end{}", end + 1);
        if bits.is_empty() || !around.is_used(&name) {
            names.push(Vec::new());
            continue;
        }
        r.output(&name, bits.iter().sum());
        if bits.len() == 1 {
            names.push(vec![name]);
        } else {
            let parts: Vec<String> = (0..bits.len()).map(|i| format!("{name}_{i}")).collect();
            joins.push((name, parts.clone(), bits));
            names.push(parts);
        }
    }
    let mut taken = vec![0; ends];
    let fields: Vec<(&str, u32)> = runs
        .iter()
        .map(|&(end, bits)| {
            let Some(end) = end else { return ("", bits) };
            taken[end] += 1;
            (names[end].get(taken[end] - 1).map_or("", String::as_str), bits)
        })
        .collect();
    r.tap("whole", &fields, false);
    for (name, parts, bits) in &joins {
        let fields: Vec<(&str, u32)> = parts.iter().map(String::as_str).zip(bits.iter().copied()).collect();
        r.tap(name, &fields, true);
    }
    r.name = format!("splitter_{width}bit");
    Made::Recipe(r)
}

fn extender(s: &Settings, original: bool, mut r: Recipe) -> Made {
    let (from, to) = (s.width("in_width", 8), s.width("out_width", 16));
    r.input("in", from);
    r.output("out", to);
    if to <= from {
        // Only the lower bits, or all.
        let mut fields = vec![("out", to)];
        fields.extend((to < from).then_some(("", from - to)));
        r.tap("in", &fields, false);
        return Made::Recipe(r);
    }
    let more = to - from;
    let mut fields = vec![("in", from)];
    // Logisim-evolution has another default than Logisim.
    let how = s.text_or("type", if original { "zero" } else { "sign" });
    let fill;
    match how {
        "zero" | "one" => {
            fill = r.constant(if how == "one" { u64::MAX } else { 0 }, more);
            fields.push((&fill, more));
        }
        _ => {
            fill = if how == "input" {
                r.input("bit", 1)
            } else if from == 1 {
                "in".into()
            } else {
                r.tap("in", &[("", from - 1), ("sign", 1)], false);
                "sign".into()
            };
            fields.extend((0..more).map(|_| (fill.as_str(), 1)));
        }
    }
    let wide = r.join(&fields);
    r.add("out", PartKind::Buffer { width: to }, &[("in", &wide), ("out", "out")]);
    r.name = format!("extend_{from}_to_{to}");
    Made::Recipe(r)
}

/// The clock of a part that acts at a rising edge: one that nothing is
/// connected to stands still.
fn clock(r: &mut Recipe, s: &Settings, around: &Around<'_>) -> String {
    let is_low = is_low(s);
    if !around.is_used("C") {
        return r.constant(0, 1);
    }
    if is_low { r.input_not("C", 1) } else { r.input("C", 1) }
}

/// A part that lets `d` through to `Q` while `open` is 1, and otherwise
/// gives what it last did: `keeper` takes that when `open` ends. `pins` are
/// those it has besides; while one of `forces` is 1 they decide.
fn kept(
    r: &mut Recipe,
    keeper: PartKind,
    mut pins: Vec<(&str, String)>,
    d: &str,
    open: &str,
    forces: &[String],
    width: u32,
) {
    pins.extend([("d", d.into()), ("clk", r.invert(open, 1))]);
    add(r, "keep", keeper, &pins);
    let mut through = open.to_string();
    for force in forces {
        let not = r.invert(force, 1);
        through = and(r, &through, &not);
    }
    let pins = [("in0", "kept"), ("in1", d), ("sel", &through), ("out", "Q")];
    r.add("mux", PartKind::Mux { width, select: 1 }, &pins);
}

fn flip_flop(c: &Component, around: &Around<'_>, mut r: Recipe, notes: &mut Remarks) -> Made {
    let s = &c.settings;
    let initial = Some("0".to_string());
    let names: &[&str] = match c.kind.as_str() {
        "D Flip-Flop" => &["D"],
        "T Flip-Flop" => &["T"],
        "J-K Flip-Flop" => &["J", "K"],
        _ => &["S", "R"],
    };
    r.name = format!("{}ff", names.concat().to_lowercase());
    let mut inputs: Vec<String> = if names == ["D"] {
        vec![r.input("D", 1)]
    } else {
        names.iter().map(|n| around.or_zero(&mut r, n, 1)).collect()
    };
    let clock = clock(&mut r, s, around);
    let en = if around.pins.contains("en") { around.enable(&mut r, "en") } else { None };
    let mut forces: Vec<(&str, String)> = Vec::new();
    forces.extend(around.action(&mut r, "set").map(|n| ("set", n)));
    forces.extend(around.action(&mut r, "reset").map(|n| ("reset", n)));
    r.output("Q", 1);
    let opposite = around.is_used("~Q");
    if opposite {
        r.output("~Q", 1);
    }
    if shape::is_level(s) {
        let mut open = match en {
            Some(en) => and(&mut r, &clock, &en),
            None => clock,
        };
        match names[0] {
            "D" => {}
            "S" => {
                // Something is only stored if one of them is 1.
                let pins = [("in0", &*inputs[0]), ("in1", &inputs[1]), ("out", "changes")];
                r.add("or", PartKind::Or { inputs: 2, width: 1 }, &pins);
                open = and(&mut r, &open, "changes");
            }
            _ => return Made::Missing(Some("one that toggles at a level")),
        }
        let nets: Vec<String> = forces.iter().map(|f| f.1.clone()).collect();
        let mut pins = vec![("q", "kept".to_string())];
        pins.extend(forces);
        kept(&mut r, PartKind::DFlipFlop { initial }, pins, &inputs[0], &open, &nets, 1);
        if opposite {
            r.add("not", PartKind::Not { width: 1 }, &[("in", "Q"), ("out", "~Q")]);
        }
        r.name = format!("{}latch", names.concat().to_lowercase());
        return Made::Recipe(r);
    }
    if let Some(en) = &en {
        if names == ["D"] {
            let pins = [("in0", "Q"), ("in1", &*inputs[0]), ("sel", en), ("out", "next")];
            r.add("mux", PartKind::Mux { width: 1, select: 1 }, &pins);
            inputs[0] = "next".into();
        } else {
            inputs = inputs.iter().map(|i| and(&mut r, i, en)).collect();
        }
    }
    let (kind, ours): (_, &[&str]) = match names[0] {
        "D" => (PartKind::DFlipFlop { initial }, &["d"]),
        "T" => (PartKind::TFlipFlop { initial }, &["t"]),
        first => {
            if first == "S" {
                notes.push((false, "is a JK flip-flop: with S and R both 1 it toggles".into()));
            }
            (PartKind::JkFlipFlop { initial }, &["j", "k"])
        }
    };
    let mut pins: Vec<(&str, String)> = ours.iter().copied().zip(inputs).collect();
    pins.push(("clk", clock));
    pins.extend(forces);
    pins.push(("q", "Q".into()));
    if opposite {
        pins.push(("nq", "~Q".into()));
    }
    add(&mut r, "ff", kind, &pins);
    Made::Recipe(r)
}

/// Our counter if it only counts up to all ones and round again; otherwise
/// a register and what it holds next.
fn counter(s: &Settings, around: &Around<'_>, original: bool, width: u32, r: &mut Recipe) {
    let all = u64::MAX >> (64 - width);
    let max = s.number("max", 0xff) as u64 & all;
    let goal = s.text_or("ongoal", "wrap");
    let initial = Some("0".to_string());
    let clk = clock(r, s, around);
    let en = around.enable(r, "en");
    let load = around.action(r, "ld");
    let clear = around.action(r, "clr");
    // One that goes down only is one that can.
    let up = if original { None } else { around.enable(r, "up") };
    let has_carry = around.is_used("carry");
    let round = max == all && matches!(goal, "wrap" | "continue");
    let is_plain = round && up.is_none() && !(original && load.is_some()) && !(has_carry && en.is_some());
    r.output("Q", width);
    if has_carry {
        r.output("carry", 1);
    }
    if is_plain {
        let mut pins = vec![("clk", clk), ("q", "Q".into())];
        pins.extend(en.map(|n| ("en", n)));
        pins.extend(clear.map(|n| ("clr", n)));
        if let Some(load) = load {
            pins.push(("load", load));
            pins.push(("d", around.or_zero(r, "D", width)));
        }
        if has_carry {
            pins.push(("carry", "carry".into()));
        }
        add(r, "count", PartKind::Counter { width, initial }, &pins);
        return;
    }
    let data = if load.is_some() || goal == "load" { Some(around.or_zero(r, "D", width)) } else { None };
    // The original counts down while its load is 1 and it is enabled.
    let down = if original { load.clone() } else { up.map(|up| r.invert(&up, 1)) };
    let loads = match (&load, &en) {
        (Some(load), Some(en)) if original => {
            let not = r.invert(en, 1);
            Some(and(r, load, &not))
        }
        (Some(_), None) if original => None,
        (load, _) => load.clone(),
    };
    let mux = PartKind::Mux { width, select: 1 };
    let choose = |r: &mut Recipe, no: &str, yes: &str, sel: &str, out: &str| {
        r.add("mux", mux.clone(), &[("in0", no), ("in1", yes), ("sel", sel), ("out", out)]);
    };
    // One step: 1 up, or all ones down.
    let one = r.constant(1, 1);
    let mut fields = vec![(one.as_str(), 1)];
    let zeros = if down.is_none() && width > 1 { r.constant(0, width - 1) } else { String::new() };
    match &down {
        Some(down) => fields.extend((1..width).map(|_| (down.as_str(), 1))),
        None if width > 1 => fields.push((&zeros, width - 1)),
        None => {}
    }
    let step = if width == 1 { one } else { r.join(&fields) };
    r.add("adder", PartKind::Adder { width }, &[("a", "Q"), ("b", &step), ("sum", "stepped")]);
    let (zero, top) = (r.constant(0, width), r.constant(max, width));
    let (end, start) = match &down {
        Some(down) => {
            choose(r, &top, &zero, down, "end");
            choose(r, &zero, &top, down, "start");
            ("end".to_string(), "start".to_string())
        }
        None => (top, zero),
    };
    r.add(
        "compare",
        PartKind::Comparator { width, signed: false },
        &[("a", "Q"), ("b", &end), ("eq", "at_end")],
    );
    if has_carry {
        r.add("carry", PartKind::Buffer { width: 1 }, &[("in", "at_end"), ("out", "carry")]);
    }
    let turned = match (goal, &data) {
        ("stay", _) => "Q",
        ("load", Some(data)) => data,
        ("continue", _) => "stepped",
        _ => &start,
    };
    choose(r, "stepped", turned, "at_end", "counted");
    let mut next = "counted";
    let mut enable = en;
    if let (Some(loads), Some(data)) = (&loads, &data) {
        choose(r, "counted", data, loads, "next");
        next = "next";
        enable = enable.map(|en| {
            r.add(
                "or",
                PartKind::Or { inputs: 2, width: 1 },
                &[("in0", &en), ("in1", loads), ("out", "write")],
            );
            "write".to_string()
        });
    }
    let mut pins = vec![("d", next.to_string()), ("clk", clk), ("q", "Q".into())];
    pins.extend(enable.map(|n| ("en", n)));
    pins.extend(clear.map(|n| ("clr", n)));
    add(r, "value", PartKind::Register { width, initial }, &pins);
}

/// The words of a memory, without the line that says how many bits.
fn words(s: &Settings) -> &str {
    let text = s.text("contents").trim_start();
    if text.starts_with("addr/data") { text.split_once('\n').map_or("", |t| t.1) } else { text }
}

/// The signal that selects a memory of the original's, if it has to be
/// selected.
fn chosen(r: &mut Recipe, s: &Settings, around: &Around<'_>) -> Option<String> {
    let low = s.text("Select") == "low";
    if !around.is_used("cs") || around.fixed.get("cs") == Some(&!low) {
        return None;
    }
    Some(if low { r.input_not("cs", 1) } else { r.input("cs", 1) })
}

fn memory(s: &Settings, around: &Around<'_>, mut r: Recipe, notes: &mut Remarks) -> Made {
    let (addr_width, width) = (s.width("addrWidth", 8), s.width("dataWidth", 8));
    if addr_width > 24 {
        return Made::Missing(Some("one of more than 16 Mi words"));
    }
    if around.pins.contains("line0") {
        return Made::Missing(Some("one that writes several words at once"));
    }
    if around.is_used("clr") && around.fixed.get("clr") != Some(&false) {
        notes.push((true, "is not cleared by its clear pin here".into()));
    }
    let holds = |kind: &mut PartKind, low: u32, width: u32| {
        if let PartKind::Ram { contents: held, .. } = kind
            && !words(s).trim().is_empty()
        {
            *held = Some(contents(words(s), addr_width, width, low));
        }
    };
    let mut basic = ram(addr_width, width, MemoryInterface::Basic);
    holds(&mut basic, 0, width);
    let mut bus = ram(addr_width, width, MemoryInterface::Bus);
    holds(&mut bus, 0, width);
    r.name = format!("ram_{addr_width}x{width}");
    r.input("A", addr_width);

    if around.pins.contains("cs") {
        // The original's.
        let cs = chosen(&mut r, s, around);
        let oe = around.enable(&mut r, "oe");
        if s.text("bus") == "asynch" {
            // Written for as long as it is not read.
            let ce_n = match &cs {
                Some(cs) => r.invert(cs, 1),
                None => r.constant(0, 1),
            };
            let (we_n, oe_n) = match &oe {
                Some(oe) => (oe.clone(), r.invert(oe, 1)),
                None => (r.constant(1, 1), r.constant(0, 1)),
            };
            let pins = [("a", "A".into()), ("ce_n", ce_n), ("we_n", we_n), ("oe_n", oe_n)];
            r.output("D", width);
            add(&mut r, "ram", bus, &[&pins[..], &[("d", "D".into())]].concat());
            return Made::Recipe(r);
        }
        let clk = clock(&mut r, s, around);
        let with = |r: &mut Recipe, net: Option<String>| match (net, &cs) {
            (Some(net), Some(cs)) => Some(and(r, cs, &net)),
            (net, cs) => net.or_else(|| cs.clone()),
        };
        let (d, we) = if s.text("bus") == "separate" {
            let we = around.enable(&mut r, "we");
            let we = with(&mut r, we).unwrap_or_else(|| r.constant(1, 1));
            (around.or_zero(&mut r, "Din", width), we)
        } else {
            let we = match &oe {
                Some(oe) => {
                    let not = r.invert(oe, 1);
                    with(&mut r, Some(not.clone())).unwrap_or(not)
                }
                None => r.constant(0, 1),
            };
            ("D".into(), we)
        };
        let oe = with(&mut r, oe);
        r.output("D", width);
        let mut pins = vec![("addr", "A".into()), ("d", d), ("we", we), ("clk", clk), ("q", "D".into())];
        pins.extend(oe.map(|n| ("oe", n)));
        add(&mut r, "ram", basic, &pins);
        return Made::Recipe(r);
    }

    let early = shape::is_early(around.version);
    let two_way = shape::is_two_way(s, around.version);
    let opens = two_way || s.text("databus") == "bibusControlled";
    let level = shape::is_level(s);
    let at_once = level || s.text("enables") == "line" || s.is("asyncread", false);
    let din = if two_way { "D".to_string() } else { around.or_zero(&mut r, "Din", width) };
    let oe = if around.pins.contains("oe") { around.enable(&mut r, "oe") } else { None };
    let low = level && s.text("trigger") == "low";
    let we = match (around.is_used("we"), low) {
        (true, true) => r.input_not("we", 1),
        (true, false) => r.input("we", 1),
        (false, _) => r.constant(0, 1),
    };
    if at_once && !opens && oe.is_some() {
        notes.push((false, "goes on to show what it reads while its output enable is 0".into()));
    }
    let hidden = if opens && oe.is_some() { "read" } else { "D" };
    if level {
        // Written for as long as `we` is 1.
        let zero = r.constant(0, 1);
        let not_we = r.invert(&we, 1);
        r.output("D", width);
        let pins = [("a", "A"), ("ce_n", &*zero), ("we_n", &not_we), ("oe_n", &we), ("d", "cells")];
        r.add("ram", bus, &pins);
        r.add("write", PartKind::TriState { width }, &[("in", &din), ("en", &we), ("out", "cells")]);
        r.add("read", PartKind::Buffer { width }, &[("in", "cells"), ("out", hidden)]);
    } else {
        let clk = clock(&mut r, s, around);
        // The bytes that are written by themselves, or all of it.
        let count = around.pins.iter().filter(|p| p.starts_with("byte")).count() as u32;
        let lanes: Vec<(u32, u32)> = match count {
            0 => vec![(0, width)],
            n => (0..n).map(|i| (8 * i, 8.min(width - 8 * i))).collect(),
        };
        let name = |of: &str, i: usize| format!("{of}_{i}");
        let split = |r: &mut Recipe, net: &str, of: &str, merge: bool| {
            let names: Vec<String> = (0..lanes.len()).map(|i| name(of, i)).collect();
            let fields: Vec<(&str, u32)> =
                names.iter().map(String::as_str).zip(lanes.iter().map(|l| l.1)).collect();
            r.tap(net, &fields, merge);
        };
        let whole = lanes.len() == 1;
        if !whole {
            split(&mut r, &din, "in", false);
        }
        r.output("D", width);
        for (i, &(low, bits)) in lanes.iter().enumerate() {
            let (din, out) =
                if whole { (din.clone(), hidden.to_string()) } else { (name("in", i), name("out", i)) };
            let pin = format!("byte{i}");
            let we = match (whole, around.is_used(&pin)) {
                (true, _) => we.clone(),
                (false, true) => {
                    let byte = r.input(&pin, 1);
                    and(&mut r, &we, &byte)
                }
                (false, false) => r.constant(0, 1),
            };
            let mut kind = ram(addr_width, bits, MemoryInterface::Basic);
            holds(&mut kind, low, bits);
            let cells = if at_once { out.clone() } else { name("cells", i) };
            let pins = [("addr", "A"), ("d", &*din), ("we", &we), ("clk", &clk), ("q", &cells)];
            r.add("ram", kind, &pins);
            if at_once {
                continue;
            }
            // What is read appears at the clock's edge too.
            let mut next = cells;
            if s.text_or("read", "raw") == "raw" {
                let new = name("new", i);
                let pins = [("in0", &*next), ("in1", &din), ("sel", &we), ("out", &new)];
                r.add("mux", PartKind::Mux { width: bits, select: 1 }, &pins);
                next = new;
            }
            let mut pins = vec![("d", next), ("clk", clk.clone()), ("q", out)];
            // It is taken over with the output off only by early ones.
            if !(early && two_way) {
                pins.extend(oe.clone().map(|n| ("en", n)));
            }
            add(&mut r, "out", PartKind::Register { width: bits, initial: Some("0".into()) }, &pins);
        }
        if !whole {
            split(&mut r, hidden, "out", true);
        }
    }
    if let (true, Some(oe)) = (hidden != "D", oe) {
        r.add("driver", PartKind::TriState { width }, &[("in", hidden), ("en", &oe), ("out", "D")]);
    }
    Made::Recipe(r)
}
