//! Making a subcircuit of some of a circuit's parts: which nets cross the
//! edge and become ports, and the two circuits that come of it.
//!
//! A port joins the net inside to the one outside, so the two together
//! simulate as the one circuit did. Tunnels join nets only within a
//! circuit: what they joined across the edge goes through a port too.

use std::collections::{BTreeMap, BTreeSet};

use dls_format::{CircuitFile, PartEntry, PartKind, PortDir, PortInfo, Step, TestCase};

use crate::model::{PinRef, pin_drives};
use crate::symbol::{GridPos, Placed, Side, symbol_of};

/// Room between the parts and the ports beside them, for the wires.
const PORT_GAP: i32 = 6;

/// A connection that crosses the edge.
#[derive(Clone, Debug, PartialEq)]
pub struct Crossing {
    /// The port's name, which may be changed before [`Plan::split`].
    pub name: String,
    pub dir: PortDir,
    pub width: u32,
    /// Its net inside, and nets that become part of it: outside parts
    /// joined them.
    inside: Vec<String>,
    /// Its net outside, and nets that become part of it.
    outside: Vec<String>,
    /// Only tunnels joined the inside to the outside: the subcircuit gets
    /// a tunnel with this label.
    tunnel: Option<String>,
    /// Tunnels with this label join the net inside: its port gets one too,
    /// rather than a wire across them.
    tunnel_inside: Option<String>,
}

/// How some parts of a circuit become a subcircuit.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub ports: Vec<Crossing>,
    /// The switches and buttons that go inside, where nobody can reach them.
    pub switches: Vec<String>,
    /// How many tunnels go inside that were not asked for.
    pub tunnels: usize,
    /// What goes inside. Tunnels go where the parts they serve are.
    moved: BTreeSet<String>,
    /// Tunnels that are left with nothing to join.
    dropped: BTreeSet<String>,
}

/// What [`Plan::split`] makes.
pub struct Split {
    pub inside: CircuitFile,
    pub outside: CircuitFile,
    /// The name of the subcircuit's part.
    pub part: String,
}

/// Who is on a net, but for tunnels.
#[derive(Clone, Copy, Default)]
struct Ends {
    inside: bool,
    outside: bool,
}

/// True for a name nobody chose, such as `n12`.
fn is_automatic(net: &str) -> bool {
    net.strip_prefix('n').is_some_and(|n| n.parse::<u32>().is_ok())
}

/// `wanted`, or with a number after it if that is taken.
fn free_name(wanted: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(wanted) {
        return wanted.to_string();
    }
    (2..).map(|i| format!("{wanted}_{i}")).find(|n| !taken(n)).unwrap()
}

/// Groups `nets` by the `tunnels` (label and net) that join them, in order.
fn joined<'a>(nets: &BTreeSet<&'a str>, tunnels: &[(&str, &'a str)]) -> Vec<Vec<&'a str>> {
    let mut left = nets.clone();
    let mut groups = Vec::new();
    while let Some(first) = left.pop_first() {
        let mut group = vec![first];
        let mut next = 0;
        while let Some(&net) = group.get(next) {
            next += 1;
            for (label, _) in tunnels.iter().filter(|(_, n)| *n == net) {
                for (_, other) in tunnels.iter().filter(|(l, _)| l == label) {
                    group.extend(left.take(other));
                }
            }
        }
        groups.push(group);
    }
    groups
}

impl Plan {
    /// Looks at what `parts` of `file` are connected to. An error says what
    /// has to change before they can be a subcircuit.
    pub fn new(file: &CircuitFile, parts: &BTreeSet<String>) -> Result<Plan, String> {
        let mut entries = parts.iter().filter_map(|p| Some((p, file.parts.get(p)?)));
        if let Some((port, _)) = entries.find(|(_, e)| matches!(e.kind, PartKind::Port { .. })) {
            return Err(format!("{port} is a port of this circuit, and has to stay in it: leave it out"));
        }
        let panel = file.panel.as_ref();
        if let Some(part) = parts.iter().find(|p| panel.is_some_and(|f| f.parts.contains_key(*p))) {
            return Err(format!("{part} is on the front panel: leave it out, or take it off the panel"));
        }
        let plan = Plan::around(file, parts);
        let nets: BTreeSet<&str> =
            plan.moved.iter().flat_map(|p| file.parts[p].pins.values()).map(String::as_str).collect();
        for (param, targets) in &file.params {
            let names_it = |t: &&String| match t.strip_prefix("nets.") {
                Some(net) => nets.contains(net),
                None => {
                    plan.moved.iter().any(|p| t.strip_prefix(p.as_str()).is_some_and(|r| r.starts_with('.')))
                }
            };
            if let Some(target) = targets.iter().find(names_it) {
                return Err(format!(
                    "this circuit's parameter {param} sets {target}, which would be out of its reach"
                ));
            }
        }
        Ok(plan)
    }

    /// Works out what goes inside and what crosses the edge.
    fn around(file: &CircuitFile, parts: &BTreeSet<String>) -> Plan {
        let mut moved: BTreeSet<String> =
            parts.iter().filter(|p| file.parts.contains_key(*p)).cloned().collect();
        let tunnel = |name: &str| match &file.parts[name] {
            PartEntry { kind: PartKind::Tunnel { label, .. }, pins, .. } => {
                pins.get("p").map(|net| (label.as_str(), net.as_str()))
            }
            _ => None,
        };

        // Who is on each net, and the tunnels.
        let flows = file.tap_flows();
        let mut ends: BTreeMap<&str, Ends> =
            file.nets.keys().map(|n| (n.as_str(), Ends::default())).collect();
        let mut tunnels: Vec<(&str, &str, &str)> = Vec::new();
        let mut driven_inside: BTreeSet<&str> = BTreeSet::new();
        for (name, entry) in &file.parts {
            if matches!(entry.kind, PartKind::Tunnel { .. }) {
                tunnels.extend(tunnel(name).map(|(label, net)| (name.as_str(), label, net)));
                continue;
            }
            let inside = moved.contains(name);
            let symbol = inside.then(|| symbol_of(entry));
            for (pin, net) in &entry.pins {
                let on = ends.entry(net).or_default();
                *(if inside { &mut on.inside } else { &mut on.outside }) = true;
                let geom = symbol.as_ref().and_then(|s| s.pin(pin));
                if geom.is_some_and(|g| pin_drives(&flows, name, pin, g.dir)) {
                    driven_inside.insert(net);
                }
            }
        }
        let pairs: Vec<(&str, &str)> = tunnels.iter().map(|&(_, label, net)| (label, net)).collect();

        let mut ports = Vec::new();
        let mut dropped = BTreeSet::new();
        for group in joined(&ends.keys().copied().collect(), &pairs) {
            let group: BTreeSet<&str> = group.into_iter().collect();
            let here: Vec<_> = tunnels.iter().filter(|(_, _, net)| group.contains(net)).copied().collect();
            let inside = group.iter().any(|n| ends[n].inside);
            let outside = group.iter().any(|n| ends[n].outside);
            let all_picked = here.iter().all(|(t, ..)| moved.contains(*t));
            for &(t, _, net) in &here {
                let goes_in = match (inside, outside) {
                    (true, true) => match ends[net] {
                        Ends { inside: true, outside: false } => true,
                        Ends { inside: false, outside: true } => false,
                        _ => moved.contains(t),
                    },
                    (false, false) => all_picked,
                    _ => inside,
                };
                if goes_in {
                    moved.insert(t.to_string());
                } else {
                    moved.remove(t);
                }
            }
            if !inside || !outside {
                continue;
            }

            // The nets on each side, and which are on both.
            let (ins, outs): (Vec<_>, Vec<_>) = here.iter().partition(|(t, ..)| moved.contains(*t));
            let side = |tunnels: &[(&str, &str, &str)], end: fn(&Ends) -> bool| -> BTreeSet<&str> {
                let on = |n: &&str| end(&ends[n]) || tunnels.iter().any(|(_, _, net)| net == n);
                group.iter().copied().filter(on).collect()
            };
            let (nets_in, nets_out) = (side(&ins, |e| e.inside), side(&outs, |e| e.outside));
            let direct = nets_in.iter().find(|n| nets_out.contains(*n)).copied();
            // The port's net, and one of each group that nothing on this
            // side joins to it any more.
            let parts_of = |nets: &BTreeSet<&str>, tunnels: &[(&str, &str, &str)]| -> Vec<String> {
                let pairs: Vec<_> = tunnels.iter().map(|&(_, label, net)| (label, net)).collect();
                let mut groups = joined(nets, &pairs);
                let first = groups.iter().position(|g| direct.is_some_and(|d| g.contains(&d))).unwrap_or(0);
                groups.swap(0, first);
                let pick = |g: &Vec<&str>| direct.filter(|d| g.contains(d)).unwrap_or(g[0]).to_string();
                groups.iter().map(pick).collect()
            };
            let tunnel = match direct {
                Some(_) => None,
                None => outs.first().map(|(_, label, _)| label.to_string()),
            };
            // A tunnel that lost all others of its label joins nothing.
            for tunnels in [&ins, &outs] {
                for (t, label, _) in tunnels {
                    let count =
                        |all: &[(&str, &str, &str)]| all.iter().filter(|(_, l, _)| l == label).count();
                    let added = std::ptr::eq(tunnels, &outs) && tunnel.as_deref() == Some(*label);
                    let kept = std::ptr::eq(tunnels, &ins) && tunnel.is_some();
                    if count(&here) > 1 && count(tunnels) == 1 && !added && !kept {
                        dropped.insert(t.to_string());
                    }
                }
            }
            let any = direct.or(nets_in.first().copied()).expect("a part inside is on it");
            let inside = parts_of(&nets_in, &ins);
            let pairs: Vec<_> = ins
                .iter()
                .filter(|(t, ..)| !dropped.contains(*t))
                .map(|&(_, label, net)| (label, net))
                .collect();
            let groups = joined(&nets_in, &pairs);
            let with_port = groups.iter().find(|g| g.contains(&inside[0].as_str()));
            let mut labels = pairs.iter().filter(|(_, net)| with_port.is_some_and(|g| g.contains(net)));
            let tunnel_inside = labels
                .clone()
                .find(|(label, _)| tunnel.as_deref() == Some(*label))
                .or_else(|| labels.next())
                .map(|(label, _)| label.to_string());
            ports.push(Crossing {
                name: String::new(),
                dir: if group.iter().any(|n| driven_inside.contains(n)) { PortDir::Out } else { PortDir::In },
                width: file.nets.get(any).copied().unwrap_or(1),
                inside,
                outside: parts_of(&nets_out, &outs),
                tunnel,
                tunnel_inside,
            });
            // Named after the tunnels or the net, or the switch or light
            // that is there.
            let port = ports.last_mut().unwrap();
            let chosen = direct.into_iter().chain(group.iter().copied()).find(|n| !is_automatic(n));
            let label = here.first().map(|(_, label, _)| *label);
            let wanted = port.tunnel.as_deref().or(chosen).or(label).map(str::to_string).or_else(|| {
                let shows = |e: &PartEntry| is_switch(&e.kind) || is_light(&e.kind);
                let on = |e: &PartEntry| e.pins.values().any(|n| group.contains(n.as_str()));
                file.parts.iter().find(|(_, e)| shows(e) && on(e)).map(|(name, _)| name.clone())
            });
            port.name = wanted.unwrap_or_default().replace(['.', '/'], "_");
        }

        // Those without a name of their own come last.
        for i in 0..ports.len() {
            let (wanted, numbered) = match (ports[i].name.as_str(), ports[i].dir) {
                ("", PortDir::In) => ("in", true),
                ("", PortDir::Out) => ("out", true),
                (name, _) => (name, false),
            };
            let taken = |n: &str| {
                moved.contains(n) && !dropped.contains(n)
                    || ports.iter().enumerate().any(|(j, p)| j != i && p.name == n)
            };
            ports[i].name = if numbered {
                (1..).map(|k| format!("{wanted}{k}")).find(|n| !taken(n)).unwrap()
            } else {
                free_name(wanted, taken)
            };
        }
        let switches = moved.iter().filter(|p| is_switch(&file.parts[*p].kind)).cloned().collect();
        let tunnels = moved.iter().filter(|p| !parts.contains(*p) && !dropped.contains(*p)).count();
        ports.sort_by_key(|p| (p.dir == PortDir::Out, p.name.to_lowercase()));
        Plan { ports, switches, tunnels, moved, dropped }
    }

    /// How many parts go inside.
    pub fn parts(&self) -> usize {
        self.moved.len() - self.moved.intersection(&self.dropped).count()
    }

    /// What is wrong with the ports' names, if anything is.
    pub fn problem(&self) -> Option<String> {
        for (i, port) in self.ports.iter().enumerate() {
            let name = port.name.as_str();
            if name.trim().is_empty() {
                return Some("A port has no name".into());
            }
            if name.contains(['.', '/']) {
                return Some(format!("The port's name {name:?} cannot have a dot or a slash in it"));
            }
            if self.ports[..i].iter().any(|p| p.name == name) {
                return Some(format!("Two ports are named {name:?}"));
            }
            if self.moved.contains(name) && !self.dropped.contains(name) {
                return Some(format!("A part that goes inside is named {name:?} too"));
            }
        }
        None
    }

    /// Makes the two circuits of `file`, for a subcircuit called `name` in
    /// the file `path`, in the same folder. `drawings` go inside as well.
    pub fn split(
        &self,
        file: &CircuitFile,
        drawings: &BTreeSet<usize>,
        name: &str,
        path: &str,
    ) -> Result<Split, String> {
        if let Some(problem) = self.problem() {
            return Err(problem);
        }
        let mut inside = CircuitFile::new(name);
        inside.base_dir = file.base_dir.clone();
        let mut outside = file.clone();
        outside.parts.retain(|p, _| !self.moved.contains(p) && !self.dropped.contains(p));
        inside.parts = file
            .parts
            .iter()
            .filter(|(p, _)| self.moved.contains(*p) && !self.dropped.contains(*p))
            .map(|(p, e)| (p.clone(), e.clone()))
            .collect();

        // Nets that one side's parts no longer join become one.
        let (mut renamed_in, mut renamed_out) = (BTreeMap::new(), BTreeMap::new());
        for port in &self.ports {
            for (nets, renamed) in [(&port.inside, &mut renamed_in), (&port.outside, &mut renamed_out)] {
                renamed.extend(nets[1..].iter().map(|n| (n.as_str(), nets[0].as_str())));
            }
        }
        rename_nets(&mut inside, &renamed_in);
        rename_nets(&mut outside, &renamed_out);

        // Wires keep their drawn way where both of their ends stay together.
        let ends = crate::route::net_ends(file);
        let root = |pin: &PinRef| {
            let net = file.parts.get(&pin.part)?.pins.get(&pin.pin)?;
            let ends = ends.get(net.as_str())?;
            Some(self.moved.contains(&ends[crate::route::root_of(ends)].pin.part))
        };
        outside.wires.clear();
        for (key, wire) in &file.wires {
            let Some(pin) = PinRef::parse(key) else { continue };
            let goes_in = self.moved.contains(&pin.part);
            let mut wire = wire.clone();
            if root(&pin) != Some(goes_in) {
                wire.via = None;
            }
            if wire != Default::default() && !self.dropped.contains(&pin.part) {
                (if goes_in { &mut inside } else { &mut outside }).wires.insert(key.clone(), wire);
            }
        }

        inside.drawings = drawings.iter().filter_map(|&i| file.drawings.get(i).cloned()).collect();
        let mut i = 0;
        outside.drawings.retain(|_| {
            i += 1;
            !drawings.contains(&(i - 1))
        });

        let middle = self.middle(file);
        self.add_ports(file, &mut inside);
        let part = self.add_subcircuit(&mut outside, &inside, name, path, middle);

        for (net, &width) in &file.nets {
            if inside.parts.values().any(|e| e.pins.values().any(|n| n == net)) {
                inside.nets.insert(net.clone(), width);
                if let Some(color) = file.wire_colors.get(net) {
                    inside.wire_colors.insert(net.clone(), color.clone());
                }
            }
        }
        // A net that had no pin before is none of our business.
        let uses = |f: &CircuitFile, net: &str| f.parts.values().any(|e| e.pins.values().any(|n| n == net));
        let keep: BTreeSet<String> =
            outside.nets.keys().filter(|n| uses(&outside, n) || !uses(file, n)).cloned().collect();
        outside.nets.retain(|n, _| keep.contains(n));
        outside.wire_colors.retain(|n, _| keep.contains(n));

        self.move_tests(file, &mut outside, &part, &renamed_in, &renamed_out)?;
        Ok(Split { inside, outside, part })
    }

    /// The middle of the parts that go inside.
    fn middle(&self, file: &CircuitFile) -> GridPos {
        let (a, b) = bounds(self.moved.iter().filter_map(|p| file.parts.get(p)));
        GridPos::new((a.x + b.x).div_euclid(2), (a.y + b.y).div_euclid(2))
    }

    /// Puts the ports beside the parts inside, inputs on the left and
    /// outputs on the right, level with the pins they go to if there is
    /// room.
    fn add_ports(&self, file: &CircuitFile, inside: &mut CircuitFile) {
        let (a, b) = bounds(inside.parts.values());
        let tunnel = |port: &Crossing| {
            let label = port.tunnel_inside.clone()?;
            Some(PartEntry::new(PartKind::Tunnel { label, width: port.width }))
        };
        for dir in [PortDir::In, PortDir::Out] {
            let mut column: Vec<(i32, &Crossing)> = self
                .ports
                .iter()
                .filter(|p| p.dir == dir)
                .map(|p| {
                    // (The tunnels that went stood by the pins as well.)
                    let net = p.inside[0].as_str();
                    let pins = inside.parts.values().flat_map(|e| {
                        let placed = Placed::of(e);
                        let on = e.pins.iter().filter(|(_, n)| *n == net);
                        on.filter_map(|(pin, _)| Some(placed.pos.y + placed.symbol.pin(pin)?.offset.y))
                            .collect::<Vec<_>>()
                    });
                    (pins.min().unwrap_or(a.y), p)
                })
                .collect();
            column.sort_by(|(y0, p), (y1, q)| (y0, &p.name).cmp(&(y1, &q.name)));
            let wide = column.iter().filter_map(|(_, p)| tunnel(p)).map(|t| symbol_of(&t).size.x + 2).max();
            let gap = PORT_GAP + wide.unwrap_or(0);
            let mut free = i32::MIN;
            for (y, port) in column {
                let mut entry = PartEntry::new(PartKind::Port { dir, width: port.width });
                let symbol = symbol_of(&entry);
                let (pin, x) = match dir {
                    PortDir::In => ("out", a.x - gap - symbol.size.x),
                    PortDir::Out => ("in", b.x + gap),
                };
                let y = (y - symbol.pin(pin).map_or(0, |p| p.offset.y)).max(free);
                // Its name is above it.
                free = y + symbol.size.y + 2;
                entry.pos = Some((x, y));
                let mut net = port.inside[0].clone();
                if let Some(mut entry) = tunnel(port) {
                    let new = |n: &String| !file.nets.contains_key(n) && !inside.nets.contains_key(n);
                    let own = (1..).map(|i| format!("n{i}")).find(new).unwrap();
                    inside.nets.insert(own.clone(), port.width);
                    if let Some(color) = file.wire_colors.get(&net) {
                        inside.wire_colors.insert(own.clone(), color.clone());
                    }
                    net = own;
                    let size = symbol_of(&entry).size;
                    let pin_y = y + symbol.pin(pin).map_or(0, |p| p.offset.y);
                    let at = match dir {
                        PortDir::In => x + symbol.size.x + 2,
                        PortDir::Out => x - 2 - size.x,
                    };
                    entry.rotation = if dir == PortDir::In { 0 } else { 180 };
                    let down = symbol_of(&entry).pin("p").map_or(0, |p| p.offset.y);
                    entry.pos = Some((at, pin_y - down));
                    entry.pins.insert("p".into(), net.clone());
                    let taken =
                        |n: &str| inside.parts.contains_key(n) || self.ports.iter().any(|p| p.name == n);
                    let name = free_name(&format!("{}_tunnel", port.name), taken);
                    inside.parts.insert(name, entry);
                }
                entry.pins.insert(pin.into(), net);
                inside.parts.insert(port.name.clone(), entry);
                inside.port_order.push(port.name.clone());
            }
        }
    }

    /// Puts the subcircuit in, as near to `middle` as there is room, with
    /// its tunnels. Returns its name.
    fn add_subcircuit(
        &self,
        outside: &mut CircuitFile,
        inside: &CircuitFile,
        name: &str,
        path: &str,
        middle: GridPos,
    ) -> String {
        let ports: Vec<PortInfo> = dls_format::ports_of(inside);
        let mut sub = PartEntry::new(PartKind::Subcircuit {
            path: path.to_string(),
            params: Default::default(),
            form: Default::default(),
            ports,
            param_names: Vec::new(),
            has_behavioral: false,
        });
        let symbol = symbol_of(&sub);
        // `half_adder1`, but `alu74181_1`.
        let joint = if name.ends_with(|c: char| c.is_ascii_digit()) { "_" } else { "" };
        let part = (1..)
            .map(|i| format!("{name}{joint}{i}"))
            .find(|n| !outside.parts.contains_key(n))
            .expect("there is always another number");

        let mut tunnels = Vec::new();
        for port in &self.ports {
            let Some(label) = &port.tunnel else {
                sub.pins.insert(port.name.clone(), port.outside[0].clone());
                continue;
            };
            let net = (1..).map(|i| format!("n{i}")).find(|n| !outside.nets.contains_key(n)).unwrap();
            outside.nets.insert(net.clone(), port.width);
            if let Some(color) = outside.wire_colors.get(&port.outside[0]).cloned() {
                outside.wire_colors.insert(net.clone(), color);
            }
            sub.pins.insert(port.name.clone(), net.clone());
            let Some(geom) = symbol.pin(&port.name) else { continue };
            let mut entry = PartEntry::new(PartKind::Tunnel { label: label.clone(), width: port.width });
            // Turned so that its pin faces the subcircuit's.
            entry.rotation = match geom.side {
                Side::Right => 0,
                Side::Bottom => 90,
                Side::Left => 180,
                Side::Top => 270,
            };
            entry.pins.insert("p".into(), net);
            let pin = symbol_of(&entry).pin("p").map_or(GridPos::default(), |p| p.offset);
            let out = geom.side.normal();
            let at = geom.offset + out + out - pin;
            tunnels.push((port.name.clone(), at, entry));
        }

        // Where nothing is in the way, looking in wider and wider rings.
        let room = GridPos::new(2, 2);
        let mine: Vec<(GridPos, GridPos)> = std::iter::once((GridPos::default() - room, symbol.size + room))
            .chain(tunnels.iter().map(|(_, at, e)| (*at, *at + symbol_of(e).size)))
            .collect();
        let others: Vec<(GridPos, GridPos)> = outside
            .parts
            .values()
            .map(|e| {
                let placed = Placed::of(e);
                (placed.pos, placed.pos + placed.symbol.size)
            })
            .collect();
        let clear = |at: GridPos| {
            mine.iter().all(|(a, b)| {
                let (a, b) = (*a + at, *b + at);
                others.iter().all(|(c, d)| a.x >= d.x || c.x >= b.x || a.y >= d.y || c.y >= b.y)
            })
        };
        let start = middle - GridPos::new(symbol.size.x / 2, symbol.size.y / 2);
        let at = (0..500)
            .flat_map(|r: i32| {
                let edge = move |x: i32| if x.abs() == r { 1 } else { (2 * r).max(1) as usize };
                (-r..=r).flat_map(move |x| (-r..=r).step_by(edge(x)).map(move |y| GridPos::new(x, y)))
            })
            .map(|d| start + d)
            .find(|&at| clear(at))
            .unwrap_or(start);
        sub.pos = Some((at.x, at.y));
        outside.parts.insert(part.clone(), sub);
        for (port, offset, mut entry) in tunnels {
            let pos = at + offset;
            entry.pos = Some((pos.x, pos.y));
            let name = free_name(&format!("{part}_{port}"), |n| outside.parts.contains_key(n));
            outside.parts.insert(name, entry);
        }
        part
    }

    /// Has the circuit's tests find what went inside under its new name.
    fn move_tests(
        &self,
        file: &CircuitFile,
        outside: &mut CircuitFile,
        part: &str,
        renamed_in: &BTreeMap<&str, &str>,
        renamed_out: &BTreeMap<&str, &str>,
    ) -> Result<(), String> {
        let (nets, outside_parts) = (&outside.nets, &outside.parts);
        // A net's name from outside. Tests look parts with one pin up by
        // their net.
        let checked = |name: &str| -> String {
            let gone = self.moved.contains(name) || self.dropped.contains(name);
            let net = match file.parts.get(name) {
                Some(e) if e.pins.len() == 1 && !gone => return name.to_string(),
                Some(e) if e.pins.len() == 1 => e.pins.values().next().unwrap().as_str(),
                _ => name,
            };
            // A tunnel's label names its net too.
            let label = |e: &PartEntry| matches!(&e.kind, PartKind::Tunnel { label, .. } if label == net);
            let net = match file.nets.contains_key(net) {
                true => net,
                false if outside_parts.values().any(label) => return name.to_string(),
                false => match file.parts.values().find(|e| label(e)).and_then(|e| e.pins.get("p")) {
                    Some(net) => net,
                    None => return name.to_string(),
                },
            };
            let out = renamed_out.get(net).copied().unwrap_or(net);
            if nets.contains_key(out) {
                return out.to_string();
            }
            format!("{part}/{}", renamed_in.get(net).copied().unwrap_or(net))
        };
        let set = |test: &str, name: &str| -> Result<String, String> {
            if !self.moved.contains(name) {
                return Ok(name.to_string());
            }
            if matches!(file.parts[name].kind, PartKind::Clock { .. }) {
                return Err(format!("the test {test:?} works the clock {name}: leave it out"));
            }
            Ok(format!("{part}/{name}"))
        };
        for test in &mut outside.tests {
            let title = test.name().to_string();
            match test {
                TestCase::Table { inputs, outputs, .. } => {
                    for i in inputs {
                        *i = set(&title, i)?;
                    }
                    for o in outputs {
                        *o = checked(o);
                    }
                }
                TestCase::Script { steps, .. } => {
                    for step in steps {
                        match step {
                            Step::Set(values) => {
                                *values = std::mem::take(values)
                                    .into_iter()
                                    .map(|(name, v)| Ok((set(&title, &name)?, v)))
                                    .collect::<Result<_, String>>()?;
                            }
                            Step::Pulse(name) => *name = set(&title, name)?,
                            Step::Expect(values) => {
                                *values = std::mem::take(values)
                                    .into_iter()
                                    .map(|(name, v)| (checked(&name), v))
                                    .collect();
                            }
                            Step::Until { name, .. } => *name = checked(name),
                            Step::Run(_) => {}
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

/// Some parts of a circuit on their own, to try them: with a port for each
/// net that crosses the edge. Also the net of the circuit that each port
/// is on.
pub fn cut_out(
    file: &CircuitFile,
    parts: &BTreeSet<String>,
) -> Result<(CircuitFile, BTreeMap<String, String>), String> {
    let mut plan = Plan::around(file, parts);
    // What a switch gives or a light shows inside needs no port as well.
    let shown: BTreeSet<&String> = plan
        .moved
        .iter()
        .map(|p| &file.parts[p])
        .filter(|e| is_switch(&e.kind) || is_light(&e.kind))
        .flat_map(|e| e.pins.values())
        .collect();
    plan.ports.retain(|p| p.dir == PortDir::In || !p.inside.iter().any(|n| shown.contains(n)));
    let nets = plan.ports.iter().map(|p| (p.name.clone(), p.outside[0].clone())).collect();
    let without_tests = CircuitFile { tests: Vec::new(), ..file.clone() };
    let inside = plan.split(&without_tests, &BTreeSet::new(), "selection", "selection.ron")?.inside;
    Ok((inside, nets))
}

/// A part that is worked by hand.
pub(crate) fn is_switch(kind: &PartKind) -> bool {
    matches!(kind, PartKind::Input { .. } | PartKind::Button { .. } | PartKind::Throw { .. })
}

/// A part that shows a net.
pub(crate) fn is_light(kind: &PartKind) -> bool {
    matches!(kind, PartKind::Led | PartKind::Probe { .. } | PartKind::Port { .. })
}

/// The corners of the box around `parts`.
fn bounds<'a>(parts: impl Iterator<Item = &'a PartEntry>) -> (GridPos, GridPos) {
    parts
        .map(|e| {
            let placed = Placed::of(e);
            (placed.pos, placed.pos + placed.symbol.size)
        })
        .reduce(|(a, b), (c, d)| {
            (GridPos::new(a.x.min(c.x), a.y.min(c.y)), GridPos::new(b.x.max(d.x), b.y.max(d.y)))
        })
        .unwrap_or_default()
}

fn rename_nets(file: &mut CircuitFile, names: &BTreeMap<&str, &str>) {
    for net in file.parts.values_mut().flat_map(|e| e.pins.values_mut()) {
        if let Some(new) = names.get(net.as_str()) {
            *net = new.to_string();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;

    /// What a circuit simulates, whatever its nets are called: each part
    /// with its kind and delay, and the pins that are joined. What is in
    /// the subcircuit `part` counts as being outside.
    fn wiring(file: &CircuitFile, part: &str) -> (BTreeMap<String, String>, BTreeSet<BTreeSet<String>>) {
        let netlist = file.netlist().unwrap_or_else(|e| panic!("{}: {e}", file.name));
        let prefix = format!("{part}/");
        let mut parts = BTreeMap::new();
        let mut nets = vec![BTreeSet::new(); netlist.nets.len()];
        for p in &netlist.parts {
            let name = p.name.strip_prefix(&prefix).unwrap_or(&p.name);
            parts.insert(name.to_string(), format!("{:?} {:?} {}", p.kind, p.delay, p.saved));
            for (pin, net) in &p.pins {
                nets[*net].insert(format!("{name}.{pin}"));
            }
        }
        (parts, nets.into_iter().filter(|n| !n.is_empty()).collect())
    }

    /// Splits `file`, with the subcircuit's file kept in memory at `path`
    /// in its folder.
    fn split(file: &CircuitFile, parts: &BTreeSet<String>, path: &str) -> Result<Split, String> {
        let plan = Plan::new(file, parts)?;
        let split = plan.split(file, &BTreeSet::new(), "part", path)?;
        let folder = file.base_dir.clone().unwrap_or_else(|| PathBuf::from("/nowhere"));
        dls_format::files::add(folder.join(path), split.inside.to_ron().into_bytes());
        let mut read = CircuitFile::from_ron(&split.outside.to_ron()).unwrap();
        read.base_dir = Some(folder);
        assert_eq!(read.resolve_subcircuits(), [], "{}", file.name);
        Ok(Split { outside: read, ..split })
    }

    fn names(parts: &[&str]) -> BTreeSet<String> {
        parts.iter().map(|p| p.to_string()).collect()
    }

    fn circuit(nets: &str, parts: &str) -> CircuitFile {
        let text = format!("Circuit(format_version: 5, name: \"t\", nets: {{{nets}}}, parts: {{{parts}}})");
        let mut file = CircuitFile::from_ron(&text).unwrap();
        file.base_dir = Some("/nowhere".into());
        file
    }

    fn overlaps(file: &CircuitFile, name: &str) -> Option<String> {
        let of = |n: &str| bounds(file.parts.get(n).into_iter());
        let (a, b) = of(name);
        file.parts
            .keys()
            .filter(|n| *n != name)
            .find(|n| {
                let (c, d) = of(n);
                a.x < d.x && c.x < b.x && a.y < d.y && c.y < b.y
            })
            .cloned()
    }

    fn circuits(folder: &Path, found: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() && !path.ends_with("plugins") {
                circuits(&path, found);
            } else if path.extension().is_some_and(|e| e == "ron") {
                found.push(path);
            }
        }
    }

    /// Every `of`th example from the `first`. (Together they take long.)
    fn split_examples(first: usize, of: usize) {
        let mut paths = Vec::new();
        circuits(Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples")), &mut paths);
        paths.sort();
        let mut done = 0;
        for path in paths.into_iter().skip(first).step_by(of) {
            let file = CircuitFile::load(&path).unwrap();
            // (The largest take long to go through.)
            let tries = if file.parts.len() > 300 { 2 } else { 6 };
            let fixed = |p: &String| {
                matches!(file.parts[p].kind, PartKind::Port { .. })
                    || file.panel.as_ref().is_some_and(|f| f.parts.contains_key(p))
            };
            let free: Vec<&String> = file.parts.keys().filter(|p| !fixed(p)).collect();
            let before = wiring(&file, "part1");
            let (mut seed, mut was) = (7u32, None);
            for i in 0..tries {
                let middle = {
                    let mut xs: Vec<i32> =
                        free.iter().map(|p| file.parts[*p].pos.unwrap_or_default().0).collect();
                    xs.sort_unstable();
                    xs.get(xs.len() * (i + 1) / (tries + 1)).copied().unwrap_or(0)
                };
                // Half of them by place, as a user would, and half by luck.
                let parts: BTreeSet<String> = free
                    .iter()
                    .filter(|p| match i % 2 {
                        0 => file.parts[**p].pos.unwrap_or_default().0 < middle,
                        _ => {
                            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                            (seed >> 16) % 3 == 0
                        }
                    })
                    .map(|p| p.to_string())
                    .collect();
                let split = match split(&file, &parts, &format!("extracted_{}_{i}.ron", file.name)) {
                    Ok(split) => split,
                    Err(e) if e.contains("parameter") || e.contains("works the clock") => continue,
                    Err(e) => panic!("{}: {e}", path.display()),
                };
                assert!(wiring(&split.outside, &split.part) == before, "{} {i}: {parts:?}", path.display());
                assert_eq!(overlaps(&split.outside, &split.part), None, "{} {i}", path.display());
                for port in &split.inside.port_order {
                    assert_eq!(overlaps(&split.inside, port), None, "{} {i}", path.display());
                }
                // (The wiring is the same, so this is about the names in them.)
                if i < 2 && file.parts.len() < 300 {
                    let was = was.get_or_insert_with(|| file.run_tests());
                    for (old, new) in was.iter().zip(split.outside.run_tests()) {
                        assert_eq!((old.checks, old.failures), (new.checks, new.failures), "{new:?}");
                    }
                }
                done += 1;
            }
        }
        assert!(done > 50, "{done}");
    }

    #[test]
    fn examples_are_the_same_circuits_with_any_of_their_parts_in_a_subcircuit() {
        split_examples(0, 3);
    }

    #[test]
    fn so_are_the_examples_after_those() {
        split_examples(1, 3);
    }

    #[test]
    fn so_are_the_rest_of_the_examples() {
        split_examples(2, 3);
    }

    #[test]
    fn nets_across_the_edge_become_ports() {
        let file = circuit(
            r#""n1": 1, "b": 1, "n2": 1, "sum": 1"#,
            r#""a": (kind: Input(), pins: { "out": "n1" }, pos: (0, 0)),
               "sw": (kind: Input(), pins: { "out": "b" }, pos: (0, 4)),
               "x": (kind: Xor(), pins: { "in0": "n1", "in1": "b", "out": "n2" }, pos: (10, 0)),
               "y": (kind: Not(), pins: { "in": "n2", "out": "sum" }, pos: (20, 0)),
               "led": (kind: Led, pins: { "in": "sum" }, pos: (30, 0))"#,
        );
        let split = split(&file, &names(&["x", "y"]), "gates.ron").unwrap();
        // The net's own name, or the switch's on it.
        assert_eq!(split.inside.port_order, ["a", "b", "sum"]);
        assert_eq!(split.outside.parts.keys().collect::<Vec<_>>(), ["a", "led", "part1", "sw"]);
        assert_eq!(split.outside.nets.keys().collect::<Vec<_>>(), ["b", "n1", "sum"]);
        assert_eq!(wiring(&split.outside, "part1"), wiring(&file, "part1"));
        assert_eq!(Plan::new(&file, &names(&["a", "x"])).unwrap().switches, ["a"]);
    }

    #[test]
    fn what_tunnels_join_across_the_edge_goes_through_a_port() {
        let tunnel = |name: &str, label: &str, net: &str, y: i32| {
            format!(
                r#""{name}": (kind: Tunnel(label: "{label}"), pins: {{ "p": "{net}" }}, pos: (40, {y})),"#
            )
        };
        let parts = [
            r#""a": (kind: Input(), pins: { "out": "n1" }, pos: (0, 0)),
               "x": (kind: Not(), pins: { "in": "n2", "out": "n3" }, pos: (10, 0)),
               "y": (kind: Not(), pins: { "in": "n4", "out": "n5" }, pos: (20, 0)),
               "led": (kind: Led, pins: { "in": "n5" }, pos: (30, 0)),"#
                .to_string(),
            tunnel("t1", "CLK", "n1", 0),
            tunnel("t2", "CLK", "n2", 4),
            tunnel("t3", "MID", "n3", 8),
            tunnel("t4", "MID", "n4", 12),
        ]
        .concat();
        let file = circuit(r#""n1": 1, "n2": 1, "n3": 1, "n4": 1, "n5": 1"#, &parts);
        let split = split(&file, &names(&["x", "y"]), "tunnels.ron").unwrap();
        // CLK's port has a tunnel on either side; MID's went along.
        assert_eq!(
            split.inside.parts.keys().collect::<Vec<_>>(),
            ["CLK", "CLK_tunnel", "led", "t2", "t3", "t4", "x", "y"]
        );
        assert_eq!(split.outside.parts.keys().collect::<Vec<_>>(), ["a", "led", "part1", "part1_CLK", "t1"]);
        assert_eq!(wiring(&split.outside, "part1"), wiring(&file, "part1"));
    }

    #[test]
    fn what_cannot_go_inside_is_said() {
        let mut file = circuit(
            r#""n1": 1"#,
            r#""p": (kind: Port(dir: In), pins: { "out": "n1" }), "q": (kind: Led, pins: { "in": "n1" }),
               "r": (kind: Not())"#,
        );
        assert!(Plan::new(&file, &names(&["p"])).unwrap_err().contains("p is a port"));
        file.params.insert("fast".into(), vec!["q.delay".into()]);
        assert!(Plan::new(&file, &names(&["q"])).unwrap_err().contains("parameter fast sets q.delay"));
        file.params.clear();
        let mut plan = Plan::new(&file, &names(&["q", "r"])).unwrap();
        assert_eq!((plan.ports[0].name.as_str(), plan.problem()), ("p", None));
        for bad in ["", "a.b", "q"] {
            plan.ports[0].name = bad.into();
            assert!(plan.problem().is_some(), "{bad:?}");
        }
        // Its port may have the name of a part that stays outside.
        file.parts.get_mut("q").unwrap().pos = Some((9, 9));
        assert!(
            Plan::new(&file, &names(&["q"])).unwrap().split(&file, &BTreeSet::new(), "s", "s.ron").is_ok()
        );
    }
}
