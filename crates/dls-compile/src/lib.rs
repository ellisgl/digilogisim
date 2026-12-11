//! The circuit compiler: a flattened circuit becomes a [`Machine`] whose
//! gates are computed in order, inputs before outputs, with no delay, and
//! whose other parts run as they do in the interactive simulator.
//!
//! [`plan`] sorts the gates and lays out the nets; [`Interpreter`] runs
//! the sorted gates directly, and the code generator writes them out as
//! Rust.

use dls_core::analysis::strongly_connected_components;
use dls_core::{Harness, Logic, PinDir, Strength, Value};
use dls_format::{Netlist, PartKind};
use dls_parts::GateOp;
use dls_runtime::{Block, Layout, Machine, State};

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
}

/// One gate: its inputs (nets) and outputs (the block's drivers).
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
    /// The width of each net; nets for unwired pins come after the
    /// netlist's own.
    pub nets: Vec<u32>,
    pub net_names: Vec<String>,
    /// The gates' drivers: the net each drives.
    pub drivers: Vec<u32>,
    /// The gates, in order.
    pub groups: Vec<Group>,
    /// The library parts, run through harnesses.
    pub parts: Vec<(String, Harness, Vec<Option<u32>>)>,
    pub warnings: Vec<String>,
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
        PartKind::Split { fields } => OpKind::Split(fields.clone()),
        PartKind::Merge { fields } => OpKind::Merge(fields.clone()),
        _ => return None,
    })
}

/// Sorts a netlist's gates and lays out its nets and parts.
pub fn plan(netlist: Netlist) -> Result<Plan, String> {
    let mut nets: Vec<u32> = netlist.nets.iter().map(|n| n.width).collect();
    let mut net_names: Vec<String> = netlist.nets.iter().map(|n| n.name.clone()).collect();
    let mut drivers: Vec<u32> = Vec::new();
    let mut ops: Vec<Op> = Vec::new();
    let mut parts = Vec::new();
    for part in netlist.parts {
        let specs = part.component.pins();
        if specs.iter().any(|p| p.dir == PinDir::Pass) {
            return Err(format!(
                "{}: switch contacts and bus taps (packaged bus chips) cannot be compiled yet",
                part.name
            ));
        }
        // Every pin gets a net, as in the simulator: an unwired one, its own.
        let pin_nets: Vec<u32> = specs
            .iter()
            .map(|spec| match part.pins.iter().find(|(p, _)| *p == spec.name) {
                Some(&(_, net)) => net as u32,
                None => {
                    nets.push(spec.width);
                    net_names.push(format!("{}.{}", part.name, spec.name));
                    nets.len() as u32 - 1
                }
            })
            .collect();
        match part.kind.as_ref().and_then(op_kind) {
            Some(kind) => {
                let mut op =
                    Op { kind, inputs: Vec::new(), outputs: Vec::new(), widths: Vec::new(), part: part.name };
                for (spec, &net) in specs.iter().zip(&pin_nets) {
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
            None => {
                let mut harness = Harness::new(part.component);
                if let Some(delay) = part.delay {
                    harness = harness.with_delay(delay);
                }
                parts.push((part.name, harness, pin_nets.into_iter().map(Some).collect()));
            }
        }
    }

    // Order the gates: an edge from each gate to the gates reading its
    // outputs.
    let mut readers: Vec<Vec<u32>> = vec![Vec::new(); nets.len()];
    for (i, op) in ops.iter().enumerate() {
        for &net in &op.inputs {
            readers[net as usize].push(i as u32);
        }
    }
    let adjacency: Vec<Vec<u32>> = ops
        .iter()
        .map(|op| {
            let mut out: Vec<u32> = op
                .outputs
                .iter()
                .flat_map(|&d| readers[drivers[d as usize] as usize].iter().copied())
                .collect();
            out.sort_unstable();
            out.dedup();
            out
        })
        .collect();
    let mut sccs = strongly_connected_components(&adjacency);
    sccs.reverse();
    let mut warnings = Vec::new();
    let groups = sccs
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
    Ok(Plan { name: netlist.name, nets, net_names, drivers, groups, parts, warnings })
}

impl Plan {
    /// A machine running this plan with `block` as its gates.
    pub fn machine_with(self, block: Box<dyn Block>) -> Machine {
        let gate_inputs = self.groups.iter().flat_map(|g| g.ops.iter().map(|o| o.inputs.clone())).collect();
        let layout = Layout {
            nets: self.nets,
            block_drivers: self.drivers.iter().map(|&n| (n, Strength::Strong)).collect(),
            parts: self.parts,
            gate_inputs,
        };
        Machine::new(layout, block)
    }

    /// A machine running this plan with its gates interpreted.
    pub fn machine(self) -> Machine {
        let block = Interpreter { groups: self.groups.clone() };
        self.machine_with(Box::new(block))
    }
}

/// Times a looped group is computed before giving up on it settling.
pub const LOOP_LIMIT: u32 = 1000;

/// Runs a plan's gates directly: the reference for generated code.
pub struct Interpreter {
    groups: Vec<Group>,
}

impl Block for Interpreter {
    fn settle(&mut self, state: &mut State) {
        let mut first = 0;
        for group in &self.groups {
            for _ in 0..LOOP_LIMIT {
                let mut ran = false;
                for (i, op) in group.ops.iter().enumerate() {
                    if state.take_dirty(first + i) {
                        run(op, state);
                        ran = true;
                    }
                }
                if !group.looped || !ran {
                    break;
                }
            }
            first += group.ops.len();
        }
    }
}

/// Computes one gate. Returns true if an output net changed.
pub fn run(op: &Op, state: &mut State) -> bool {
    let input = |i: usize| state.net(op.inputs[i] as usize);
    match &op.kind {
        OpKind::Gate(g) => {
            let mut acc = input(0).clone();
            for i in 1..op.inputs.len() {
                let v = input(i);
                match g {
                    GateOp::And | GateOp::Nand => acc.and_assign(v),
                    GateOp::Or | GateOp::Nor => acc.or_assign(v),
                    GateOp::Xor | GateOp::Xnor => acc.xor_assign(v),
                }
            }
            if matches!(g, GateOp::Nand | GateOp::Nor | GateOp::Xnor) {
                acc = acc.not();
            } else if op.inputs.len() == 1 {
                acc.and_assign(&Value::ones(op.widths[0]));
            }
            state.drive(op.outputs[0] as usize, acc)
        }
        OpKind::Not => {
            let v = input(0).not();
            state.drive(op.outputs[0] as usize, v)
        }
        OpKind::Buffer => {
            let mut v = input(0).clone();
            v.and_assign(&Value::ones(op.widths[0]));
            state.drive(op.outputs[0] as usize, v)
        }
        OpKind::TriState => {
            let w = op.widths[0];
            let v = match input(1).get(0) {
                Logic::One => {
                    let mut v = input(0).clone();
                    v.and_assign(&Value::ones(w));
                    v
                }
                Logic::Zero => Value::z(w),
                _ => Value::x(w),
            };
            state.drive(op.outputs[0] as usize, v)
        }
        OpKind::Mux => {
            let n = op.inputs.len() - 1;
            let w = op.widths[0];
            let v = match input(n).to_u64() {
                Some(sel) => {
                    let mut v = input(sel as usize).clone();
                    v.and_assign(&Value::ones(w));
                    v
                }
                None => Value::x(w),
            };
            state.drive(op.outputs[0] as usize, v)
        }
        OpKind::Split(fields) => {
            let src = input(0).clone();
            let mut changed = false;
            let mut lo = 0;
            for (i, &w) in fields.iter().enumerate() {
                let v = src.slice(lo, w);
                changed |= state.drive(op.outputs[i] as usize, v);
                lo += w;
            }
            changed
        }
        OpKind::Merge(fields) => {
            let mut out = Value::zero(op.widths[0]);
            let mut lo = 0;
            for (i, &w) in fields.iter().enumerate() {
                out.splice(lo, input(i));
                lo += w;
            }
            state.drive(op.outputs[0] as usize, out)
        }
    }
}

#[cfg(test)]
mod tests;
