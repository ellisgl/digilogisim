//! Circuits of [Digital](https://github.com/hneemann/Digital), `.dig`.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use dls_format::{
    CircuitFile, Drawing as Decoration, LabelPlace, PartKind, PortDir, PortInfo, Shape, TestCase,
};

use crate::build::Draft;
use crate::build::{self, Nets, Pin, PinMap, draft, entry, lay_out, same, subcircuit, widths};
use crate::recipe::Recipe;
use crate::{ImportError, Imported, clean_name, free_name, port_order};

mod parts;
mod read;
mod shape;
mod testing;

use parts::{Around, Made};
use read::{Drawing, Element};
use testing::Cell;

/// Our grid squares to a cell of Digital's: the pins of both are then
/// equally far apart.
const SCALE: f32 = 2.0 / shape::CELL as f32;

/// How many files and directories to look at for the circuits used.
const MOST_ENTRIES: usize = 20_000;

pub fn import(path: &Path, libraries: &[PathBuf]) -> Result<Imported, ImportError> {
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut dirs = vec![dir.to_path_buf()];
    dirs.extend_from_slice(libraries);
    let mut importer = Importer { dirs, ..Importer::default() };
    let drawing = importer.read(path)?;
    importer.out.main = importer.name_of(path);
    importer.convert(path, &drawing, true);
    while let Some(next) = importer.waiting.pop() {
        if let Ok(drawing) = importer.read(&next) {
            importer.convert(&next, &drawing, false);
        }
    }
    importer.out.notes.sort();
    importer.out.notes.dedup();
    Ok(importer.out)
}

#[derive(Default)]
struct Importer {
    /// Where to look for the circuits that are used.
    dirs: Vec<PathBuf>,
    /// The `.dig` files there, by name; made when it is first needed.
    index: Option<HashMap<String, PathBuf>>,
    read: HashMap<PathBuf, Rc<Drawing>>,
    /// The file each circuit is written to.
    names: HashMap<PathBuf, String>,
    /// Circuits used by those done, still to do.
    waiting: Vec<PathBuf>,
    out: Imported,
}

impl Importer {
    fn read(&mut self, path: &Path) -> Result<Rc<Drawing>, ImportError> {
        if let Some(d) = self.read.get(path) {
            return Ok(d.clone());
        }
        let shown = path.display().to_string();
        let text = std::fs::read_to_string(path)
            .map_err(|source| ImportError::Io { path: shown.clone(), source })?;
        let drawing = read::read(&text).map_err(|message| ImportError::Format { path: shown, message })?;
        let drawing = Rc::new(drawing);
        self.read.insert(path.to_path_buf(), drawing.clone());
        Ok(drawing)
    }

    /// The file that the circuit at `path` is written to.
    fn name_of(&mut self, path: &Path) -> String {
        if let Some(name) = self.names.get(path) {
            return name.clone();
        }
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("circuit");
        let stem: String =
            stem.chars().map(|c| if c.is_alphanumeric() || "-_ .".contains(c) { c } else { '_' }).collect();
        let taken = |n: &str| self.names.values().any(|v| v.eq_ignore_ascii_case(&format!("{n}.ron")));
        let name = format!("{}.ron", free_name(&stem, taken));
        self.names.insert(path.to_path_buf(), name.clone());
        name
    }

    /// The circuit called `name`, beside the main one or in a directory
    /// below it or a library, as Digital looks for it.
    fn locate(&mut self, name: &str) -> Option<PathBuf> {
        let name = name.rsplit(['/', '\\']).next()?;
        let beside = self.dirs[0].join(name);
        if beside.is_file() {
            return Some(beside);
        }
        let dirs = &self.dirs;
        let index = self.index.get_or_insert_with(|| {
            let mut index = HashMap::new();
            let mut left = MOST_ENTRIES;
            for dir in dirs {
                look_in(dir, 0, &mut left, &mut index);
            }
            index
        });
        index.get(name).cloned()
    }

    /// True if the circuit at `outer` is the one at `inner`, or uses it. A
    /// circuit can only use itself if a program in it says when to stop.
    fn contains(&mut self, outer: &Path, inner: &Path, seen: &mut BTreeSet<PathBuf>) -> bool {
        if outer == inner {
            return true;
        }
        if !seen.insert(outer.to_path_buf()) {
            return false;
        }
        let Ok(drawing) = self.read(outer) else { return false };
        drawing
            .elements
            .iter()
            .filter(|e| e.kind.ends_with(".dig"))
            .any(|e| self.locate(&e.kind).is_some_and(|used| self.contains(&used, inner, seen)))
    }

    fn convert(&mut self, path: &Path, drawing: &Drawing, is_main: bool) {
        let file_name = self.name_of(path);
        let title = path.file_stem().and_then(|s| s.to_str()).unwrap_or("circuit");
        let mut file = CircuitFile::new(title);
        file.description = plain(drawing.settings.text("Description"));
        self.out.files.insert(file_name.clone(), CircuitFile::new(title)); // Its name is taken.
        if drawing.settings.is("isGeneric", false) {
            let text = "is made by a program inside it, which is not run: it is as it was drawn".into();
            self.out.note(&file_name, true, text);
        }
        let port_names = port_names(drawing);
        let in_order = shape::ports(drawing).into_iter().map(|p| port_names[&p.element].clone());
        file.port_order = port_order(in_order.collect());

        // The circuits it uses, and each element's pins.
        let elements = &drawing.elements;
        let mut inner: Vec<Option<(PathBuf, Rc<Drawing>)>> = Vec::new();
        let mut pins: Vec<Option<Vec<Pin>>> = Vec::new();
        for e in elements {
            let mut circuit = None;
            if e.kind.ends_with(".dig") {
                circuit = self.locate(&e.kind).and_then(|p| Some((p.clone(), self.read(&p).ok()?)));
            }
            if let Some((inner, _)) = &circuit
                && self.contains(inner, path, &mut BTreeSet::new())
            {
                circuit = None;
            }
            let at = match &circuit {
                Some((_, d)) => shape::subcircuit(e, d),
                None => shape::pins(e),
            };
            let place = |(name, x, y): shape::At| Pin { name, at: shape::turned(e, x, y) };
            pins.push(at.map(|list| list.into_iter().map(place).collect()));
            inner.push(circuit);
        }

        let mut nets = Nets { parent: Vec::new(), at: HashMap::new() };
        let mut ends: HashMap<(i32, i32), usize> = HashMap::new();
        for &(a, b) in &drawing.wires {
            let (i, j) = (nets.point(a), nets.point(b));
            nets.join(i, j);
            *ends.entry(a).or_default() += 1;
            *ends.entry(b).or_default() += 1;
        }
        for pin in pins.iter().flatten().flatten() {
            ends.remove(&pin.at);
        }
        ends.retain(|_, n| *n == 1);
        guess_pins(elements, &mut pins, &ends);

        // How many pins are on each net, and which nets are only a 0.
        let mut on_net: HashMap<usize, usize> = HashMap::new();
        let mut zeros: HashMap<usize, bool> = HashMap::new();
        for (e, list) in elements.iter().zip(&pins) {
            for pin in list.iter().flatten() {
                let point = nets.point(pin.at);
                let net = nets.find(point);
                *on_net.entry(net).or_default() += 1;
                if e.kind == "Ground" {
                    zeros.entry(net).or_insert(true);
                } else if matches!(e.kind.as_str(), "Tunnel" | "Splitter" | "Const" | "VDD") {
                    zeros.insert(net, false);
                }
            }
        }

        // Tunnels of one name are one net to everything that asks for its
        // width.
        let mut classes = Nets { parent: (0..nets.parent.len()).collect(), at: HashMap::new() };
        let mut tunnels: BTreeMap<&str, usize> = BTreeMap::new();
        for (e, list) in elements.iter().zip(&pins) {
            if let ("Tunnel", Some([pin])) = (e.kind.as_str(), list.as_deref()) {
                let net = nets.at[&pin.at];
                let net = nets.find(net);
                let first = *tunnels.entry(e.settings.text("NetName").trim()).or_insert(net);
                classes.join(first, net);
            }
        }

        let mut taken: BTreeSet<String> = port_names.values().cloned().collect();
        let mut drafts: Vec<Draft> = Vec::new();
        let mut missing: Vec<(String, usize, HashMap<&str, usize>)> = Vec::new();
        let mut signals: Signals = BTreeMap::new();
        for (i, e) in elements.iter().enumerate() {
            if let Some(decoration) = decoration(e) {
                file.drawings.extend(decoration);
                continue;
            }
            let list = pins[i].as_deref().unwrap_or(&[]);
            let net_of: HashMap<&str, usize> = list
                .iter()
                .filter_map(|p| {
                    let net = nets.at[&p.at];
                    let net = nets.find(net);
                    (on_net[&net] > 1).then_some((p.name.as_str(), net))
                })
                .collect();
            let label = clean_name(&plain(e.label()));
            let shown = || {
                let kind = e.kind.trim_end_matches(".dig");
                if e.label().is_empty() {
                    format!("a {kind}")
                } else {
                    format!("{} ({kind})", plain(e.label()))
                }
            };

            // Ports, circuits and tunnels; anything else has a recipe.
            let mut direct: Option<(PartKind, PinMap)> = None;
            if let Some(name) = port_names.get(&i) {
                let is_input = e.kind != "Out";
                let width = if e.kind == "Clock" { 1 } else { e.settings.bits() };
                let own_time = e.settings.is("runRealTime", false);
                let kind = if e.kind == "Clock" && is_main && own_time {
                    let hz = e.settings.number("Frequency", 1).max(1);
                    PartKind::Clock {
                        frequency: Some(format!("{hz}Hz")),
                        period: None,
                        duty: None,
                        phase: None,
                    }
                } else {
                    let dir = if is_input { PortDir::In } else { PortDir::Out };
                    if e.kind == "Clock" && is_main {
                        let text = format!(
                            "{name}: a clock worked by hand, as in Digital, is a switch. To have it run by itself, put a Clock in its place"
                        );
                        self.out.note(&file_name, false, text);
                    }
                    PartKind::Port { dir, width }
                };
                direct = Some((kind, vec![same(if is_input { "out" } else { "in" })]));
            } else if e.kind == "Tunnel" {
                let label = plain(e.settings.text("NetName"));
                let kind = PartKind::Tunnel { label, width: 1 };
                direct = Some((kind, vec![("p".into(), "in".into())]));
            } else if let (Some((path, inner)), true) = (&inner[i], !list.is_empty()) {
                let path_name = self.name_of(path);
                if !self.out.files.contains_key(&path_name) && !self.waiting.contains(path) {
                    self.waiting.push(path.clone());
                }
                let names = self::port_names(inner);
                let mut ports: Vec<PortInfo> = Vec::new();
                let mut map = Vec::new();
                for p in shape::ports(inner) {
                    let name = names[&p.element].clone();
                    map.push((name.clone(), p.label.clone()));
                    let dir = if p.is_input { PortDir::In } else { PortDir::Out };
                    ports.push(PortInfo { name, width: p.width, dir });
                }
                direct = Some((subcircuit(path_name, ports), map));
            }
            let base = label_or(&label, e);
            if let Some((kind, map)) = direct {
                let name = match port_names.get(&i) {
                    Some(name) => name.clone(),
                    None => free_name(&base, |n| taken.contains(n)),
                };
                taken.insert(name.clone());
                let mut entry = entry(kind, turned(e, 0));
                if port_names.contains_key(&i) {
                    signals.insert(e.label().into(), Signal::of(&name, e, e.kind != "Out"));
                }
                if label.is_empty() {
                    entry.label = Some(LabelPlace::Hidden);
                }
                drafts.push(draft(name, entry, &map, list, &net_of, SCALE));
                continue;
            }

            let used: BTreeSet<String> = net_of.keys().map(|k| k.to_string()).collect();
            let zero: BTreeSet<String> = net_of
                .iter()
                .filter(|(_, n)| zeros.get(n) == Some(&true))
                .map(|(k, _)| k.to_string())
                .collect();
            let mut remarks = Vec::new();
            let made = if e.kind.ends_with(".dig") {
                Made::Missing(Some("its file was not found, is no circuit, or contains itself"))
            } else {
                parts::make(e, &Around { used: &used, zero: &zero }, &mut remarks)
            };
            for remark in remarks {
                self.out.note(&file_name, false, format!("{} {remark}", shown()));
            }
            let recipe = match made {
                Made::Nothing => continue,
                Made::Recipe(recipe) => recipe,
                Made::Missing(why) => {
                    let why = why.map(|w| format!(" ({w})")).unwrap_or_default();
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
            let name = free_name(&base, |n| taken.contains(n));
            taken.insert(name.clone());
            let (mut entry, map) = match recipe.single() {
                Some((kind, map)) => (entry(kind.clone(), turned(e, turn_of(e))), map.to_vec()),
                None => self.out.made(list, &recipe, turned(e, 0)),
            };
            if label.is_empty() && !matches!(entry.kind, PartKind::Subcircuit { .. }) {
                entry.label = Some(LabelPlace::Hidden);
            }
            if matches!(entry.kind, PartKind::Tap { .. }) {
                // The bus on the side that it was.
                let bus = map.iter().find(|(p, _)| p == "bus").map(|(_, n)| n.as_str()).unwrap_or("");
                entry.mirror = bus.starts_with("out") != e.settings.is("mirror", false);
                entry.fan = Some(dls_format::FanStyle::Left);
            }
            match e.kind.as_str() {
                "Button" | "DipSwitch" => {
                    signals.entry(e.label().into()).or_insert_with(|| Signal::of(&name, e, true));
                }
                "LED" | "Probe" | "LightBulb" => {
                    signals.entry(e.label().into()).or_insert_with(|| Signal::of(&name, e, false));
                }
                _ => {}
            }
            if e.kind == "LED" {
                entry.color = Some("red".into());
            }
            drafts.push(draft(name, entry, &map, list, &net_of, SCALE));
        }
        // The widths and directions of the pins of parts we do not have are
        // what the others on their wires make them.
        let (widths, driven) = widths(&drafts, &mut classes);
        for (name, i, net_of) in missing {
            let e = &elements[i];
            let list = pins[i].as_deref().unwrap_or(&[]);
            let kind = clean_name(e.kind.trim_end_matches(".dig")).to_lowercase();
            let mut recipe = Recipe::new(kind, BTreeSet::new());
            for pin in list {
                let class = net_of.get(pin.name.as_str()).map(|&n| classes.find(n));
                let width = class.and_then(|c| widths.get(&c)).copied().unwrap_or(1);
                if class.is_some_and(|c| driven.contains(&c)) {
                    recipe.input(&pin.name, width);
                } else {
                    recipe.output(&pin.name, width);
                }
            }
            let (entry, map) = self.out.made(list, &recipe, turned(e, 0));
            drafts.push(draft(name, entry, &map, list, &net_of, SCALE));
        }
        let ports: Vec<(String, (i32, i32))> =
            port_names.iter().map(|(&i, name)| (name.clone(), elements[i].pos)).collect();
        self.out.connect(&file_name, &mut file, &mut drafts, &mut nets, &mut classes, &ports);

        if is_main {
            let differs = |e: &&Element| e.kind == "In" && matches!(start_of(e), Cell::Number(n) if n != 0);
            let names: Vec<String> = elements.iter().filter(differs).map(|e| plain(e.label())).collect();
            if !names.is_empty() {
                let text = format!("inputs that do not start at 0 in Digital do here: {}", names.join(", "));
                self.out.note(&file_name, false, text);
            }
        }

        // What is on the wire of a port that is also driven from inside.
        for (&i, name) in &port_names {
            let e = &elements[i];
            let port = drafts.iter().find(|d| d.name == *name);
            if e.settings.is("isHighZ", false)
                && let Some(net) = port.and_then(|d| d.piece.entry.pins.get("out"))
            {
                signals.insert(format!("{}_out", e.label()), Signal::of(net, e, false));
            }
        }
        for e in elements.iter().filter(|e| e.kind == "Testcase") {
            let name = match plain(e.label()) {
                name if name.is_empty() => "test".into(),
                name => name,
            };
            let name = free_name(&name, |n| file.tests.iter().any(|t| t.name() == n));
            match test(&name, e, elements, &signals) {
                Ok((test, cut)) => {
                    if cut {
                        let most = testing::MOST_ROWS;
                        let text = format!("its test {name:?} is long: only its first {most} rows are here");
                        self.out.note(&file_name, false, text);
                    }
                    file.tests.push(test);
                }
                Err(why) => {
                    self.out.note(&file_name, false, format!("its test {name:?} was not imported: {why}"));
                }
            }
        }

        lay_out(&mut file, drafts);
        self.out.files.insert(file_name, file);
    }
}

/// What we call a pin of Digital's.
fn pin_name(name: &str) -> String {
    build::pin_name(&plain(name))
}

/// Text without the translations that may follow it, `{{de ...}}`.
fn plain(text: &str) -> String {
    let mut plain = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("{{") {
        plain.push_str(&rest[..start]);
        rest = rest[start..].find("}}").map_or("", |end| &rest[start + end + 2..]);
    }
    plain.push_str(rest);
    plain.trim().to_string()
}

/// What an input is until it is set.
fn start_of(e: &Element) -> Cell {
    match e.settings.text("InDefault").trim() {
        "Z" => Cell::Open,
        other => Cell::Number(other.parse().unwrap_or(0)),
    }
}

/// Something that a test can set or check: one of our parts.
struct Signal {
    name: String,
    width: u32,
    is_input: bool,
}

/// The signals of a circuit, by their labels.
type Signals = BTreeMap<String, Signal>;

impl Signal {
    fn of(name: &str, e: &Element, is_input: bool) -> Signal {
        let width = if e.kind == "Clock" { 1 } else { e.settings.bits() };
        Signal { name: name.into(), width, is_input }
    }

    /// A value for it, as a test of ours has it.
    fn text(&self, cell: Cell) -> String {
        match cell {
            Cell::Any => "-".into(),
            Cell::Open => "Z".into(),
            Cell::Clock => "C".into(),
            Cell::Number(n) => match n as u64 & (u64::MAX >> (64 - self.width)) {
                n if n < 10 => n.to_string(),
                n => format!("{n:#X}").replacen("0X", "0x", 1),
            },
        }
    }
}

/// The test that `e` holds, and whether it is only the start of it.
fn test(
    name: &str,
    e: &Element,
    elements: &[Element],
    signals: &Signals,
) -> Result<(TestCase, bool), String> {
    let table = testing::table(e.settings.text("Testdata"))?;
    let mut columns: Vec<&Signal> = Vec::new();
    for name in &table.names {
        // A signal may be given by the number of its pin.
        let label = name.strip_prefix('/').and_then(|number| {
            let has_it = |e: &&Element| e.settings.text("pinNumber").trim() == number;
            elements.iter().find(has_it).map(Element::label)
        });
        let signal = signals.get(label.unwrap_or(name));
        columns.push(signal.ok_or_else(|| format!("{name:?} in it is no port, probe or LED here"))?);
    }
    let of =
        |is_input: bool| (0..columns.len()).filter(|&i| columns[i].is_input == is_input).collect::<Vec<_>>();
    let (inputs, outputs) = (of(true), of(false));
    if inputs.is_empty() || outputs.is_empty() {
        return Err("it needs an input and an output".into());
    }
    let mut cut = table.cut;
    let mut rows = Vec::new();
    for mut row in table.rows {
        if outputs.iter().any(|&i| row[i] == Cell::Clock) {
            return Err("it has a clock pulse for an output".into());
        }
        // An input that may be anything is tried with 0 and with 1.
        let any: Vec<usize> = inputs.iter().copied().filter(|&i| row[i] == Cell::Any).collect();
        for n in 0..1usize << any.len().min(16) {
            for (bit, &i) in any.iter().enumerate() {
                row[i] = Cell::Number((n >> bit.min(63) & 1) as i64);
            }
            let side =
                |of: &[usize]| of.iter().map(|&i| columns[i].text(row[i])).collect::<Vec<_>>().join(" ");
            rows.push(format!("{} | {}", side(&inputs), side(&outputs)));
        }
        if rows.len() > testing::MOST_ROWS {
            rows.truncate(testing::MOST_ROWS);
            cut = true;
            break;
        }
    }
    let names = |of: &[usize]| -> Vec<String> { of.iter().map(|&i| columns[i].name.clone()).collect() };
    let (mut inputs, outputs) = (names(&inputs), names(&outputs));
    // An input that the test leaves out is at its default, which for a port
    // of ours is 0.
    let mut others = String::new();
    for e in elements.iter().filter(|e| e.kind == "In") {
        let start = start_of(e);
        if let Some(signal) = signals.get(e.label())
            && start != Cell::Number(0)
            && !inputs.contains(&signal.name)
        {
            inputs.push(signal.name.clone());
            others += &format!("{} ", signal.text(start));
        }
    }
    if !others.is_empty() {
        rows.iter_mut().for_each(|row| *row = row.replacen("| ", &format!("{others}| "), 1));
    }
    let case = TestCase::Table { name: name.into(), inputs, outputs, rows };
    Ok((case, cut))
}

/// Adds the circuits in `dir` and below it to `index`.
fn look_in(dir: &Path, depth: usize, left: &mut usize, index: &mut HashMap<String, PathBuf>) {
    let Ok(list) = std::fs::read_dir(dir) else { return };
    let mut list: Vec<_> = list.flatten().take(*left).collect();
    *left -= list.len();
    list.sort_by_key(|e| e.file_name());
    for entry in list {
        let Ok(kind) = entry.file_type() else { continue };
        let name = entry.file_name().to_string_lossy().into_owned();
        if kind.is_dir() && depth < 12 && !name.starts_with('.') {
            look_in(&entry.path(), depth + 1, left, index);
        } else if name.ends_with(".dig") {
            index.entry(name).or_insert_with(|| entry.path());
        }
    }
}

/// The name of each port of a circuit, by the number of its element.
fn port_names(drawing: &Drawing) -> BTreeMap<usize, String> {
    let mut names: BTreeMap<usize, String> = BTreeMap::new();
    for port in shape::ports(drawing) {
        let mut name = pin_name(&port.label);
        if name.is_empty() {
            name = if port.is_input { "in" } else { "out" }.into();
        }
        let name = free_name(&name, |n| names.values().any(|v| v == n));
        names.insert(port.element, name);
    }
    names
}

fn label_or(label: &str, e: &Element) -> String {
    if !label.is_empty() {
        return label.to_string();
    }
    let kind = clean_name(&e.kind.trim_end_matches(".dig").to_lowercase());
    format!("{}_1", if kind.is_empty() { "part".into() } else { kind })
}

/// How far a part of ours is turned, clockwise, to look as Digital's does
/// when it is not turned.
fn turn_of(e: &Element) -> i32 {
    match e.kind.as_str() {
        // Our output is on the right; its is on top, or at the bottom.
        "Ground" | "PullDown" => 270,
        "VDD" | "PullUp" => 90,
        _ => 0,
    }
}

/// The rotation of a part of ours that is turned by `turn` when the element
/// is not turned.
fn turned(e: &Element, turn: i32) -> u16 {
    (turn - 90 * e.turns()).rem_euclid(360) as u16
}

/// Gives the elements we do not know pins where wires end at nothing near
/// them.
fn guess_pins(elements: &[Element], pins: &mut [Option<Vec<Pin>>], ends: &HashMap<(i32, i32), usize>) {
    let unknown: Vec<usize> = (0..elements.len())
        .filter(|&i| pins[i].is_none() && decoration(&elements[i]).is_none())
        .filter(|&i| {
            !matches!(
                elements[i].kind.as_str(),
                "Testcase" | "PowerSupply" | "Data" | "GenericInitCode" | "GenericCode" | "AsyncSeq"
            )
        })
        .collect();
    let mut ends: Vec<(i32, i32)> = ends.keys().copied().collect();
    ends.sort_unstable_by_key(|p| (p.1, p.0));
    for end in ends {
        // In the element's own directions, its pins are mostly to the
        // right of its place and below it.
        let distance = |&i: &usize| {
            let e = &elements[i];
            let (dx, dy) = ((end.0 - e.pos.0) / shape::CELL, (end.1 - e.pos.1) / shape::CELL);
            let (x, y) = match e.turns() {
                0 => (dx, dy),
                1 => (-dy, dx),
                2 => (-dx, -dy),
                _ => (dy, -dx),
            };
            ((-2..=12).contains(&x) && (-4..=20).contains(&y)).then_some(((dx.abs() + dy.abs()), i))
        };
        if let Some((_, i)) = unknown.iter().filter_map(distance).min() {
            let list = pins[i].get_or_insert_default();
            list.push(Pin { name: format!("p{:02}", list.len() + 1), at: end });
        }
    }
}

/// Text or a box around parts, if that is all that the element is.
fn decoration(e: &Element) -> Option<Vec<Decoration>> {
    let at = |x: i32, y: i32| ((x as f32 * SCALE).round() as i32, (y as f32 * SCALE).round() as i32);
    let text = |text: String, pos: (i32, i32), size: Option<f32>| Decoration {
        shape: Shape::Text { text, size },
        pos,
        color: None,
    };
    match e.kind.as_str() {
        "Text" => {
            let content = plain(match e.settings.text("Description") {
                "" => e.settings.text("Label"),
                long => long,
            });
            if content.is_empty() {
                return Some(Vec::new());
            }
            // Its size is in points on a grid of 20; 18 is usual.
            let size = e.settings.number("textFontSize", 18).clamp(6, 200) as f32 * SCALE;
            let decoration = text(content, (0, 0), Some((size * 10.0).round() / 10.0));
            let ((_, _), (w, h)) = decoration.bounds();
            let orientation = e.settings.text("textOrientation");
            let x = if orientation.starts_with("RIGHT") {
                w
            } else if orientation.starts_with("CENTER") {
                w / 2.0
            } else {
                0.0
            };
            let y = if orientation.ends_with("BOTTOM") {
                h
            } else if orientation.ends_with("CENTER") {
                h / 2.0
            } else {
                0.0
            };
            let pos = at(e.pos.0, e.pos.1);
            Some(vec![Decoration { pos: (pos.0 - x.round() as i32, pos.1 - y.round() as i32), ..decoration }])
        }
        "Rectangle" => {
            let pos = at(e.pos.0, e.pos.1);
            let size = |name| (e.settings.number(name, 3).clamp(1, 1000) * 2) as i32;
            let mut list = vec![Decoration {
                shape: Shape::Rect { size: (size("RectWidth"), size("RectHeight")), filled: false },
                pos,
                color: None,
            }];
            let label = plain(e.label());
            if !label.is_empty() {
                list.push(text(label, (pos.0, pos.1 - 2), Some(1.8)));
            }
            Some(list)
        }
        _ => None,
    }
}
