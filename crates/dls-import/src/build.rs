//! What the importers have in common: the points that wires join, and the
//! way from there to a circuit file.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use dls_format::{CircuitFile, PartEntry, PartKind, PortInfo, Shape};

use crate::place::{self, Piece};
use crate::recipe::Recipe;
use crate::{Imported, Note, PARTS_DIR, clean_name, free_name};

/// A pin of an element, and where it is.
pub struct Pin {
    pub name: String,
    pub at: (i32, i32),
}

/// The points that wires join.
pub struct Nets {
    pub parent: Vec<usize>,
    pub at: HashMap<(i32, i32), usize>,
}

impl Nets {
    pub fn point(&mut self, p: (i32, i32)) -> usize {
        *self.at.entry(p).or_insert_with(|| {
            self.parent.push(self.parent.len());
            self.parent.len() - 1
        })
    }

    pub fn find(&mut self, mut n: usize) -> usize {
        while self.parent[n] != n {
            self.parent[n] = self.parent[self.parent[n]];
            n = self.parent[n];
        }
        n
    }

    pub fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        self.parent[a] = b;
    }
}

/// Our pins, each with the name of the other's that it is.
pub type PinMap = Vec<(String, String)>;

/// One of our parts, before it has a place, with the net on each pin.
pub struct Draft {
    pub name: String,
    pub piece: Piece,
    /// Our pin and the net it is on.
    pub nets: Vec<(String, usize)>,
    /// It is as wide as its wire.
    pub follows: bool,
}

impl Imported {
    pub fn note(&mut self, file: &str, broken: bool, text: String) {
        self.notes.push(Note { broken, file: file.into(), text });
    }

    /// Names the nets, finds their widths, and connects the parts to them.
    pub fn connect(
        &mut self,
        file_name: &str,
        file: &mut CircuitFile,
        drafts: &mut [Draft],
        nets: &mut Nets,
        classes: &mut Nets,
        ports: &[(String, (i32, i32))],
    ) {
        let (width_of, _) = widths(drafts, classes);

        // Names: a tunnel's label, a port's name, or a number.
        let mut names: HashMap<usize, String> = HashMap::new();
        let mut taken: BTreeSet<String> = BTreeSet::new();
        let mut call = |names: &mut HashMap<usize, String>, net: usize, name: &str| {
            if !name.is_empty() && !names.contains_key(&net) {
                let name = free_name(name, |n| taken.contains(n));
                taken.insert(name.clone());
                names.insert(net, name);
            }
        };
        for (name, at) in ports {
            if let Some(&point) = nets.at.get(at) {
                call(&mut names, nets.find(point), name);
            }
        }
        for d in drafts.iter() {
            if let (PartKind::Tunnel { label, .. }, Some((_, net))) = (&d.piece.entry.kind, d.nets.first()) {
                call(&mut names, *net, &clean_name(label));
            }
        }
        let mut number = 0;
        for d in drafts.iter() {
            for (_, net) in &d.nets {
                if !names.contains_key(net) {
                    number += 1;
                    call(&mut names, *net, &format!("n{number}"));
                }
            }
        }

        for d in drafts {
            let entry = &mut d.piece.entry;
            if d.follows
                && let (Some(width), Some((_, net))) = (entry.kind.width_mut(), d.nets.first())
            {
                *width = width_of.get(&classes.find(*net)).copied().unwrap_or(1);
            }
            let specs = entry.kind.pin_specs().unwrap_or_default();
            for (pin, net) in &d.nets {
                let width = width_of.get(&classes.find(*net)).copied().unwrap_or(1);
                let Some(own) = specs.iter().find(|s| s.name == *pin).map(|s| s.width) else { continue };
                let name = &names[net];
                if own != width {
                    let text =
                        format!("{}: pin {pin} has {own} bits and its wire {width}: not connected", d.name);
                    self.note(file_name, true, text);
                    continue;
                }
                file.nets.insert(name.clone(), width);
                entry.pins.insert(pin.clone(), name.clone());
            }
        }
    }

    /// The part that uses `circuit`, made for one with these pins.
    pub fn made(&mut self, list: &[Pin], recipe: &Recipe, rotation: u16) -> (PartEntry, PinMap) {
        let circuit = recipe.file(pin_name);
        let ports = dls_format::ports_of(&circuit);
        let map = list.iter().map(|p| (pin_name(&p.name), p.name.clone())).collect();
        let path = self.part_file(circuit);
        (entry(subcircuit(path, ports), rotation), map)
    }

    /// An empty subcircuit with the pins of a part that we do not have:
    /// their widths and directions are what the others on their wires make
    /// them, from [`widths`].
    pub fn stand_in(
        &mut self,
        name: String,
        list: &[Pin],
        net_of: &HashMap<&str, usize>,
        rotation: u16,
        (widths, driven): &(HashMap<usize, u32>, BTreeSet<usize>),
        classes: &mut Nets,
    ) -> (PartEntry, PinMap) {
        let mut recipe = Recipe::new(name, BTreeSet::new());
        for pin in list {
            let class = net_of.get(pin.name.as_str()).map(|&n| classes.find(n));
            let width = class.and_then(|c| widths.get(&c)).copied().unwrap_or(1);
            if class.is_some_and(|c| driven.contains(&c)) {
                recipe.input(&pin.name, width);
            } else {
                recipe.output(&pin.name, width);
            }
        }
        self.made(list, &recipe, rotation)
    }

    /// Keeps a circuit made for a part, and returns where. One like it is
    /// used again.
    fn part_file(&mut self, mut made: CircuitFile) -> String {
        let base = made.name.clone();
        for n in 1.. {
            let name = if n == 1 { base.clone() } else { format!("{base}_{n}") };
            let path = format!("{PARTS_DIR}/{name}.ron");
            made.name = name;
            match self.files.get(&path) {
                Some(other) if *other == made => return path,
                Some(_) => {}
                None => {
                    self.files.insert(path.clone(), made);
                    return path;
                }
            }
        }
        unreachable!("there are enough numbers")
    }
}

/// A pin that has the same name in both.
pub fn same(pin: &str) -> (String, String) {
    (pin.into(), pin.into())
}

pub fn subcircuit(path: String, ports: Vec<PortInfo>) -> PartKind {
    PartKind::Subcircuit {
        path,
        params: BTreeMap::new(),
        form: Default::default(),
        ports,
        param_names: Vec::new(),
        has_behavioral: false,
    }
}

pub fn entry(kind: PartKind, rotation: u16) -> PartEntry {
    let mut entry = PartEntry::new(kind);
    entry.rotation = rotation;
    entry
}

/// `scale` is how many of our grid squares there are to a unit of the
/// places of its pins.
pub fn draft(
    name: String,
    entry: PartEntry,
    map: &[(String, String)],
    list: &[Pin],
    net_of: &HashMap<&str, usize>,
    scale: f32,
) -> Draft {
    let mut places = Vec::new();
    let mut nets = Vec::new();
    for (ours, theirs) in map {
        if let Some(pin) = list.iter().find(|p| p.name == *theirs) {
            places.push((ours.clone(), (pin.at.0 as f32 * scale, pin.at.1 as f32 * scale)));
        }
        if let Some(&net) = net_of.get(theirs.as_str()) {
            nets.push((ours.clone(), net));
        }
    }
    let follows = matches!(entry.kind, PartKind::Tunnel { .. } | PartKind::Probe { .. });
    Draft { name, piece: Piece { entry, pins: places }, nets, follows }
}

/// How wide each net is, and which of them something drives. A net is as
/// wide as what drives it, or else as most of its pins.
pub fn widths(drafts: &[Draft], classes: &mut Nets) -> (HashMap<usize, u32>, BTreeSet<usize>) {
    let mut votes: HashMap<usize, BTreeMap<u32, usize>> = HashMap::new();
    let mut driven = BTreeSet::new();
    for d in drafts.iter().filter(|d| !d.follows) {
        let kind = &d.piece.entry.kind;
        let specs = kind.pin_specs().unwrap_or_default();
        for (pin, net) in &d.nets {
            let Some(s) = specs.iter().find(|s| s.name == *pin) else { continue };
            let drives = s.is_output() && !matches!(kind, PartKind::Tap { .. });
            let net = classes.find(*net);
            *votes.entry(net).or_default().entry(s.width).or_default() += if drives { 1000 } else { 1 };
            if drives {
                driven.insert(net);
            }
        }
    }
    let widest = |v: BTreeMap<u32, usize>| v.into_iter().max_by_key(|v| v.1).map_or(1, |v| v.0);
    (votes.into_iter().map(|(net, v)| (net, widest(v))).collect(), driven)
}

/// Places the parts, and the drawings with them, and puts them in `file`.
pub fn lay_out(file: &mut CircuitFile, drafts: Vec<Draft>) {
    let mut pieces: Vec<Piece> = Vec::new();
    let mut names = Vec::new();
    for d in drafts {
        names.push(d.name);
        pieces.push(d.piece);
    }
    let stretch = place::place(&mut pieces);
    for d in &mut file.drawings {
        d.pos.0 = (d.pos.0 as f32 * stretch.0).round() as i32;
        d.pos.1 = (d.pos.1 as f32 * stretch.1).round() as i32;
        if let Shape::Rect { size, .. } = &mut d.shape {
            size.0 = (size.0 as f32 * stretch.0).round() as i32;
            size.1 = (size.1 as f32 * stretch.1).round() as i32;
        }
    }
    for (name, piece) in names.into_iter().zip(pieces) {
        file.parts.insert(name, piece.entry);
    }
}

/// What we call a pin of another simulator's.
pub fn pin_name(name: &str) -> String {
    match name {
        ">" => "gt".into(),
        "=" => "eq".into(),
        "<" => "lt".into(),
        _ => clean_name(name),
    }
}
