//! Compiled gates inside the simulator.
//!
//! A circuit's plain gates can leave the event queue: a [`Block`] computes
//! them all, in an order that puts each gate after the gates feeding it,
//! with no delay. The simulator runs the block once a delta cycle, after
//! the nets have changed and before the parts they wake are evaluated.
//! The block drives its outputs through its own drivers, so its nets
//! resolve, wake parts and show contention as any other.

use super::*;

/// Compiled gates: generated code, or an interpreter.
pub trait Block {
    /// Computes the gates whose inputs changed ([`Gates::take_dirty`]),
    /// driving their outputs through [`Gates::drive`], each gate after
    /// the gates that feed it.
    fn settle(&mut self, gates: &mut Gates<'_>);
}

/// Where a block's gates connect.
pub struct BlockLayout {
    /// The net each of the block's drivers drives: driver `i` is the
    /// block's `i`.
    pub drivers: Vec<NetId>,
    /// For each gate, in the block's order, the nets it reads.
    pub gate_inputs: Vec<Vec<NetId>>,
}

/// The simulator's record of its block.
pub(super) struct BlockData {
    pub(super) first_driver: u32,
    /// Gates reading each net: ranges into `gate_list`.
    pub(super) net_gates: Vec<(u32, u32)>,
    pub(super) gate_list: Vec<u32>,
    pub(super) dirty: Vec<bool>,
    /// A gate is dirty: the block must run.
    pub(super) pending: bool,
    /// Watched nets the block changed, to report.
    pub(super) changed: Vec<u32>,
}

pub(super) struct BlockSlot {
    pub(super) code: Box<dyn Block>,
    pub(super) data: BlockData,
}

impl BlockData {
    pub(super) fn new(layout: &BlockLayout, first_driver: u32, net_count: usize) -> BlockData {
        let pairs: Vec<(u32, u32)> = layout
            .gate_inputs
            .iter()
            .enumerate()
            .flat_map(|(g, nets)| nets.iter().map(move |n| (n.0, g as u32)))
            .collect();
        let (net_gates, gate_list) = group_by_net(net_count, &pairs);
        BlockData {
            first_driver,
            net_gates,
            gate_list,
            dirty: vec![true; layout.gate_inputs.len()],
            pending: true,
            changed: Vec::new(),
        }
    }

    /// Marks the gates reading net `n`.
    #[inline]
    pub(super) fn touch(&mut self, n: usize) {
        let (g0, g1) = self.net_gates[n];
        for &g in &self.gate_list[g0 as usize..g1 as usize] {
            self.dirty[g as usize] = true;
            self.pending = true;
        }
    }
}

/// What a block sees while it runs: the nets, and its drivers.
pub struct Gates<'a> {
    pub(super) sim: &'a mut Simulator,
    pub(super) data: &'a mut BlockData,
}

impl Gates<'_> {
    /// What net `net` carries.
    #[inline]
    pub fn net(&self, net: usize) -> &Value {
        &self.sim.nets[net].value
    }

    /// True if gate `gate`'s inputs changed since it last ran; clears it.
    #[inline]
    pub fn take_dirty(&mut self, gate: usize) -> bool {
        std::mem::replace(&mut self.data.dirty[gate], false)
    }

    /// Drives `value` on the block's driver `driver` now. Returns true if
    /// its net changed.
    pub fn drive(&mut self, driver: usize, value: Value) -> bool {
        let sim = &mut *self.sim;
        let d = &mut sim.sched.drivers[self.data.first_driver as usize + driver];
        if d.value == value {
            return false;
        }
        d.scheduled = value.clone();
        d.value = value;
        let n = d.net as usize;
        let (value, contention) = sim.resolve(n);
        if contention != sim.nets[n].in_contention {
            let now = sim.sched.now;
            sim.contention_changed(n, contention, now);
        }
        if value == sim.nets[n].value {
            return false;
        }
        sim.nets[n].value = value;
        self.changed(n);
        // Nets derived from this one follow it now.
        let (d0, d1) = self.sim.nets[n].derived;
        if d0 == d1 {
            return true;
        }
        let mut i = 0;
        let mut stack = vec![n as u32];
        while i < stack.len() {
            let (d0, d1) = self.sim.nets[stack[i] as usize].derived;
            i += 1;
            for j in d0..d1 {
                let dn = self.sim.net_derived[j as usize] as usize;
                let v = self.sim.derive(dn);
                if v != self.sim.nets[dn].value {
                    self.sim.nets[dn].value = v;
                    self.changed(dn);
                    stack.push(dn as u32);
                }
            }
        }
        true
    }

    /// Net `n` has a new value: wake its readers.
    fn changed(&mut self, n: usize) {
        let sim = &mut *self.sim;
        sim.stats.net_changes += 1;
        if sim.nets[n].watched {
            self.data.changed.push(n as u32);
        }
        let (r0, r1) = sim.nets[n].readers;
        for i in r0..r1 {
            let reader = sim.net_readers[i as usize];
            sim.queue_eval(reader);
        }
        self.data.touch(n);
    }
}

/// What each kind of gate computes, matching the simulator's gate parts
/// bit for bit: for generated code and the interpreter alike.
pub mod ops {
    use super::Gates;
    use crate::{Logic, Value};

    /// How a gate combines its inputs.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Combine {
        And,
        Or,
        Xor,
    }

    /// AND / OR / XOR of the inputs, inverted with `invert`. One input
    /// that is not inverted is a buffer: `Z` becomes `X`.
    #[inline]
    pub fn gate(s: &Gates<'_>, combine: Combine, invert: bool, inputs: &[u32], width: u32) -> Value {
        let mut acc = s.net(inputs[0] as usize).clone();
        for &n in &inputs[1..] {
            let v = s.net(n as usize);
            match combine {
                Combine::And => acc.and_assign(v),
                Combine::Or => acc.or_assign(v),
                Combine::Xor => acc.xor_assign(v),
            }
        }
        if invert {
            acc.not()
        } else {
            if inputs.len() == 1 {
                acc.and_assign(&Value::ones(width));
            }
            acc
        }
    }

    #[inline]
    pub fn not(s: &Gates<'_>, input: u32) -> Value {
        s.net(input as usize).not()
    }

    /// `Z` and `X` become `X`.
    #[inline]
    pub fn buffer(s: &Gates<'_>, input: u32, width: u32) -> Value {
        let mut v = s.net(input as usize).clone();
        v.and_assign(&Value::ones(width));
        v
    }

    /// `input` while `enable` is 1, `Z` while it is 0, `X` otherwise.
    #[inline]
    pub fn tri_state(s: &Gates<'_>, input: u32, enable: u32, width: u32) -> Value {
        match s.net(enable as usize).get(0) {
            Logic::One => buffer(s, input, width),
            Logic::Zero => Value::z(width),
            _ => Value::x(width),
        }
    }

    /// The input `select` picks; `X` for an unknown select.
    #[inline]
    pub fn mux(s: &Gates<'_>, inputs: &[u32], select: u32, width: u32) -> Value {
        match s.net(select as usize).to_u64() {
            Some(i) => buffer(s, inputs[i as usize], width),
            None => Value::x(width),
        }
    }

    /// Bits `lo .. lo + width` of `input`.
    #[inline]
    pub fn field(s: &Gates<'_>, input: u32, lo: u32, width: u32) -> Value {
        s.net(input as usize).slice(lo, width)
    }

    /// The inputs side by side, the first least significant.
    #[inline]
    pub fn merge(s: &Gates<'_>, inputs: &[u32], width: u32) -> Value {
        let mut out = Value::zero(width);
        let mut lo = 0;
        for &n in inputs {
            let v = s.net(n as usize);
            out.splice(lo, v);
            lo += v.width();
        }
        out
    }
}
