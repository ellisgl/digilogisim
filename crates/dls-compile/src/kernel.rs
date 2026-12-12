//! The kernel: a two-state, zero-delay engine for running a circuit as
//! fast as it can go, cycle by cycle, rather than with the simulator's
//! timing.
//!
//! Every net is a word of bits, 0 or 1, with no `X` or `Z`. A net with
//! several drivers, or one that can let go (a tri-state or open-collector
//! output), is resolved from each driver's value and the bits it enables:
//! bits nobody drives take a pull-up's or pull-down's level, or float. A
//! part the kernel hosts reads floating bits as `Z`, so a TTL chip reads
//! them high and an unwired pin reads as unwired.
//!
//! Time moves from clock edge to clock edge (and to the wake-ups parts ask
//! for). At each, the parts woken are settled in steps of one gate delay
//! until nothing changes:
//!
//! 1. Every combinational part woken computes from the values of the step
//!    before, and its outputs change at the end of the step. A clock
//!    reaches parts through its inverters and gates a step at a time, as
//!    through real gates.
//! 2. Sequential parts (registers, counters, memories) woken in a step
//!    sample the same values, as at a real clock edge, but drive their
//!    outputs only once the gates are quiet: a register is slower than a
//!    gate.
//!
//! Gates, buffers, splits, merges, constants, clocks, inputs, ROMs and RAMs
//! are computed by the kernel itself. Other parts run their own two-state code
//! ([`Component::eval_bits`]) if they have it, or else their simulation
//! code in a [`PartHost`].

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use dls_core::analysis::strongly_connected_components;
use dls_core::sim::host::PartHost;
use dls_core::{BitIo, Component, PinDir, PinSpec, Strength, Time, Value};
use dls_format::{Netlist, PartKind};
use dls_parts::dip::bits::{BitEval, BitPins};
use dls_parts::dip::{DipChip, DipPinKind};
use dls_parts::{GateOp, Ram, Rom};

const NONE: u32 = u32::MAX;

/// In a wake code: a sequential part (the low bits are its index; a
/// combinational part's are its rank).
const SEQUENTIAL: u32 = 1 << 31;
/// In a wake code: the reader's pin number, for a DIP chip's clock pin
/// whose fall changes nothing.
const CLOCK_SHIFT: u32 = 24;
const INDEX: u32 = (1 << CLOCK_SHIFT) - 1;
/// In `order`: a part in a loop, whose drives wait for the end of the step.
const HELD: u32 = 1 << 31;

/// Times the parts are settled at one instant before giving up on them
/// settling (an oscillating loop).
pub const SETTLE_LIMIT: u32 = 1000;

/// What computes a part.
enum Body {
    /// AND / OR / XOR of the inputs, inverted if `invert`.
    Gate {
        op: GateOp,
        inputs: usize,
    },
    /// Inverts or copies the input.
    Not,
    Buffer,
    /// `in`, `en`, `out`.
    TriState,
    /// Input `in` cut into the outputs, low field first.
    Split(Vec<u32>),
    /// The inputs, low field first, joined on output `out`.
    Merge(Vec<u32>),
    /// Drives a fixed value once.
    Constant(u64),
    /// Set from outside.
    Input(u64),
    /// Toggles, staying high for `high` and low for `low`.
    Clock {
        high: Time,
        low: Time,
        phase: Time,
        level: bool,
    },
    /// A DIP chip's two-state code, its pins as bits by pin number: input
    /// pins' (net, number) and output pins' (driver, number), the
    /// open-collector pins, and whether floating inputs read high.
    Dip {
        code: BitEval,
        pins: BitPins,
        inputs: Vec<(u32, u8)>,
        outputs: Vec<(u32, u8)>,
        open_collector: u64,
        ttl: bool,
        /// Outputs as last driven, and their enabled bits.
        out: u64,
        enabled: u64,
    },
    /// A ROM: its words are memory `mem`. Pins `addr`, `oe`, `data`.
    Rom {
        mem: u32,
    },
    /// A RAM: its words are memory `mem`, and `clk` is its clock as last
    /// computed. Pins `addr`, `d`, `we`, `clk`, `oe`, `q`.
    Ram {
        mem: u32,
        clk: bool,
    },
    /// The part's own two-state code ([`Component::eval_bits`]), with
    /// its pins' words, and what it last drove on each.
    Bits {
        component: Box<dyn Component>,
        values: Vec<u64>,
        floating: Vec<u64>,
        out: Vec<(u64, u64)>,
        wakeup: bool,
    },
    /// The part's own simulation code.
    Hosted {
        component: Box<dyn Component>,
        host: Box<PartHost>,
    },
}

/// A part in the kernel.
struct Part {
    name: String,
    body: Body,
    /// The net of each pin, in [`Component::pins`] order.
    nets: Vec<u32>,
    /// The driver of each pin, or `NONE` for an input.
    drivers: Vec<u32>,
    widths: Vec<u32>,
    sequential: bool,
    /// Place in the combinational order, or `NONE` for a sequential part.
    rank: u32,
    /// True for a combinational part in a loop: its drives wait for the
    /// end of each step.
    held: bool,
}

/// How a net gets its value.
#[derive(Clone, Copy)]
enum Resolve {
    /// No driver: it floats.
    Floating,
    /// One strong driver that always drives every bit: the net is its value.
    Direct,
    /// Several drivers, or ones that can let go: `drivers` range.
    Wired,
}

/// A circuit, running two-state.
pub struct Kernel {
    now: Time,
    net_names: Vec<String>,
    net_index: HashMap<String, u32>,
    masks: Vec<u64>,
    values: Vec<u64>,
    /// Bits of each net that nothing drives (read as 0).
    floating: Vec<u64>,
    /// The words of each ROM and RAM.
    memories: Vec<Vec<u64>>,
    resolve: Vec<Resolve>,
    /// Range into `net_drivers` of each net.
    driver_ranges: Vec<(u32, u32)>,
    net_drivers: Vec<u32>,
    /// Range into `net_readers`: the parts a change of each net wakes, as
    /// wake codes (see [`Kernel::wake_code`]).
    reader_ranges: Vec<(u32, u32)>,
    net_readers: Vec<u32>,
    /// Each part's wake code.
    codes: Vec<u32>,
    /// Range into `dip_pins`: the DIP input pins on each net, as
    /// `part << 8 | pin << 1 | ttl`.
    dip_ranges: Vec<(u32, u32)>,
    dip_pins: Vec<u32>,
    /// Each DIP part's input pins as they are, kept up to date as nets
    /// change, and as they were when it was last computed.
    dip_now: Vec<u64>,
    dip_seen: Vec<u64>,
    /// Each driver's net, value and enabled bits; true for a weak one.
    driver_net: Vec<u32>,
    driver_value: Vec<u64>,
    driver_enable: Vec<u64>,
    driver_weak: Vec<bool>,
    parts: Vec<Part>,
    part_index: HashMap<String, u32>,
    /// Combinational parts in order, and which of them need computing.
    order: Vec<u32>,
    dirty: Vec<u64>,
    /// Sequential parts that need computing, once each.
    queued: Vec<u32>,
    in_queue: Vec<bool>,
    /// Drives of the sequential phase, applied together after it:
    /// (driver, value, enabled bits).
    pending: Vec<(u32, u64, u64)>,
    /// Sequential parts' drives, waiting for the gates to settle.
    later: Vec<(u32, u64, u64)>,
    scratch: Vec<u64>,
    /// Wake-ups: (time, part).
    timers: BinaryHeap<Reverse<(Time, u32)>>,
    /// Parts computed so far.
    pub evaluations: u64,
}

/// An error building or running a kernel.
#[derive(Debug, thiserror::Error)]
pub enum KernelError {
    #[error("{0}")]
    Build(String),
    #[error("the circuit does not settle at {time} ps (a loop oscillates); last computed: {part}")]
    Unsettled { time: Time, part: String },
}

fn mask(width: u32) -> u64 {
    if width >= 64 { !0 } else { (1u64 << width) - 1 }
}

/// A part the kernel computes itself, if it is one.
fn native(kind: Option<&PartKind>, component: &mut dyn Component, pins: &[PinSpec]) -> Option<Body> {
    use PartKind::*;
    if component.is_clock_source() {
        let clock = component.as_any()?.downcast_ref::<dls_parts::Clock>()?;
        let (high, low, phase) = clock.timing();
        return Some(Body::Clock { high, low, phase, level: false });
    }
    let inputs = pins.len() - 1;
    Some(match kind? {
        And { .. } => Body::Gate { op: GateOp::And, inputs },
        Or { .. } => Body::Gate { op: GateOp::Or, inputs },
        Xor { .. } => Body::Gate { op: GateOp::Xor, inputs },
        Nand { .. } => Body::Gate { op: GateOp::Nand, inputs },
        Nor { .. } => Body::Gate { op: GateOp::Nor, inputs },
        Xnor { .. } => Body::Gate { op: GateOp::Xnor, inputs },
        Not { .. } => Body::Not,
        Buffer { .. } => Body::Buffer,
        TriState { .. } => Body::TriState,
        Split { fields } => Body::Split(fields.clone()),
        Merge { fields } => Body::Merge(fields.clone()),
        Constant { .. } => Body::Constant(first_drive(component)?),
        Input { .. } | Button => Body::Input(first_drive(component)?),
        _ => return None,
    })
}

/// What a part with one output drives when it starts, two-state.
fn first_drive(component: &mut dyn Component) -> Option<u64> {
    let mut host = PartHost::new(&component.pins());
    let drives = host.evaluate(component, 0, true);
    drives.first().map(|(_, v)| two_state(v).0)
}

/// A part's 4-state drive as two-state: (value, enabled bits). `Z` bits
/// are let go; `X` bits drive 0.
fn two_state(value: &Value) -> (u64, u64) {
    let (val, m) = value.to_planes_u64().unwrap_or((0, 0));
    let z = m & !val;
    (val & !m, mask(value.width()) & !z)
}

impl Kernel {
    /// Builds a kernel for a flattened circuit and starts it at time 0.
    pub fn new(netlist: Netlist) -> Result<Kernel, KernelError> {
        let err = |m: String| KernelError::Build(m);
        let mut net_names: Vec<String> = Vec::new();
        let mut widths: Vec<u32> = Vec::new();
        let mut net_index = HashMap::new();
        for net in &netlist.nets {
            if net.width > 64 {
                return Err(err(format!(
                    "net {} is {} bits: the kernel takes up to 64",
                    net.name, net.width
                )));
            }
            let id = net_names.len() as u32;
            for name in std::iter::once(&net.name).chain(&net.aliases).chain(&net.labels) {
                net_index.entry(name.clone()).or_insert(id);
            }
            net_names.push(net.name.clone());
            widths.push(net.width);
        }

        // Parts, their nets and drivers.
        let mut parts: Vec<Part> = Vec::new();
        let mut memories: Vec<Vec<u64>> = Vec::new();
        let mut driver_net: Vec<u32> = Vec::new();
        let mut driver_weak: Vec<bool> = Vec::new();
        let mut driver_always: Vec<bool> = Vec::new();
        let mut wakes: Vec<(u32, u32)> = Vec::new();
        // Every input pin's (net, part), sampled or not.
        let mut reads: Vec<(u32, u32)> = Vec::new();
        for mut p in netlist.parts {
            let pins = p.component.pins();
            if pins.iter().any(|s| s.dir == PinDir::Pass) {
                return Err(err(format!("{}: switch contacts are not in the kernel yet", p.name)));
            }
            let mut nets = Vec::with_capacity(pins.len());
            let mut drivers = Vec::with_capacity(pins.len());
            let body = native(p.kind.as_ref(), p.component.as_mut(), &pins);
            // Only these can let go of a net.
            let can_let_go = match &body {
                Some(Body::TriState) => true,
                Some(_) => false,
                None => true,
            };
            // A DIP chip's clocks that act on their rising edge only.
            let clocks: Option<(u64, Vec<u8>)> = p
                .component
                .as_any()
                .and_then(|a| a.downcast_ref::<DipChip>())
                .filter(|c| c.bit_code().is_some() && c.is_sequential())
                .map(|c| (c.rising_clocks(), c.package_pins().iter().map(|p| p.number).collect()));
            for (pin, spec) in pins.iter().enumerate() {
                if spec.width > 64 {
                    return Err(err(format!("{}: pin {} is wider than 64 bits", p.name, spec.name)));
                }
                let net = match p.pins.iter().find(|(n, _)| *n == spec.name) {
                    Some(&(_, net)) => net as u32,
                    None => {
                        net_names.push(format!("{}.{}", p.name, spec.name));
                        widths.push(spec.width);
                        net_names.len() as u32 - 1
                    }
                };
                nets.push(net);
                if spec.is_output() {
                    drivers.push(driver_net.len() as u32);
                    driver_net.push(net);
                    driver_weak.push(spec.strength == Strength::Weak);
                    driver_always.push(!can_let_go && spec.strength == Strength::Strong);
                } else {
                    drivers.push(NONE);
                }
                if spec.is_input() {
                    reads.push((net, parts.len() as u32));
                }
                if spec.is_input() && !spec.sampled {
                    let clock = match &clocks {
                        Some((mask, numbers)) if mask >> numbers[pin] & 1 == 1 => numbers[pin] as u32,
                        _ => 0,
                    };
                    wakes.push((net, parts.len() as u32 | clock << CLOCK_SHIFT));
                }
            }
            let sequential = match &body {
                Some(Body::Clock { .. } | Body::Input(_) | Body::Constant(_)) => true,
                Some(_) => false,
                None => p.component.is_sequential(),
            };
            let dip = p.component.as_any().and_then(|a| a.downcast_ref::<DipChip>());
            let memory = p.component.as_any().and_then(|a| {
                a.downcast_ref::<Rom>()
                    .map(|m| (m.words(), false))
                    .or_else(|| a.downcast_ref::<Ram>().map(|m| (m.words(), true)))
            });
            let body = match body {
                Some(b) => b,
                None if memory.is_some() => {
                    let (words, ram) = memory.unwrap();
                    memories.push(words);
                    let mem = memories.len() as u32 - 1;
                    if ram { Body::Ram { mem, clk: false } } else { Body::Rom { mem } }
                }
                None if dip.is_some_and(|c| c.bit_code().is_some()) => {
                    let chip = dip.unwrap();
                    let mut inputs = Vec::new();
                    let mut outputs = Vec::new();
                    let mut open_collector = 0;
                    for (i, pin) in chip.package_pins().iter().enumerate() {
                        if matches!(pin.kind, DipPinKind::Input | DipPinKind::Bidir) {
                            inputs.push((nets[i], pin.number));
                        }
                        if pin.kind != DipPinKind::Input {
                            outputs.push((drivers[i], pin.number));
                        }
                        if pin.kind == DipPinKind::OpenCollector {
                            open_collector |= 1 << pin.number;
                        }
                    }
                    Body::Dip {
                        code: chip.bit_code().unwrap(),
                        pins: BitPins::default(),
                        inputs,
                        outputs,
                        open_collector,
                        ttl: chip.ttl_inputs(),
                        out: 0,
                        enabled: 0,
                    }
                }
                None if p.component.has_bits() => Body::Bits {
                    component: p.component,
                    values: vec![0; pins.len()],
                    floating: vec![0; pins.len()],
                    out: vec![(0, 0); pins.len()],
                    wakeup: false,
                },
                None => Body::Hosted { host: Box::new(PartHost::new(&pins)), component: p.component },
            };
            parts.push(Part {
                name: p.name,
                body,
                nets,
                drivers,
                widths: pins.iter().map(|s| s.width).collect(),
                sequential,
                rank: NONE,
                held: false,
            });
        }

        let n_nets = net_names.len();
        let group = |pairs: &[(u32, u32)]| -> (Vec<(u32, u32)>, Vec<u32>) {
            let mut sorted = pairs.to_vec();
            sorted.sort_by_key(|&(n, _)| n);
            let mut ranges = vec![(0u32, 0u32); n_nets];
            for (i, &(n, _)) in sorted.iter().enumerate() {
                let r = &mut ranges[n as usize];
                if r.0 == r.1 {
                    r.0 = i as u32;
                }
                r.1 = i as u32 + 1;
            }
            (ranges, sorted.into_iter().map(|(_, x)| x).collect())
        };
        let driver_pairs: Vec<(u32, u32)> =
            driver_net.iter().enumerate().map(|(d, &n)| (n, d as u32)).collect();
        let (driver_ranges, net_drivers) = group(&driver_pairs);
        let (reader_ranges, mut net_readers) = group(&wakes);
        let resolve: Vec<Resolve> = (0..n_nets)
            .map(|n| {
                let (s, e) = driver_ranges[n];
                match e - s {
                    0 => Resolve::Floating,
                    1 if driver_always[net_drivers[s as usize] as usize] => Resolve::Direct,
                    _ => Resolve::Wired,
                }
            })
            .collect();

        // The combinational parts in order: an edge from each to the
        // combinational parts reading its outputs. A part in a loop (one
        // that reads itself, through others or not) is held.
        let comb: Vec<u32> = (0..parts.len() as u32).filter(|&i| !parts[i as usize].sequential).collect();
        let mut place = vec![NONE; parts.len()];
        for (k, &i) in comb.iter().enumerate() {
            place[i as usize] = k as u32;
        }
        let (read_ranges, net_reads) = group(&reads);
        let adjacency: Vec<Vec<u32>> = comb
            .iter()
            .map(|&i| {
                let p = &parts[i as usize];
                let mut out: Vec<u32> = Vec::new();
                for (pin, &d) in p.drivers.iter().enumerate() {
                    if d == NONE {
                        continue;
                    }
                    let (s, e) = read_ranges[p.nets[pin] as usize];
                    out.extend(
                        net_reads[s as usize..e as usize]
                            .iter()
                            .map(|&r| place[r as usize])
                            .filter(|&k| k != NONE),
                    );
                }
                out.sort_unstable();
                out.dedup();
                out
            })
            .collect();
        let mut sccs = strongly_connected_components(&adjacency);
        sccs.reverse();
        let mut order: Vec<u32> = Vec::with_capacity(comb.len());
        for scc in sccs {
            let held = scc.len() > 1 || adjacency[scc[0] as usize].contains(&scc[0]);
            for k in scc {
                let i = comb[k as usize];
                let part = &mut parts[i as usize];
                part.rank = order.len() as u32;
                part.held = held;
                order.push(if held { i | HELD } else { i });
            }
        }
        if parts.len() as u32 > INDEX {
            return Err(err(format!("{} parts: the kernel takes up to {INDEX}", parts.len())));
        }
        let codes: Vec<u32> = (0..parts.len() as u32)
            .map(|i| {
                let p = &parts[i as usize];
                if p.sequential { SEQUENTIAL | i } else { p.rank }
            })
            .collect();
        for r in &mut net_readers {
            *r = codes[(*r & INDEX) as usize] | (*r & !INDEX);
        }

        let mut dip_list = Vec::new();
        for (i, p) in parts.iter().enumerate() {
            if let Body::Dip { inputs, ttl, .. } = &p.body {
                for &(net, pin) in inputs {
                    dip_list.push((net, (i as u32) << 8 | u32::from(pin) << 1 | u32::from(*ttl)));
                }
            }
        }
        let (dip_ranges, dip_pins) = group(&dip_list);

        let n_drivers = driver_net.len();
        let n_dirty = order.len().div_ceil(64);
        let part_index = parts.iter().enumerate().map(|(i, p)| (p.name.clone(), i as u32)).collect();
        let mut k = Kernel {
            now: 0,
            net_names,
            net_index,
            masks: widths.iter().map(|&w| mask(w)).collect(),
            values: vec![0; n_nets],
            floating: vec![0; n_nets],
            memories,
            resolve,
            driver_ranges,
            net_drivers,
            reader_ranges,
            net_readers,
            codes,
            dip_ranges,
            dip_pins,
            dip_now: vec![0; parts.len()],
            dip_seen: vec![0; parts.len()],
            driver_net,
            driver_value: vec![0; n_drivers],
            driver_enable: vec![0; n_drivers],
            driver_weak,
            in_queue: vec![false; parts.len()],
            parts,
            part_index,
            dirty: vec![0; n_dirty],
            order,
            queued: Vec::new(),
            pending: Vec::new(),
            later: Vec::new(),
            scratch: vec![0; n_dirty],
            timers: BinaryHeap::new(),
            evaluations: 0,
        };
        for n in 0..n_nets {
            (k.values[n], k.floating[n]) = k.resolved(n);
            k.update_dip_pins(n);
        }
        k.start()?;
        Ok(k)
    }

    /// Starts every part at time 0 and settles the circuit.
    fn start(&mut self) -> Result<(), KernelError> {
        for i in 0..self.parts.len() {
            self.compute(i as u32, true, false);
        }
        for i in 0..self.parts.len() as u32 {
            self.wake(i);
        }
        self.settle()
    }

    /// The value net `n` resolves to from its drivers, and its floating
    /// bits.
    fn resolved(&self, n: usize) -> (u64, u64) {
        let (s, e) = self.driver_ranges[n];
        let (mut strong, mut strong_en, mut weak, mut weak_en) = (0u64, 0u64, 0u64, 0u64);
        for &d in &self.net_drivers[s as usize..e as usize] {
            let (v, en) = (self.driver_value[d as usize], self.driver_enable[d as usize]);
            if self.driver_weak[d as usize] {
                weak |= v & en;
                weak_en |= en;
            } else {
                strong |= v & en;
                strong_en |= en;
            }
        }
        let m = self.masks[n];
        (((strong & strong_en) | (weak & weak_en & !strong_en)) & m, !strong_en & !weak_en & m)
    }

    /// Marks part `p` to be computed.
    fn wake(&mut self, p: u32) {
        self.wake_code(self.codes[p as usize]);
    }

    /// Marks the part with wake code `code` to be computed.
    #[inline]
    fn wake_code(&mut self, code: u32) {
        let i = code & INDEX;
        if code & SEQUENTIAL != 0 {
            if !self.in_queue[i as usize] {
                self.in_queue[i as usize] = true;
                self.queued.push(i);
            }
        } else {
            let r = i as usize;
            self.dirty[r / 64] |= 1 << (r % 64);
        }
    }

    /// Sets driver `d` and the net it drives, waking the net's readers if
    /// it changed.
    fn drive(&mut self, d: u32, value: u64, enable: u64) {
        let di = d as usize;
        if self.driver_value[di] == value && self.driver_enable[di] == enable {
            return;
        }
        self.driver_value[di] = value;
        self.driver_enable[di] = enable;
        let n = self.driver_net[di] as usize;
        let (v, f) = match self.resolve[n] {
            Resolve::Direct => (value & self.masks[n], 0),
            _ => self.resolved(n),
        };
        if v == self.values[n] && f == self.floating[n] {
            return;
        }
        self.values[n] = v;
        self.floating[n] = f;
        self.update_dip_pins(n);
        let (s, e) = self.reader_ranges[n];
        for i in s..e {
            let code = self.net_readers[i as usize];
            let clock = (code >> CLOCK_SHIFT) & 0x7f;
            if clock != 0 && v & 1 == 0 {
                // A clock falling: the chip only notes it.
                self.dip_seen[(code & INDEX) as usize] &= !(1 << clock);
                continue;
            }
            self.wake_code(code);
        }
    }

    /// Brings the DIP input pins on net `n` up to date. Floating bits
    /// read high on a TTL chip.
    #[inline]
    fn update_dip_pins(&mut self, n: usize) {
        let (s, e) = self.dip_ranges[n];
        if s == e {
            return;
        }
        let (v, f) = (self.values[n], self.floating[n]);
        for i in s..e {
            let entry = self.dip_pins[i as usize];
            let float = if entry & 1 == 1 { f } else { 0 };
            let pin = entry >> 1 & 0x7f;
            let word = &mut self.dip_now[(entry >> 8) as usize];
            *word = *word & !(1 << pin) | ((v | float) & 1) << pin;
        }
    }

    /// Computes part `p`. A sequential part's drives wait in `pending`
    /// when `hold` is set.
    fn compute(&mut self, p: u32, init: bool, hold: bool) {
        self.evaluations += 1;
        let pi = p as usize;
        let mut out: [(u32, u64, u64); 4] = [(NONE, 0, 0); 4];
        let mut n_out = 0;
        let mut put = |d: u32, v: u64, en: u64| {
            out[n_out] = (d, v, en);
            n_out += 1;
        };
        let part = &mut self.parts[pi];
        let values = &self.values;
        let floating = &self.floating;
        let input = |pin: usize| values[part.nets[pin] as usize];
        match &mut part.body {
            Body::Gate { op, inputs } => {
                let mut v = input(0);
                for i in 1..*inputs {
                    let x = input(i);
                    v = match op {
                        GateOp::And | GateOp::Nand => v & x,
                        GateOp::Or | GateOp::Nor => v | x,
                        GateOp::Xor | GateOp::Xnor => v ^ x,
                    };
                }
                if matches!(op, GateOp::Nand | GateOp::Nor | GateOp::Xnor) {
                    v = !v;
                }
                put(part.drivers[*inputs], v, !0);
            }
            Body::Not => put(part.drivers[1], !input(0), !0),
            Body::Buffer => put(part.drivers[1], input(0), !0),
            Body::TriState => {
                let en = if input(1) & 1 == 1 { !0 } else { 0 };
                put(part.drivers[2], input(0), en);
            }
            Body::Split(fields) => {
                // Splits can have many fields: the changed ones wait in
                // `pending`, or are driven after.
                let v = input(0);
                let from = self.pending.len();
                let mut lo = 0;
                for (i, &w) in fields.iter().enumerate() {
                    let field = (v >> lo) & mask(w);
                    lo += w;
                    let d = part.drivers[i + 1];
                    if self.driver_value[d as usize] != field || self.driver_enable[d as usize] != !0 {
                        self.pending.push((d, field, !0));
                    }
                }
                if !hold {
                    self.drain(from);
                }
                return;
            }
            Body::Merge(fields) => {
                let mut v = 0u64;
                let mut lo = 0;
                for (i, &w) in fields.iter().enumerate() {
                    v |= (input(i) & mask(w)) << lo;
                    lo += w;
                }
                put(part.drivers[fields.len()], v, !0);
            }
            Body::Constant(v) | Body::Input(v) => put(part.drivers[0], *v, !0),
            Body::Clock { phase, level, .. } => {
                // Its timer toggles it (see `run_until`).
                if init {
                    *level = false;
                    self.timers.push(Reverse((self.now + *phase, p)));
                }
                put(part.drivers[0], *level as u64, !0);
            }
            Body::Dip { code, pins, outputs, open_collector, out, enabled, .. } => {
                let now = self.dip_now[pi];
                pins.before = if init { now } else { self.dip_seen[pi] };
                self.dip_seen[pi] = now;
                pins.now = now;
                (*code)(pins);
                // Open-collector outputs let go when high.
                let en = pins.enabled & !(pins.out & *open_collector);
                let changed = (pins.out ^ *out) | (en ^ *enabled);
                if changed == 0 && !init {
                    return;
                }
                *out = pins.out;
                *enabled = en;
                let (o, e) = (*out, *enabled);
                let from = self.pending.len();
                for &(d, n) in outputs.iter() {
                    if init || (changed >> n & 1 == 1) {
                        self.pending.push((d, o >> n & 1, e >> n & 1));
                    }
                }
                if !hold {
                    self.drain(from);
                }
                return;
            }
            Body::Rom { mem } => {
                let (addr, oe, data) = (part.nets[0] as usize, part.nets[1] as usize, part.drivers[2]);
                let (v, en) = if (values[oe] | floating[oe]) & 1 == 1 {
                    let words = &self.memories[*mem as usize];
                    (words[values[addr] as usize & (words.len() - 1)], mask(part.widths[2]))
                } else {
                    (0, 0)
                };
                put(data, v, en);
            }
            Body::Ram { mem, clk } => {
                let n = |pin: usize| part.nets[pin] as usize;
                let now = values[n(3)] & 1 == 1;
                let words = &mut self.memories[*mem as usize];
                let addr = values[n(0)] as usize & (words.len() - 1);
                // Written on the rising edge of `clk`.
                if !init && !*clk && now && values[n(2)] & 1 == 1 {
                    words[addr] = values[n(1)];
                }
                *clk = now;
                let (v, en) = if (values[n(4)] | floating[n(4)]) & 1 == 1 {
                    (words[addr], mask(part.widths[5]))
                } else {
                    (0, 0)
                };
                put(part.drivers[5], v, en);
            }
            Body::Bits { component, values: pv, floating: pf, out: po, wakeup } => {
                for (pin, &net) in part.nets.iter().enumerate() {
                    pv[pin] = values[net as usize];
                    pf[pin] = floating[net as usize];
                }
                let mut io = BitIo::new(self.now, std::mem::take(wakeup), pv, pf, po);
                if init {
                    component.init_bits(&mut io);
                } else {
                    component.eval_bits(&mut io);
                }
                if let Some(t) = io.wake_at() {
                    self.timers.push(Reverse((t.max(self.now), p)));
                }
                // Changed drives wait in `pending`, or are made now.
                let from = self.pending.len();
                for ((&d, &w), &(v, en)) in part.drivers.iter().zip(&part.widths).zip(po.iter()) {
                    if d == NONE {
                        continue;
                    }
                    let m = mask(w);
                    let (v, en) = (v & m, en & m);
                    let di = d as usize;
                    if self.driver_value[di] != v || self.driver_enable[di] != en {
                        self.pending.push((d, v, en));
                    }
                }
                if !hold {
                    self.drain(from);
                }
                return;
            }
            Body::Hosted { component, host } => {
                // Every pin reads what its net carries (a bidirectional
                // pin reads the bus).
                for (pin, &net) in part.nets.iter().enumerate() {
                    let n = net as usize;
                    host.set_input(pin, Value::from_planes_u64(part.widths[pin], values[n], floating[n]));
                }
                let drives: Vec<(u32, u64, u64)> = host
                    .evaluate(component.as_mut(), self.now, init)
                    .iter()
                    .map(|(pin, v)| {
                        let (val, en) = two_state(v);
                        (part.drivers[*pin as usize], val, en)
                    })
                    .collect();
                if let Some(t) = host.next_wake() {
                    self.timers.push(Reverse((t.max(self.now), p)));
                }
                for (d, v, en) in drives {
                    self.drive_or_hold(d, v, en, hold);
                }
                return;
            }
        }
        for &(d, v, en) in &out[..n_out] {
            self.drive_or_hold(d, v, en, hold);
        }
    }

    /// Makes the drives in `pending` from `from` on, in order.
    fn drain(&mut self, from: usize) {
        let mut i = from;
        while i < self.pending.len() {
            let (d, v, en) = self.pending[i];
            self.drive(d, v, en);
            i += 1;
        }
        self.pending.truncate(from);
    }

    fn drive_or_hold(&mut self, d: u32, v: u64, en: u64, hold: bool) {
        if hold {
            self.pending.push((d, v, en));
        } else {
            self.drive(d, v, en);
        }
    }

    /// Computes everything woken until nothing changes.
    fn settle(&mut self) -> Result<(), KernelError> {
        let mut last = NONE;
        let mut changes = std::mem::take(&mut self.later);
        let mut woken = std::mem::take(&mut self.scratch);
        let mut result = Ok(());
        'rounds: for _ in 0..SETTLE_LIMIT {
            // Steps of one gate delay: every part woken computes from the
            // values of the step before.
            let mut steps = 0;
            loop {
                let comb = self.dirty.iter().any(|&w| w != 0);
                if !comb && self.queued.is_empty() {
                    break;
                }
                steps += 1;
                if steps > SETTLE_LIMIT {
                    result = Err(KernelError::Unsettled {
                        time: self.now,
                        part: self.parts[last as usize].name.clone(),
                    });
                    break 'rounds;
                }
                // Sequential parts sample first; they drive once the gates
                // have settled, as a register is slower than a gate.
                let queued = std::mem::take(&mut self.queued);
                for &p in &queued {
                    self.in_queue[p as usize] = false;
                    self.compute(p, false, true);
                    last = p;
                }
                self.queued = queued;
                self.queued.clear();
                changes.append(&mut self.pending);
                // Then the gates, last rank first: each reads its inputs
                // before the parts driving them, of lower ranks, change
                // them. Parts in loops drive at the end of the step.
                self.dirty.swap_with_slice(&mut woken);
                for word in (0..woken.len()).rev() {
                    let mut bits = std::mem::take(&mut woken[word]);
                    while bits != 0 {
                        let bit = 63 - bits.leading_zeros() as usize;
                        bits &= !(1 << bit);
                        let entry = self.order[word * 64 + bit];
                        let p = entry & !HELD;
                        self.compute(p, false, entry & HELD != 0);
                        last = p;
                    }
                }
                self.drain(0);
            }
            if changes.is_empty() {
                break;
            }
            for &(d, v, en) in &changes {
                self.drive(d, v, en);
            }
            changes.clear();
        }
        self.later = changes;
        self.scratch = woken;
        result
    }

    /// Runs until `until`.
    pub fn run_until(&mut self, until: Time) -> Result<(), KernelError> {
        while let Some(&Reverse((t, _))) = self.timers.peek() {
            if t > until {
                break;
            }
            self.now = t;
            while let Some(&Reverse((t2, p))) = self.timers.peek() {
                if t2 != t {
                    break;
                }
                self.timers.pop();
                match &mut self.parts[p as usize].body {
                    Body::Clock { high, low, level, .. } => {
                        *level = !*level;
                        let at = t + if *level { *high } else { *low };
                        self.timers.push(Reverse((at, p)));
                        self.compute(p, false, false);
                    }
                    Body::Hosted { host, .. } => {
                        host.set_wakeup();
                        self.wake(p);
                    }
                    Body::Bits { wakeup, .. } => {
                        *wakeup = true;
                        self.wake(p);
                    }
                    _ => {}
                }
            }
            self.settle()?;
        }
        self.now = until;
        Ok(())
    }

    /// Simulated time.
    pub fn now(&self) -> Time {
        self.now
    }

    /// The net named `name`.
    pub fn net(&self, name: &str) -> Option<u32> {
        self.net_index.get(name).copied()
    }

    /// The value of net `n`.
    pub fn value(&self, n: u32) -> u64 {
        self.values[n as usize]
    }

    pub fn net_names(&self) -> &[String] {
        &self.net_names
    }

    /// Sets an input part (a switch or button) from outside.
    pub fn set_input(&mut self, part: &str, value: u64) -> Result<(), KernelError> {
        let p = *self.part_index.get(part).ok_or_else(|| KernelError::Build(format!("no part {part}")))?;
        let Body::Input(v) = &mut self.parts[p as usize].body else {
            return Err(KernelError::Build(format!("{part} is not an input")));
        };
        *v = value;
        self.compute(p, false, false);
        self.settle()
    }

    /// The simulation code of part `name`, if the kernel runs it that way
    /// (to type on a keyboard, or read a screen). Call
    /// [`Kernel::wake_part`] after changing it.
    pub fn component_mut(&mut self, name: &str) -> Option<&mut dyn Component> {
        let p = *self.part_index.get(name)?;
        match &mut self.parts[p as usize].body {
            Body::Hosted { component, .. } | Body::Bits { component, .. } => Some(component.as_mut()),
            _ => None,
        }
    }

    /// The words of ROM or RAM `name`. Call [`Kernel::wake_part`] after
    /// changing them.
    pub fn memory_mut(&mut self, name: &str) -> Option<&mut [u64]> {
        let p = *self.part_index.get(name)?;
        match &self.parts[p as usize].body {
            Body::Rom { mem } | Body::Ram { mem, .. } => Some(&mut self.memories[*mem as usize]),
            _ => None,
        }
    }

    /// Computes part `name` again, as after a change from outside.
    pub fn wake_part(&mut self, name: &str) -> Result<(), KernelError> {
        if let Some(&p) = self.part_index.get(name) {
            self.wake(p);
        }
        self.settle()
    }
}
