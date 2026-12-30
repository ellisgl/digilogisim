//! Where the pins of Digital's elements are. Wires say only where they
//! go, so this is what decides what is connected to what.

use std::collections::BTreeSet;

use super::read::{Drawing, Element};

/// The size of Digital's grid.
pub const CELL: i32 = 20;

/// A pin's name, and its place in cells from the element's own, before it
/// is turned.
pub type At = (String, i32, i32);

/// A pin of a circuit that is used in another.
#[derive(Clone, Debug)]
pub struct PortPin {
    pub label: String,
    /// The number of the element that it is, in its circuit.
    pub element: usize,
    pub is_input: bool,
    pub width: u32,
}

/// The inputs of a circuit, then its outputs.
pub fn ports(drawing: &Drawing) -> Vec<PortPin> {
    let of = |inputs: bool| {
        drawing.elements.iter().enumerate().filter_map(move |(element, e)| {
            let is_input = match e.kind.as_str() {
                "In" | "Clock" => true,
                "Out" => false,
                _ => return None,
            };
            let width = if e.kind == "Clock" { 1 } else { e.settings.bits() };
            (is_input == inputs).then(|| PortPin { label: e.label().to_string(), element, is_input, width })
        })
    };
    of(true).chain(of(false)).collect()
}

/// The box that most elements are: inputs on the left, outputs on the
/// right, and with one output, that in the middle.
fn block(
    inputs: &[&str],
    outputs: &[&str],
    width: i32,
    bubble: bool,
    inverted: &BTreeSet<String>,
) -> Vec<At> {
    let n = inputs.len() as i32;
    let one = outputs.len() == 1;
    let mut pins = Vec::new();
    for (i, name) in (0..).zip(inputs) {
        let gap = i32::from(one && n % 2 == 0 && i >= n / 2);
        pins.push((name.to_string(), -i32::from(inverted.contains(*name)), i + gap));
    }
    let top = if one { n / 2 } else { 0 };
    for (i, name) in (0..).zip(outputs) {
        pins.push((name.to_string(), width + i32::from(bubble), top + i));
    }
    pins
}

/// The pins of an element of Digital's own, if it is one we know.
pub fn pins(e: &Element) -> Option<Vec<At>> {
    let s = &e.settings;
    let inverted = s.inverted();
    let width = s.number("Width", 3).clamp(1, 1000) as i32;
    let boxed = |i: &[&str], o: &[&str]| Some(block(i, o, width, false, &inverted));
    let at = |list: &[(&str, i32, i32)]| Some(list.iter().map(|&(n, x, y)| (n.to_string(), x, y)).collect());
    let numbered = |name: &str, n: usize| -> Vec<String> { (0..n).map(|i| format!("{name}{i}")).collect() };
    let select = s.width("Selector Bits", 1).min(8);
    let flip = s.is("flipSelPos", false);
    match e.kind.as_str() {
        "And" | "Or" | "XOr" | "NAnd" | "NOr" | "XNOr" => {
            let n = s.number("Inputs", 2).clamp(1, 64) as usize;
            let names: Vec<String> = (1..=n).map(|i| format!("In_{i}")).collect();
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            let wide = if s.is("wideShape", false) { 4 } else { 3 };
            let bubble = matches!(e.kind.as_str(), "NAnd" | "NOr" | "XNOr");
            Some(block(&names, &["out"], wide, bubble, &inverted))
        }
        "Not" => Some(block(&["in"], &["out"], 1 + i32::from(s.is("wideShape", false)), true, &inverted)),
        "In" | "Clock" | "Const" | "Ground" | "VDD" | "PullUp" | "PullDown" | "Button" | "DipSwitch"
        | "Reset" => at(&[("out", 0, 0)]),
        "Out" | "LED" | "Probe" | "Tunnel" | "Break" => at(&[("in", 0, 0)]),
        "LightBulb" => at(&[("A", 0, 0), ("B", 0, 2)]),
        "Delay" => at(&[("in", 0, 0), ("out", 2, 0)]),
        "Driver" | "DriverInvSel" => {
            let out = if s.is("invertDriverOutput", false) { 2 } else { 1 };
            at(&[("in", -1, 0), ("sel", 0, if flip { 1 } else { -1 }), ("out", out, 0)])
        }
        "Multiplexer" => {
            let n = 1 << select;
            let step = if n == 2 { 2 } else { 1 };
            let mut pins = vec![("sel".to_string(), 1, if flip { 0 } else { n })];
            pins.extend((0..n).map(|i| (format!("in_{i}"), 0, i * step)));
            pins.push(("out".into(), 2, n / 2));
            Some(pins)
        }
        "Demultiplexer" | "Decoder" => {
            let n = 1 << select;
            let step = if n == 2 { 2 } else { 1 };
            let mut pins = vec![("sel".to_string(), 1, if flip { 0 } else { n })];
            pins.extend((0..n).map(|i| (format!("out_{i}"), 2, i * step)));
            if e.kind == "Demultiplexer" {
                pins.push(("in".into(), 0, n / 2));
            }
            Some(pins)
        }
        "BitSelector" => at(&[("sel", 1, if flip { -1 } else { 1 }), ("in", 0, 0), ("out", 2, 0)]),
        "PriorityEncoder" => {
            let names = numbered("in", 1 << select);
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            Some(block(&names, &["num", "any"], 4, false, &inverted))
        }
        "Splitter" => {
            let spread = s.number("splitterSpreading", 1).clamp(1, 100) as i32;
            let (ins, outs) = splitting(e);
            let side = |list: &[(u32, u32)], name: &str, x: i32| -> Vec<At> {
                (0..).zip(list).map(|(i, _)| (format!("{name}{i}"), x, i * spread)).collect()
            };
            let mut pins = side(&ins, "in", 0);
            pins.extend(side(&outs, "out", 1));
            Some(pins)
        }
        "BusSplitter" => {
            let spread = s.number("splitterSpreading", 1).clamp(1, 100) as i32;
            let mut pins = vec![("D".to_string(), 0, 0), ("OE".to_string(), 0, 1)];
            pins.extend((0..s.bits() as i32).map(|i| (format!("D{i}"), 1, i * spread)));
            Some(pins)
        }
        "Switch" | "SwitchDT" | "Relay" | "RelayDT" => {
            let poles = s.number("poles", 1).clamp(1, 64) as i32;
            let mut pins = Vec::new();
            if e.kind.starts_with("Relay") {
                pins.extend([("in1".to_string(), 0, -2), ("in2".to_string(), 2, -2)]);
            }
            for p in 0..poles {
                pins.extend([(format!("A{}", p + 1), 0, 2 * p), (format!("B{}", p + 1), 2, 2 * p)]);
                if e.kind.ends_with("DT") {
                    pins.push((format!("C{}", p + 1), 2, 2 * p + 1));
                }
            }
            Some(pins)
        }
        "Seven-Seg" => {
            let mut pins: Vec<At> =
                (0..).zip(["a", "b", "c", "d"]).map(|(x, n)| (n.to_string(), x, 0)).collect();
            pins.extend((0..).zip(["e", "f", "g", "dp"]).map(|(x, n)| (n.to_string(), x, 7)));
            if s.is("commonCathode", false) {
                pins.push(("cc".into(), 4, 7));
            }
            Some(pins)
        }
        "Seven-Seg-Hex" => at(&[("d", 2, 7), ("dp", 3, 7)]),
        "Add" | "Sub" => boxed(&["a", "b", "c_i"], &["s", "c_o"]),
        "Neg" | "BitExtender" | "BitCount" => boxed(&["in"], &["out"]),
        "Mul" => boxed(&["a", "b"], &["mul"]),
        "Div" => boxed(&["a", "b"], &["q", "r"]),
        "Comparator" => boxed(&["a", "b"], &[">", "=", "<"]),
        "BarrelShifter" => boxed(&["in", "shift"], &["out"]),
        "D_FF" => boxed(&["D", "C"], &["Q", "~Q"]),
        "D_FF_AS" => boxed(&["Set", "D", "C", "Clr"], &["Q", "~Q"]),
        "JK_FF" => boxed(&["J", "C", "K"], &["Q", "~Q"]),
        "JK_FF_AS" => boxed(&["Set", "J", "C", "K", "Clr"], &["Q", "~Q"]),
        "RS_FF" => boxed(&["S", "C", "R"], &["Q", "~Q"]),
        "RS_FF_AS" => boxed(&["S", "R"], &["Q", "~Q"]),
        "T_FF" if s.is("withEnable", true) => boxed(&["T", "C"], &["Q", "~Q"]),
        "T_FF" => boxed(&["C"], &["Q", "~Q"]),
        "Register" => boxed(&["D", "C", "en"], &["Q"]),
        "Counter" => boxed(&["en", "C", "clr"], &["out", "ovf"]),
        "CounterPreset" => boxed(&["en", "C", "dir", "in", "ld", "clr"], &["out", "ovf"]),
        // A memory is as wide whatever its settings say.
        "ROM" => Some(block(&["A", "sel"], &["D"], 3, false, &inverted)),
        "RAMDualPort" => Some(block(&["A", "Din", "str", "C", "ld"], &["D"], 3, false, &inverted)),
        "RAMSinglePort" => Some(block(&["A", "str", "C", "ld"], &["D"], 3, false, &inverted)),
        "RAMSinglePortSel" => Some(block(&["A", "CS", "WE", "OE"], &["D"], 3, false, &inverted)),
        "RAMAsync" => Some(block(&["A", "D", "we"], &["Q"], 3, false, &inverted)),
        _ => None,
    }
}

/// The lowest bit and the width of each pin on a side of a splitter.
pub type Fields = Vec<(u32, u32)>;

/// The two sides of a splitter.
pub fn splitting(e: &Element) -> (Fields, Fields) {
    let side = |name, default| {
        let text = e.settings.text(name);
        fields(if text.trim().is_empty() { default } else { text })
    };
    (side("Input Splitting", "4,4"), side("Output Splitting", "8"))
}

/// `4,4`, `8*1` or `0-3,4-7`.
fn fields(text: &str) -> Vec<(u32, u32)> {
    let number = |t: &str| {
        let t = t.trim();
        let hex = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X"));
        hex.map_or_else(|| t.parse().ok(), |h| u32::from_str_radix(h, 16).ok()).filter(|&n| n <= 64)
    };
    let mut list: Vec<(u32, u32)> = Vec::new();
    let mut end = 0;
    for part in text.split(',') {
        if let Some((width, count)) = part.split_once('*') {
            for _ in 0..number(count).unwrap_or(0) {
                let width = number(width).unwrap_or(1);
                list.push((end, width));
                end += width;
            }
        } else if let Some((a, b)) = part.split_once('-') {
            let (a, b) = (number(a).unwrap_or(0), number(b).unwrap_or(0));
            list.push((a.min(b), a.abs_diff(b) + 1));
            end = end.max(a.max(b) + 1);
        } else if let Some(width) = number(part) {
            list.push((end, width));
            end += width;
        }
    }
    if list.is_empty() { vec![(0, 1)] } else { list }
}

/// The pins of a circuit used in another, by the shape that `e` asks for,
/// or else its own circuit. None if a pin has no place.
pub fn subcircuit(e: &Element, inner: &Drawing) -> Option<Vec<At>> {
    let ports = ports(inner);
    let s = &inner.settings;
    let of = |inputs: bool| -> Vec<&str> {
        ports.iter().filter(|p| p.is_input == inputs).map(|p| p.label.as_str()).collect()
    };
    let shape = match e.settings.text("shapeType") {
        "" | "DEFAULT" => s.text("shapeType"),
        own => own,
    };
    let width = s.number("Width", 3).clamp(1, 1000) as i32;
    match shape {
        "DIL" => {
            let mut numbers: Vec<Option<i32>> = Vec::new();
            for p in &ports {
                let n = inner.elements[p.element].settings.number("pinNumber", 0).clamp(0, 1000) as i32;
                numbers.push((n > 0 && !numbers.contains(&Some(n))).then_some(n));
            }
            for i in 0..numbers.len() {
                if numbers[i].is_none() {
                    numbers[i] = (1..).find(|n| !numbers.contains(&Some(*n)));
                }
            }
            let most = numbers.iter().flatten().copied().max().unwrap_or(0);
            let count = most.max(s.number("pinCount", 0).clamp(0, 1000) as i32);
            let count = count + count % 2;
            let place = |n: i32| if n <= count / 2 { (0, 2 * (n - 1)) } else { (width + 1, 2 * (count - n)) };
            Some(
                ports
                    .iter()
                    .zip(numbers)
                    .map(|(p, n)| {
                        let (x, y) = place(n.unwrap_or(1));
                        (p.label.clone(), x, y)
                    })
                    .collect(),
            )
        }
        "LAYOUT" => {
            // Each pin on the side of the box that its port is on.
            let mut sides: [Vec<(i32, &str)>; 4] = Default::default();
            for p in &ports {
                let port = &inner.elements[p.element];
                let side = (port.turns() + if p.is_input { 0 } else { 2 }) % 4;
                let order = if side % 2 == 0 { port.pos.1 } else { port.pos.0 };
                sides[side as usize].push((order, &p.label));
            }
            sides.iter_mut().for_each(|s| s.sort_by_key(|p| p.0));
            let least = |a: usize, b: usize| sides[a].len().max(sides[b].len()) as i32 + 1;
            let height = (s.number("Height", 3).clamp(1, 1000) as i32).max(least(0, 2));
            let width = width.max(least(1, 3));
            let mut pins = Vec::new();
            for (side, list) in sides.iter().enumerate() {
                let length = if side % 2 == 0 { height } else { width };
                let n = list.len() as i32;
                let step = (length + 2) / (n + 1);
                let start = (length - step * (n - 1)) / 2;
                for (i, (_, name)) in (0..).zip(list) {
                    let along = start + step * i;
                    // Left, bottom, right, top.
                    let (x, y) = [(0, along), (along, height), (width, along), (along, 0)][side];
                    pins.push((name.to_string(), x, y));
                }
            }
            Some(pins)
        }
        "MINIMIZED" => None,
        "CUSTOM" if s.shape_pins().is_some() => {
            let places = s.shape_pins()?;
            ports
                .iter()
                .map(|p| places.get(&p.label).map(|&(x, y)| (p.label.clone(), x / CELL, y / CELL)))
                .collect()
        }
        _ => Some(block(&of(true), &of(false), width, false, &BTreeSet::new())),
    }
}

/// A place in cells from the element's own, as a place in the drawing.
pub fn turned(e: &Element, x: i32, y: i32) -> (i32, i32) {
    let y = if e.settings.is("mirror", false) { -y } else { y };
    let (x, y) = match e.turns() {
        0 => (x, y),
        1 => (y, -x),
        2 => (-x, -y),
        _ => (-y, x),
    };
    (e.pos.0 + x * CELL, e.pos.1 + y * CELL)
}
