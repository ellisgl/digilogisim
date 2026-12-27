//! What each of Digital's elements is among our parts.

use std::collections::BTreeSet;

use dls_format::{MemoryInterface, PartKind};

use super::read::Element;
use super::shape;
use crate::recipe::{Recipe, constant};

/// What an element becomes.
#[derive(Debug)]
pub enum Made {
    Recipe(Recipe),
    /// Nothing: it is not part of the circuit.
    Nothing,
    /// We have no such part, or not with these settings: why, if there is
    /// more to say.
    Missing(Option<&'static str>),
}

/// What is known about an element's surroundings.
pub struct Around<'a> {
    /// The pins that are connected to anything.
    pub used: &'a BTreeSet<String>,
    /// The pins that are always 0.
    pub zero: &'a BTreeSet<String>,
}

/// The initial state of a flip-flop.
fn state(e: &Element) -> Option<String> {
    Some(if e.settings.number("Default", 0) & 1 == 1 { "1" } else { "0" }.into())
}

pub fn make(e: &Element, around: &Around<'_>, notes: &mut Vec<String>) -> Made {
    let s = &e.settings;
    let width = s.bits();
    let select = s.width("Selector Bits", 1).min(8);
    let name = e.kind.to_lowercase();
    let mut r = Recipe::new(&name, s.inverted());
    match e.kind.as_str() {
        "Testcase" | "Text" | "Rectangle" | "PowerSupply" | "Data" | "AsyncSeq" | "GenericInitCode"
        | "GenericCode" => return Made::Nothing,

        "And" | "Or" | "XOr" | "NAnd" | "NOr" | "XNOr" => {
            let inputs = s.number("Inputs", 2).clamp(1, 64) as usize;
            let kind = match e.kind.as_str() {
                "And" => PartKind::And { inputs, width },
                "Or" => PartKind::Or { inputs, width },
                "XOr" => PartKind::Xor { inputs, width },
                "NAnd" => PartKind::Nand { inputs, width },
                "NOr" => PartKind::Nor { inputs, width },
                _ => PartKind::Xnor { inputs, width },
            };
            let mut pins: Vec<(String, String)> =
                (0..inputs).map(|i| (format!("in{i}"), r.input(&format!("In_{}", i + 1), width))).collect();
            pins.push(("out".into(), r.output("out", width)));
            let pins: Vec<(&str, &str)> = pins.iter().map(|(p, n)| (p.as_str(), n.as_str())).collect();
            r.add("gate", kind, &pins);
            r.name = format!("{name}{inputs}");
        }
        "Not" => {
            let (i, o) = (r.input("in", width), r.output("out", width));
            r.add("not", PartKind::Not { width }, &[("in", &i), ("out", &o)]);
        }
        "Delay" => {
            let (i, o) = (r.input("in", width), r.output("out", width));
            r.add("delay", PartKind::Buffer { width }, &[("in", &i), ("out", &o)]);
            notes.push("is a buffer with the usual delay".into());
        }
        "Driver" | "DriverInvSel" => {
            let mut i = r.input("in", width);
            let en = if e.kind == "Driver" { r.input("sel", 1) } else { r.input_not("sel", 1) };
            let o = r.output("out", width);
            if s.is("invertDriverOutput", false) {
                i = r.invert(&i, width);
            }
            r.add("driver", PartKind::TriState { width }, &[("in", &i), ("en", &en), ("out", &o)]);
        }

        "Const" => source(&mut r, constant(s.number("Value", 1) as u64, width), width),
        "Ground" => source(&mut r, constant(0, width), width),
        "VDD" => source(&mut r, constant(u64::MAX, width), width),
        "PullUp" => source(&mut r, PartKind::PullUp { width }, width),
        "PullDown" => source(&mut r, PartKind::PullDown { width }, width),
        "Button" => source(&mut r, PartKind::Button { active_low: s.is("activeLow", false) }, 1),
        "DipSwitch" => {
            let initial = s.is("dipDefault", false).then(|| "1".to_string());
            source(&mut r, PartKind::Input { width: 1, initial }, 1);
        }
        "Reset" => {
            source(&mut r, constant(u64::from(s.is("invertOutput", true)), 1), 1);
            notes.push("gives no reset when the circuit starts: it is a constant".into());
        }
        "LED" => {
            r.input("in", width);
            let kind = if width == 1 { PartKind::Led } else { PartKind::Probe { width } };
            r.add("led", kind, &[("in", "in")]);
        }
        "LightBulb" => {
            if !around.zero.contains("B") {
                return Made::Missing(Some("one that is not wired to ground"));
            }
            r.input("A", 1);
            r.add("led", PartKind::Led, &[("in", "A")]);
        }
        "Probe" => {
            r.input("in", width);
            r.add("probe", PartKind::Probe { width }, &[("in", "in")]);
        }
        "Seven-Seg" => {
            if s.is("commonCathode", false) {
                return Made::Missing(Some("a digit with a common pin"));
            }
            let segments = ["a", "b", "c", "d", "e", "f", "g", "dp"];
            for pin in segments {
                r.input(pin, 1);
            }
            r.add("digit", chip("7seg"), &segments.map(|p| (p, p)));
        }
        "Seven-Seg-Hex" => {
            r.input("d", 4);
            r.add("digit", PartKind::Probe { width: 4 }, &[("in", "d")]);
            notes.push("shows its value as a probe does, without the decimal point".into());
        }
        "Switch" => {
            let poles = s.number("poles", 1).clamp(1, 64) as u32;
            let mut pins = Vec::new();
            for p in 1..=poles {
                let n = if poles == 1 { String::new() } else { p.to_string() };
                pins.push((format!("c{n}"), r.input(&format!("A{p}"), width)));
                pins.push((format!("a{n}"), r.output(&format!("B{p}"), width)));
            }
            let pins: Vec<(&str, &str)> = pins.iter().map(|(p, n)| (p.as_str(), n.as_str())).collect();
            let to_b = !s.is("Closed", false);
            r.add("switch", PartKind::Throw { poles, width, to_b, momentary: false }, &pins);
        }

        "Multiplexer" => {
            r.input("sel", select);
            let mut pins = vec![("sel".to_string(), "sel".to_string())];
            pins.extend((0..1 << select).map(|i| (format!("in{i}"), r.input(&format!("in_{i}"), width))));
            pins.push(("out".into(), r.output("out", width)));
            let pins: Vec<(&str, &str)> = pins.iter().map(|(p, n)| (p.as_str(), n.as_str())).collect();
            r.add("mux", PartKind::Mux { width, select }, &pins);
        }
        "Decoder" | "Demultiplexer" => {
            r.input("sel", select);
            let mut pins = vec![("in".to_string(), "sel".to_string())];
            let is_decoder = e.kind == "Decoder";
            if !is_decoder {
                r.input("in", width);
                if s.number("Default", 0) != 0 {
                    return Made::Missing(Some("one whose idle outputs are not 0"));
                }
            }
            let outs: Vec<String> = (0..1 << select).map(|i| r.output(&format!("out_{i}"), width)).collect();
            if is_decoder || width == 1 {
                if !is_decoder {
                    pins.push(("en".into(), "in".into()));
                }
                pins.extend(outs.iter().enumerate().map(|(i, o)| (format!("out{i}"), o.clone())));
            } else {
                let zero = r.constant(0, width);
                pins.extend((0..outs.len()).map(|i| (format!("out{i}"), format!("pick{i}"))));
                for (i, o) in outs.iter().enumerate() {
                    let sel = format!("pick{i}");
                    let kind = PartKind::Mux { width, select: 1 };
                    r.add("out", kind, &[("in0", &zero), ("in1", "in"), ("sel", &sel), ("out", o)]);
                }
            }
            let pins: Vec<(&str, &str)> = pins.iter().map(|(p, n)| (p.as_str(), n.as_str())).collect();
            r.add("decoder", PartKind::Decoder { select }, &pins);
        }
        "BitSelector" => {
            if select > 6 {
                return Made::Missing(Some("one for more than 64 bits"));
            }
            r.input("sel", select);
            r.input("in", 1 << select);
            r.output("out", 1);
            let bits: Vec<String> = (0..1 << select).map(|i| format!("bit{i}")).collect();
            r.tap("in", &bits.iter().map(|b| (b.as_str(), 1)).collect::<Vec<_>>(), false);
            let names: Vec<String> = (0..bits.len()).map(|i| format!("in{i}")).collect();
            let mut pins: Vec<(&str, &str)> =
                names.iter().zip(&bits).map(|(p, n)| (p.as_str(), n.as_str())).collect();
            pins.extend([("sel", "sel"), ("out", "out")]);
            r.add("mux", PartKind::Mux { width: 1, select }, &pins);
        }
        "PriorityEncoder" => {
            let mut pins: Vec<(String, String)> =
                (0..1 << select).map(|i| (format!("in{i}"), r.input(&format!("in{i}"), 1))).collect();
            pins.push(("out".into(), r.output("num", select)));
            pins.push(("valid".into(), r.output("any", 1)));
            let pins: Vec<(&str, &str)> = pins.iter().map(|(p, n)| (p.as_str(), n.as_str())).collect();
            r.add("encoder", PartKind::Encoder { select }, &pins);
        }
        "Splitter" => return splitter(e, r),

        "Add" => {
            let (a, b, ci) = (r.input("a", width), r.input("b", width), r.input("c_i", 1));
            let (sum, co) = (r.output("s", width), r.output("c_o", 1));
            let pins = [("a", &*a), ("b", &b), ("cin", &ci), ("sum", &sum), ("cout", &co)];
            r.add("adder", PartKind::Adder { width }, &pins);
        }
        "Sub" => {
            // a - b - c_i = a + not b + not c_i, and a borrow is no carry.
            let (a, b, ci) = (r.input("a", width), r.input_not("b", width), r.input_not("c_i", 1));
            let sum = r.output("s", width);
            r.output("c_o", 1);
            let pins = [("a", &*a), ("b", &b), ("cin", &ci), ("sum", &sum), ("cout", "carry")];
            r.add("adder", PartKind::Adder { width }, &pins);
            r.add("not", PartKind::Not { width: 1 }, &[("in", "carry"), ("out", "c_o")]);
        }
        "Neg" => {
            let a = r.input_not("in", width);
            let o = r.output("out", width);
            let (zero, one) = (r.constant(0, width), r.constant(1, 1));
            let pins = [("a", &*a), ("b", &zero), ("cin", &one), ("sum", &o)];
            r.add("adder", PartKind::Adder { width }, &pins);
        }
        "Comparator" => {
            let (mut a, mut b) = (r.input("a", width), r.input("b", width));
            if s.is("Signed", false) {
                a = shifted(&mut r, &a, width);
                b = shifted(&mut r, &b, width);
                r.name = "cmps".into(); // Short enough for its box.
            }
            let (gt, eq, lt) = (r.output(">", 1), r.output("=", 1), r.output("<", 1));
            let pins = [("a", &*a), ("b", &b), ("lt", &lt), ("eq", &eq), ("gt", &gt)];
            r.add("comparator", PartKind::Comparator { width }, &pins);
        }
        "BitExtender" => {
            let (from, to) = (s.width("inputBits", 8), s.width("outputBits", 16));
            if to <= from {
                return Made::Missing(Some("one that does not widen its value"));
            }
            r.input("in", from);
            r.output("out", to);
            let sign = if from == 1 {
                "in"
            } else {
                r.tap("in", &[("", from - 1), ("sign", 1)], false);
                "sign"
            };
            let mut fields = vec![("in", from)];
            fields.extend((from..to).map(|_| (sign, 1)));
            let wide = r.join(&fields);
            r.add("out", PartKind::Buffer { width: to }, &[("in", &wide), ("out", "out")]);
            r.name = format!("extend_{from}_to_{to}");
            return Made::Recipe(r);
        }

        "D_FF" | "D_FF_AS" => {
            let is_async = e.kind == "D_FF_AS";
            if width > 1 && is_async {
                return Made::Missing(Some("one of several bits"));
            }
            let d = r.input("D", width);
            let c = r.input("C", 1);
            r.output("Q", width);
            r.output("~Q", width);
            if width > 1 {
                let initial = Some((s.number("Default", 0) as u64 & (u64::MAX >> (64 - width))).to_string());
                r.add("reg", PartKind::Register { width, initial }, &[("d", &d), ("clk", &c), ("q", "Q")]);
                if around.used.contains("~Q") {
                    r.add("not", PartKind::Not { width }, &[("in", "Q"), ("out", "~Q")]);
                }
            } else {
                let mut pins = vec![("d", d), ("clk", c), ("q", "Q".into()), ("nq", "~Q".into())];
                if is_async {
                    pins.extend([("set", r.input("Set", 1)), ("reset", r.input("Clr", 1))]);
                }
                add(&mut r, "ff", PartKind::DFlipFlop { initial: state(e) }, &pins);
            }
        }
        "JK_FF" | "JK_FF_AS" | "RS_FF" => {
            let (j, k) = if e.kind == "RS_FF" { ("S", "R") } else { ("J", "K") };
            let mut pins = vec![("j", r.input(j, 1)), ("clk", r.input("C", 1)), ("k", r.input(k, 1))];
            pins.extend([("q", r.output("Q", 1)), ("nq", r.output("~Q", 1))]);
            if e.kind == "JK_FF_AS" {
                pins.extend([("set", r.input("Set", 1)), ("reset", r.input("Clr", 1))]);
            }
            if e.kind == "RS_FF" {
                notes.push("is a JK flip-flop: with S and R both 1 it toggles".into());
            }
            add(&mut r, "ff", PartKind::JkFlipFlop { initial: state(e) }, &pins);
        }
        "T_FF" => {
            let t = if s.is("withEnable", true) { r.input("T", 1) } else { r.constant(1, 1) };
            let c = r.input("C", 1);
            let pins = [("t", t), ("clk", c), ("q", r.output("Q", 1)), ("nq", r.output("~Q", 1))];
            add(&mut r, "ff", PartKind::TFlipFlop { initial: state(e) }, &pins);
        }
        "RS_FF_AS" => {
            let pins = [
                ("s", r.input("S", 1)),
                ("r", r.input("R", 1)),
                ("q", r.output("Q", 1)),
                ("nq", r.output("~Q", 1)),
            ];
            add(&mut r, "latch", PartKind::SrLatch, &pins);
        }
        "Register" => {
            let pins = [
                ("d", r.input("D", width)),
                ("clk", r.input("C", 1)),
                ("en", r.input("en", 1)),
                ("q", r.output("Q", width)),
            ];
            add(&mut r, "reg", PartKind::Register { width, initial: Some("0".into()) }, &pins);
        }
        "Counter" => {
            // Its clear waits for the clock, as our load does and our clear
            // does not.
            let mut pins = vec![("en", r.input("en", 1)), ("clk", r.input("C", 1))];
            let clear = r.input("clr", 1);
            if !around.zero.contains("clr") {
                pins.push(("load", clear));
                pins.push(("d", r.constant(0, width)));
            }
            pins.extend([("q", r.output("out", width)), ("carry", r.output("ovf", 1))]);
            add(&mut r, "count", PartKind::Counter { width, initial: Some("0".into()) }, &pins);
        }
        "CounterPreset" => preset(&mut r, width, s.number("maxValue", 0) as u64),

        "ROM" => {
            let addr_width = s.width("AddrBits", 2).min(24);
            let contents = contents(s.text("Data"), addr_width, width);
            if s.is("autoReload", false) {
                notes.push("holds what it did when it was saved: its file is not read again".into());
            }
            let kind = PartKind::Rom {
                addr_width,
                data_width: width,
                contents: Some(contents),
                image: None,
                interface: MemoryInterface::Basic,
                write_time: None,
            };
            let pins = [
                ("addr", r.input("A", addr_width)),
                ("oe", r.input("sel", 1)),
                ("data", r.output("D", width)),
            ];
            add(&mut r, "rom", kind, &pins);
        }
        "RAMDualPort" | "RAMSinglePort" => {
            let addr_width = s.width("AddrBits", 2).min(24);
            let mut pins = vec![("addr", r.input("A", addr_width))];
            if e.kind == "RAMDualPort" {
                pins.push(("d", r.input("Din", width)));
            } else {
                // Data goes in and out by one pin.
                pins.push(("d", "D".into()));
            }
            pins.extend([("we", r.input("str", 1)), ("clk", r.input("C", 1)), ("oe", r.input("ld", 1))]);
            pins.push(("q", r.output("D", width)));
            add(&mut r, "ram", ram(addr_width, width, MemoryInterface::Basic), &pins);
        }
        "RAMSinglePortSel" => {
            let addr_width = s.width("AddrBits", 2).min(24);
            let pins = [
                ("a", r.input("A", addr_width)),
                ("ce_n", r.input_not("CS", 1)),
                ("we_n", r.input_not("WE", 1)),
                ("oe_n", r.input_not("OE", 1)),
                ("d", r.output("D", width)),
            ];
            add(&mut r, "ram", ram(addr_width, width, MemoryInterface::Bus), &pins);
        }
        _ => return Made::Missing(None),
    }
    if width > 1 {
        r.name = format!("{}_{width}bit", r.name);
    }
    Made::Recipe(r)
}

fn chip(name: &str) -> PartKind {
    PartKind::Chip { name: name.into(), params: Default::default() }
}

/// A part with one pin, an output.
fn source(r: &mut Recipe, kind: PartKind, width: u32) {
    r.output("out", width);
    r.add("source", kind, &[("out", "out")]);
}

fn add(r: &mut Recipe, name: &str, kind: PartKind, pins: &[(&str, String)]) {
    let pins: Vec<(&str, &str)> = pins.iter().map(|(p, n)| (*p, n.as_str())).collect();
    r.add(name, kind, &pins);
}

fn ram(addr_width: u32, data_width: u32, interface: MemoryInterface) -> PartKind {
    // Digital's memories hold zeros at first.
    let contents = Some(format!("{}*0", 1u64 << addr_width));
    PartKind::Ram { addr_width, data_width, contents, image: None, interface }
}

/// What a ROM holds: hex numbers with commas between them, `4*0` for four
/// zeros. Those left out at the end are zeros.
fn contents(data: &str, addr_width: u32, width: u32) -> String {
    let size = 1usize << addr_width;
    let mask = u64::MAX >> (64 - width);
    let mut runs: Vec<(usize, u64)> = Vec::new();
    let mut length = 0;
    for token in data.split([',', ' ', '\n', '\r', '\t']).filter(|t| !t.is_empty()) {
        let (count, word) = match token.split_once('*') {
            Some((c, w)) => (c.trim().parse().unwrap_or(0), w),
            None => (1usize, token),
        };
        let count = count.min(size - length);
        let word = u64::from_str_radix(word.trim(), 16).unwrap_or(0) & mask;
        length += count;
        runs.push((count, word));
    }
    if length < size {
        runs.push((size - length, 0));
    }
    let digits = width.div_ceil(4) as usize;
    let mut text = String::new();
    for (i, (count, word)) in runs.into_iter().filter(|r| r.0 > 0).enumerate() {
        let many = if count > 1 { format!("{count}*") } else { String::new() };
        if !text.is_empty() {
            text.push(if i % 16 == 0 { '\n' } else { ' ' });
        }
        text.push_str(&format!("{many}{word:0digits$x}"));
    }
    text
}

/// `net` with its highest bit inverted: signed values so changed compare
/// as unsigned ones.
fn shifted(r: &mut Recipe, net: &str, width: u32) -> String {
    if width == 1 {
        return r.invert(net, 1);
    }
    let (low, sign) = (format!("low_{net}"), format!("sign_{net}"));
    r.tap(net, &[(&low, width - 1), (&sign, 1)], false);
    let sign = r.invert(&sign, 1);
    r.join(&[(&low, width - 1), (&sign, 1)])
}

/// The counter that goes up and down between 0 and `max` (all ones, if
/// that is 0) and can be loaded.
fn preset(r: &mut Recipe, width: u32, max: u64) {
    let all = u64::MAX >> (64 - width);
    let max = if max == 0 { all } else { max & all };
    let (en, clk, dir) = (r.input("en", 1), r.input("C", 1), r.input("dir", 1));
    let (input, load, clear) = (r.input("in", width), r.input("ld", 1), r.input("clr", 1));
    r.output("out", width);
    r.output("ovf", 1);
    let mux = PartKind::Mux { width, select: 1 };
    // One step: 1 up, or all ones down.
    let step = if width == 1 {
        r.constant(1, 1)
    } else {
        let one = r.constant(1, 1);
        let mut fields = vec![(one.as_str(), 1)];
        fields.extend((1..width).map(|_| (dir.as_str(), 1)));
        r.join(&fields)
    };
    r.add("step", PartKind::Adder { width }, &[("a", "out"), ("b", &step), ("sum", "stepped")]);
    // At the end it turns to the other.
    let (zero, top) = (r.constant(0, width), r.constant(max, width));
    r.add("ends", mux.clone(), &[("in0", &top), ("in1", &zero), ("sel", &dir), ("out", "end")]);
    r.add("starts", mux.clone(), &[("in0", &zero), ("in1", &top), ("sel", &dir), ("out", "start")]);
    r.add("compare", PartKind::Comparator { width }, &[("a", "out"), ("b", "end"), ("eq", "at_end")]);
    r.add("turn", mux.clone(), &[("in0", "stepped"), ("in1", "start"), ("sel", "at_end"), ("out", "next")]);
    r.add("loads", mux.clone(), &[("in0", "next"), ("in1", &input), ("sel", &load), ("out", "loaded")]);
    r.add("clears", mux, &[("in0", "loaded"), ("in1", &zero), ("sel", &clear), ("out", "d")]);
    r.add(
        "any",
        PartKind::Or { inputs: 3, width: 1 },
        &[("in0", &en), ("in1", &load), ("in2", &clear), ("out", "write")],
    );
    let reg = PartKind::Register { width, initial: Some("0".into()) };
    r.add("value", reg, &[("d", "d"), ("clk", &clk), ("en", "write"), ("q", "out")]);
    r.add("over", PartKind::And { inputs: 2, width: 1 }, &[("in0", &en), ("in1", "at_end"), ("out", "ovf")]);
}

/// A splitter is a bus tap if it has one pin on one side and does not take
/// a bit twice; otherwise several, by way of a bus of all its bits.
fn splitter(e: &Element, mut r: Recipe) -> Made {
    let (ins, outs) = shape::splitting(e);
    let bits = |side: &[(u32, u32)]| side.iter().map(|&(low, w)| low + w).max().unwrap_or(1);
    let all = bits(&ins).max(bits(&outs));
    if all > 64 {
        return Made::Missing(Some("one for more than 64 bits"));
    }
    let names = |r: &mut Recipe, side: &[(u32, u32)], name: &str| -> Vec<String> {
        let input = name == "in";
        (0..side.len())
            .map(|i| {
                let pin = format!("{name}{i}");
                if input { r.input(&pin, side[i].1) } else { r.output(&pin, side[i].1) }
            })
            .collect()
    };
    let in_names = names(&mut r, &ins, "in");
    let out_names = names(&mut r, &outs, "out");
    let whole = |side: &[(u32, u32)]| side == [(0, all)];
    let bus = if whole(&ins) {
        "in0"
    } else if whole(&outs) {
        "out0"
    } else {
        "join0"
    };
    if bus != "in0" {
        taps(&mut r, bus, &ins, &in_names, all, true);
    }
    if bus != "out0" {
        taps(&mut r, bus, &outs, &out_names, all, false);
    }
    if r.parts.is_empty() {
        // As wide on both sides: only a wire.
        r.add("wire", PartKind::Buffer { width: all }, &[("in", "in0"), ("out", "out0")]);
    }
    Made::Recipe(r)
}

/// Taps of `bus` for these fields: one, or more if they overlap. `merge`
/// if the fields drive the bus.
fn taps(r: &mut Recipe, bus: &str, side: &[(u32, u32)], names: &[String], all: u32, merge: bool) {
    let mut left: Vec<usize> = (0..side.len()).collect();
    left.sort_by_key(|&i| side[i].0);
    while !left.is_empty() {
        let mut fields: Vec<(&str, u32)> = Vec::new();
        let mut end = 0;
        left.retain(|&i| {
            let (low, width) = side[i];
            if low < end {
                return true;
            }
            if low > end {
                fields.push(("", low - end));
            }
            fields.push((&names[i], width));
            end = low + width;
            false
        });
        if end < all {
            fields.push(("", all - end));
        }
        r.tap(bus, &fields, merge);
    }
}
