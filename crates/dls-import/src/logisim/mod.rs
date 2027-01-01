//! Circuits of [Logisim](http://www.cburch.com/logisim/) and
//! [Logisim-evolution](https://github.com/logisim-evolution/logisim-evolution),
//! `.circ`. Each circuit of a project becomes a file of its own.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use dls_format::{CircuitFile, Drawing, FanStyle, LabelPlace, PartEntry, PartKind, PortDir, PortInfo, Shape};

use crate::build::{Draft, Nets, Pin, PinMap, draft, entry, lay_out, pin_name, subcircuit, widths};
use crate::find::{Finder, circuit_file_name};
use crate::recipe::{Made, constant};
use crate::{ImportError, Imported, clean_name, free_name, port_order};

mod parts;
mod read;
mod shape;

use parts::Around;
use read::{Circuit, Component, Library, Point, Project};

/// Our grid squares to a unit of Logisim's, whose grid is of 10: the pins
/// of both are then equally far apart.
const SCALE: f32 = 0.2;

/// Clock ticks in a second. Logisim lets its user set it, and does not say
/// in the file.
const TICKS: u32 = 1000;

pub fn import(path: &Path, libraries: &[PathBuf]) -> Result<Imported, ImportError> {
    let mut importer = Importer { finder: Finder::new(path, libraries, ".circ"), ..Importer::default() };
    let project = importer.read(path)?;
    let of = |name: &str| Place { file: path.to_path_buf(), circuit: name.into() };
    importer.out.main = importer.name_of(&of(&project.main));
    // The main circuit is the last in the list, to be done first.
    let mut all: Vec<Place> = project.circuits.iter().map(|c| of(&c.name)).collect();
    all.sort_by_key(|p| p.circuit == project.main);
    for place in all.iter().rev() {
        importer.name_of(place);
    }
    importer.waiting = all;
    while let Some(next) = importer.waiting.pop() {
        importer.convert(&next);
    }
    importer.out.notes.sort();
    importer.out.notes.dedup();
    Ok(importer.out)
}

/// A circuit of a file.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct Place {
    file: PathBuf,
    circuit: String,
}

/// Something that is used, or why it cannot be had.
type Found<T> = Result<T, String>;

/// The circuit that a component is, if it is one.
type Inner = Option<Found<(Place, Rc<Project>)>>;

/// The components of a circuit and what joins them.
struct Links {
    inner: Vec<Inner>,
    pins: Vec<Option<Vec<Pin>>>,
    nets: Nets,
    /// The nets, those with tunnels of one name joined.
    classes: Nets,
    /// How many pins are on each net.
    on_net: HashMap<usize, usize>,
    /// The classes that only a constant drives: its value.
    fixed: HashMap<usize, Option<bool>>,
}

#[derive(Default)]
struct Importer {
    /// Finds the files of libraries.
    finder: Finder,
    read: HashMap<PathBuf, Rc<Project>>,
    /// The file each circuit is written to.
    names: HashMap<Place, String>,
    /// Circuits still to do.
    waiting: Vec<Place>,
    /// What [`Importer::idle`] found.
    idle: HashMap<Place, Rc<HashMap<usize, bool>>>,
    /// Those done.
    done: HashSet<Place>,
    out: Imported,
}

impl Importer {
    fn read(&mut self, path: &Path) -> Result<Rc<Project>, ImportError> {
        if let Some(p) = self.read.get(path) {
            return Ok(p.clone());
        }
        let shown = path.display().to_string();
        let bytes = dls_format::files::read(path)
            .map_err(|source| ImportError::Io { path: shown.clone(), source })?;
        // Older ones are in the character set of the computer they were
        // made on; only names and texts have anything but ASCII.
        let text = String::from_utf8_lossy(&bytes);
        let project = read::read(&text).map_err(|message| ImportError::Format { path: shown, message })?;
        let project = Rc::new(project);
        self.read.insert(path.to_path_buf(), project.clone());
        Ok(project)
    }

    /// The file that a circuit is written to.
    fn name_of(&mut self, place: &Place) -> String {
        if let Some(name) = self.names.get(place) {
            return name.clone();
        }
        let name = match place.circuit.trim() {
            "" => "circuit",
            name => name,
        };
        let name = circuit_file_name(name, self.names.values());
        self.names.insert(place.clone(), name.clone());
        name
    }

    /// The circuit that a component of one in `file` is, if it is one, or
    /// why it cannot be had.
    fn used(&mut self, file: &Path, project: &Project, c: &Component) -> Option<Found<Place>> {
        let place = |file: PathBuf| Place { file, circuit: c.kind.clone() };
        let Some(library) = &c.library else {
            let is_there = project.circuit(&c.kind).is_some();
            let missing = || "there is no such circuit in the file".to_string();
            return Some(is_there.then(|| place(file.to_path_buf())).ok_or_else(missing));
        };
        let library = match project.libraries.get(library)? {
            Library::File(path) => path,
            Library::BuiltIn(_) => return None,
            Library::Other => return Some(Err("it is of a library of Java code".into())),
        };
        let beside = file.parent().unwrap_or(Path::new(".")).join(library);
        let path =
            if dls_format::files::is_file(&beside) { Some(beside) } else { self.finder.locate(library) };
        let short = library.rsplit('/').next().unwrap_or(library);
        let Some(path) = path else { return Some(Err(format!("its library {short} was not found"))) };
        Some(match self.read(&path) {
            Ok(p) if p.circuit(&c.kind).is_some() => Ok(place(path)),
            Ok(_) => Err(format!("its library {short} has no such circuit")),
            Err(_) => Err(format!("its library {short} cannot be read")),
        })
    }

    /// True if `outer` is `inner`, or uses it, which none can.
    fn contains(&mut self, outer: &Place, inner: &Place, seen: &mut HashSet<Place>) -> bool {
        if outer == inner {
            return true;
        }
        if !seen.insert(outer.clone()) {
            return false;
        }
        let Ok(project) = self.read(&outer.file) else { return false };
        let Some(circuit) = project.circuit(&outer.circuit) else { return false };
        let mut kinds = HashSet::new();
        circuit.components.iter().filter(|c| kinds.insert((&c.library, &c.kind))).any(|c| {
            matches!(self.used(&outer.file, &project, c), Some(Ok(used)) if self.contains(&used, inner, seen))
        })
    }

    /// What each component of a circuit is, and what is joined to what.
    fn links(&mut self, place: &Place, project: &Rc<Project>, circuit: &Circuit) -> Links {
        let components = &circuit.components;
        // What each component is, and its pins.
        let wires = Wires::new(circuit);
        let mut inner: Vec<Inner> = Vec::new();
        let mut pins: Vec<Option<Vec<Pin>>> = Vec::new();
        let mut uses: HashMap<(&Option<String>, &str), Option<Found<Place>>> = HashMap::new();
        for c in components {
            let known = uses.entry((&c.library, &c.kind)).or_insert_with(|| {
                let used = self.used(&place.file, project, c);
                match used {
                    Some(Ok(used)) if self.contains(&used, place, &mut HashSet::new()) => {
                        Some(Err("it contains itself".into()))
                    }
                    used => used,
                }
            });
            let used = known.clone().map(|used| {
                let used = used?;
                let project = self.read(&used.file).map_err(|e| e.to_string())?;
                Ok((used, project))
            });
            let ways = match &used {
                None => shape::pins(c, project.version),
                Some(Ok((used, project))) => {
                    project.circuit(&used.circuit).map(|inner| shape::circuit(c, inner)).unwrap_or_default()
                }
                Some(Err(_)) => Vec::new(),
            };
            let is_none = ways.is_empty();
            // Saved wires have an end wherever there is a pin, so one that
            // only runs over it says nothing.
            let mut best: Option<(usize, Vec<Pin>)> = None;
            for way in ways {
                let put = |(name, x, y): shape::At| Pin { name, at: (c.at.0 + x, c.at.1 + y) };
                let way: Vec<Pin> = way.into_iter().map(put).collect();
                let met = way.iter().filter(|p| wires.ends.contains_key(&p.at)).count();
                if best.as_ref().is_none_or(|b| met > b.0) {
                    best = Some((met, way));
                }
            }
            pins.push(best.map(|b| b.1).filter(|_| !is_none));
            inner.push(used);
        }
        guess_pins(components, &mut pins, &wires);

        // A wire joins what it ends at, and what ends or lies on it.
        let mut nets = Nets { parent: Vec::new(), at: HashMap::new() };
        for &(a, b) in &circuit.wires {
            let (i, j) = (nets.point(a), nets.point(b));
            nets.join(i, j);
        }
        for pin in pins.iter().flatten().flatten() {
            nets.point(pin.at);
        }
        let mut points: Vec<Point> = nets.at.keys().copied().collect();
        points.sort_unstable();
        for p in points {
            for start in wires.over(p) {
                let (i, j) = (nets.point(p), nets.point(start));
                nets.join(i, j);
            }
        }

        // Tunnels of one name are one net to everything that asks about it.
        let mut classes = Nets { parent: (0..nets.parent.len()).collect(), at: HashMap::new() };
        let mut tunnels: BTreeMap<&str, usize> = BTreeMap::new();
        for (c, list) in components.iter().zip(&pins) {
            if let ("Tunnel", Some([pin])) = (c.kind.as_str(), list.as_deref()) {
                let point = nets.at[&pin.at];
                let net = nets.find(point);
                let first = *tunnels.entry(c.label()).or_insert(net);
                classes.join(first, net);
            }
        }

        // How many pins are on each net, and which nets are only a constant.
        let mut on_net: HashMap<usize, usize> = HashMap::new();
        let mut fixed: HashMap<usize, Option<bool>> = HashMap::new();
        for (c, list) in components.iter().zip(&pins) {
            for pin in list.iter().flatten() {
                let point = nets.at[&pin.at];
                let net = nets.find(point);
                *on_net.entry(net).or_default() += 1;
                let value = match c.kind.as_str() {
                    "Ground" => Some(false),
                    "Power" => Some(true),
                    "Constant" if c.settings.width("width", 1) == 1 => {
                        Some(c.settings.number("value", 1) & 1 == 1)
                    }
                    "Splitter" => None,
                    _ => continue,
                };
                let known = fixed.entry(classes.find(net)).or_insert(value);
                if *known != value {
                    *known = None;
                }
            }
        }
        Links { inner, pins, nets, classes, on_net, fixed }
    }

    /// What each input of a circuit does nothing at, if there is such a
    /// value, or what it takes an open one for, by the number of its
    /// component.
    fn idle(&mut self, place: &Place) -> Rc<HashMap<usize, bool>> {
        if let Some(known) = self.idle.get(place) {
            return known.clone();
        }
        let mut idle = HashMap::new();
        if let Ok(project) = self.read(&place.file)
            && let Some(circuit) = project.circuit(&place.circuit)
        {
            let mut links = self.links(place, &project, circuit);
            let components = &circuit.components;
            let list: Vec<(usize, Option<bool>)> = (components.iter().enumerate())
                .flat_map(|(i, c)| {
                    let inside = match &links.inner[i] {
                        Some(Ok((used, _))) => Some(self.idle(used)),
                        _ => None,
                    };
                    let mut list = Vec::new();
                    for pin in links.pins[i].iter().flatten() {
                        let value = match &inside {
                            Some(inside) => {
                                pin.name.parse().ok().and_then(|n: usize| inside.get(&n).copied())
                            }
                            None => parts::idle(c, &pin.name, project.version < (2, 8)),
                        };
                        let net = links.nets.find(links.nets.at[&pin.at]);
                        list.push((links.classes.find(net), value));
                    }
                    list
                })
                .collect();
            // What goes only through inverters and buffers first: the nets
            // before and after them, and whether they invert.
            let mut through: Vec<(usize, usize, bool)> = Vec::new();
            for (i, c) in components.iter().enumerate() {
                let inverts = c.kind == "NOT Gate";
                if links.inner[i].is_none()
                    && (inverts || c.kind == "Buffer")
                    && let Some(pins) = &links.pins[i]
                {
                    let mut net_of = |name: &str| {
                        let pin = pins.iter().find(|p| p.name == name)?;
                        let net = links.nets.find(links.nets.at[&pin.at]);
                        Some(links.classes.find(net))
                    };
                    if let (Some(from), Some(to)) = (net_of("in"), net_of("out")) {
                        through.push((from, to, inverts));
                    }
                }
            }
            // What those on each net take it for: none if they differ.
            let mut taken_for: HashMap<usize, Option<bool>> = HashMap::new();
            for _ in 0..=through.len().min(16) {
                let mut next: HashMap<usize, Option<bool>> = HashMap::new();
                let direct = list.iter().copied();
                let behind = through.iter().map(|(from, to, inverts)| {
                    (*from, taken_for.get(to).copied().flatten().map(|value| value != *inverts))
                });
                for (net, value) in direct.chain(behind).filter(|(_, value)| value.is_some()) {
                    let known = next.entry(net).or_insert(value);
                    if *known != value {
                        *known = None;
                    }
                }
                let is_settled = next == taken_for;
                taken_for = next;
                if is_settled {
                    break;
                }
            }
            for port in shape::ports(circuit).iter().filter(|p| p.is_input) {
                if matches!(port.component.settings.text("pull"), "up" | "down") {
                    continue;
                }
                if shape::takes_open_as_0(&port.component.settings, project.version) {
                    idle.insert(port.number, false);
                    continue;
                }
                let net = links.nets.find(links.nets.at[&port.component.at]);
                if let Some(Some(value)) = taken_for.get(&links.classes.find(net)) {
                    idle.insert(port.number, *value);
                }
            }
        }
        let idle = Rc::new(idle);
        self.idle.insert(place.clone(), idle.clone());
        idle
    }

    fn convert(&mut self, place: &Place) {
        if !self.done.insert(place.clone()) {
            return;
        }
        let Ok(project) = self.read(&place.file) else { return };
        let Some(circuit) = project.circuit(&place.circuit) else { return };
        let file_name = self.name_of(place);
        let mut file = CircuitFile::new(circuit.name.trim());
        let port_names = port_names(circuit);
        file.port_order =
            port_order(shape::ports(circuit).iter().map(|p| port_names[&p.number].clone()).collect());
        let components = &circuit.components;
        let is_main = self.out.main == file_name;

        let Links { inner, pins, mut nets, mut classes, on_net, fixed } =
            self.links(place, &project, circuit);

        let mut taken: BTreeSet<String> = port_names.values().cloned().collect();
        let mut drafts: Vec<Draft> = Vec::new();
        let mut missing: Vec<(String, usize, HashMap<&str, usize>)> = Vec::new();
        let mut held: Vec<String> = Vec::new();
        for (i, c) in components.iter().enumerate() {
            if c.kind == "Text" && inner[i].is_none() {
                file.drawings.extend(text(c));
                continue;
            }
            let list = pins[i].as_deref().unwrap_or(&[]);
            let mut net_of: HashMap<&str, usize> = list
                .iter()
                .filter_map(|p| {
                    let net = nets.at[&p.at];
                    let net = nets.find(net);
                    (on_net[&net] > 1).then_some((p.name.as_str(), net))
                })
                .collect();
            let label = clean_name(c.label());
            let shown = || {
                let kind = &c.kind;
                if c.label().is_empty() { format!("a {kind}") } else { format!("{} ({kind})", c.label()) }
            };
            let base = if label.is_empty() || c.kind == "Tunnel" {
                let kind = clean_name(&c.kind.to_lowercase());
                format!("{}_1", if kind.is_empty() { "part".into() } else { kind })
            } else {
                label.clone()
            };

            // Ports, clocks, tunnels and circuits; anything else has a
            // recipe.
            let mut direct: Option<(PartKind, PinMap)> = None;
            if let Some(name) = port_names.get(&i) {
                let is_input = shape::is_input(&c.settings);
                let width = c.settings.width("width", 1);
                let dir = if is_input { PortDir::In } else { PortDir::Out };
                let own = if is_input { "out" } else { "in" };
                direct = Some((PartKind::Port { dir, width }, vec![(own.into(), "pin".into())]));
                if is_input && c.settings.number("initial", 0) != 0 && is_main {
                    let text = format!("{name}: starts at 0 here, not at {}", c.settings.text("initial"));
                    self.out.note(&file_name, false, text);
                }
                if let (true, false, up @ ("up" | "down")) = (is_input, is_main, c.settings.text("pull")) {
                    let width = c.settings.width("width", 1);
                    let kind =
                        if up == "up" { PartKind::PullUp { width } } else { PartKind::PullDown { width } };
                    let name = free_name(&format!("pull_{name}"), |n| taken.contains(n));
                    taken.insert(name.clone());
                    // Beside the pin's box.
                    let list = [Pin { name: "pin".into(), at: (c.at.0, c.at.1 + 20) }];
                    let map = [("out".to_string(), "pin".to_string())];
                    let mut part = entry(kind, 0);
                    part.label = Some(LabelPlace::Hidden);
                    drafts.push(draft(name, part, &map, &list, &net_of, SCALE));
                }
            } else if let Some(used) = &inner[i] {
                if let (Ok((used, project)), false) = (used, list.is_empty()) {
                    let inner = project.circuit(&used.circuit).expect("it was looked up");
                    if !self.done.contains(used) && !self.waiting.contains(used) {
                        self.waiting.push(used.clone());
                    }
                    let names = self::port_names(inner);
                    let mut open = Vec::new();
                    let mut ports = Vec::new();
                    let mut map = Vec::new();
                    for p in shape::ports(inner) {
                        let name = names[&p.number].clone();
                        map.push((name.clone(), p.number.to_string()));
                        let dir = if p.is_input { PortDir::In } else { PortDir::Out };
                        let width = p.component.settings.width("width", 1);
                        let pin = list.iter().find(|pin| pin.name == p.number.to_string());
                        if let Some(pin) = pin.filter(|pin| p.is_input && !net_of.contains_key(&*pin.name)) {
                            let is_0 = shape::takes_open_as_0(&p.component.settings, project.version);
                            open.push((p.number, name.clone(), width, pin, is_0));
                        }
                        ports.push(PortInfo { name, width, dir });
                    }
                    // Logisim's parts take no notice of an input that is
                    // open; ours in there are given a value that does as
                    // little.
                    let idle = if open.is_empty() { Default::default() } else { self.idle(used) };
                    for (number, port, width, pin, is_0) in open {
                        let Some(&value) = idle.get(&number) else { continue };
                        let net = nets.at[&pin.at];
                        let net = nets.find(net);
                        net_of.insert(&pin.name, net);
                        let name = free_name(&format!("open_{port}"), |n| taken.contains(n));
                        taken.insert(name.clone());
                        let mut part = entry(constant(if value { u64::MAX } else { 0 }, width), 0);
                        part.label = Some(LabelPlace::Hidden);
                        let list = [Pin { name: "out".into(), at: (pin.at.0 - 10, pin.at.1) }];
                        let map = [("out".to_string(), "out".to_string())];
                        let net_of = HashMap::from([("out", net)]);
                        drafts.push(draft(name, part, &map, &list, &net_of, SCALE));
                        if !is_0 {
                            held.push(format!("{port} of {}", shown()));
                        }
                    }
                    direct = Some((subcircuit(self.name_of(used), ports), map));
                }
            } else if c.kind == "Tunnel" {
                let kind = PartKind::Tunnel { label: c.label().into(), width: 1 };
                direct = Some((kind, vec![("p".into(), "pin".into())]));
            } else if c.kind == "Clock" {
                direct = Some((self.clock(c, &file_name), vec![("out".into(), "pin".into())]));
            }
            if let Some((kind, map)) = direct {
                let name = match port_names.get(&i) {
                    Some(name) => name.clone(),
                    None => free_name(&base, |n| taken.contains(n)),
                };
                taken.insert(name.clone());
                let mut entry = entry(kind, 0);
                turn(c, &mut entry);
                if label.is_empty() {
                    entry.label = Some(LabelPlace::Hidden);
                }
                drafts.push(draft(name, entry, &map, list, &net_of, SCALE));
                continue;
            }

            if net_of.is_empty() && list.len() > 2 && inner[i].is_none() {
                let text =
                    "is connected to nothing here: if it was, its pins are in other places than expected";
                self.out.note(&file_name, false, format!("{} {text}", shown()));
            }
            let used: BTreeSet<String> = net_of.keys().map(|k| k.to_string()).collect();
            let all: BTreeSet<String> = list.iter().map(|p| p.name.clone()).collect();
            let mut always = BTreeMap::new();
            for (pin, &net) in &net_of {
                if let Some(Some(value)) = fixed.get(&classes.find(net)) {
                    always.insert(pin.to_string(), *value);
                }
            }
            let mut remarks = Vec::new();
            let mut why = None;
            let made = match &inner[i] {
                Some(problem) => {
                    why = Some(match problem {
                        Err(problem) => problem.clone(),
                        Ok(_) => "it has no pins".into(),
                    });
                    Made::Missing(None)
                }
                None => {
                    let around = Around { version: project.version, pins: &all, used: &used, fixed: &always };
                    parts::make(c, &around, &mut remarks)
                }
            };
            for (broken, remark) in remarks {
                self.out.note(&file_name, broken, format!("{} {remark}", shown()));
            }
            let recipe = match made {
                Made::Nothing => continue,
                Made::Recipe(recipe) => recipe,
                Made::Missing(reason) => {
                    let why = why.or(reason.map(String::from)).map(|w| format!(" ({w})")).unwrap_or_default();
                    let left = if list.is_empty() { "left out" } else { "an empty subcircuit with its pins" };
                    self.out.note(&file_name, true, format!("{}{why} has no part here: {left}", shown()));
                    if !list.is_empty() {
                        let name = free_name(&base, |n| taken.contains(n));
                        taken.insert(name.clone());
                        missing.push((name, i, net_of));
                    }
                    continue;
                }
            };
            debug_assert!(recipe.pins.iter().all(|p| all.contains(&p.name)), "{}: {:?}", c.kind, recipe.pins);
            let name = free_name(&base, |n| taken.contains(n));
            taken.insert(name.clone());
            let (mut entry, map) = match recipe.single() {
                Some((kind, map)) => (entry(kind.clone(), 0), map.to_vec()),
                None => self.out.made(list, &recipe, 0),
            };
            turn(c, &mut entry);
            if label.is_empty() && !matches!(entry.kind, PartKind::Subcircuit { .. }) {
                entry.label = Some(LabelPlace::Hidden);
            }
            if c.kind == "LED" {
                entry.color = Some("red".into());
            }
            let mut draft = draft(name, entry, &map, list, &net_of, SCALE);
            draft.follows |= c.kind == "Pull Resistor";
            drafts.push(draft);
        }
        if !held.is_empty() {
            held.sort();
            held.dedup();
            let text = format!(
                "inputs that are not connected are held at the value that they have no effect at: {}",
                held.join(", ")
            );
            self.out.note(&file_name, false, text);
        }
        let found = widths(&drafts, &mut classes);
        for (name, i, net_of) in missing {
            let kind = clean_name(&components[i].kind).to_lowercase();
            let list = pins[i].as_deref().unwrap_or(&[]);
            let (entry, map) = self.out.stand_in(kind, list, &net_of, 0, &found, &mut classes);
            drafts.push(draft(name, entry, &map, list, &net_of, SCALE));
        }
        let ports: Vec<(String, Point)> =
            port_names.iter().map(|(&i, name)| (name.clone(), components[i].at)).collect();
        self.out.connect(&file_name, &mut file, &mut drafts, &mut nets, &mut classes, &ports);
        lay_out(&mut file, drafts);
        self.out.files.insert(file_name, file);
    }

    fn clock(&mut self, c: &Component, file_name: &str) -> PartKind {
        let ticks = |name| c.settings.number(name, 1).clamp(1, 1 << 20) as u32;
        let (high, low) = (ticks("highDuration"), ticks("lowDuration"));
        let hz = f64::from(TICKS) / f64::from(high + low);
        let frequency = format!("{}Hz", (hz * 1000.0).round() / 1000.0);
        let text = format!(
            "its clock runs at {frequency}: Logisim's files do not say how fast. Change it to run faster or slower"
        );
        self.out.note(file_name, false, text);
        PartKind::Clock {
            frequency: Some(frequency),
            period: None,
            duty: (high != low).then(|| f64::from(high) / f64::from(high + low)),
            phase: None,
        }
    }
}

/// The wires of a circuit, to ask what lies on them.
struct Wires {
    /// Those along each row and column, from their lower ends.
    rows: HashMap<i32, Vec<(i32, i32)>>,
    columns: HashMap<i32, Vec<(i32, i32)>>,
    /// How many wires end at a point.
    ends: HashMap<Point, usize>,
}

impl Wires {
    fn new(circuit: &Circuit) -> Wires {
        let mut wires = Wires { rows: HashMap::new(), columns: HashMap::new(), ends: HashMap::new() };
        for &(a, b) in &circuit.wires {
            *wires.ends.entry(a).or_default() += 1;
            *wires.ends.entry(b).or_default() += 1;
            if a.1 == b.1 {
                wires.rows.entry(a.1).or_default().push((a.0.min(b.0), a.0.max(b.0)));
            } else if a.0 == b.0 {
                wires.columns.entry(a.0).or_default().push((a.1.min(b.1), a.1.max(b.1)));
            }
        }
        wires
    }

    /// The starts of the wires that `p` lies on, but at none of their ends.
    fn over(&self, p: Point) -> Vec<Point> {
        let on = |list: Option<&Vec<(i32, i32)>>, v: i32| -> Vec<i32> {
            list.into_iter().flatten().filter(|w| w.0 < v && v < w.1).map(|w| w.0).collect()
        };
        let along = on(self.rows.get(&p.1), p.0).into_iter().map(|x| (x, p.1));
        let down = on(self.columns.get(&p.0), p.1).into_iter().map(|y| (p.0, y));
        along.chain(down).collect()
    }
}

/// The name of each port of a circuit, by the number of its component.
fn port_names(circuit: &Circuit) -> BTreeMap<usize, String> {
    let mut names: BTreeMap<usize, String> = BTreeMap::new();
    for port in shape::ports(circuit) {
        let mut name = pin_name(port.component.label());
        if name.is_empty() {
            name = if port.is_input { "in" } else { "out" }.into();
        }
        let name = free_name(&name, |n| names.values().any(|v| v == n));
        names.insert(port.number, name);
    }
    names
}

/// Turns our part so that its pins are on the sides where the component's
/// are.
fn turn(c: &Component, entry: &mut PartEntry) {
    let facing = |default| c.settings.facing(default);
    if let PartKind::Tap { .. } = entry.kind {
        if c.kind == "Splitter" {
            let way = facing("east");
            entry.mirror = way >= 2;
            entry.rotation = if way % 2 == 1 { 90 } else { 0 };
            entry.fan = Some(match c.settings.text_or("appear", "left") {
                "left" => FanStyle::Left,
                "right" => FanStyle::Right,
                _ => FanStyle::Centered,
            });
        }
        return;
    }
    let quarters = match c.kind.as_str() {
        // Ours have their pin on the left, theirs where they face.
        "Tunnel" | "LED" => facing("west") + 2,
        "Probe" => facing("east") + 2,
        "Pin" if !shape::is_input(&c.settings) => facing("east") + 2,
        "Hex Digit Display" => 3,
        // Ours have it on the right, theirs away from where they face.
        "Ground" => facing("south") + 2,
        "Power" => facing("north") + 2,
        "Pull Resistor" => facing("south"),
        _ => facing("east"),
    };
    entry.rotation = (quarters % 4 * 90) as u16;
}

/// Gives the components we do not know pins where wires end at nothing
/// near them.
fn guess_pins(components: &[Component], pins: &mut [Option<Vec<Pin>>], wires: &Wires) {
    let unknown: Vec<usize> =
        (0..components.len()).filter(|&i| pins[i].is_none() && components[i].kind != "Text").collect();
    if unknown.is_empty() {
        return;
    }
    let known: HashSet<Point> = pins.iter().flatten().flatten().map(|p| p.at).collect();
    let is_loose = |(p, n): (&Point, &usize)| (*n == 1 && !known.contains(p)).then_some(*p);
    let mut ends: Vec<Point> = wires.ends.iter().filter_map(is_loose).collect();
    ends.retain(|p| wires.over(*p).is_empty());
    ends.sort_unstable_by_key(|p| (p.1, p.0));
    for end in ends {
        let distance = |&i: &usize| {
            let at = components[i].at;
            let (dx, dy) = ((end.0 - at.0).abs(), (end.1 - at.1).abs());
            (dx <= 300 && dy <= 300).then_some((dx + dy, i))
        };
        if let Some((_, i)) = unknown.iter().filter_map(distance).min() {
            let list = pins[i].get_or_insert_default();
            list.push(Pin { name: format!("p{:02}", list.len() + 1), at: end });
        }
    }
}

fn text(c: &Component) -> Option<Drawing> {
    let s = &c.settings;
    let text = s.text("text").trim();
    if text.is_empty() {
        return None;
    }
    // `SansSerif plain 12`; it is in units of the grid.
    let size = s.text("font").rsplit(' ').next().and_then(|n| n.parse::<f32>().ok()).unwrap_or(12.0);
    let size = (size.clamp(6.0, 200.0) * SCALE * 10.0).round() / 10.0;
    let mut drawing = Drawing {
        shape: Shape::Text { text: text.into(), size: Some(size), fixed_width: false },
        pos: (0, 0),
        color: None,
    };
    let ((_, _), (w, h)) = drawing.bounds();
    let x = match s.text_or("halign", "center") {
        "left" => 0.0,
        "right" => w,
        _ => w / 2.0,
    };
    let y = match s.text_or("valign", "base") {
        "top" => 0.0,
        "center" => h / 2.0,
        "bottom" => h,
        _ => h * 0.8,
    };
    let at = |v: i32, less: f32| (v as f32 * SCALE - less).round() as i32;
    drawing.pos = (at(c.at.0, x), at(c.at.1, y));
    Some(drawing)
}
