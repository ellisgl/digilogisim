//! Building a simulatable circuit from a file, with its subcircuits
//! flattened in.
//!
//! A subcircuit's parts and nets are added under its instance path
//! (`cpu/alu/carry`). Its ports are not parts: each port's inside net is
//! joined to the outside net wired to that pin of the instance, and the
//! joined net keeps the outermost name.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use dls_core::{Circuit, Component, Delay, DelayMode, NetId, PinDir};

use crate::taps::{self, TapFlow};
use crate::{
    CircuitFile, DelayModeDef, Form, ImageFile, LoadError, PartEntry, PartKind, PortDir, parse_delay,
};

/// Subcircuits nested deeper than this are reported as an error.
const MAX_DEPTH: usize = 64;

struct Net {
    name: String,
    width: u32,
    /// Union-find parent; a root is its own parent.
    parent: usize,
}

struct Part {
    name: String,
    entry: PartEntry,
    dir: PathBuf,
    pins: Vec<(String, usize)>,
    /// The part, if it was built already; otherwise it is made from
    /// `entry`.
    built: Option<Box<dyn Component>>,
    /// The image a memory starts with in place of its own.
    image: Option<ImageFile>,
    /// Made while loading; `entry` only stands in for it.
    stand_in: bool,
}

#[derive(Default)]
struct Flat {
    /// Images to start memories with, by their full names.
    images: BTreeMap<String, ImageFile>,
    nets: Vec<Net>,
    parts: Vec<Part>,
    /// Subcircuit files already read, by the path they were found at: the
    /// canonical path and the file.
    cache: BTreeMap<PathBuf, (PathBuf, Rc<CircuitFile>)>,
    /// Tunnel labels (with their instance prefix) and a net of each.
    labels: Vec<(String, usize)>,
}

impl Flat {
    fn find(&mut self, mut n: usize) -> usize {
        while self.nets[n].parent != n {
            let up = self.nets[n].parent;
            self.nets[n].parent = self.nets[up].parent;
            n = up;
        }
        n
    }
}

/// The path of the port's pin inside the subcircuit: `out` for inputs
/// (the port drives the inside), `in` for outputs.
pub(crate) fn port_pin(dir: PortDir) -> &'static str {
    match dir {
        PortDir::In => "out",
        PortDir::Out => "in",
    }
}

/// Loads a subcircuit file, relative to `dir`.
pub(crate) fn load_child(dir: &Path, path: &str) -> Result<(PathBuf, CircuitFile), String> {
    let full = dir.join(path);
    let canonical =
        crate::files::canonicalize(&full).map_err(|e| format!("cannot open subcircuit {path:?}: {e}"))?;
    let file = CircuitFile::load_unresolved(&canonical).map_err(|e| format!("subcircuit {path:?}: {e}"))?;
    Ok((canonical, file))
}

/// A circuit flattened to its nets and parts, subcircuits and tunnels
/// joined in: what [`CircuitFile::build`] simulates, and what the compiler
/// compiles.
pub struct Netlist {
    pub name: String,
    pub nets: Vec<NetlistNet>,
    pub parts: Vec<NetlistPart>,
}

impl Netlist {
    /// A copy, with each part as it now is; `None` if one of them cannot be
    /// copied ([`Component::snapshot`]).
    pub fn copy(&self) -> Option<Netlist> {
        let part = |p: &NetlistPart| {
            Some(NetlistPart {
                name: p.name.clone(),
                kind: p.kind.clone(),
                pins: p.pins.clone(),
                component: p.component.snapshot()?,
                delay: p.delay,
                saved: p.saved,
            })
        };
        let parts = self.parts.iter().map(part).collect::<Option<Vec<_>>>()?;
        Some(Netlist { name: self.name.clone(), nets: self.nets.clone(), parts })
    }

    /// The circuit that simulates it.
    pub fn build(self) -> Result<Circuit, LoadError> {
        build(self)
    }
}

#[derive(Clone)]
pub struct NetlistNet {
    pub name: String,
    pub width: u32,
    /// Other names the net is known by: the inside names of joined
    /// subcircuit ports.
    pub aliases: Vec<String>,
    /// Labels of tunnels on the net.
    pub labels: Vec<String>,
}

pub struct NetlistPart {
    /// The full name, with its subcircuit path (`cpu/alu/carry`).
    pub name: String,
    /// What the file says the part is; `None` for a part made while
    /// loading, such as the bus tap of a chip drawn as its package.
    pub kind: Option<PartKind>,
    /// Pin name and net index, for the pins that are wired.
    pub pins: Vec<(String, usize)>,
    pub component: Box<dyn Component>,
    /// The delay the file sets, if it sets one.
    pub delay: Option<Delay>,
    /// What this memory holds is to be kept between runs: the file asks for
    /// that ([`PartEntry::saved`]), or it is a card. `component` starts with its own contents:
    /// a program that keeps them reads and replaces those with
    /// [`dls_parts::storage`] before it runs the netlist.
    pub saved: bool,
}

pub(crate) fn netlist(file: &CircuitFile) -> Result<Netlist, LoadError> {
    let mut flat = Flat { images: file.images.clone(), ..Flat::default() };
    let dir = file.base_dir.clone().unwrap_or_else(|| PathBuf::from("."));
    let mut stack = Vec::new();
    add(&mut flat, file, &dir, "", &BTreeMap::new(), &mut stack)?;

    let roots: Vec<usize> = (0..flat.nets.len()).map(|i| flat.find(i)).collect();
    let mut index: Vec<usize> = vec![usize::MAX; flat.nets.len()];
    let mut nets = Vec::new();
    for (i, net) in flat.nets.iter().enumerate() {
        if roots[i] == i {
            index[i] = nets.len();
            nets.push(NetlistNet {
                name: net.name.clone(),
                width: net.width,
                aliases: Vec::new(),
                labels: Vec::new(),
            });
        }
    }
    for (i, net) in flat.nets.iter().enumerate() {
        if roots[i] != i {
            nets[index[roots[i]]].aliases.push(net.name.clone());
        }
    }
    for (label, net) in &flat.labels {
        nets[index[roots[*net]]].labels.push(label.clone());
    }
    let mut built = Vec::with_capacity(flat.parts.len());
    for mut part in std::mem::take(&mut flat.parts) {
        let part_err = |message: String| LoadError::Part { part: part.name.clone(), message };
        let mut component = match part.built.take() {
            Some(c) => c,
            None => {
                part.entry.kind.instantiate_with(Some(&part.dir), part.image.as_ref()).map_err(part_err)?
            }
        };
        if part.entry.write_protected
            && let Some(memory) = component.as_any_mut()
        {
            dls_parts::storage::set_write_protected(memory, true);
        }
        built.push((part, component));
    }
    resolve_taps(&mut built, |net| index[roots[net]], nets.len());
    let mut parts = Vec::with_capacity(built.len());
    for (part, component) in built {
        let part_err = |message: String| LoadError::Part { part: part.name.clone(), message };
        let entry = &part.entry;
        let mut delay = match &entry.delay {
            Some(text) => Some(parse_delay(text).map_err(part_err)?),
            None => None,
        };
        if let Some(mode) = entry.delay_mode {
            let d = delay.get_or_insert_with(|| component.default_delay());
            d.mode = match mode {
                DelayModeDef::Inertial => DelayMode::Inertial,
                DelayModeDef::Transport => DelayMode::Transport,
            };
        }
        let pins = part.pins.iter().map(|(pin, net)| (pin.clone(), index[roots[*net]])).collect();
        let kind = (!part.stand_in).then(|| part.entry.kind.clone());
        let saved = component.as_any().is_some_and(|c| {
            part.entry.saved && dls_parts::storage::is_memory(c) || dls_parts::storage::is_slot(c)
        });
        parts.push(NetlistPart { name: part.name, kind, pins, component, delay, saved });
    }
    Ok(Netlist { name: file.name.clone(), nets, parts })
}

/// Makes each bus tap a split, a merge or, driven from both sides, a
/// part passing signals both ways (see [`crate::taps`]). `net` gives a
/// flat net's index among the `count` joined nets.
fn resolve_taps(parts: &mut [(Part, Box<dyn Component>)], net: impl Fn(usize) -> usize, count: usize) {
    let mut driven = vec![false; count];
    let mut taps = Vec::new();
    let mut at = Vec::new();
    for (i, (part, component)) in parts.iter().enumerate() {
        let wired = |pin: &str| part.pins.iter().find(|(p, _)| p == pin).map(|&(_, n)| net(n));
        if let (PartKind::Tap { fields }, false) = (&part.entry.kind, part.stand_in) {
            taps.push((wired("bus"), (0..fields.len()).map(|f| wired(&taps::field_pin(f))).collect()));
            at.push(i);
            continue;
        }
        for spec in component.pins().iter().filter(|s| s.dir != PinDir::In) {
            if let Some(n) = wired(&spec.name) {
                driven[n] = true;
            }
        }
    }
    for (flow, i) in taps::flows(&driven, &taps).into_iter().zip(at) {
        let (part, component) = &mut parts[i];
        let PartKind::Tap { fields } = part.entry.kind.clone() else { continue };
        // Each pin's name on the part the tap becomes.
        let (kind, bus, field): (Option<PartKind>, &str, &str) = match flow {
            TapFlow::Split => (Some(PartKind::Split { fields }), "in", "out"),
            TapFlow::Merge => (Some(PartKind::Merge { fields }), "out", "in"),
            TapFlow::Both => (None, "bus", "f"),
        };
        for (pin, _) in &mut part.pins {
            *pin = match pin.strip_prefix('f') {
                Some(i) => format!("{field}{i}"),
                None => bus.to_string(),
            };
        }
        match kind {
            Some(kind) => {
                // Built from fields that built as a tap, so they are valid.
                *component = kind.instantiate_in(None).expect("a tap's fields");
                part.entry.kind = kind;
            }
            None => part.stand_in = true,
        }
    }
}

pub(crate) fn build(netlist: Netlist) -> Result<Circuit, LoadError> {
    let mut c = Circuit::new(&netlist.name);
    let mut ids = Vec::with_capacity(netlist.nets.len());
    for net in &netlist.nets {
        ids.push(c.add_net(&net.name, net.width)?);
    }
    // Joined nets stay findable by every name.
    for (net, &id) in netlist.nets.iter().zip(&ids) {
        for alias in &net.aliases {
            c.add_alias(alias, id)?;
        }
    }
    // A tunnel's label names its net too, unless a net has that name.
    for (net, &id) in netlist.nets.iter().zip(&ids) {
        for label in &net.labels {
            let _ = c.add_alias(label, id);
        }
    }
    for part in netlist.parts {
        let conns: Vec<(&str, NetId)> =
            part.pins.iter().map(|(pin, net)| (pin.as_str(), ids[*net])).collect();
        let id = c.add_part(&part.name, part.component, &conns)?;
        if let Some(delay) = part.delay {
            c.set_delay(id, delay);
        }
    }
    Ok(c)
}

/// Adds `file`'s nets and parts under `prefix`. `bindings` maps this
/// circuit's port names to outside nets (empty at the top level, where
/// ports are ordinary input / output parts).
fn add(
    flat: &mut Flat,
    file: &CircuitFile,
    dir: &Path,
    prefix: &str,
    bindings: &BTreeMap<String, usize>,
    stack: &mut Vec<PathBuf>,
) -> Result<(), LoadError> {
    let top = prefix.is_empty();
    let mut local: BTreeMap<&str, usize> = BTreeMap::new();
    // Nets with a tunnel on them, by label.
    let mut tunnels: BTreeMap<&str, Vec<(usize, u32, String)>> = BTreeMap::new();
    for (name, &width) in &file.nets {
        local.insert(name.as_str(), flat.nets.len());
        let id = flat.nets.len();
        flat.nets.push(Net { name: format!("{prefix}{name}"), width, parent: id });
    }
    for (name, entry) in &file.parts {
        let full = format!("{prefix}{name}");
        let part_err = |message: String| LoadError::Part { part: full.clone(), message };
        let mut pins = Vec::with_capacity(entry.pins.len());
        for (pin, net) in &entry.pins {
            let &id = local.get(net.as_str()).ok_or_else(|| LoadError::UnknownNet {
                part: full.clone(),
                pin: pin.clone(),
                net: format!("{prefix}{net}"),
            })?;
            pins.push((pin.clone(), id));
        }
        match &entry.kind {
            PartKind::Tunnel { label, width } => {
                if let Some(&(_, net)) = pins.iter().find(|(p, _)| p == "p") {
                    tunnels.entry(label.as_str()).or_default().push((net, *width, full.clone()));
                }
            }
            PartKind::Port { dir: port_dir, width } if !top => {
                // Join the inside net to the outside one.
                let inside = pins.iter().find(|(p, _)| p == port_pin(*port_dir)).map(|&(_, n)| n);
                if let (Some(inside), Some(&outside)) = (inside, bindings.get(name)) {
                    let (a, b) = (flat.find(inside), flat.find(outside));
                    if flat.nets[a].width != *width || flat.nets[b].width != *width {
                        return Err(part_err(format!(
                            "port is {width} bit(s) but is wired to {} bit(s) outside",
                            flat.nets[b].width
                        )));
                    }
                    flat.nets[a].parent = b; // the outside name wins
                }
            }
            PartKind::Subcircuit { path, params, form, .. } => {
                if stack.len() >= MAX_DEPTH {
                    return Err(part_err(format!("subcircuits nested more than {MAX_DEPTH} deep")));
                }
                let (canonical, child) = match flat.cache.get(&dir.join(path)) {
                    Some((canonical, f)) => (canonical.clone(), Rc::clone(f)),
                    None => {
                        let (canonical, loaded) = load_child(dir, path).map_err(part_err)?;
                        let loaded = Rc::new(loaded);
                        flat.cache.insert(dir.join(path), (canonical.clone(), Rc::clone(&loaded)));
                        (canonical, loaded)
                    }
                };
                if stack.contains(&canonical) {
                    return Err(part_err(format!("subcircuit {path:?} contains itself")));
                }
                let child = if params.is_empty() {
                    child
                } else {
                    Rc::new(child.with_params(params).map_err(part_err)?)
                };
                // Check the instance's pins against the child's ports.
                let ports = crate::ports_of(&child);
                let mut child_bindings = BTreeMap::new();
                for (pin, net) in &pins {
                    let (pin, net) = (pin.as_str(), *net);
                    let port = ports
                        .iter()
                        .find(|p| p.name == pin)
                        .ok_or_else(|| part_err(format!("{path:?} has no port named {pin:?}")))?;
                    let width = flat.nets[net].width;
                    if width != port.width {
                        return Err(part_err(format!(
                            "pin {pin:?} is {} bit(s) but is wired to a {width}-bit net",
                            port.width
                        )));
                    }
                    child_bindings.insert(pin.to_string(), net);
                }
                let child_dir = child.base_dir.clone().unwrap_or_else(|| dir.to_path_buf());
                if *form == Form::Behavioral {
                    // One part in place of the circuit, its pins wired
                    // where the instance's are.
                    let (kind, map) = child
                        .behavioral_pins()
                        .map_err(part_err)?
                        .ok_or_else(|| part_err(format!("{path:?} has no behavioral form")))?;
                    let pins = child_bindings
                        .iter()
                        .map(|(port, &net)| {
                            let pin = map.iter().find(|(p, _)| p == port).map_or(port, |(_, pin)| pin);
                            (pin.clone(), net)
                        })
                        .collect();
                    let mut part_entry = PartEntry::new(kind);
                    part_entry.delay = entry.delay.clone();
                    part_entry.delay_mode = entry.delay_mode;
                    part_entry.saved = entry.saved;
                    part_entry.write_protected = entry.write_protected;
                    let image = flat.images.get(&full).cloned();
                    flat.parts.push(Part {
                        name: full,
                        entry: part_entry,
                        dir: child_dir,
                        pins,
                        built: None,
                        image,
                        stand_in: false,
                    });
                    continue;
                }
                stack.push(canonical);
                add(flat, &child, &child_dir, &format!("{full}/"), &child_bindings, stack)?;
                stack.pop();
            }
            PartKind::Chip { name: chip, .. } if entry.package => {
                add_package(flat, full.clone(), entry, dir, chip, pins).map_err(part_err)?
            }
            _ => flat.parts.push(Part {
                image: flat.images.get(&full).cloned(),
                name: full,
                entry: entry.clone(),
                dir: dir.to_path_buf(),
                pins,
                built: None,
                stand_in: false,
            }),
        }
    }
    // Join the nets of tunnels with the same label.
    for (label, ends) in tunnels {
        let (first, width, _) = &ends[0];
        flat.labels.push((format!("{prefix}{label}"), *first));
        for (net, w, part) in &ends {
            if w != width {
                return Err(LoadError::Part {
                    part: part.clone(),
                    message: format!(
                        "tunnel {label:?} is {w} bit(s) but another tunnel {label:?} is {width}"
                    ),
                });
            }
            let (a, b) = (flat.find(*net), flat.find(*first));
            if a != b {
                flat.nets[a].parent = b;
            }
        }
    }
    Ok(())
}

/// Adds a chip drawn as its package. A chip with buses is wired a pin per
/// bit: each bus goes to a hidden net, joined to the package pins' nets
/// by a merge (inputs), a split (outputs) or a bus tap (both ways). A
/// chip whose pins are all one bit, such as a 7400, is added as it is.
fn add_package(
    flat: &mut Flat,
    name: String,
    entry: &PartEntry,
    dir: &Path,
    chip: &str,
    wired: Vec<(String, usize)>,
) -> Result<(), String> {
    let info = dls_parts::library::find(chip)?;
    let component = entry.kind.instantiate_with(Some(dir), flat.images.get(&name))?;
    let specs = component.pins();
    let plain = Part {
        name: name.clone(),
        entry: entry.clone(),
        dir: PathBuf::new(),
        pins: Vec::new(),
        built: None,
        image: None,
        stand_in: false,
    };
    if info.dip.is_none() || specs.iter().all(|p| p.width == 1) {
        flat.parts.push(Part { pins: wired, built: Some(component), ..plain });
        return Ok(());
    }
    // The nets wired to each bit of each pin.
    let mut bits: Vec<Vec<Option<usize>>> = specs.iter().map(|p| vec![None; p.width as usize]).collect();
    for (pin, net) in wired {
        let (i, bit) = dls_parts::library::package_pin(&specs, &pin)
            .ok_or_else(|| format!("the {chip} package has no pin {pin:?}"))?;
        if flat.nets[net].width != 1 {
            return Err(format!("package pin {pin:?} is wired to a {}-bit net", flat.nets[net].width));
        }
        bits[i][bit as usize] = Some(net);
    }
    let mut pins = Vec::new();
    for (spec, bits) in specs.iter().zip(bits) {
        if spec.width == 1 {
            if let Some(net) = bits[0] {
                pins.push((spec.name.to_string(), net));
            }
            continue;
        }
        if bits.iter().all(Option::is_none) {
            continue;
        }
        let hidden = flat.nets.len();
        let path = format!("{name}:{}", spec.name);
        flat.nets.push(Net { name: path.clone(), width: spec.width, parent: hidden });
        pins.push((spec.name.to_string(), hidden));
        let ones = vec![1; spec.width as usize];
        let wired_bits = |prefix: &str| -> Vec<(String, usize)> {
            bits.iter().enumerate().filter_map(|(b, n)| n.map(|n| (format!("{prefix}{b}"), n))).collect()
        };
        let (kind, bus_pin, prefix, built): (PartKind, &str, &str, Option<Box<dyn Component>>) =
            match spec.dir {
                PinDir::In => (PartKind::Merge { fields: ones }, "out", "in", None),
                PinDir::Out => (PartKind::Split { fields: ones }, "in", "out", None),
                PinDir::InOut | PinDir::Pass => (
                    PartKind::Merge { fields: ones },
                    "bus",
                    "f",
                    Some(Box::new(dls_parts::BusTap::new(spec.width))),
                ),
            };
        let mut adapter_pins = wired_bits(prefix);
        adapter_pins.push((bus_pin.to_string(), hidden));
        let stand_in = built.is_some();
        flat.parts.push(Part {
            name: path,
            entry: PartEntry::new(kind),
            dir: PathBuf::new(),
            pins: adapter_pins,
            built,
            image: None,
            stand_in,
        });
    }
    flat.parts.push(Part { pins, built: Some(component), ..plain });
    Ok(())
}
