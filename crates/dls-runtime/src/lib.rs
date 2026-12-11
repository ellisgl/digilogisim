//! The run-time of compiled circuits.
//!
//! A compiled circuit is a [`Machine`]: the nets, a [`Block`] of
//! generated code that computes the gates, and the library's parts, run
//! through [`Harness`]es. Gates take no time: after anything changes, the
//! block computes every gate again in order, inputs before outputs. Parts
//! keep their own delays and wake-ups, so the machine steps from one of
//! their events to the next.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use dls_core::{Harness, HarnessEvent, Strength, Time, Value};

pub mod ops;

/// The nets of a compiled circuit, and the drivers on them.
pub struct State {
    nets: Vec<Value>,
    /// What each driver drives.
    drivers: Vec<Value>,
    driver_net: Vec<u32>,
    driver_weak: Vec<bool>,
    /// The drivers of each net, when it has more than one.
    net_drivers: Vec<Vec<u32>>,
    /// Nets changed since the parts last looked.
    changed: Vec<u32>,
    is_changed: Vec<bool>,
    /// The gates reading each net, by their place in the block's order.
    net_gates: Vec<Vec<u32>>,
    /// Gates whose inputs changed since they last ran.
    dirty: Vec<bool>,
}

impl State {
    /// What net `net` carries.
    #[inline]
    pub fn net(&self, net: usize) -> &Value {
        &self.nets[net]
    }

    /// True if gate `gate`'s inputs changed since it last ran; clears it.
    #[inline]
    pub fn take_dirty(&mut self, gate: usize) -> bool {
        std::mem::replace(&mut self.dirty[gate], false)
    }

    /// Sets what driver `driver` drives, and its net with it. Returns
    /// true if the net changed.
    #[inline]
    pub fn drive(&mut self, driver: usize, value: Value) -> bool {
        if self.drivers[driver] == value {
            return false;
        }
        self.drivers[driver] = value;
        let net = self.driver_net[driver] as usize;
        let resolved =
            if self.net_drivers[net].is_empty() { self.drivers[driver].clone() } else { self.resolve(net) };
        if resolved == self.nets[net] {
            return false;
        }
        self.nets[net] = resolved;
        for &g in &self.net_gates[net] {
            self.dirty[g as usize] = true;
        }
        if !self.is_changed[net] {
            self.is_changed[net] = true;
            self.changed.push(net as u32);
        }
        true
    }

    fn resolve(&self, net: usize) -> Value {
        let width = self.nets[net].width();
        let mut strong: Option<Value> = None;
        let mut weak: Option<Value> = None;
        for &d in &self.net_drivers[net] {
            let acc = if self.driver_weak[d as usize] { &mut weak } else { &mut strong };
            match acc {
                None => *acc = Some(self.drivers[d as usize].clone()),
                Some(v) => {
                    v.resolve_assign(&self.drivers[d as usize]);
                }
            }
        }
        let mut value = strong.unwrap_or_else(|| Value::z(width));
        if let Some(w) = weak
            && value.has_z()
        {
            value.fill_z_from(&w);
        }
        value
    }
}

/// The gates of a compiled circuit: generated code, or an interpreter.
pub trait Block {
    /// Computes the gates whose inputs changed ([`State::take_dirty`]),
    /// driving their outputs through [`State::drive`], in an order that
    /// puts each gate after the gates that feed it. Returns once the
    /// gates are settled.
    fn settle(&mut self, state: &mut State);
}

/// A library part in a compiled circuit.
struct Part {
    name: String,
    harness: Harness,
    /// The net of each pin, if it is wired.
    nets: Vec<Option<u32>>,
    /// The driver of each pin the part drives (the strong one for a pass
    /// pin; the weak twin is the next).
    drivers: Vec<Option<u32>>,
    /// When the part's next event is due, as last queued.
    queued: Option<Time>,
}

/// Where the pins of a part read from: (part, pin, wakes the part).
type Reader = (u32, u32, bool);

/// Counts of what a machine has done, to see where its time goes.
#[derive(Clone, Copy, Debug, Default)]
pub struct MachineStats {
    /// Times with something to do.
    pub steps: u64,
    /// Runs of the gate block.
    pub block_runs: u64,
    /// Part evaluations (wake-ups included).
    pub part_evals: u64,
    /// Part events applied.
    pub events: u64,
}

/// A compiled circuit, ready to run.
pub struct Machine {
    pub stats: MachineStats,
    state: State,
    block: Box<dyn Block>,
    parts: Vec<Part>,
    /// For each net, the part pins reading it.
    readers: Vec<Vec<Reader>>,
    queue: BinaryHeap<Reverse<(Time, u32)>>,
    now: Time,
    events: Vec<HarnessEvent>,
    to_run: Vec<u32>,
    run_mark: Vec<bool>,
}

/// How a compiled circuit is put together.
pub struct Layout {
    /// The width of each net.
    pub nets: Vec<u32>,
    /// The block's drivers: the net each drives, and how strongly. Driver
    /// `i` of the block is driver `i` of the machine.
    pub block_drivers: Vec<(u32, Strength)>,
    /// The library parts: name, part, and the net of each pin.
    pub parts: Vec<(String, Harness, Vec<Option<u32>>)>,
    /// How many gates the block has, and the nets each reads.
    pub gate_inputs: Vec<Vec<u32>>,
}

impl Machine {
    /// Builds the machine and initializes it at time 0.
    pub fn new(layout: Layout, block: Box<dyn Block>) -> Machine {
        let Layout { nets: widths, block_drivers, parts: part_list, gate_inputs } = layout;
        let mut drivers = Vec::new();
        let mut driver_net = Vec::new();
        let mut driver_weak = Vec::new();
        let mut add = |net: u32, value: Value, weak: bool| {
            drivers.push(value);
            driver_net.push(net);
            driver_weak.push(weak);
            drivers.len() as u32 - 1
        };
        for &(net, strength) in &block_drivers {
            let w = widths[net as usize];
            let weak = strength == Strength::Weak;
            add(net, if weak { Value::z(w) } else { Value::x(w) }, weak);
        }
        let mut readers: Vec<Vec<Reader>> = vec![Vec::new(); widths.len()];
        let mut parts = Vec::with_capacity(part_list.len());
        for (pi, (name, harness, nets)) in part_list.into_iter().enumerate() {
            let mut pin_drivers = Vec::with_capacity(nets.len());
            for (pin, (spec, net)) in harness.pins().iter().zip(&nets).enumerate() {
                let Some(net) = *net else {
                    pin_drivers.push(None);
                    continue;
                };
                if spec.is_input() {
                    readers[net as usize].push((pi as u32, pin as u32, !spec.sampled));
                }
                pin_drivers.push(if spec.dir == dls_core::PinDir::Pass {
                    let strong = add(net, Value::z(spec.width), false);
                    add(net, Value::z(spec.width), true);
                    Some(strong)
                } else if spec.is_output() {
                    let weak = spec.strength == Strength::Weak;
                    Some(add(net, if weak { Value::z(spec.width) } else { Value::x(spec.width) }, weak))
                } else {
                    None
                });
            }
            parts.push(Part { name, harness, nets, drivers: pin_drivers, queued: None });
        }
        let mut net_drivers: Vec<Vec<u32>> = vec![Vec::new(); widths.len()];
        for (d, &net) in driver_net.iter().enumerate() {
            net_drivers[net as usize].push(d as u32);
        }
        // A net with one driver takes its value straight from it.
        for list in &mut net_drivers {
            if list.len() == 1 && !driver_weak[list[0] as usize] {
                list.clear();
            }
        }
        let n = widths.len();
        let mut state = State {
            nets: widths.iter().map(|&w| Value::z(w)).collect(),
            drivers,
            driver_net,
            driver_weak,
            net_drivers,
            changed: Vec::new(),
            is_changed: vec![false; n],
            net_gates: vec![Vec::new(); n],
            // Every gate runs once to start.
            dirty: vec![true; gate_inputs.len()],
        };
        for (g, inputs) in gate_inputs.iter().enumerate() {
            for &net in inputs {
                state.net_gates[net as usize].push(g as u32);
            }
        }
        // Starting values: each net from its drivers.
        for (d, &net) in state.driver_net.iter().enumerate() {
            if state.net_drivers[net as usize].is_empty() {
                state.nets[net as usize] = state.drivers[d].clone();
            }
        }
        for net in 0..n {
            if !state.net_drivers[net].is_empty() {
                state.nets[net] = state.resolve(net);
            }
        }
        let count = parts.len();
        let mut m = Machine {
            stats: MachineStats::default(),
            state,
            block,
            parts,
            readers,
            queue: BinaryHeap::new(),
            now: 0,
            events: Vec::new(),
            to_run: Vec::new(),
            run_mark: vec![false; count],
        };
        for p in 0..m.parts.len() {
            m.load_pins(p);
            m.parts[p].harness.init(0);
            m.requeue(p);
        }
        m.settle();
        m
    }

    /// Current time.
    pub fn now(&self) -> Time {
        self.now
    }

    /// What net `net` carries.
    pub fn net(&self, net: usize) -> &Value {
        self.state.net(net)
    }

    /// The library part called `name`.
    pub fn part(&self, name: &str) -> Option<usize> {
        self.parts.iter().position(|p| p.name == name)
    }

    /// The component of part `part`, to read or change it. After changing
    /// it, call [`Machine::wake`].
    pub fn component_mut(&mut self, part: usize) -> &mut dyn dls_core::Component {
        self.parts[part].harness.component_mut()
    }

    /// Evaluates part `part` now, as after a change made from outside.
    pub fn wake(&mut self, part: usize) {
        self.parts[part].harness.evaluate(self.now, false);
        self.requeue(part);
        self.settle();
    }

    /// Copies the nets into part `p`'s pins.
    fn load_pins(&mut self, p: usize) {
        let part = &mut self.parts[p];
        for (pin, net) in part.nets.iter().enumerate() {
            if let Some(net) = net {
                part.harness.set(pin, self.state.nets[*net as usize].clone());
            }
        }
    }

    fn requeue(&mut self, p: usize) {
        let next = self.parts[p].harness.next_time();
        if next != self.parts[p].queued {
            self.parts[p].queued = next;
            if let Some(t) = next {
                self.queue.push(Reverse((t, p as u32)));
            }
        }
    }

    /// Settles everything at the current time: the gates, then the parts
    /// woken by what changed, then their events due now, until quiet.
    fn settle(&mut self) {
        loop {
            self.stats.block_runs += 1;
            self.block.settle(&mut self.state);
            // Hand changed nets to the parts reading them.
            let changed = std::mem::take(&mut self.state.changed);
            for &net in &changed {
                self.state.is_changed[net as usize] = false;
                for &(p, pin, wakes) in &self.readers[net as usize] {
                    let value = self.state.nets[net as usize].clone();
                    self.parts[p as usize].harness.set(pin as usize, value);
                    if wakes && !self.run_mark[p as usize] {
                        self.run_mark[p as usize] = true;
                        self.to_run.push(p);
                    }
                }
            }
            self.state.changed = changed;
            self.state.changed.clear();
            let to_run = std::mem::take(&mut self.to_run);
            for &p in &to_run {
                self.run_mark[p as usize] = false;
                self.stats.part_evals += 1;
                self.parts[p as usize].harness.evaluate(self.now, false);
                self.requeue(p as usize);
            }
            self.to_run = to_run;
            self.to_run.clear();
            // Events due now (zero-delay drives) go round again.
            match self.queue.peek() {
                Some(&Reverse((t, _))) if t <= self.now => self.apply_due(),
                _ if self.state.changed.is_empty() => return,
                _ => {}
            }
        }
    }

    /// Applies every part event due at the current time.
    fn apply_due(&mut self) {
        while let Some(&Reverse((t, p))) = self.queue.peek() {
            if t > self.now {
                break;
            }
            self.queue.pop();
            let p = p as usize;
            if self.parts[p].queued != Some(t) {
                continue; // stale
            }
            self.parts[p].queued = None;
            let mut events = std::mem::take(&mut self.events);
            if self.parts[p].harness.take(&mut events) == Some(t) {
                self.stats.events += events.len() as u64;
                let mut wake = false;
                for ev in events.drain(..) {
                    match ev {
                        HarnessEvent::Drive { pin, value, weak } => {
                            if let Some(d) = self.parts[p].drivers[pin] {
                                self.state.drive(d as usize + weak as usize, value);
                            }
                        }
                        HarnessEvent::Wake => wake = true,
                    }
                }
                if wake {
                    self.stats.part_evals += 1;
                    self.parts[p].harness.evaluate(self.now, true);
                }
            }
            self.events = events;
            self.requeue(p);
        }
    }

    /// Runs until time `end`.
    pub fn run_until(&mut self, end: Time) {
        while let Some(&Reverse((t, _))) = self.queue.peek() {
            if t > end {
                break;
            }
            self.now = t;
            self.stats.steps += 1;
            self.apply_due();
            self.settle();
        }
        self.now = self.now.max(end);
    }
}
