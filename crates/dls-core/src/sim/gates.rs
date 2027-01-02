//! Compiled gates and parts inside the simulator.
//!
//! A circuit's plain gates, and its combinational parts that need no
//! timers ([`crate::Component::is_timeless`]), can leave the event queue:
//! a [`Block`] computes them all, in an order that puts each after the
//! items feeding it, with no delay. Gates drive their outputs through the
//! block's own drivers and parts through their own, so the nets resolve,
//! wake parts and show contention as any other.
//!
//! The simulator runs the block once a delta cycle, after the parts woken
//! in it have been evaluated, and then evaluates the parts the block
//! woke. So a part clocked by an edge reads its inputs as they were
//! before the block reacted to the same edge, as if the block's items took
//! a moment: a processor reading memory as its clock falls still sees the
//! data, though the falling clock turns the memory's output off through
//! the block.

use super::*;

/// Compiled gates: generated code, or an interpreter. Like the parts, they
/// go with the simulator when another thread takes it over.
pub trait Block: Send {
    /// Computes the items whose inputs changed ([`Gates::take_dirty`] or
    /// [`Gates::next_dirty`]), gates driving their outputs through
    /// [`Gates::drive`] and parts computed with [`Gates::part`], each
    /// after the items that feed it.
    fn settle(&mut self, gates: &mut Gates<'_>);
}

/// Where a block's gates connect, and which parts it computes.
pub struct BlockLayout {
    /// The net each of the block's gate drivers drives: driver `i` is the
    /// block's `i`.
    pub drivers: Vec<NetId>,
    /// The block's items, in its order.
    pub items: Vec<BlockItem>,
}

/// One thing a block computes.
pub enum BlockItem {
    /// A gate, with the nets it reads.
    Gate(Vec<NetId>),
    /// A combinational part of the circuit.
    Part(PartId),
}

/// The simulator's record of its block.
pub(super) struct BlockData {
    pub(super) first_driver: u32,
    /// For each item: its part, or `NONE` for a gate.
    item_part: Vec<u32>,
    /// Nets to update, while a drive updates derived nets.
    scratch: Vec<u32>,
    /// A part's drives while it is computed.
    captured: Vec<(u32, Value)>,
    /// Gates reading each net: ranges into `gate_list`.
    pub(super) net_gates: Vec<(u32, u32)>,
    pub(super) gate_list: Vec<u32>,
    /// One bit an item: its inputs changed since it last ran.
    dirty: Vec<u64>,
    /// A gate is dirty: the block must run.
    pub(super) pending: bool,
    /// The item the block took last ([`Gates::take_dirty`]).
    pub(super) cursor: usize,
    /// An item at or before the cursor was marked: the block must run
    /// again.
    pub(super) rerun: bool,
    /// Watched nets the block changed, to report.
    pub(super) changed: Vec<u32>,
}

/// What changes in [`BlockData`] as the simulation runs, for a
/// [`Snapshot`].
#[derive(Clone)]
pub(super) struct BlockState {
    dirty: Vec<u64>,
    pending: bool,
    cursor: usize,
    rerun: bool,
}

impl BlockData {
    pub(super) fn state(&self) -> BlockState {
        BlockState {
            dirty: self.dirty.clone(),
            pending: self.pending,
            cursor: self.cursor,
            rerun: self.rerun,
        }
    }

    pub(super) fn set_state(&mut self, state: &BlockState) {
        self.dirty.clone_from(&state.dirty);
        self.pending = state.pending;
        self.cursor = state.cursor;
        self.rerun = state.rerun;
        self.changed.clear();
    }
}

pub(super) struct BlockSlot {
    pub(super) code: Box<dyn Block>,
    pub(super) data: BlockData,
}

impl BlockData {
    pub(super) fn new(layout: &BlockLayout, first_driver: u32, net_count: usize) -> BlockData {
        let mut pairs: Vec<(u32, u32)> = Vec::new();
        let mut item_part = Vec::with_capacity(layout.items.len());
        for (i, item) in layout.items.iter().enumerate() {
            match item {
                BlockItem::Gate(nets) => {
                    pairs.extend(nets.iter().map(|n| (n.0, i as u32)));
                    item_part.push(NONE);
                }
                // Parts are marked when the simulator would queue them.
                BlockItem::Part(part) => item_part.push(part.0),
            }
        }
        let (net_gates, gate_list) = group_by_net(net_count, &pairs);
        BlockData {
            first_driver,
            item_part,
            captured: Vec::new(),
            net_gates,
            gate_list,
            dirty: {
                let n = layout.items.len();
                let mut bits = vec![!0u64; n.div_ceil(64)];
                if !n.is_multiple_of(64) {
                    *bits.last_mut().unwrap() = (1 << (n % 64)) - 1;
                }
                bits
            },
            scratch: Vec::new(),
            pending: true,
            cursor: 0,
            rerun: false,
            changed: Vec::new(),
        }
    }

    /// Marks item `item` to run.
    #[inline]
    pub(super) fn mark(&mut self, item: usize) {
        self.dirty[item / 64] |= 1 << (item % 64);
        self.pending = true;
        self.rerun |= item <= self.cursor;
    }

    /// Marks the gates reading net `n`.
    #[inline]
    pub(super) fn touch(&mut self, n: usize) {
        let (g0, g1) = self.net_gates[n];
        for &g in &self.gate_list[g0 as usize..g1 as usize] {
            self.dirty[g as usize / 64] |= 1 << (g % 64);
            self.pending = true;
            self.rerun |= g as usize <= self.cursor;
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

    /// True if item `item`'s inputs changed since it last ran; clears it.
    #[inline]
    pub fn take_dirty(&mut self, item: usize) -> bool {
        self.data.cursor = item;
        let (w, bit) = (&mut self.data.dirty[item / 64], 1 << (item % 64));
        let was = *w & bit != 0;
        *w &= !bit;
        was
    }

    /// The first item from `from` up to (not including) `to` whose inputs
    /// changed, which it clears, as [`Gates::take_dirty`].
    #[inline]
    pub fn next_dirty(&mut self, from: usize, to: usize) -> Option<usize> {
        let dirty = &mut self.data.dirty;
        let mut w = from / 64;
        let mut bits = dirty.get(w)? & (!0u64 << (from % 64));
        loop {
            if bits != 0 {
                let item = w * 64 + bits.trailing_zeros() as usize;
                if item >= to {
                    return None;
                }
                dirty[w] &= !(1 << (item % 64));
                self.data.cursor = item;
                return Some(item);
            }
            w += 1;
            if w * 64 >= to {
                return None;
            }
            bits = dirty[w];
        }
    }

    /// Drives `value` on the block's driver `driver` now. Returns true if
    /// its net changed.
    #[inline]
    pub fn drive(&mut self, driver: usize, value: Value) -> bool {
        self.drive_driver(self.data.first_driver + driver as u32, value)
    }

    /// Computes item `item`, a part.
    pub fn part(&mut self, item: usize) {
        let mut out = std::mem::take(&mut self.data.captured);
        self.sim.call_part_into(self.data.item_part[item], &mut out, false);
        for (driver, value) in out.drain(..) {
            self.drive_driver(driver, value);
        }
        self.data.captured = out;
    }

    /// Drives `value` on the simulator's driver `driver` now.
    fn drive_driver(&mut self, driver: u32, value: Value) -> bool {
        let sim = &mut *self.sim;
        let d = &mut sim.sched.drivers[driver as usize];
        if d.value == value {
            return false;
        }
        // Cancels any change still waiting in the queue.
        d.generation = d.generation.wrapping_add(1);
        d.scheduled = value.clone();
        let n = d.net as usize;
        let net = &sim.nets[n];
        if net.drivers.1 - net.drivers.0 == 1
            && d.strength == Strength::Strong
            && value.width() == net.value.width()
            && d.lo == 0
        {
            // The only driver, of all of the net from its first bit (not a
            // net joined with others in another order): the net takes its
            // value.
            debug_assert_eq!(d.tally, NONE, "a net with one driver keeps no tally");
            d.value = value.clone();
            sim.nets[n].value = value;
            sim.sched.touched[n] = sim.stamp;
        } else {
            sim.sched.set_value(driver as usize, value);
            let (value, contention) = sim.resolve(n);
            let now = sim.sched.now;
            sim.note_contention(n, contention, now);
            if value == sim.nets[n].value {
                return false;
            }
            sim.nets[n].value = value;
            sim.sched.touched[n] = sim.stamp;
        }
        self.changed(n);
        // Nets derived from this one follow it now.
        let (d0, d1) = self.sim.nets[n].derived;
        if d0 == d1 {
            return true;
        }
        let mut i = 0;
        let mut stack = std::mem::take(&mut self.data.scratch);
        stack.clear();
        stack.push(n as u32);
        while i < stack.len() {
            let (d0, d1) = self.sim.nets[stack[i] as usize].derived;
            i += 1;
            for j in d0..d1 {
                let dn = self.sim.net_derived[j as usize] as usize;
                let v = self.sim.derive(dn);
                if v != self.sim.nets[dn].value {
                    self.sim.nets[dn].value = v;
                    self.sim.sched.touched[dn] = self.sim.stamp;
                    self.changed(dn);
                    stack.push(dn as u32);
                }
            }
        }
        self.data.scratch = stack;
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
            let item = sim.parts[reader as usize].block_item;
            if item == NONE {
                sim.queue_reader(reader, n as u32);
            } else {
                self.data.mark(item as usize);
            }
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
