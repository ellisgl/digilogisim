//! Where the pins of Logisim's components are, from the place of the
//! component. A wire only joins a pin that it ends at, so these must be
//! exact.
//!
//! Some have been drawn differently by one version than by another, and the
//! file does not always say which way it is. Then all the ways are given,
//! and the one whose pins meet the wires is taken.

use super::read::{Appearance, Circuit, Component, Point, Settings};

/// A pin, and where it is.
pub type At = (String, i32, i32);

/// A point turned from facing right to `facing`, in quarters with the
/// clock.
pub fn turn((x, y): Point, facing: i32) -> Point {
    match facing.rem_euclid(4) {
        0 => (x, y),
        1 => (-y, x),
        2 => (-x, -y),
        _ => (y, -x),
    }
}

fn list(pins: &[(&str, i32, i32)]) -> Vec<At> {
    pins.iter().map(|&(name, x, y)| (name.into(), x, y)).collect()
}

/// How many inputs a gate has.
pub fn gate_inputs(s: &Settings, original: bool) -> usize {
    s.number("inputs", if original { 5 } else { 2 }).clamp(1, 64) as usize
}

/// The end of a splitter that a bit goes to, if any.
pub fn end_of(s: &Settings, bit: usize) -> Option<usize> {
    match s.text(&format!("bit{bit}")) {
        "" => Some(bit),
        text => text.parse().ok(),
    }
}

/// The number of bits that select one of `parts`.
pub fn bits_for(parts: u32) -> u32 {
    (32 - parts.saturating_sub(1).leading_zeros()).max(1)
}

/// How many groups a bit selector chooses from, and the bits that do.
pub fn groups(s: &Settings) -> (u32, u32) {
    let groups = s.width("width", 8).div_ceil(s.width("group", 1));
    (groups, bits_for(groups))
}

/// The LEDs across and down of a dot matrix.
pub fn matrix_size(s: &Settings) -> (u32, u32) {
    (s.width("matrixcols", 5), s.width("matrixrows", 7))
}

/// True for Logisim-evolution before 3.0, which still did some things as
/// the original does.
pub fn is_early(version: (u32, u32)) -> bool {
    ((2, 8)..(3, 0)).contains(&version)
}

/// Whether a circuit takes one of its inputs for 0 when that is open: in
/// Logisim-evolution before 4.0, unless its pin may float.
pub fn takes_open_as_0(pin: &Settings, version: (u32, u32)) -> bool {
    ((2, 8)..(4, 0)).contains(&version)
        && !pin.is("tristate", false)
        && !matches!(pin.text("pull"), "up" | "down")
}

/// Whether Logisim-evolution's memory is written through the pins that show
/// what it reads.
pub fn is_two_way(s: &Settings, version: (u32, u32)) -> bool {
    s.text_or("databus", if is_early(version) { "bidir" } else { "bibus" }) == "bidir"
}

/// Whether a multiplexer, demultiplexer or decoder has its enable pin.
pub fn has_enable(c: &Component, version: (u32, u32)) -> bool {
    c.settings.is("enable", c.kind == "Decoder" || version < (3, 7))
}

/// The ways the component may be, the likeliest first: none if we do not
/// know it.
pub fn pins(c: &Component, version: (u32, u32)) -> Vec<Vec<At>> {
    let s = &c.settings;
    let original = version < (2, 8);
    let one = |pins: &[(&str, i32, i32)]| vec![list(pins)];
    // Placed by its output, which it faces.
    let turned = |pins: &[(&str, i32, i32)], default: &str| {
        let facing = s.facing(default);
        let place = |&(name, x, y): &(&str, i32, i32)| {
            let (x, y) = turn((x, y), facing);
            (name.to_string(), x, y)
        };
        vec![pins.iter().map(place).collect::<Vec<At>>()]
    };
    let facing = s.facing("east");
    let upright = facing % 2 == 1;
    // Where along its output's direction a point is, and how far across:
    // across, the first is always the uppermost or leftmost.
    let across = |along: i32, across: i32| match facing {
        0 => (along, across),
        1 => (across, along),
        2 => (-along, across),
        _ => (across, -along),
    };
    // The original draws each in one way.
    let only_old =
        original && !["appearance", "databus", "enables", "trigger"].iter().any(|n| !s.text(n).is_empty());
    let both = |classic: Vec<At>, new: Vec<At>| match s.text("appearance") {
        "" if original => vec![classic],
        "" => vec![new, classic],
        "classic" => vec![classic],
        _ => vec![new],
    };
    let select = s.width("select", 1).min(8);
    let bottom = s.text_or("selloc", "bl") == "bl";
    match c.kind.as_str() {
        "Pin" | "Clock" | "Tunnel" | "Probe" | "LED" => one(&[("pin", 0, 0)]),
        "Constant" | "Power" | "Ground" | "Pull Resistor" | "Button" | "Power-On Reset" => {
            one(&[("out", 0, 0)])
        }
        "AND Gate" | "OR Gate" | "NAND Gate" | "NOR Gate" | "XOR Gate" | "XNOR Gate" | "Odd Parity"
        | "Even Parity" => {
            let n = gate_inputs(s, original) as i32;
            let size = s.number("size", 50).clamp(10, 100) as i32;
            let wider = c.kind.starts_with('X') || c.kind.ends_with("Parity");
            let bubble = matches!(c.kind.as_str(), "NAND Gate" | "NOR Gate" | "XNOR Gate" | "Even Parity");
            let length = size + if wider { 10 } else { 0 } + if bubble { 10 } else { 0 };
            let (start, step, gap) = match n {
                ..=3 if size < 40 => (-5, 10, 10),
                ..=3 if size < 60 || n <= 2 => (-10, 20, 20),
                ..=3 => (-15, 30, 30),
                4 if size >= 60 => (-5, 20, 0),
                _ => (-5, 10, 10),
            };
            let mut pins = vec![("out".to_string(), 0, 0)];
            for i in 0..n {
                let mut y = if n % 2 == 1 { start * (n - 1) } else { start * n } + step * i;
                if n % 2 == 0 && i >= n / 2 {
                    y += gap;
                }
                if n == 4 && size >= 60 {
                    y -= 10;
                }
                let x = length + if s.is(&format!("negate{i}"), false) { 10 } else { 0 };
                let (x, y) = across(-x, y);
                pins.push((format!("in{i}"), x, y));
            }
            vec![pins]
        }
        "NOT Gate" => {
            let length = if s.number("size", 30) == 20 { 20 } else { 30 };
            turned(&[("out", 0, 0), ("in", -length, 0)], "east")
        }
        "Buffer" => turned(&[("out", 0, 0), ("in", -20, 0)], "east"),
        "Controlled Buffer" | "Controlled Inverter" => {
            let left = s.text("control") == "left";
            let more = if c.kind == "Controlled Inverter" { 10 } else { 0 };
            let en = if left { -10 } else { 10 };
            turned(&[("out", 0, 0), ("in", -20 - more, 0), ("en", -10 - more, en)], "east")
        }
        "Bit Extender" => one(&[("out", 0, 0), ("in", -40, 0), ("bit", -20, -20)]),
        "Transistor" | "Transmission Gate" => {
            // The gate is at a side of the drawing, however it is turned.
            let old = s.text_or("gate", if version < (3, 0) { "tl" } else { "" });
            let side = match if old.is_empty() { s.text_or("selloc", "tr") } else { old } {
                "tl" => -20,
                "br" => 20,
                "tr" => {
                    if upright {
                        20
                    } else {
                        -20
                    }
                }
                _ => {
                    if upright {
                        -20
                    } else {
                        20
                    }
                }
            };
            let mut pins = vec![("out", across(0, 0)), ("in", across(-40, 0))];
            if c.kind == "Transistor" {
                pins.push(("gate", across(-20, side)));
            } else {
                pins.extend([("p", across(-20, side)), ("n", across(-20, -side))]);
            }
            vec![pins.into_iter().map(|(name, (x, y))| (name.into(), x, y)).collect()]
        }
        "Splitter" => {
            let n = s.number("fanout", 2).clamp(1, 64) as i32;
            let gap = 10 * s.number("spacing", 1).clamp(1, 9) as i32;
            // To the left of the way it faces, to the right, or in the
            // middle.
            let side = match s.text_or("appear", "left") {
                "center" | "legacy" => 0,
                "right" => 1,
                _ => -1,
            };
            let mut pins = vec![("whole".to_string(), 0, 0)];
            for i in 0..n {
                let (x, y) = if upright {
                    let m = if facing == 3 { 1 } else { -1 };
                    let first = match side {
                        0 => gap * ((n + 1) / 2 - 1),
                        side if m * side < 0 => -10,
                        _ => 10 + gap * (n - 1),
                    };
                    (first - gap * i, -20 * m)
                } else {
                    let m = if facing == 2 { -1 } else { 1 };
                    let first = match side {
                        0 => -gap * (n / 2),
                        side if m * side > 0 => 10,
                        _ => -(10 + gap * (n - 1)),
                    };
                    (20 * m, first + gap * i)
                };
                // One without bits is not connected to what it touches.
                if (0..s.width("incoming", 2) as usize).any(|bit| end_of(s, bit) == Some(i as usize)) {
                    pins.push((format!("end{}", i + 1), x, y));
                }
            }
            vec![pins]
        }
        "Multiplexer" | "Demultiplexer" => {
            let is_mux = c.kind == "Multiplexer";
            let n = 1 << select;
            let narrow = is_mux && s.number("size", 30) == 20;
            let (length, sel) = match (narrow, n) {
                (true, _) => (20, 10),
                (_, 2) => (30, 20),
                _ => (40, 20),
            };
            // The one output of a multiplexer is ahead, the outputs of a
            // demultiplexer are.
            let way = if is_mux { -1 } else { 1 };
            let far = if n == 2 { 20 } else { 5 * n };
            let mut at = if n == 2 { far } else { 10 * (n / 2) };
            at = if bottom { at } else { -at };
            if upright {
                at = -at;
            }
            let (mut sx, mut sy) = across(way * sel, at);
            if narrow && n > 2 {
                if upright && bottom {
                    sx -= 10;
                } else if !upright && !bottom {
                    sy -= 10;
                }
            }
            let (ex, ey) = turn((10 * -way * if is_mux { 1 } else { -1 }, 0), facing);
            let (ex, ey) = if is_mux { (ex, ey) } else { (-ex, -ey) };
            let (one_name, many) = if is_mux { ("out", "in") } else { ("in", "out") };
            let mut pins = vec![(one_name.to_string(), 0, 0), ("sel".into(), sx, sy)];
            if has_enable(c, version) {
                pins.push(("en".into(), sx + ex, sy + ey));
            }
            for i in 0..n {
                let y = if n == 2 { 20 * i - 10 } else { 10 * i - 5 * n };
                let (x, y) = across(way * length, y);
                pins.push((format!("{many}{i}"), x, y));
            }
            vec![pins]
        }
        "Decoder" => {
            let n = 1 << select;
            let mut pins = vec![("sel".to_string(), 0, 0)];
            if has_enable(c, version) {
                let (x, y) = turn((-10, 0), facing);
                pins.push(("en".into(), x, y));
            }
            for i in 0..n {
                let y = match (n, bottom != upright) {
                    (2, true) => -30 + 20 * i,
                    (2, false) => 10 + 20 * i,
                    (_, true) => 10 * (i - n),
                    (_, false) => 10 * i,
                };
                let (x, y) = across(if n == 2 { 10 } else { 20 }, y);
                pins.push((format!("out{i}"), x, y));
            }
            vec![pins]
        }
        "Priority Encoder" => {
            let n = 1 << s.width("select", 3).min(6);
            let start = 10 - 5 * n;
            let mut pins: Vec<At> = Vec::new();
            let mut put = |name: String, (x, y): Point| pins.push((name, x, y));
            put("out".into(), (0, 0));
            put("group".into(), if upright { (10, 0) } else { (0, 10) });
            let (first, last) = (across(-20, start + 10 * n), across(-20, start - 10));
            put("en".into(), first);
            put("en_out".into(), last);
            for i in 0..n {
                put(format!("in{i}"), across(-40, start + 10 * i));
            }
            vec![pins]
        }
        "BitSelector" | "Bit Selector" => {
            let side = if bottom { 10 } else { -10 };
            // With the clock from facing left, `bl` is above.
            let sel = match facing {
                0 => (-10, side),
                1 => (-side, -10),
                2 => (10, -side),
                _ => (-side, 10),
            };
            let (x, y) = turn((-30, 0), facing);
            one(&[("out", 0, 0), ("in", x, y), ("sel", sel.0, sel.1)])
        }
        "Adder" | "Subtractor" | "Multiplier" | "Divider" => {
            one(&[("a", -40, -10), ("b", -40, 10), ("out", 0, 0), ("c_in", -20, -20), ("c_out", -20, 20)])
        }
        "Negator" => one(&[("in", -40, 0), ("out", 0, 0)]),
        "Comparator" => one(&[("a", -40, -10), ("b", -40, 10), ("gt", 0, -10), ("eq", 0, 0), ("lt", 0, 10)]),
        "Shifter" => one(&[("in", -40, -10), ("by", -40, 10), ("out", 0, 0)]),
        "D Flip-Flop" | "T Flip-Flop" | "J-K Flip-Flop" | "S-R Flip-Flop" => {
            let two = matches!(c.kind.as_str(), "J-K Flip-Flop" | "S-R Flip-Flop");
            let (a, b) = match c.kind.as_str() {
                "D Flip-Flop" => ("D", ""),
                "T Flip-Flop" => ("T", ""),
                "J-K Flip-Flop" => ("J", "K"),
                _ => ("S", "R"),
            };
            let mut old =
                vec![("Q", 0, 0), ("~Q", 0, 20), ("reset", -10, 30), ("en", -20, 30), ("set", -30, 30)];
            let mut new = vec![("Q", 50, 10), ("~Q", 50, 50), ("reset", 20, 60), ("set", 20, 0)];
            if two {
                old.extend([(a, -40, 0), (b, -40, 20), ("C", -40, 10)]);
                new.extend([(a, -10, 10), (b, -10, 30), ("C", -10, 50)]);
            } else {
                old.extend([(a, -40, 20), ("C", -40, 0)]);
                new.extend([(a, -10, 10), ("C", -10, 50)]);
            }
            both(list(&old), list(&new))
        }
        "Register" => both(
            list(&[("Q", 0, 0), ("D", -30, 0), ("C", -20, 20), ("clr", -10, 20), ("en", -30, 10)]),
            list(&[("Q", 60, 30), ("D", 0, 30), ("C", 0, 70), ("clr", 30, 90), ("en", 0, 50)]),
        ),
        "Counter" => {
            let width = s.width("width", 8);
            let mut old = vec![("Q", 0, 0), ("D", -30, 0), ("C", -20, 20), ("clr", -10, 20)];
            old.extend([("ld", -30, -10), ("en", -30, 10), ("carry", 0, 10)]);
            if !original {
                old.push(("up", -20, -20));
            }
            // As wide as its value is when it is written out.
            let new = |x: i32| {
                let y = if width == 1 { 120 } else { 110 };
                let mut pins = vec![("Q", x, y), ("D", 0, y), ("C", 0, 80), ("clr", 0, 20), ("ld", 0, 30)];
                pins.extend([("up", 0, 50), ("en", 0, 70), ("carry", x, 50)]);
                list(&pins)
            };
            let mut ways = both(list(&old), new(190));
            if !original || ways[0][0].1 != 0 {
                ways.extend((10..=40).filter(|x| *x != 19).map(|x| new(10 * x)));
            }
            ways
        }
        "Random" => {
            let mut ways = both(
                list(&[("Q", 40, 20), ("C", 10, 40), ("en", 0, 30), ("clr", 30, 40)]),
                list(&[("Q", 80, 80), ("C", 0, 50), ("en", 0, 40), ("clr", 0, 30)]),
            );
            ways.insert(0, list(&[("Q", 0, 0), ("C", -30, -10), ("en", -30, 10), ("clr", -20, 20)]));
            ways
        }
        "Shift Register" => {
            let length = s.number("length", 8).clamp(1, 64) as i32;
            let parallel = s.is("parallel", true);
            let end = if parallel { 20 + 10 * length } else { 30 };
            let mut old =
                list(&[("out", end, 0), ("in", 0, 0), ("shift", 0, -10), ("C", 0, 10), ("clr", 10, 20)]);
            let last = 70 + 20 * length;
            let mut new =
                list(&[("out", 120, last), ("in", 0, 80), ("shift", 0, 40), ("C", 0, 50), ("clr", 0, 20)]);
            if parallel {
                old.push(("ld".into(), 10, -20));
                new.push(("ld".into(), 0, 30));
                for i in 0..length {
                    old.push((format!("D{i}"), 20 + 10 * i, -20));
                    old.push((format!("Q{i}"), 20 + 10 * i, 20));
                    new.push((format!("D{i}"), 0, 90 + 20 * i));
                    // The last is `out`.
                    if i + 1 < length {
                        new.push((format!("Q{i}"), 120, 90 + 20 * i));
                    }
                }
            }
            both(old, new)
        }
        "DotMatrix" => {
            let (cols, rows) = matrix_size(s);
            let (cols, rows) = (cols as i32, rows as i32);
            vec![match s.text_or("inputtype", "column") {
                "row" => {
                    let x = if bottom { 0 } else { 10 * cols };
                    (0..rows).map(|i| (format!("row{i}"), x, 10 * i)).collect()
                }
                "select" if rows == 1 => list(&[("cols", 0, 0), ("rows", 10 * cols, 0)]),
                "select" => {
                    let x = if bottom { 0 } else { 10 * cols };
                    list(&[("cols", x, 0), ("rows", x, 10)])
                }
                _ => {
                    let y = if bottom { 0 } else { -10 * rows };
                    (0..cols).map(|i| (format!("col{i}"), 10 * i, y)).collect()
                }
            }]
        }
        "ROM" => {
            let old = list(&[("A", -140, 0), ("D", 0, 0), ("cs", -90, 40)]);
            if only_old {
                return vec![old];
            }
            let y = 60 + if s.width("dataWidth", 8) == 1 { 10 } else { 0 };
            let new = list(&[("A", 0, 10), ("D", 240, y)]);
            let classic = list(&[("A", 0, 10), ("D", 240, 60)]);
            if original { vec![old, new, classic] } else { vec![new, classic, old] }
        }
        "RAM" => {
            let bus = s.text("bus");
            let mut old =
                vec![("A", -140, 0), ("D", 0, 0), ("cs", -90, 40), ("oe", -50, 40), ("clr", -30, 40)];
            if bus != "asynch" {
                old.push(("C", -70, 40));
            }
            if bus == "separate" {
                old.extend([("Din", -140, 20), ("we", -110, 40)]);
            }
            let mut ways = vec![list(&old)];
            if only_old {
                return ways;
            }
            for classic in [false, true] {
                let way = new_ram(s, classic, version);
                ways.insert(if original { ways.len() } else { usize::from(classic) }, way);
            }
            if !original && s.text("appearance") == "classic" {
                ways.swap(0, 1);
            }
            ways
        }
        "Hex Digit Display" => one(&[("d", 0, 0), ("dp", 20, 0)]),
        "7-Segment Display" => one(&[
            ("g", 0, 0),
            ("f", 10, 0),
            ("a", 20, 0),
            ("b", 30, 0),
            ("e", 0, 60),
            ("d", 10, 60),
            ("c", 20, 60),
            ("dp", 30, 60),
        ]),
        "TTY" => one(&[("C", 0, 0), ("D", 0, -10), ("we", 10, 10), ("clr", 20, 10)]),
        "Keyboard" => {
            one(&[("C", 0, 0), ("re", 10, 10), ("clr", 20, 10), ("avail", 130, 10), ("Q", 140, 10)])
        }
        _ => Vec::new(),
    }
}

/// The bytes that a memory of Logisim-evolution lets be written by
/// themselves.
pub fn byte_enables(s: &Settings) -> u32 {
    let asked = s.text("byteenables") == "byteEnables" || s.text("byteEnables") == "byteEnables";
    let width = s.width("dataWidth", 8);
    if asked && width > 8 && !is_level(s) { width.div_ceil(8) } else { 0 }
}

/// True if it is written for as long as a signal has a level, not at a
/// clock's edge.
pub fn is_level(s: &Settings) -> bool {
    matches!(s.text("trigger"), "high" | "low")
}

/// Logisim-evolution's memory.
fn new_ram(s: &Settings, classic: bool, version: (u32, u32)) -> Vec<At> {
    let two_way = is_two_way(s, version);
    let right = if two_way && is_early(version) { 250 } else { 240 };
    let line = s.text("enables") == "line";
    let several = match s.text("line") {
        "dual" => 2,
        "quad" => 4,
        "octo" => 8,
        _ => 1,
    };
    let lines = if line && several > 1 { several } else { 0 };
    let bytes = if line { 0 } else { byte_enables(s) as i32 };
    let level = is_level(s);
    let near = line && classic;
    let mut pins = list(&[("A", 0, 10), ("we", 0, if near { 30 } else { 50 })]);
    if two_way || !line {
        pins.push(("oe".into(), 0, if near { 20 } else { 60 }));
    }
    let clock = if near { 40 } else { 70 };
    if line || !level {
        pins.push(("C".into(), 0, clock + 10 * (lines + bytes)));
    }
    for i in 0..lines {
        pins.push((format!("line{i}"), 0, clock + 10 * i));
    }
    for i in 0..bytes {
        pins.push((format!("byte{i}"), 0, 70 + 10 * (bytes - i - 1)));
    }
    let mut data = 60;
    if line {
        data += if classic { 0 } else { 30 } + 10 * lines;
    } else {
        data += 20 + if level { 0 } else { 10 } + 10 * bytes;
    }
    if !classic && s.width("dataWidth", 8) == 1 {
        data += 10;
    }
    for i in 0..lines.max(1) {
        let name = |of: &str| if i == 0 { of.to_string() } else { format!("{of}{i}") };
        pins.push((name("D"), right, data + 10 * i));
        if !two_way {
            pins.push((name("Din"), 0, data + 10 * i));
        }
    }
    if s.is("clearpin", false) {
        pins.push(("clr".into(), 40, 0));
    }
    pins
}

/// The pins of a circuit, by the numbers of their components: those on the
/// left or top come first.
pub fn ports(circuit: &Circuit) -> Vec<Port<'_>> {
    let mut ports: Vec<Port<'_>> = circuit
        .components
        .iter()
        .enumerate()
        .filter(|(_, c)| c.kind == "Pin")
        .map(|(number, component)| Port { number, component, is_input: is_input(&component.settings) })
        .collect();
    ports.sort_by_key(|p| (!p.is_input, p.component.at.1, p.component.at.0));
    ports
}

pub struct Port<'a> {
    pub number: usize,
    pub component: &'a Component,
    pub is_input: bool,
}

pub fn is_input(s: &Settings) -> bool {
    !s.is("output", false) && s.text("type") != "output"
}

/// The ways that a circuit may look as a part of another. Its pins have
/// the numbers of their components as names.
pub fn circuit(c: &Component, inner: &Circuit) -> Vec<Vec<At>> {
    let facing = c.settings.facing("east");
    let put = |anchor: Point, from: i32, pins: Vec<(usize, Point)>| {
        let place = |(number, (x, y)): (usize, Point)| {
            let (x, y) = turn((x - anchor.0, y - anchor.1), facing - from);
            (number.to_string(), x, y)
        };
        pins.into_iter().map(place).collect::<Vec<At>>()
    };
    let ports = ports(inner);
    let look = match (inner.settings.text("appearance"), &inner.appearance) {
        ("" | "custom", Some(_)) => "custom",
        ("" | "custom", None) if inner.settings.is("circuitnamedbox", false) => "evolution",
        ("" | "custom", None) => "classic",
        (look, _) => look,
    };
    if look == "custom"
        && let Some(Appearance { ports: drawn, anchor, facing }) = &inner.appearance
    {
        let place =
            |(pin, at): &(Point, Point)| Some((ports.iter().find(|p| p.component.at == *pin)?.number, *at));
        // On the grid, whatever the size of the boxes that they are in.
        let round =
            |(x, y): Point| ((x as f32 / 10.0).round() as i32 * 10, (y as f32 / 10.0).round() as i32 * 10);
        let pins = drawn.iter().filter_map(place).map(|(n, at)| (n, round(at))).collect();
        return vec![put(round(*anchor), *facing, pins)];
    }

    // The original's: each pin on the side that it faces away from.
    let mut sides: [Vec<&Port<'_>>; 4] = Default::default();
    for p in &ports {
        sides[(p.component.settings.facing("east") as usize + 2) % 4].push(p);
    }
    for (side, list) in sides.iter_mut().enumerate() {
        let across = side % 2 == 1;
        list.sort_by_key(|p| if across { p.component.at } else { (p.component.at.1, p.component.at.0) });
    }
    let n = sides.each_ref().map(|s| s.len() as i32);
    let (most_across, most_down) = (n[1].max(n[3]), n[0].max(n[2]));
    let size = |this: i32, other: i32| match (this, other) {
        (..3, _) => 30,
        (_, 0) => 10 * this,
        _ => 10 * this + 10,
    };
    let (width, height) = (size(most_across, most_down), size(most_down, most_across));
    let start = |side: usize| {
        let most = n[side].max(n[(side + 2) % 4]);
        let others = if side % 2 == 0 { most_across } else { most_down };
        let first = match (most, others) {
            (..=1, 0) => 15,
            (3.., 0) => 5,
            _ => 10,
        };
        first + 10 * ((most - n[side]) / 2)
    };
    // Right, bottom, left, top.
    let at = |side: usize, i: i32| {
        let along = start(side) + 10 * i;
        [(width, along), (along, height), (0, along), (along, 0)][side]
    };
    let anchor = [0, 3, 2, 1].into_iter().find(|&s| n[s] > 0).map_or((0, 0), |s| at(s, 0));
    let pins = (0..4).flat_map(|s| (0..).zip(&sides[s]).map(move |(i, p)| (p.number, (s, i))));
    let classic = put(anchor, 0, pins.map(|(number, (s, i))| (number, at(s, i))).collect());
    if matches!(look, "classic" | "custom") {
        return vec![classic];
    }

    // The later ones: inputs on the left, outputs on the right, in a box
    // as wide as the names in it.
    let longest = |inputs: bool| {
        let of = ports.iter().filter(|p| p.is_input == inputs);
        of.map(|p| p.component.label().chars().count() as i32).max().unwrap_or(0)
    };
    let labels = longest(true) + longest(false);
    let has_title = look == "evolution";
    let (step, width) = if has_title {
        let title = 8 * inner.name.chars().count() as i32 + 15;
        (20, (8 * labels + 35).max(title) / 10 * 10 + 20)
    } else {
        (10, (6 * labels + 34) / 10 * 10)
    };
    let mut widths: Vec<i32> = (10..=40).map(|w| 10 * w).chain([width]).collect();
    // One of a fixed size has room for 25 letters.
    widths.sort_by_key(|&w| if has_title && w == 220 { 1 } else { (w - width.max(100)).abs() });
    let (ins, outs): (Vec<&Port<'_>>, Vec<&Port<'_>>) = ports.iter().partition(|p| p.is_input);
    let place = |width: i32| {
        let column = |list: &[&Port<'_>], x: i32| {
            (0..).zip(list).map(|(i, p)| (p.number, (x, step * i))).collect::<Vec<_>>()
        };
        let anchor = (if outs.is_empty() { 0 } else { width }, 0);
        put(anchor, 0, [column(&ins, 0), column(&outs, width)].concat())
    };
    widths.into_iter().map(place).chain([classic]).collect()
}
