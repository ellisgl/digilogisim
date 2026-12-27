//! A part of another simulator, built from ours.
//!
//! A [`Recipe`] is a small netlist whose outer nets are named after the
//! part's own pins. If it comes to one part, that part is used itself;
//! otherwise the recipe is laid out as a circuit file ([`Recipe::file`]),
//! to be used as a subcircuit.

use std::collections::{BTreeMap, BTreeSet};

use dls_format::symbol::{GridPos, symbol_of};
use dls_format::{CircuitFile, LabelPlace, MemoryInterface, PartEntry, PartKind, PortDir};

/// A pin of the part that is built.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outer {
    pub name: String,
    pub width: u32,
    pub dir: PortDir,
}

/// Its name, kind, and each of its pins with the net it is on.
pub type Part = (String, PartKind, Vec<(String, String)>);

/// What a part of another simulator becomes.
#[derive(Debug)]
pub enum Made {
    Recipe(Recipe),
    /// Nothing: it is not part of the circuit.
    Nothing,
    /// We have no such part, or not with these settings: why, if there is
    /// more to say.
    Missing(Option<&'static str>),
}

#[derive(Clone, Debug, Default)]
pub struct Recipe {
    /// What to call it: the start of the names of its file and instances.
    pub name: String,
    pub pins: Vec<Outer>,
    pub parts: Vec<Part>,
    /// Input pins that are to be inverted.
    inverted: BTreeSet<String>,
    /// The parts that are taps whose fields drive the bus.
    merges: BTreeSet<usize>,
}

impl Recipe {
    pub fn new(name: impl Into<String>, inverted: BTreeSet<String>) -> Recipe {
        Recipe { name: name.into(), inverted, ..Recipe::default() }
    }

    /// An input pin. Returns the net its value is on: an inverted one is
    /// inverted first.
    pub fn input(&mut self, name: &str, width: u32) -> String {
        self.pins.push(Outer { name: name.into(), width, dir: PortDir::In });
        if self.inverted.contains(name) { self.invert(name, width) } else { name.into() }
    }

    /// An input pin, and the net that has its opposite.
    pub fn input_not(&mut self, name: &str, width: u32) -> String {
        self.pins.push(Outer { name: name.into(), width, dir: PortDir::In });
        if self.inverted.contains(name) { name.into() } else { self.invert(name, width) }
    }

    pub fn output(&mut self, name: &str, width: u32) -> String {
        self.pins.push(Outer { name: name.into(), width, dir: PortDir::Out });
        name.into()
    }

    /// The net with the opposite of `net`.
    pub fn invert(&mut self, net: &str, width: u32) -> String {
        let out = format!("not_{net}");
        self.add("not", PartKind::Not { width }, &[("in", net), ("out", &out)]);
        out
    }

    /// The net with a constant.
    pub fn constant(&mut self, value: u64, width: u32) -> String {
        let out = format!("const{}", self.parts.len());
        self.add("const", constant(value, width), &[("out", &out)]);
        out
    }

    /// The net with these nets side by side, lowest first.
    pub fn join(&mut self, nets: &[(&str, u32)]) -> String {
        let bus = format!("join{}", self.parts.len());
        self.tap(&bus, nets, true);
        bus
    }

    /// Joins `bus` to its fields, lowest first; those without a name are
    /// left open. `merge` if the fields drive the bus.
    pub fn tap(&mut self, bus: &str, fields: &[(&str, u32)], merge: bool) {
        if merge {
            self.merges.insert(self.parts.len());
        }
        let kind = PartKind::Tap { fields: fields.iter().map(|f| f.1).collect() };
        let names: Vec<String> = (0..fields.len()).map(|i| format!("f{i}")).collect();
        let mut pins = vec![("bus", bus)];
        pins.extend(
            names.iter().zip(fields).filter(|(_, f)| !f.0.is_empty()).map(|(n, f)| (n.as_str(), f.0)),
        );
        self.add("tap", kind, &pins);
    }

    pub fn add(&mut self, name: &str, kind: PartKind, pins: &[(&str, &str)]) {
        let number = self.parts.iter().filter(|p| p.0.starts_with(name)).count() + 1;
        let pins = pins.iter().map(|(p, n)| (p.to_string(), n.to_string())).collect();
        self.parts.push((format!("{name}{number}"), kind, pins));
    }

    /// The one part that it is, and each of its pins with the outer pin it
    /// is.
    pub fn single(&self) -> Option<(&PartKind, &[(String, String)])> {
        match &self.parts[..] {
            [(_, kind, pins)] if pins.iter().all(|(_, n)| self.pins.iter().any(|p| p.name == *n)) => {
                Some((kind, pins))
            }
            _ => None,
        }
    }

    /// It as a circuit: ports on the left and right, and between them its
    /// parts in columns, in the order that signals go through them. `rename`
    /// gives the name of a pin's port.
    pub fn file(&self, rename: impl Fn(&str) -> String) -> CircuitFile {
        let mut file = CircuitFile::new(&self.name);
        file.port_order = crate::port_order(self.pins.iter().map(|p| rename(&p.name)).collect());
        let mut parts: Vec<Part> = Vec::new();
        for pin in &self.pins {
            let kind = PartKind::Port { dir: pin.dir, width: pin.width };
            let port_pin = if pin.dir == PortDir::In { "out" } else { "in" };
            parts.push((rename(&pin.name), kind, vec![(port_pin.into(), pin.name.clone())]));
        }
        let ports = parts.len();
        parts.extend(self.parts.iter().cloned());

        // How far each part is from the inputs. A net's drivers come
        // before the parts that read it, but for a register's feedback.
        let is_merge = |i: usize| i >= ports && self.merges.contains(&(i - ports));
        let mut driven: Vec<BTreeSet<&str>> = Vec::new();
        for (i, (_, kind, pins)) in parts.iter().enumerate() {
            let specs = kind.pin_specs().unwrap_or_default();
            let drives = |pin: &str| match kind {
                PartKind::Tap { .. } => (pin == "bus") == is_merge(i),
                _ => specs.iter().any(|s| s.name == *pin && s.is_output()),
            };
            driven.push(pins.iter().filter(|(p, _)| drives(p)).map(|(_, n)| n.as_str()).collect());
        }
        let mut column = vec![0usize; parts.len()];
        for _ in 0..parts.len() {
            for i in ports..parts.len() {
                let before = (0..parts.len())
                    .filter(|&j| {
                        j != i
                            && !is_stored(&parts[j].1)
                            && parts[i].2.iter().any(|(_, n)| {
                                driven[j].contains(n.as_str()) && !driven[i].contains(n.as_str())
                            })
                    })
                    .map(|j| column[j] + 1)
                    .max();
                column[i] = before.unwrap_or(1).max(1).min(parts.len());
            }
        }
        let last = column.iter().copied().max().unwrap_or(0) + 1;
        for (i, pin) in self.pins.iter().enumerate() {
            column[i] = if pin.dir == PortDir::In { 0 } else { last };
        }

        let widths = self.widths();
        let mut entries: Vec<PartEntry> = Vec::new();
        for (i, (_, kind, pins)) in parts.iter().enumerate() {
            let mut entry = PartEntry::new(kind.clone());
            entry.pins = pins.iter().cloned().collect();
            if i >= ports {
                entry.label = Some(LabelPlace::Hidden);
            }
            entry.mirror = is_merge(i);
            entries.push(entry);
        }
        let sizes: Vec<GridPos> = entries.iter().map(|e| symbol_of(e).size).collect();
        let mut x = 2;
        for c in 0..=last {
            let members: Vec<usize> = (0..parts.len()).filter(|&i| column[i] == c).collect();
            let Some(w) = members.iter().map(|&i| sizes[i].x).max() else { continue };
            let mut y = 2;
            for i in members {
                entries[i].pos = Some((x, y));
                y += sizes[i].y + 3;
            }
            x += w + 6;
        }
        for ((name, ..), entry) in parts.into_iter().zip(entries) {
            for net in entry.pins.values() {
                file.nets.insert(net.clone(), widths.get(net).copied().unwrap_or(1));
            }
            file.parts.insert(name, entry);
        }
        file
    }

    /// The width of each net.
    fn widths(&self) -> BTreeMap<String, u32> {
        let mut widths: BTreeMap<String, u32> = self.pins.iter().map(|p| (p.name.clone(), p.width)).collect();
        for (_, kind, pins) in &self.parts {
            let specs = kind.pin_specs().unwrap_or_default();
            for (pin, net) in pins {
                if let Some(s) = specs.iter().find(|s| s.name == *pin) {
                    widths.insert(net.clone(), s.width);
                }
            }
        }
        widths
    }
}

/// A part that keeps a value, whose output does not follow its inputs.
fn is_stored(kind: &PartKind) -> bool {
    matches!(kind, PartKind::Register { .. } | PartKind::Counter { .. })
}

pub fn constant(value: u64, width: u32) -> PartKind {
    let mask = if width >= 64 { u64::MAX } else { (1 << width) - 1 };
    let value = value & mask;
    PartKind::Constant { width, value: if value < 10 { value.to_string() } else { format!("{value:#x}") } }
}

/// One of our chips, as it is without settings.
pub fn chip(name: &str) -> PartKind {
    PartKind::Chip { name: name.into(), params: Default::default() }
}

/// A part with one pin, an output.
pub fn source(r: &mut Recipe, kind: PartKind, width: u32) {
    r.output("out", width);
    r.add("source", kind, &[("out", "out")]);
}

/// [`Recipe::add`] for the names that it gives.
pub fn add(r: &mut Recipe, name: &str, kind: PartKind, pins: &[(&str, String)]) {
    let pins: Vec<(&str, &str)> = pins.iter().map(|(p, n)| (*p, n.as_str())).collect();
    r.add(name, kind, &pins);
}

/// A memory that starts with zeros.
pub fn ram(addr_width: u32, data_width: u32, interface: MemoryInterface) -> PartKind {
    // Those of others hold zeros at first.
    let contents = Some(format!("{}*0", 1u64 << addr_width));
    PartKind::Ram { addr_width, data_width, contents, image: None, interface }
}

/// What a memory holds, from hex numbers with commas between them, `4*0` for four
/// zeros. Those left out at the end are zeros. Of each, the `width` bits from
/// `low` up.
pub fn contents(data: &str, addr_width: u32, width: u32, low: u32) -> String {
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
        let word = u64::from_str_radix(word.trim(), 16).unwrap_or(0) >> low & mask;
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
pub fn shifted(r: &mut Recipe, net: &str, width: u32) -> String {
    if width == 1 {
        return r.invert(net, 1);
    }
    let (low, sign) = (format!("low_{net}"), format!("sign_{net}"));
    r.tap(net, &[(&low, width - 1), (&sign, 1)], false);
    let sign = r.invert(&sign, 1);
    r.join(&[(&low, width - 1), (&sign, 1)])
}
