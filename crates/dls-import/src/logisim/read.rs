//! The `.circ` file: XML that lists a project's libraries and circuits,
//! each circuit with its components and wires.

use std::collections::BTreeMap;

use roxmltree::{Document, Node};

pub type Point = (i32, i32);

/// The settings of a component or circuit. Those at their default are left
/// out of the file, and the defaults differ between versions.
#[derive(Clone, Debug, Default)]
pub struct Settings(BTreeMap<String, String>);

impl Settings {
    fn of(node: Node<'_, '_>) -> Settings {
        let entry = |a: Node<'_, '_>| {
            let value = a.attribute("val").map(String::from).unwrap_or_else(|| {
                a.children().filter_map(|c| c.is_text().then(|| c.text()).flatten()).collect()
            });
            Some((a.attribute("name")?.to_string(), value))
        };
        Settings(node.children().filter(|n| n.has_tag_name("a")).filter_map(entry).collect())
    }

    pub fn text(&self, name: &str) -> &str {
        self.0.get(name).map_or("", String::as_str)
    }

    pub fn text_or<'a>(&'a self, name: &str, default: &'a str) -> &'a str {
        self.0.get(name).map_or(default, String::as_str)
    }

    /// A number, in decimal or with `0x` in front.
    pub fn number(&self, name: &str, default: i64) -> i64 {
        let text = self.text(name).trim();
        match text.strip_prefix("0x") {
            Some(hex) => u64::from_str_radix(hex, 16).map_or(default, |n| n as i64),
            None => text.parse().unwrap_or(default),
        }
    }

    pub fn is(&self, name: &str, default: bool) -> bool {
        match self.text(name) {
            "true" => true,
            "false" => false,
            _ => default,
        }
    }

    /// A number of bits.
    pub fn width(&self, name: &str, default: u32) -> u32 {
        self.number(name, i64::from(default)).clamp(1, 64) as u32
    }

    /// Quarter turns with the clock from facing right.
    pub fn facing(&self, default: &str) -> i32 {
        match self.text_or("facing", default) {
            "south" => 1,
            "west" => 2,
            "north" => 3,
            _ => 0,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Component {
    /// The name of its library in [`Project::libraries`]; none for a
    /// circuit of the same project.
    pub library: Option<String>,
    pub kind: String,
    pub at: Point,
    pub settings: Settings,
}

impl Component {
    pub fn label(&self) -> &str {
        self.settings.text("label").trim()
    }
}

/// How a circuit looks as a part of another: where its pins are, by the
/// places they have in it, and the point that it is placed by.
#[derive(Clone, Debug, Default)]
pub struct Appearance {
    pub ports: Vec<(Point, Point)>,
    pub anchor: Point,
    /// Quarter turns that the anchor faces.
    pub facing: i32,
}

#[derive(Clone, Debug, Default)]
pub struct Circuit {
    pub name: String,
    pub settings: Settings,
    pub components: Vec<Component>,
    pub wires: Vec<(Point, Point)>,
    pub appearance: Option<Appearance>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Library {
    /// One of Logisim's own.
    BuiltIn(String),
    /// The circuits of another project: its file.
    File(String),
    /// Java code.
    Other,
}

#[derive(Debug, Default)]
pub struct Project {
    /// The first two numbers of the version that wrote it.
    pub version: (u32, u32),
    pub main: String,
    pub libraries: BTreeMap<String, Library>,
    pub circuits: Vec<Circuit>,
}

impl Project {
    pub fn circuit(&self, name: &str) -> Option<&Circuit> {
        self.circuits.iter().find(|c| c.name == name)
    }
}

pub fn read(text: &str) -> Result<Project, String> {
    let doc = Document::parse(text).map_err(|e| e.to_string())?;
    let root = doc.root_element();
    if !root.has_tag_name("project") {
        return Err(format!("it holds a {:?}, not a project", root.tag_name().name()));
    }
    let mut numbers = root.attribute("source").unwrap_or("").split('.').map(|n| n.parse().unwrap_or(0));
    let mut project =
        Project { version: (numbers.next().unwrap_or(0), numbers.next().unwrap_or(0)), ..Project::default() };
    for node in root.children().filter(Node::is_element) {
        match node.tag_name().name() {
            "main" => project.main = node.attribute("name").unwrap_or("").into(),
            "lib" => {
                let desc = node.attribute("desc").unwrap_or("");
                let library = match desc.split_once('#') {
                    Some(("", name)) => Library::BuiltIn(name.into()),
                    Some(("file", path)) => Library::File(path.replace('\\', "/")),
                    _ => Library::Other,
                };
                project.libraries.insert(node.attribute("name").unwrap_or("").into(), library);
            }
            "circuit" => project.circuits.push(circuit(node)?),
            _ => {}
        }
    }
    if project.circuits.is_empty() {
        return Err("it has no circuits".into());
    }
    if project.circuit(&project.main).is_none() {
        project.main = project.circuits[0].name.clone();
    }
    Ok(project)
}

fn circuit(node: Node<'_, '_>) -> Result<Circuit, String> {
    let name = node.attribute("name").unwrap_or("").to_string();
    let mut circuit = Circuit { name, settings: Settings::of(node), ..Circuit::default() };
    for n in node.children().filter(Node::is_element) {
        match n.tag_name().name() {
            "comp" => {
                let kind = n.attribute("name").unwrap_or("").to_string();
                let at = n.attribute("loc").and_then(point);
                circuit.components.push(Component {
                    library: n.attribute("lib").map(String::from),
                    at: at.ok_or_else(|| format!("{kind:?} in {:?} has no place", circuit.name))?,
                    kind,
                    settings: Settings::of(n),
                });
            }
            "wire" => {
                let end = |name| n.attribute(name).and_then(point);
                if let (Some(a), Some(b)) = (end("from"), end("to")) {
                    circuit.wires.push((a, b));
                }
            }
            "appear" => circuit.appearance = appearance(n),
            _ => {}
        }
    }
    Ok(circuit)
}

/// None if it has no pins drawn.
fn appearance(node: Node<'_, '_>) -> Option<Appearance> {
    let mut appearance = Appearance::default();
    for n in node.descendants().filter(Node::is_element) {
        let number = |name| n.attribute(name).and_then(|v| v.trim().parse::<f64>().ok());
        // The corner of its box, if it has one, or its middle.
        let place = || {
            let middle =
                |from, size| Some((number(from)? + number(size).unwrap_or(0.0) / 2.0).round() as i32);
            Some((middle("x", "width")?, middle("y", "height")?)).filter(fits)
        };
        match n.tag_name().name() {
            "circ-port" => {
                appearance.ports.push((n.attribute("pin").and_then(point)?, place()?));
            }
            "circ-anchor" => {
                appearance.anchor = place()?;
                appearance.facing = match n.attribute("facing") {
                    Some("south") => 1,
                    Some("west") => 2,
                    Some("north") => 3,
                    _ => 0,
                };
            }
            _ => {}
        }
    }
    (!appearance.ports.is_empty()).then_some(appearance)
}

/// So that sums of places do not overflow.
fn fits(p: &Point) -> bool {
    p.0.abs() < 1 << 24 && p.1.abs() < 1 << 24
}

/// `(120,90)`, or without the brackets.
fn point(text: &str) -> Option<Point> {
    let (x, y) = text.trim().trim_start_matches('(').trim_end_matches(')').split_once(',')?;
    Some((x.trim().parse().ok()?, y.trim().parse().ok()?)).filter(fits)
}
