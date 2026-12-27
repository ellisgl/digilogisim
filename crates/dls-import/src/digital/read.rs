//! The `.dig` file: XML that lists a circuit's elements, each with its
//! place and settings, and its wires.

use std::collections::{BTreeMap, BTreeSet};

use roxmltree::{Document, Node};

/// A setting of an element. Digital leaves out those at their default.
#[derive(Clone, Debug, PartialEq)]
pub enum Setting {
    /// A number, a truth value or a text, as it is written.
    Text(String),
    /// The names of pins that are inverted.
    Names(BTreeSet<String>),
    /// Where the pins of a drawn shape are.
    Pins(BTreeMap<String, (i32, i32)>),
}

#[derive(Clone, Debug, Default)]
pub struct Settings(BTreeMap<String, Setting>);

impl Settings {
    pub fn text(&self, name: &str) -> &str {
        match self.0.get(name) {
            Some(Setting::Text(t)) => t,
            _ => "",
        }
    }

    pub fn number(&self, name: &str, default: i64) -> i64 {
        self.text(name).trim().parse().unwrap_or(default)
    }

    pub fn is(&self, name: &str, default: bool) -> bool {
        match self.text(name).trim() {
            "true" => true,
            "false" => false,
            _ => default,
        }
    }

    pub fn inverted(&self) -> BTreeSet<String> {
        match self.0.get("inverterConfig") {
            Some(Setting::Names(n)) => n.clone(),
            _ => BTreeSet::new(),
        }
    }

    pub fn shape_pins(&self) -> Option<&BTreeMap<String, (i32, i32)>> {
        match self.0.get("customShape") {
            Some(Setting::Pins(p)) if !p.is_empty() => Some(p),
            _ => None,
        }
    }

    /// The width of its values: `Bits`.
    pub fn bits(&self) -> u32 {
        self.width("Bits", 1)
    }

    /// A setting that is a number of bits.
    pub fn width(&self, name: &str, default: u32) -> u32 {
        self.number(name, i64::from(default)).clamp(1, 64) as u32
    }
}

#[derive(Clone, Debug)]
pub struct Element {
    pub kind: String,
    pub settings: Settings,
    pub pos: (i32, i32),
}

impl Element {
    pub fn label(&self) -> &str {
        self.settings.text("Label").trim()
    }

    /// Quarter turns, against the clock.
    pub fn turns(&self) -> i32 {
        self.settings.number("rotation", 0).rem_euclid(4) as i32
    }
}

#[derive(Debug, Default)]
pub struct Drawing {
    pub settings: Settings,
    pub elements: Vec<Element>,
    pub wires: Vec<((i32, i32), (i32, i32))>,
}

pub fn read(text: &str) -> Result<Drawing, String> {
    let doc = Document::parse(text).map_err(|e| e.to_string())?;
    let root = doc.root_element();
    if root.tag_name().name() != "circuit" {
        return Err(format!("it holds a {:?}, not a circuit", root.tag_name().name()));
    }
    let mut drawing = Drawing::default();
    if let Some(list) = child(root, "attributes") {
        drawing.settings = settings(list);
    }
    for node in child(root, "visualElements").into_iter().flat_map(|n| n.children()) {
        let node = resolve(node);
        if node.tag_name().name() != "visualElement" {
            continue;
        }
        let kind = child(node, "elementName").and_then(|n| n.text()).unwrap_or("").trim().to_string();
        let settings = child(node, "elementAttributes").map(settings).unwrap_or_default();
        let pos = child(node, "pos").and_then(point).ok_or_else(|| format!("{kind:?} has no place"))?;
        drawing.elements.push(Element { kind, settings, pos });
    }
    for node in child(root, "wires").into_iter().flat_map(|n| n.children()).filter(|n| n.is_element()) {
        let end = |name| child(node, name).and_then(point);
        if let (Some(a), Some(b)) = (end("p1"), end("p2")) {
            drawing.wires.push((a, b));
        }
    }
    Ok(drawing)
}

fn child<'a, 'd>(node: Node<'a, 'd>, name: &str) -> Option<Node<'a, 'd>> {
    node.children().find(|n| n.tag_name().name() == name).map(resolve)
}

/// The writer puts a value that occurs again as a reference to the first:
/// a path of `..` and `name[number]`.
fn resolve<'a, 'd>(node: Node<'a, 'd>) -> Node<'a, 'd> {
    let Some(path) = node.attribute("reference") else { return node };
    let mut at = node;
    for step in path.split('/') {
        let next = if step == ".." {
            at.parent()
        } else {
            let (name, number) = match step.strip_suffix(']').and_then(|s| s.split_once('[')) {
                Some((name, n)) => (name, n.parse().unwrap_or(1)),
                None => (step, 1usize),
            };
            at.children().filter(|n| n.tag_name().name() == name).nth(number.max(1) - 1)
        };
        match next {
            Some(n) => at = n,
            None => return node,
        }
    }
    at
}

fn point(node: Node<'_, '_>) -> Option<(i32, i32)> {
    let get = |name| node.attribute(name)?.trim().parse::<i32>().ok().filter(|v| v.abs() < 1 << 24);
    Some((get("x")?, get("y")?))
}

fn settings(list: Node<'_, '_>) -> Settings {
    let mut all = BTreeMap::new();
    for entry in list.children().filter(|n| n.tag_name().name() == "entry") {
        let mut nodes = entry.children().filter(|n| n.is_element());
        let (Some(key), Some(value)) = (nodes.next(), nodes.next()) else { continue };
        let Some(key) = key.text() else { continue };
        all.insert(key.trim().to_string(), setting(resolve(value)));
    }
    Settings(all)
}

fn setting(value: Node<'_, '_>) -> Setting {
    match value.tag_name().name() {
        "rotation" => Setting::Text(value.attribute("rotation").unwrap_or("0").into()),
        // A value that may be undriven.
        "value" if value.attribute("z") == Some("true") => Setting::Text("Z".into()),
        "value" => Setting::Text(value.attribute("v").unwrap_or("0").into()),
        "inverterConfig" => Setting::Names(
            value.children().filter(|n| n.is_element()).filter_map(|n| Some(n.text()?.to_string())).collect(),
        ),
        "testData" => Setting::Text(child(value, "dataString").and_then(|n| n.text()).unwrap_or("").into()),
        "shape" => {
            let mut pins = BTreeMap::new();
            for entry in value.descendants().filter(|n| n.tag_name().name() == "entry") {
                let name = child(entry, "string").and_then(|n| n.text());
                let pos = child(entry, "pin").and_then(|p| child(p, "pos")).and_then(point);
                if let (Some(name), Some(pos)) = (name, pos) {
                    pins.insert(name.to_string(), pos);
                }
            }
            Setting::Pins(pins)
        }
        _ => Setting::Text(value.text().unwrap_or("").into()),
    }
}
