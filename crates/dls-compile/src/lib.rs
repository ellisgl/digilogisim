//! The circuit compiler, in two forms:
//!
//! * The [`kernel`]: a two-state engine that runs a whole circuit, cycle by
//!   cycle, as fast as it can, and the Rust code that [`kernel::emit_code`]
//!   writes for it to run one circuit. `dls compile` builds programs this
//!   way.
//! * A four-state block: the plain gates of a flattened circuit, and its
//!   parts that need no timers, computed in order, inputs before outputs,
//!   with no delay, inside a simulator that runs the other parts as usual
//!   (see [`dls_core::gates`]). [`plan`] sorts the block; [`Interpreter`]
//!   runs it directly, and [`emit_gates`] writes it out as Rust (`dls
//!   compile --four-state`).
//!
//! [`program`] writes out the whole crate of a program that runs one
//! circuit, either way: that is what `dls compile` and the editor's File >
//! Compile do.

mod emit;
pub mod kernel;
pub mod program;
mod verify;

use dls_core::analysis::strongly_connected_components;
use dls_core::gates::ops::{self, Combine};
use dls_core::gates::{Block, BlockItem, BlockLayout, Gates};
use dls_core::{Circuit, NetId, PartId, SimConfig, Simulator};
use dls_format::{Netlist, PartKind};
use dls_parts::GateOp;
use dls_parts::library::{self, Plugin};

/// What a gate computes.
#[derive(Clone, Debug, PartialEq)]
pub enum OpKind {
    /// AND / OR / XOR of the inputs, inverted for NAND / NOR / XNOR.
    Gate(GateOp),
    Not,
    /// `Z` and `X` become `X`.
    Buffer,
    /// Inputs `in`, `en`.
    TriState,
    /// Inputs: the data inputs, then the select.
    Mux,
    /// One input, one output per field.
    Split(Vec<u32>),
    /// One input per field, one output.
    Merge(Vec<u32>),
    /// A combinational part of the circuit, computed by the part itself.
    Part(PartId),
}

/// One item of the block: its inputs (nets) and outputs (for a gate, the
/// block's drivers; for a part, the nets it drives).
#[derive(Clone, Debug)]
pub struct Op {
    pub kind: OpKind,
    pub inputs: Vec<u32>,
    pub outputs: Vec<u32>,
    /// Output widths, by output.
    pub widths: Vec<u32>,
    pub part: String,
}

/// A run of gates computed together: once, or for a loop, until nothing
/// changes.
#[derive(Clone, Debug)]
pub struct Group {
    pub ops: Vec<Op>,
    pub looped: bool,
}

/// A circuit, ready to compile or to run.
pub struct Plan {
    pub name: String,
    /// The width of each net; nets for gates' unwired pins come after the
    /// netlist's own.
    pub nets: Vec<u32>,
    pub net_names: Vec<String>,
    /// The gates' drivers: the net each drives.
    pub drivers: Vec<u32>,
    /// The gates, in order.
    pub groups: Vec<Group>,
    /// Everything but the gates, for the simulator.
    pub circuit: Circuit,
    /// The simulator's id of each net.
    ids: Vec<NetId>,
    pub warnings: Vec<String>,
    /// The plugins whose chips the circuit uses ([`plugins_used`]).
    pub plugins: Vec<&'static Plugin>,
}

/// The plugins whose chips `netlist` uses, in the order first used. A
/// program that runs the circuit builds them in and installs them.
pub fn plugins_used(netlist: &Netlist) -> Vec<&'static Plugin> {
    let mut used: Vec<&'static Plugin> = Vec::new();
    for part in &netlist.parts {
        if let Some(PartKind::Chip { name, .. }) = &part.kind
            && let Some(plugin) = library::chip(name).and_then(library::plugin_of)
            && !used.iter().any(|p| std::ptr::eq(*p, plugin))
        {
            used.push(plugin);
        }
    }
    used
}

/// For a program's `Cargo.toml`: a dependency on each of `plugins`, built
/// from its source.
fn plugin_dependencies(plugins: &[&Plugin]) -> String {
    plugins.iter().map(|p| format!("{} = {{ path = {:?} }}\n", p.package, p.path)).collect()
}

/// For a program's `main`: installs each of `plugins`.
fn plugin_installs(plugins: &[&Plugin]) -> String {
    plugins
        .iter()
        .map(|p| {
            format!(
                "    dls_format::library::install(&{}::PLUGIN).expect(\"the plugin {} installs\");\n",
                p.krate, p.package
            )
        })
        .collect()
}

/// The gate a part kind compiles to, if it is one.
fn op_kind(kind: &PartKind) -> Option<OpKind> {
    Some(match kind {
        PartKind::And { .. } => OpKind::Gate(GateOp::And),
        PartKind::Or { .. } => OpKind::Gate(GateOp::Or),
        PartKind::Xor { .. } => OpKind::Gate(GateOp::Xor),
        PartKind::Nand { .. } => OpKind::Gate(GateOp::Nand),
        PartKind::Nor { .. } => OpKind::Gate(GateOp::Nor),
        PartKind::Xnor { .. } => OpKind::Gate(GateOp::Xnor),
        PartKind::Not { .. } => OpKind::Not,
        PartKind::Buffer { .. } => OpKind::Buffer,
        PartKind::TriState { .. } => OpKind::TriState,
        PartKind::Mux { .. } => OpKind::Mux,
        // Splits and merges stay in the simulator, where they are
        // usually derived nets that cost nothing.
        _ => return None,
    })
}

/// Sorts a netlist's gates and lays out its nets and parts.
pub fn plan(netlist: Netlist) -> Result<Plan, String> {
    let err = |e: dls_core::BuildError| e.to_string();
    let plugins = plugins_used(&netlist);
    let mut circuit = Circuit::new(&netlist.name);
    let mut nets: Vec<u32> = Vec::with_capacity(netlist.nets.len());
    let mut net_names: Vec<String> = Vec::with_capacity(netlist.nets.len());
    let mut ids: Vec<NetId> = Vec::with_capacity(netlist.nets.len());
    for net in &netlist.nets {
        ids.push(circuit.add_net(&net.name, net.width).map_err(err)?);
        nets.push(net.width);
        net_names.push(net.name.clone());
    }
    for (i, net) in netlist.nets.iter().enumerate() {
        for alias in &net.aliases {
            circuit.add_alias(alias, ids[i]).map_err(err)?;
        }
    }
    for (i, net) in netlist.nets.iter().enumerate() {
        for label in &net.labels {
            let _ = circuit.add_alias(label, ids[i]);
        }
    }
    let mut drivers: Vec<u32> = Vec::new();
    let mut ops: Vec<Op> = Vec::new();
    // Nets computed from each net by splits and merges, which stay in the
    // simulator as derived nets: the order must follow them.
    let mut derived: Vec<Vec<u32>> = vec![Vec::new(); nets.len()];
    for part in netlist.parts {
        if matches!(part.kind, Some(PartKind::Split { .. } | PartKind::Merge { .. })) {
            let specs = part.component.pins();
            let net_of = |name: &str| part.pins.iter().find(|(p, _)| p == name).map(|&(_, n)| n as u32);
            for i in specs.iter().filter(|p| p.is_input()).filter_map(|p| net_of(&p.name)) {
                for o in specs.iter().filter(|p| p.is_output()).filter_map(|p| net_of(&p.name)) {
                    derived[i as usize].push(o);
                }
            }
        }
        let Some(kind) = part.kind.as_ref().and_then(op_kind) else {
            let pins = part.component.pins();
            let timeless = part.component.is_timeless();
            let sequential = part.component.is_sequential();
            let conns: Vec<(&str, NetId)> =
                part.pins.iter().map(|(pin, net)| (pin.as_str(), ids[*net])).collect();
            let id = circuit.add_part(&part.name, part.component, &conns).map_err(err)?;
            if let Some(delay) = part.delay {
                circuit.set_delay(id, delay);
            }
            // Sequential parts keep their delays: a pass of the block
            // for each of their changes would cost more than it saves.
            if timeless && !sequential {
                let mut op = Op {
                    kind: OpKind::Part(id),
                    inputs: Vec::new(),
                    outputs: Vec::new(),
                    widths: Vec::new(),
                    part: part.name.clone(),
                };
                for spec in &pins {
                    if let Some(&(_, net)) = part.pins.iter().find(|(p, _)| *p == spec.name) {
                        if spec.is_input() {
                            op.inputs.push(net as u32);
                        }
                        if spec.is_output() {
                            op.outputs.push(net as u32);
                            op.widths.push(spec.width);
                        }
                    }
                }
                ops.push(op);
            }
            continue;
        };
        let mut op =
            Op { kind, inputs: Vec::new(), outputs: Vec::new(), widths: Vec::new(), part: part.name.clone() };
        for spec in part.component.pins() {
            // An unwired pin gets a net of its own, as in the simulator.
            let net = match part.pins.iter().find(|(p, _)| *p == spec.name) {
                Some(&(_, net)) => net as u32,
                None => {
                    let name = format!("{}.{}", part.name, spec.name);
                    let id = circuit.add_net(&name, spec.width).map_err(err)?;
                    nets.push(spec.width);
                    net_names.push(name);
                    ids.push(id);
                    ids.len() as u32 - 1
                }
            };
            if spec.is_output() {
                drivers.push(net);
                op.outputs.push(drivers.len() as u32 - 1);
                op.widths.push(spec.width);
            } else {
                op.inputs.push(net);
            }
        }
        ops.push(op);
    }

    // Order the items: an edge from each item to the items reading its
    // outputs.
    let out_nets = |op: &Op| -> Vec<u32> {
        match op.kind {
            OpKind::Part(_) => op.outputs.clone(),
            _ => op.outputs.iter().map(|&d| drivers[d as usize]).collect(),
        }
    };
    let mut readers: Vec<Vec<u32>> = vec![Vec::new(); nets.len()];
    for (i, op) in ops.iter().enumerate() {
        for &net in &op.inputs {
            readers[net as usize].push(i as u32);
        }
    }
    derived.resize(nets.len(), Vec::new());
    let adjacency: Vec<Vec<u32>> = ops
        .iter()
        .map(|op| {
            let mut out: Vec<u32> = Vec::new();
            let mut seen = std::collections::HashSet::new();
            let mut stack = out_nets(op);
            while let Some(n) = stack.pop() {
                if seen.insert(n) {
                    out.extend(&readers[n as usize]);
                    stack.extend(&derived[n as usize]);
                }
            }
            out.sort_unstable();
            out.dedup();
            out
        })
        .collect();
    let mut sccs = strongly_connected_components(&adjacency);
    sccs.reverse();
    let mut warnings = Vec::new();
    let groups: Vec<Group> = sccs
        .into_iter()
        .map(|scc| {
            let looped = scc.len() > 1 || adjacency[scc[0] as usize].contains(&scc[0]);
            if looped {
                let mut names: Vec<&str> = scc.iter().map(|&i| ops[i as usize].part.as_str()).collect();
                names.sort_unstable();
                warnings.push(format!("combinational loop, computed until it settles: {}", names.join(", ")));
            }
            Group { ops: scc.iter().map(|&i| ops[i as usize].clone()).collect(), looped }
        })
        .collect();
    Ok(Plan { name: netlist.name, nets, net_names, drivers, groups, circuit, ids, warnings, plugins })
}

impl Plan {
    /// The block's layout: its drivers' nets and its items.
    pub fn layout(&self) -> BlockLayout {
        BlockLayout {
            drivers: self.drivers.iter().map(|&n| self.ids[n as usize]).collect(),
            items: self
                .groups
                .iter()
                .flat_map(|g| g.ops.iter())
                .map(|o| match o.kind {
                    OpKind::Part(id) => BlockItem::Part(id),
                    _ => BlockItem::Gate(o.inputs.iter().map(|&n| self.ids[n as usize]).collect()),
                })
                .collect(),
        }
    }

    /// A simulator running this plan with `block` as its gates.
    pub fn simulator_with(self, block: Box<dyn Block>, config: SimConfig) -> Simulator {
        let layout = self.layout();
        Simulator::with_block(self.circuit, config, block, layout)
    }

    /// A simulator running this plan with its gates interpreted.
    pub fn simulator(self) -> Simulator {
        let block = self.interpreter();
        self.simulator_with(Box::new(block), SimConfig::default())
    }

    /// The block that runs this plan's gates directly.
    fn interpreter(&self) -> Interpreter {
        Interpreter {
            ops: self.groups.iter().flat_map(|g| g.ops.iter().cloned()).collect(),
            segments: self.segments(),
        }
    }
}

/// Times a looped group is computed before giving up on it settling.
pub const LOOP_LIMIT: u32 = 1000;

/// Runs a plan's block directly: the reference for generated code.
pub struct Interpreter {
    ops: Vec<Op>,
    segments: Vec<Segment>,
}

/// A run of the block's items scanned together: consecutive groups that
/// are not loops, or one loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment {
    pub start: usize,
    pub end: usize,
    pub looped: bool,
}

impl Plan {
    /// The block's items as segments, in order.
    pub fn segments(&self) -> Vec<Segment> {
        let mut out: Vec<Segment> = Vec::new();
        let mut start = 0;
        for g in &self.groups {
            let end = start + g.ops.len();
            match out.last_mut() {
                Some(last) if !g.looped && !last.looped => last.end = end,
                _ => out.push(Segment { start, end, looped: g.looped }),
            }
            start = end;
        }
        out
    }
}

impl Block for Interpreter {
    fn settle(&mut self, state: &mut Gates<'_>) {
        for seg in &self.segments {
            for _ in 0..LOOP_LIMIT {
                let mut ran = false;
                let mut from = seg.start;
                while let Some(item) = state.next_dirty(from, seg.end) {
                    run(item, &self.ops[item], state);
                    ran = true;
                    from = item + 1;
                }
                if !seg.looped || !ran {
                    break;
                }
            }
        }
    }
}

/// How a gate kind combines its inputs, and whether it inverts.
pub(crate) fn combine(g: GateOp) -> (Combine, bool) {
    match g {
        GateOp::And => (Combine::And, false),
        GateOp::Or => (Combine::Or, false),
        GateOp::Xor => (Combine::Xor, false),
        GateOp::Nand => (Combine::And, true),
        GateOp::Nor => (Combine::Or, true),
        GateOp::Xnor => (Combine::Xor, true),
    }
}

/// Computes item `item`, `op`.
pub fn run(item: usize, op: &Op, state: &mut Gates<'_>) {
    if let OpKind::Part(_) = op.kind {
        return state.part(item);
    }
    let out = op.outputs[0] as usize;
    let w = op.widths[0];
    let v = match &op.kind {
        OpKind::Gate(g) => {
            let (c, invert) = combine(*g);
            ops::gate(state, c, invert, &op.inputs, w)
        }
        OpKind::Not => ops::not(state, op.inputs[0]),
        OpKind::Buffer => ops::buffer(state, op.inputs[0], w),
        OpKind::TriState => ops::tri_state(state, op.inputs[0], op.inputs[1], w),
        OpKind::Mux => {
            let (data, select) = op.inputs.split_at(op.inputs.len() - 1);
            ops::mux(state, data, select[0], w)
        }
        OpKind::Split(fields) => {
            let mut lo = 0;
            for (i, &fw) in fields.iter().enumerate() {
                let v = ops::field(state, op.inputs[0], lo, fw);
                state.drive(op.outputs[i] as usize, v);
                lo += fw;
            }
            return;
        }
        OpKind::Merge(_) => ops::merge(state, &op.inputs, w),
        OpKind::Part(_) => unreachable!(),
    };
    state.drive(out, v);
}

pub use emit::{emit_crate, emit_gates};
pub use program::Mode;
pub use verify::{Mismatch, Needs, Verified, needs, verify};

#[cfg(test)]
mod tests;
