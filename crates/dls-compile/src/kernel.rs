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
//! Nets that two-way bus taps join are the same wires, so they are kept
//! in one word, each at its place in it, and the taps are left out: a
//! part on a field's net reads and drives its bits of the word. The wires
//! can be in any order: a net whose bits are not in a row in its word
//! (two taps cross its wires, or it shares only some of them with
//! another bus) is several runs of the word's bits.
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
//!
//! The kernel can also run [`Code`] generated for one circuit by
//! [`emit_code`]: the same computations, written out part by part and net
//! by net, so nothing is looked up while it runs.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use dls_core::analysis::strongly_connected_components;
use dls_core::groups::{Run, WireGroups};
use dls_core::sim::host::PartHost;
use dls_core::{BitIo, Component, PinDir, PinSpec, Strength, Time, Value};
use dls_format::{Netlist, PartKind};
use dls_parts::dip::bits::{BitEval, BitPins};
use dls_parts::dip::{DipChip, DipPinKind};
use dls_parts::{GateOp, Ram, Rom};

mod emit;

pub use emit::{WEB_BUILD, WEB_MODULE, emit_code, emit_program, emit_web_program};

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
/// In a net's place in its word (see [`Slot::place`]): its bits are not
/// in a row there, but in its runs (see [`Slot::runs`]). Only a net of two
/// bits or more can be.
const IN_RUNS: u32 = 1 << 31;

const CHANGED: &str = "the circuit has changed since its code was generated: generate it again";

/// Times the parts are settled at one instant before giving up on them
/// settling (an oscillating loop).
pub const SETTLE_LIMIT: u32 = 1000;

/// The most parts of one type whose own code ([`Component::codegen`])
/// generated code calls, each with code written for its pins. That is
/// faster for a few parts (about 10% for ten small clocked parts); with
/// many, a jump to different code for each costs more than it saves, and
/// the kernel computes them all with one copy of its own.
pub const CODEGEN_PARTS: usize = 16;

/// A DIP chip's output pins that share a driver: (driver, the pins of
/// its outputs it drives, each pin's (number, bit of the net)).
type DipDrive = (u32, u64, Vec<(u8, u32)>);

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
    /// A two-way bus tap: pin `bus`, then its fields, low field first.
    /// Each pin has a strong driver and a weak one after it, and drives
    /// what the other side's other drivers drive. So it is woken by those
    /// drivers changing (see `watchers`), not by its nets: one driver can
    /// take over from another and leave the net as it was.
    Tap(Vec<u32>),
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
    /// pins' (net, number, bit of the net) and output pins by driver:
    /// (driver, the pins it drives, each pin's (number, bit of the net)),
    /// the open-collector pins, and whether floating inputs read high.
    Dip {
        chip: &'static str,
        code: BitEval,
        pins: BitPins,
        inputs: Vec<(u32, u8, u32)>,
        outputs: Vec<DipDrive>,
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
    /// A RAM: its words are memory `mem`. Its clock as last computed is
    /// in `Core::seen`. Pins `addr`, `d`, `we`, `clk`, `oe`, `q`.
    Ram {
        mem: u32,
    },
    /// The part's own two-state code ([`Component::eval_bits`]), with
    /// its pins' words, and what it last drove on each. Generated code
    /// calls it itself if it names the part's type
    /// ([`Component::codegen`]).
    Bits {
        component: Box<dyn Component>,
        values: Vec<u64>,
        floating: Vec<u64>,
        out: Vec<(u64, u64)>,
        wakeup: bool,
        codegen: Option<String>,
        /// Its [`Component::rising_clocks`], by pin.
        clocks: u64,
    },
    /// The part's own simulation code, and each pin as its host last had
    /// it: (value, floating bits).
    Hosted {
        component: Box<dyn Component>,
        host: Box<PartHost>,
        seen: Vec<(u64, u64)>,
    },
}

/// A part in the kernel.
struct Part {
    name: String,
    body: Body,
    /// The net of each pin, in [`Component::pins`] order: the word it is
    /// kept in, and where its bits are there (see [`Slot::place`]).
    nets: Vec<u32>,
    shifts: Vec<u32>,
    /// The driver of each pin, or `NONE` for an input. Output pins that
    /// land in one word share a driver, where the part's code drives all
    /// of them at once; they are then driven together.
    drivers: Vec<u32>,
    widths: Vec<u32>,
    sequential: bool,
    /// Place in the combinational order, or `NONE` for a sequential part.
    rank: u32,
    /// True for a combinational part in a loop: its drives wait for the
    /// end of each step.
    held: bool,
    /// True for a part with a pin whose bits are runs of its net's word.
    in_runs: bool,
}

/// Where a net is kept.
struct Slot {
    /// The word it is kept in.
    word: u32,
    /// Where its bits are there: its first bit, or, if they are not in a
    /// row, `IN_RUNS` and the net's own index, to find its runs by.
    place: u32,
    /// Its bits, in a row.
    bits: u64,
    /// The runs of the word that its bits are in, if they are not in a
    /// row there; else none.
    runs: Box<[Run]>,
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

/// The kernel's state that changes as it runs, wherever it is kept: by
/// [`Interpreted`], or by generated [`Code`] in arrays of its own.
pub struct Core<'a> {
    /// Each net's value, and its bits that nothing drives (read as 0).
    pub values: &'a mut [u64],
    pub floating: &'a mut [u64],
    /// Each driver's value and enabled bits.
    pub driver_value: &'a mut [u64],
    pub driver_enable: &'a mut [u64],
    /// Combinational parts to compute, by rank.
    pub dirty: &'a mut [u64],
    /// Sequential parts to compute, once each.
    pub queued: &'a mut Vec<u32>,
    pub in_queue: &'a mut [bool],
    /// Each part's clock pins as they were when it was last computed: a
    /// DIP chip's by pin number, another part's by pin + 1. A clock that
    /// falls is noted here without computing the part (see
    /// [`Component::rising_clocks`]).
    pub seen: &'a mut [u64],
    /// Drives made in a step, applied at its end: (driver, value,
    /// enabled bits).
    pub pending: &'a mut Vec<(u32, u64, u64)>,
    /// The words of each ROM and RAM.
    pub memories: &'a mut Vec<Vec<u64>>,
}

impl Core<'_> {
    /// Marks the combinational part of rank `rank` to be computed.
    #[inline]
    pub fn wake_rank(&mut self, rank: u32) {
        let r = rank as usize;
        self.dirty[r / 64] |= 1 << (r % 64);
    }

    /// Marks sequential part `p` to be computed.
    #[inline]
    pub fn wake_sequential(&mut self, p: u32) {
        if !self.in_queue[p as usize] {
            self.in_queue[p as usize] = true;
            self.queued.push(p);
        }
    }
}

/// An array of `N` zeros on the heap, for generated code's state.
pub fn zeroed<T: Copy + Default, const N: usize>() -> Box<[T; N]> {
    match vec![T::default(); N].into_boxed_slice().try_into() {
        Ok(array) => array,
        Err(_) => unreachable!("a vector of N items"),
    }
}

/// A DIP chip's state in generated code: its pins, its input pins as they
/// are and as they were when it was last computed, and its outputs as last
/// driven.
#[derive(Clone, Debug, Default)]
pub struct DipState {
    pub pins: BitPins,
    pub now: u64,
    pub seen: u64,
    pub out: u64,
    pub enabled: u64,
}

/// Code generated for one circuit by [`emit_code`]: it keeps the
/// kernel's state, and computes the circuit's gates, DIP chips and
/// memories and makes every drive exactly as the kernel would. The kernel
/// computes the other parts itself.
pub trait Code {
    /// False only for [`Interpreted`].
    const GENERATED: bool = true;
    /// A hash of the generated code: the kernel refuses code generated for
    /// another circuit, or for an earlier version of this one.
    const FINGERPRINT: u64;

    /// The state, for the kernel to read and change.
    fn core(&mut self) -> Core<'_>;

    /// Each net's value.
    fn values(&self) -> &[u64];

    /// Sets up the code's own state from the nets as they start.
    fn start(&mut self);

    /// Computes part `p`, as [`Kernel`] would, and returns true; or
    /// returns false to leave it to the kernel.
    fn compute(&mut self, p: u32, init: bool, hold: bool) -> bool;

    /// Sets driver `d` and the net it drives, waking the net's readers if
    /// it changed.
    fn drive(&mut self, d: u32, value: u64, enable: u64);

    /// Computes part `p`, whose two-state code the generated code calls
    /// itself ([`Component::codegen`]), as [`Kernel`] would: `part` is the
    /// part, and `out` its pins' drives as last made. Returns the wake-up
    /// the part asks for.
    fn compute_bits(
        &mut self,
        p: u32,
        part: &mut dyn Component,
        out: &mut [(u64, u64)],
        call: Call,
    ) -> Option<Time> {
        let _ = (part, out, call);
        unreachable!("part {p} has no generated code")
    }
}

/// For generated code: runs `part`, of type `T`, by its own two-state
/// code ([`Component::codegen`]), with its pins reading `values` and
/// `floating` and driving `out`, and returns the wake-up it asks for. One
/// copy serves every part of the type. `name` is the part's, for the
/// message if `part` is not a `T`.
#[inline(never)]
pub fn run_bits<T: Component + 'static>(
    part: &mut dyn Component,
    values: &[u64],
    floating: &[u64],
    out: &mut [(u64, u64)],
    call: Call,
    name: &str,
) -> Option<Time> {
    let Some(part) = part.as_any_mut().and_then(|a| a.downcast_mut::<T>()) else {
        panic!("{name}: as_any_mut does not give the {} itself", std::any::type_name::<T>())
    };
    let mut io = BitIo::new(call.now, call.wakeup, values, floating, out).with_rose(call.rose);
    if call.init {
        part.init_bits(&mut io);
    } else {
        part.eval_bits(&mut io);
    }
    io.wake_at()
}

/// How a part is computed: at time `now`, for a wake-up it asked for or
/// not, for the first time (`init`), and with its drives held to the end
/// of the step (`hold`).
#[derive(Clone, Copy, Debug)]
pub struct Call {
    pub now: Time,
    pub wakeup: bool,
    pub init: bool,
    pub hold: bool,
    /// Its [`Component::rising_clocks`] that have risen since it was last
    /// computed, by pin.
    pub rose: u64,
}

/// No generated code: the kernel keeps its state in vectors and computes
/// everything itself.
pub struct Interpreted {
    values: Vec<u64>,
    floating: Vec<u64>,
    driver_value: Vec<u64>,
    driver_enable: Vec<u64>,
    dirty: Vec<u64>,
    queued: Vec<u32>,
    in_queue: Vec<bool>,
    seen: Vec<u64>,
    pending: Vec<(u32, u64, u64)>,
    memories: Vec<Vec<u64>>,
}

impl Interpreted {
    fn new(sizes: &Sizes) -> Interpreted {
        Interpreted {
            values: vec![0; sizes.nets],
            floating: vec![0; sizes.nets],
            driver_value: vec![0; sizes.drivers],
            driver_enable: vec![0; sizes.drivers],
            dirty: vec![0; sizes.words],
            queued: Vec::new(),
            in_queue: vec![false; sizes.parts],
            seen: vec![0; sizes.parts],
            pending: Vec::new(),
            memories: Vec::new(),
        }
    }
}

impl Code for Interpreted {
    const GENERATED: bool = false;
    const FINGERPRINT: u64 = 0;

    #[inline(always)]
    fn core(&mut self) -> Core<'_> {
        Core {
            values: &mut self.values,
            floating: &mut self.floating,
            driver_value: &mut self.driver_value,
            driver_enable: &mut self.driver_enable,
            dirty: &mut self.dirty,
            queued: &mut self.queued,
            in_queue: &mut self.in_queue,
            seen: &mut self.seen,
            pending: &mut self.pending,
            memories: &mut self.memories,
        }
    }

    fn values(&self) -> &[u64] {
        &self.values
    }

    fn start(&mut self) {}

    #[inline(always)]
    fn compute(&mut self, _: u32, _: bool, _: bool) -> bool {
        false
    }

    fn drive(&mut self, _: u32, _: u64, _: u64) {
        unreachable!("the kernel drives itself")
    }
}

/// How many nets, drivers, words of `dirty` and parts a kernel has.
struct Sizes {
    nets: usize,
    drivers: usize,
    words: usize,
    parts: usize,
}

/// A circuit, running two-state, with generated code `C` if it has some.
pub struct Kernel<C: Code = Interpreted> {
    code: C,
    now: Time,
    /// The circuit's nets by name, and where each is kept.
    net_names: Vec<String>,
    net_index: HashMap<String, u32>,
    slots: Vec<Slot>,
    /// From here on a net is a word of state: one of the circuit's nets,
    /// or several that two-way bus taps join. Each word's name (that of
    /// its first net) and bits.
    word_names: Vec<String>,
    masks: Vec<u64>,
    /// How many words each ROM and RAM has.
    memory_lens: Vec<usize>,
    resolve: Vec<Resolve>,
    /// Range into `net_drivers` of each net.
    driver_ranges: Vec<(u32, u32)>,
    net_drivers: Vec<u32>,
    /// Range into `net_readers`: the parts a change of each net wakes, as
    /// wake codes (see [`Kernel::wake_code`]), and the bits of the net
    /// each reads.
    reader_ranges: Vec<(u32, u32)>,
    net_readers: Vec<u32>,
    reader_masks: Vec<u64>,
    /// Range into `watchers`: the bus taps a change of any driver of each
    /// net wakes, but a change of the tap's own (the driver given, and
    /// its weak twin), as (wake code, driver).
    watcher_ranges: Vec<(u32, u32)>,
    watchers: Vec<(u32, u32)>,
    /// Each part's wake code.
    codes: Vec<u32>,
    /// Range into `dip_pins`: the DIP input pins on each net, as
    /// `part << 16 | bit of the net << 8 | pin << 1 | ttl`.
    dip_ranges: Vec<(u32, u32)>,
    dip_pins: Vec<u64>,
    /// Each DIP part's input pins as they are, kept up to date as nets
    /// change. How they were when it was last computed is `Core::seen`,
    /// which generated code keeps too.
    dip_now: Vec<u64>,
    /// Each driver's net; true for a weak one; and the bits of the net's
    /// word it drives. A driver's value and enabled bits are those of the
    /// word, not of the pin: a pin above the word's first bit drives
    /// shifted up.
    driver_net: Vec<u32>,
    driver_weak: Vec<bool>,
    driver_mask: Vec<u64>,
    parts: Vec<Part>,
    part_index: HashMap<String, u32>,
    /// Combinational parts by rank.
    order: Vec<u32>,
    /// Sequential parts' drives, waiting for the gates to settle.
    later: Vec<(u32, u64, u64)>,
    scratch: Vec<u64>,
    /// A hosted part's drives, while they are made.
    hosted: Vec<(u32, u64, u64)>,
    /// Wake-ups: (time, part).
    timers: BinaryHeap<Reverse<(Time, u32)>>,
    /// Parts computed so far.
    pub evaluations: u64,
    /// Settle combinational logic in one pass, in dataflow order, instead
    /// of a gate delay at a time. See [`Kernel::settle_at_once`].
    at_once: bool,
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

/// A pin's bits from `word`, its net's word, where `place` (its
/// `Part::shifts`) puts them: from a row with any bits above it, or only
/// the pin's bits, gathered from its runs. With `RUNS` false the pin is
/// known to be in a row, as every pin of most parts is.
#[inline(always)]
fn from_word<const RUNS: bool>(word: u64, place: u32, slots: &[Slot]) -> u64 {
    if RUNS && place & IN_RUNS != 0 {
        gather(word, &slots[(place & !IN_RUNS) as usize].runs)
    } else {
        word >> place
    }
}

/// A pin's bits `v` where `place` puts them in its net's word: in a row,
/// with any bits of `v` above the pin's past it, or only the pin's bits,
/// spread over its runs. With `RUNS` false the pin is known to be in a
/// row.
#[inline(always)]
fn to_word<const RUNS: bool>(v: u64, place: u32, slots: &[Slot]) -> u64 {
    if RUNS && place & IN_RUNS != 0 {
        spread(v, &slots[(place & !IN_RUNS) as usize].runs)
    } else {
        v << place
    }
}

/// The bits of a net in `runs` of `word`, in a row.
#[inline]
fn gather(word: u64, runs: &[Run]) -> u64 {
    runs.iter().fold(0, |v, r| v | (word >> r.to & mask(r.width)) << r.from)
}

/// The bits `v` of a net put at its `runs` of a word.
#[inline]
fn spread(v: u64, runs: &[Run]) -> u64 {
    runs.iter().fold(0, |word, r| word | (v >> r.from & mask(r.width)) << r.to)
}

/// A part the kernel computes itself, if it is one.
fn native(kind: Option<&PartKind>, component: &mut dyn Component, pins: &[PinSpec]) -> Option<Body> {
    use PartKind::*;
    if component.is_clock_source() {
        let clock = component.as_any()?.downcast_ref::<dls_parts::Clock>()?;
        let (high, low, phase) = clock.timing();
        return Some(Body::Clock { high, low, phase, level: false });
    }
    if let Some(tap) = component.as_any().and_then(|a| a.downcast_ref::<dls_parts::BusTap>()) {
        return Some(Body::Tap(tap.fields().to_vec()));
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
        Input { .. } | Button { .. } => Body::Input(first_drive(component)?),
        _ => return None,
    })
}

/// The drivers of a net: their values, enabled bits and bits of the net's
/// word, and which are weak.
struct Drivers<'a> {
    value: &'a [u64],
    enable: &'a [u64],
    mask: &'a [u64],
    weak: &'a [bool],
}

impl Drivers<'_> {
    /// What `drivers` but a pass pin's (`own` and its weak twin) drive on
    /// their net: (strong value, strong enabled bits, weak value, weak
    /// enabled bits).
    #[inline]
    fn others(&self, own: u32, drivers: &[u32]) -> [u64; 4] {
        let mut o = [0u64; 4];
        for &d in drivers {
            if d == own || d == own + 1 {
                continue;
            }
            let di = d as usize;
            let en = self.enable[di] & self.mask[di];
            let k = if self.weak[di] { 2 } else { 0 };
            o[k] |= self.value[di] & en;
            o[k + 1] |= en;
        }
        o
    }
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
        let mut k = Kernel::build(netlist, |sizes| Ok(Interpreted::new(sizes)))?;
        k.start()?;
        Ok(k)
    }
}

impl<C: Code> Kernel<C> {
    /// Builds a kernel for a flattened circuit that runs `code`, generated
    /// for it by [`emit_code`], and starts it at time 0.
    pub fn with_code(netlist: Netlist, mut code: C) -> Result<Kernel<C>, KernelError> {
        let mut k = Kernel::build(netlist, |sizes| {
            let core = code.core();
            let fits = core.values.len() == sizes.nets
                && core.floating.len() == sizes.nets
                && core.driver_value.len() == sizes.drivers
                && core.driver_enable.len() == sizes.drivers
                && core.dirty.len() == sizes.words
                && core.in_queue.len() == sizes.parts;
            if fits { Ok(code) } else { Err(KernelError::Build(CHANGED.into())) }
        })?;
        if C::GENERATED && k.fingerprint() != C::FINGERPRINT {
            return Err(KernelError::Build(CHANGED.into()));
        }
        k.start()?;
        Ok(k)
    }

    /// Lays out a kernel for a flattened circuit, not yet started.
    fn build(
        netlist: Netlist,
        make: impl FnOnce(&Sizes) -> Result<C, KernelError>,
    ) -> Result<Kernel<C>, KernelError> {
        let err = |m: String| KernelError::Build(m);
        let mut net_names: Vec<String> = Vec::new();
        let mut net_widths: Vec<u32> = Vec::new();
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
            net_widths.push(net.width);
        }

        // The nets a two-way bus tap joins are the same wires, kept in one
        // word, and the tap is left out. One whose nets' wires would make
        // more than 64 bits stays a part.
        let mut joins = WireGroups::new(&net_widths, Some(64));
        let mut left_out = vec![false; netlist.parts.len()];
        for (i, p) in netlist.parts.iter().enumerate() {
            let Some(tap) = p.component.as_any().and_then(|a| a.downcast_ref::<dls_parts::BusTap>()) else {
                continue;
            };
            let net = |pin: &str| p.pins.iter().find(|(n, _)| n == pin).map(|&(_, net)| net);
            let mut fields = Vec::new();
            if let Some(bus) = net("bus") {
                let mut lo = 0;
                for (k, &w) in tap.fields().iter().enumerate() {
                    if let Some(field) = net(&format!("f{k}")) {
                        fields.push((bus, field, lo));
                    }
                    lo += w;
                }
            }
            left_out[i] = joins.join_all(fields);
        }
        // A part that only routes bits one way with no delay (a splitter
        // or a merger) is left out the same way, if nothing else drives
        // its outputs: each output is then the wires of its inputs.
        let mut driver_pins = vec![0u32; net_widths.len()];
        for p in &netlist.parts {
            for spec in p.component.pins().iter().filter(|s| s.is_output() || s.dir == PinDir::Pass) {
                if let Some(&(_, net)) = p.pins.iter().find(|(n, _)| *n == spec.name) {
                    driver_pins[net] += 1;
                }
            }
        }
        for (i, p) in netlist.parts.iter().enumerate() {
            let delay = p.delay.unwrap_or_else(|| p.component.default_delay());
            let Some(wiring) = p.component.wiring().filter(|_| delay.rise == 0 && delay.fall == 0) else {
                continue;
            };
            let pins = p.component.pins();
            let net = |pin: usize| p.pins.iter().find(|(n, _)| *n == pins[pin].name).map(|&(_, net)| net);
            let outputs = (0..pins.len()).filter(|&pin| pins[pin].is_output());
            let mut wires = Vec::new();
            let mut fits = true;
            for (output, pieces) in outputs.zip(&wiring) {
                // An output that is not wired is read by nothing.
                let Some(out) = net(output) else { continue };
                fits &= driver_pins[out] == 1;
                let mut at = 0;
                for w in pieces {
                    match net(w.input) {
                        // All of the output is bits of an input (a
                        // splitter), or all of an input is bits of the
                        // output (a merger).
                        Some(input) if pieces.len() == 1 => wires.push((input, out, w.lo)),
                        Some(input) if w.lo == 0 && w.width == net_widths[input] => {
                            wires.push((out, input, at))
                        }
                        Some(_) => fits = false,
                        // An input that is not wired: those bits float.
                        None => {}
                    }
                    at += w.width;
                }
            }
            left_out[i] = fits && joins.join_all(wires);
        }
        // Each net's word, and where its bits are there; each word's name
        // and width. A net whose bits are not in a row in its word is
        // runs of it.
        let layout = joins.layout();
        let mut slots: Vec<Slot> = Vec::with_capacity(net_names.len());
        let mut word_names: Vec<String> = Vec::new();
        let mut widths: Vec<u32> = Vec::new();
        let mut group_words = vec![NONE; layout.groups()];
        for (n, name) in net_names.iter().enumerate() {
            let bits = mask(net_widths[n]);
            let Some(group) = layout.group(n) else {
                word_names.push(name.clone());
                widths.push(net_widths[n]);
                slots.push(Slot { word: widths.len() as u32 - 1, place: 0, bits, runs: Box::default() });
                continue;
            };
            if group_words[group] == NONE {
                word_names.push(name.clone());
                widths.push(layout.width(group));
                group_words[group] = widths.len() as u32 - 1;
            }
            let (place, runs) = match layout.runs(n) {
                [run] => (run.to, Box::default()),
                several => (IN_RUNS | n as u32, several.into()),
            };
            slots.push(Slot { word: group_words[group], place, bits, runs });
        }

        // Parts, their nets and drivers.
        let mut parts: Vec<Part> = Vec::new();
        let mut memories: Vec<Vec<u64>> = Vec::new();
        let mut driver_net: Vec<u32> = Vec::new();
        let mut driver_weak: Vec<bool> = Vec::new();
        let mut driver_mask: Vec<u64> = Vec::new();
        let mut driver_always: Vec<bool> = Vec::new();
        // Every pin that wakes its part: (net, (wake code, its bits)).
        let mut wakes: Vec<(u32, (u32, u64))> = Vec::new();
        // Every input pin's (net, (part, its bits)), sampled or not.
        let mut reads: Vec<(u32, (u32, u64))> = Vec::new();
        // Every bus tap's pin: (net, (part, its driver)).
        let mut watches: Vec<(u32, (u32, u32))> = Vec::new();
        for (i, mut p) in netlist.parts.into_iter().enumerate() {
            if left_out[i] {
                continue;
            }
            let pins = p.component.pins();
            let mut nets = Vec::with_capacity(pins.len());
            let mut shifts = Vec::with_capacity(pins.len());
            let mut drivers = Vec::with_capacity(pins.len());
            let body = native(p.kind.as_ref(), p.component.as_mut(), &pins);
            if !matches!(body, Some(Body::Tap(_))) && pins.iter().any(|s| s.dir == PinDir::Pass) {
                return Err(err(format!("{}: switch contacts are not in the kernel yet", p.name)));
            }
            // Only these can let go of a net.
            let can_let_go = match &body {
                Some(Body::TriState | Body::Tap(_)) => true,
                Some(_) => false,
                None => true,
            };
            // A part whose code drives all its output pins at once can
            // drive the pins that land in one word of a net as one
            // driver: fewer drivers to resolve, and one update instead
            // of one a pin. A bus tap drives each side of a pin apart,
            // and a hosted part only the pins it says changed.
            let merge = match &body {
                Some(Body::Split(_)) => true,
                Some(_) => false,
                None => {
                    p.component.has_bits()
                        || p.component
                            .as_any()
                            .and_then(|a| a.downcast_ref::<DipChip>())
                            .is_some_and(|c| c.bit_code().is_some())
                }
            };
            // The output pin before this one, if its driver can take more
            // bits: (net, weak, driver).
            let mut group: Option<(u32, bool, u32)> = None;
            let dip = p.component.as_any().and_then(|a| a.downcast_ref::<DipChip>());
            // Any other part's clocks that act on their rising edge only
            // (a DIP chip's are below: its two-state code finds its own
            // edges): the kernel notes a fall without computing the part,
            // which reads its edges with `BitIo::rose`.
            let rising = if dip.is_none() && p.component.is_sequential() && p.component.has_bits() {
                p.component.rising_clocks()
            } else {
                0
            };
            // A DIP chip's clocks that act on their rising edge only.
            let clocks: Option<(u64, Vec<u8>)> = dip
                .filter(|c| c.bit_code().is_some() && c.is_sequential())
                .map(|c| (c.rising_clock_numbers(), c.package_pins().iter().map(|p| p.number).collect()));
            for (pin, spec) in pins.iter().enumerate() {
                if spec.width > 64 {
                    return Err(err(format!("{}: pin {} is wider than 64 bits", p.name, spec.name)));
                }
                let (net, shift) = match p.pins.iter().find(|(n, _)| *n == spec.name) {
                    Some(&(_, net)) => (slots[net].word, slots[net].place),
                    None => {
                        // An unwired pin has a net of its own.
                        net_names.push(format!("{}.{}", p.name, spec.name));
                        net_widths.push(spec.width);
                        word_names.push(format!("{}.{}", p.name, spec.name));
                        widths.push(spec.width);
                        let word = widths.len() as u32 - 1;
                        slots.push(Slot { word, place: 0, bits: mask(spec.width), runs: Box::default() });
                        (word, 0)
                    }
                };
                let bits = to_word::<true>(mask(spec.width), shift, &slots);
                nets.push(net);
                shifts.push(shift);
                if spec.is_output() {
                    let weak = spec.strength == Strength::Weak;
                    // Alone on its net, a driver is the net only if it
                    // drives every bit of it and never lets go.
                    let all = mask(widths[net as usize]);
                    let d = match group {
                        // The pin before it drives the same word, as
                        // strongly, and not these bits: one driver does
                        // both.
                        Some((n, w, d))
                            if merge && n == net && w == weak && driver_mask[d as usize] & bits == 0 =>
                        {
                            driver_mask[d as usize] |= bits;
                            driver_always[d as usize] =
                                !can_let_go && !weak && driver_mask[d as usize] == all;
                            d
                        }
                        _ => {
                            driver_net.push(net);
                            driver_weak.push(weak);
                            driver_mask.push(bits);
                            driver_always.push(!can_let_go && !weak && bits == all);
                            if spec.dir == PinDir::Pass {
                                // Its weak twin.
                                driver_net.push(net);
                                driver_weak.push(true);
                                driver_mask.push(bits);
                                driver_always.push(false);
                            }
                            driver_net.len() as u32 - 1 - (spec.dir == PinDir::Pass) as u32
                        }
                    };
                    group = Some((net, weak, d));
                    drivers.push(d);
                } else {
                    drivers.push(NONE);
                }
                if spec.is_input() {
                    reads.push((net, (parts.len() as u32, bits)));
                }
                if matches!(body, Some(Body::Tap(_))) {
                    watches.push((net, (parts.len() as u32, drivers[pin])));
                } else if spec.is_input() && !spec.sampled {
                    let clock = match &clocks {
                        Some((mask, numbers)) if mask >> numbers[pin] & 1 == 1 => numbers[pin] as u32,
                        // Its place in `Core::seen` is its pin and one, so
                        // that nought can mean "not a clock".
                        _ if rising >> pin & 1 == 1 => {
                            if spec.width != 1 {
                                return Err(err(format!(
                                    "{}: clock pin {} is not one bit wide",
                                    p.name, spec.name
                                )));
                            }
                            pin as u32 + 1
                        }
                        _ => 0,
                    };
                    wakes.push((net, (parts.len() as u32 | clock << CLOCK_SHIFT, bits)));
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
                    if ram { Body::Ram { mem } } else { Body::Rom { mem } }
                }
                None if dip.is_some_and(|c| c.bit_code().is_some()) => {
                    let chip = dip.unwrap();
                    let mut inputs = Vec::new();
                    let mut outputs = Vec::new();
                    let mut open_collector = 0;
                    // A package pin is one bit, so always in a row: its
                    // place is its bit of the net's word.
                    for (i, pin) in chip.package_pins().iter().enumerate() {
                        debug_assert!(shifts[i] & IN_RUNS == 0, "a package pin is one bit");
                        if matches!(pin.kind, DipPinKind::Input | DipPinKind::Bidir) {
                            inputs.push((nets[i], pin.number, shifts[i]));
                        }
                        if pin.kind != DipPinKind::Input {
                            let d = drivers[i];
                            if !outputs.last().is_some_and(|g: &DipDrive| g.0 == d) {
                                outputs.push((d, 0, Vec::new()));
                            }
                            let g = outputs.last_mut().unwrap();
                            g.1 |= 1 << pin.number;
                            g.2.push((pin.number, shifts[i]));
                        }
                        if pin.kind == DipPinKind::OpenCollector {
                            open_collector |= 1 << pin.number;
                        }
                    }
                    Body::Dip {
                        chip: chip.def().name,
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
                    codegen: p.component.codegen().map(|c| c.path.into_owned()),
                    clocks: rising,
                    component: p.component,
                    values: vec![0; pins.len()],
                    floating: vec![0; pins.len()],
                    out: vec![(0, 0); pins.len()],
                    wakeup: false,
                },
                None => Body::Hosted {
                    host: Box::new(PartHost::new(&pins)),
                    component: p.component,
                    // No pin reads a bit both set and floating: every pin is new.
                    seen: vec![(!0, !0); pins.len()],
                },
            };
            parts.push(Part {
                name: p.name,
                body,
                nets,
                in_runs: shifts.iter().any(|&s| s & IN_RUNS != 0),
                shifts,
                drivers,
                widths: pins.iter().map(|s| s.width).collect(),
                sequential,
                rank: NONE,
                held: false,
            });
        }
        // Generated code calls a part's own code by its type only for a
        // few parts of the type.
        let mut of_type: HashMap<String, usize> = HashMap::new();
        for p in &parts {
            if let Body::Bits { codegen: Some(path), .. } = &p.body {
                *of_type.entry(path.clone()).or_default() += 1;
            }
        }
        for p in &mut parts {
            if let Body::Bits { codegen, .. } = &mut p.body
                && codegen.as_ref().is_some_and(|path| of_type[path] > CODEGEN_PARTS)
            {
                *codegen = None;
            }
        }

        let n_nets = widths.len();
        /// Groups `(net, item)` pairs by net: each net's range into the
        /// items, which keep their order within a net.
        fn group<T: Copy>(n_nets: usize, pairs: &[(u32, T)]) -> (Vec<(u32, u32)>, Vec<T>) {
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
        }
        let driver_pairs: Vec<(u32, u32)> =
            driver_net.iter().enumerate().map(|(d, &n)| (n, d as u32)).collect();
        let (driver_ranges, net_drivers) = group(n_nets, &driver_pairs);
        let (reader_ranges, readers) = group(n_nets, &wakes);
        let (mut net_readers, reader_masks): (Vec<u32>, Vec<u64>) = readers.into_iter().unzip();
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
        let (read_ranges, net_reads) = group(n_nets, &reads);
        let adjacency: Vec<Vec<u32>> = comb
            .iter()
            .map(|&i| {
                let p = &parts[i as usize];
                let mut out: Vec<u32> = Vec::new();
                for (pin, &d) in p.drivers.iter().enumerate() {
                    if d == NONE {
                        continue;
                    }
                    // The parts reading the bits it drives.
                    let bits = to_word::<true>(mask(p.widths[pin]), p.shifts[pin], &slots);
                    let (s, e) = read_ranges[p.nets[pin] as usize];
                    out.extend(
                        net_reads[s as usize..e as usize]
                            .iter()
                            .filter(|&&(_, read)| read & bits != 0)
                            .map(|&(r, _)| place[r as usize])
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
        let (watcher_ranges, mut watchers) = group(n_nets, &watches);
        for (part, _) in &mut watchers {
            *part = codes[*part as usize];
        }

        let mut dip_list = Vec::new();
        for (i, p) in parts.iter().enumerate() {
            if let Body::Dip { inputs, ttl, .. } = &p.body {
                for &(net, pin, shift) in inputs {
                    let entry =
                        (i as u64) << 16 | u64::from(shift) << 8 | u64::from(pin) << 1 | u64::from(*ttl);
                    dip_list.push((net, entry));
                }
            }
        }
        let (dip_ranges, dip_pins) = group(n_nets, &dip_list);

        let n_dirty = order.len().div_ceil(64);
        let part_index = parts.iter().enumerate().map(|(i, p)| (p.name.clone(), i as u32)).collect();
        let sizes = Sizes { nets: n_nets, drivers: driver_net.len(), words: n_dirty, parts: parts.len() };
        let mut code = make(&sizes)?;
        let memory_lens = memories.iter().map(|m| m.len()).collect();
        *code.core().memories = memories;
        Ok(Kernel {
            at_once: false,
            code,
            now: 0,
            slots,
            net_names,
            net_index,
            word_names,
            masks: widths.iter().map(|&w| mask(w)).collect(),
            memory_lens,
            resolve,
            driver_ranges,
            net_drivers,
            reader_ranges,
            net_readers,
            reader_masks,
            watcher_ranges,
            watchers,
            codes,
            dip_ranges,
            dip_pins,
            dip_now: vec![0; parts.len()],
            driver_net,
            driver_weak,
            driver_mask,
            parts,
            part_index,
            order,
            later: Vec::new(),
            scratch: vec![0; n_dirty],
            hosted: Vec::new(),
            timers: BinaryHeap::new(),
            evaluations: 0,
        })
    }

    /// Starts every part at time 0 and settles the circuit.
    fn start(&mut self) -> Result<(), KernelError> {
        for n in 0..self.code.core().values.len() {
            (self.code.core().values[n], self.code.core().floating[n]) = self.resolved(n);
            self.update_dip_pins(n);
        }
        self.code.start();
        for i in 0..self.parts.len() {
            self.compute(i as u32, true, false);
        }
        // The gates settle before any clocked part looks, and no level a
        // clock starts at is an edge: everything was unknown before.
        for i in 0..self.order.len() {
            self.compute(self.order[i] & !HELD, false, false);
        }
        for i in 0..self.parts.len() {
            self.note_clocks(i);
        }
        for i in 0..self.parts.len() as u32 {
            self.wake(i);
        }
        self.settle()
    }

    /// Notes the levels part `p`'s clocks are at, as if it had been
    /// computed with them.
    fn note_clocks(&mut self, p: usize) {
        let part = &self.parts[p];
        let (nets, shifts, slots) = (&part.nets, &part.shifts, &self.slots);
        let core = self.code.core();
        let level = |pin: usize| from_word::<true>(core.values[nets[pin] as usize], shifts[pin], slots) & 1;
        core.seen[p] = match &part.body {
            Body::Dip { .. } => self.dip_now[p],
            Body::Ram { .. } => level(3) << 4,
            Body::Bits { clocks, .. } if *clocks != 0 => {
                (0..63).filter(|pin| clocks >> pin & 1 == 1).fold(0, |m, pin| m | level(pin) << (pin + 1))
            }
            _ => return,
        };
    }

    /// The value net `n` resolves to from its drivers, and its floating
    /// bits.
    fn resolved(&mut self, n: usize) -> (u64, u64) {
        let core = self.code.core();
        let (s, e) = self.driver_ranges[n];
        let (mut strong, mut strong_en, mut weak, mut weak_en) = (0u64, 0u64, 0u64, 0u64);
        for &d in &self.net_drivers[s as usize..e as usize] {
            let di = d as usize;
            let en = core.driver_enable[di] & self.driver_mask[di];
            let v = core.driver_value[di];
            if self.driver_weak[di] {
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
            self.code.core().wake_sequential(i);
        } else {
            self.code.core().wake_rank(i);
        }
    }

    /// Sets driver `d` and the net it drives, waking the net's readers if
    /// it changed.
    fn drive(&mut self, d: u32, value: u64, enable: u64) {
        if C::GENERATED {
            return self.code.drive(d, value, enable);
        }
        let di = d as usize;
        if self.code.core().driver_value[di] == value && self.code.core().driver_enable[di] == enable {
            return;
        }
        self.code.core().driver_value[di] = value;
        self.code.core().driver_enable[di] = enable;
        let n = self.driver_net[di] as usize;
        let (s, e) = self.watcher_ranges[n];
        for i in s..e {
            let (code, own) = self.watchers[i as usize];
            if d != own && d != own + 1 {
                self.wake_code(code);
            }
        }
        let (v, f) = match self.resolve[n] {
            Resolve::Direct => (value & self.masks[n], 0),
            _ => self.resolved(n),
        };
        let changed = (v ^ self.code.core().values[n]) | (f ^ self.code.core().floating[n]);
        if changed == 0 {
            return;
        }
        self.code.core().values[n] = v;
        self.code.core().floating[n] = f;
        self.update_dip_pins(n);
        let (s, e) = self.reader_ranges[n];
        for i in s..e {
            // Only the parts reading the bits that changed.
            let bits = self.reader_masks[i as usize];
            if changed & bits == 0 {
                continue;
            }
            let code = self.net_readers[i as usize];
            let clock = (code >> CLOCK_SHIFT) & 0x7f;
            if clock != 0 && v & bits == 0 {
                // A clock falling: the chip only notes it.
                self.code.core().seen[(code & INDEX) as usize] &= !(1 << clock);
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
        let (v, f) = (self.code.core().values[n], self.code.core().floating[n]);
        for i in s..e {
            let entry = self.dip_pins[i as usize];
            let float = if entry & 1 == 1 { f } else { 0 };
            let (pin, bit) = (entry >> 1 & 0x7f, entry >> 8 & 0x3f);
            let word = &mut self.dip_now[(entry >> 16) as usize];
            *word = *word & !(1 << pin) | ((v | float) >> bit & 1) << pin;
        }
    }

    /// Computes part `p`. A sequential part's drives wait in `pending`
    /// when `hold` is set.
    #[inline(always)]
    fn compute(&mut self, p: u32, init: bool, hold: bool) {
        self.evaluations += 1;
        if C::GENERATED && self.code.compute(p, init, hold) {
            return;
        }
        self.compute_here(p, init, hold);
    }

    /// [`Kernel::compute`] for the parts the kernel computes itself.
    #[inline(never)]
    fn compute_here(&mut self, p: u32, init: bool, hold: bool) {
        let pi = p as usize;
        if C::GENERATED
            && let Body::Bits { component, out, wakeup, codegen: Some(_), .. } = &mut self.parts[pi].body
        {
            let call = Call { now: self.now, wakeup: std::mem::take(wakeup), init, hold, rose: 0 };
            if let Some(t) = self.code.compute_bits(p, component.as_mut(), out, call) {
                self.timers.push(Reverse((t.max(self.now), p)));
            }
            return;
        }
        if self.parts[pi].in_runs {
            self.compute_in_runs(p, init, hold);
        } else {
            self.compute_part::<false>(p, init, hold);
        }
    }

    /// [`Kernel::compute_here`] for a part with a pin whose bits are runs
    /// of its net's word. Most circuits have none, so the code that
    /// gathers and spreads such a pin's bits is kept out of the way of
    /// the code that shifts every other part's.
    #[cold]
    #[inline(never)]
    fn compute_in_runs(&mut self, p: u32, init: bool, hold: bool) {
        self.compute_part::<true>(p, init, hold);
    }

    /// Computes part `p`, which the kernel computes itself; with `RUNS`
    /// false, every pin of it is in a row in its net's word.
    #[inline(always)]
    fn compute_part<const RUNS: bool>(&mut self, p: u32, init: bool, hold: bool) {
        let pi = p as usize;
        // The output pins to drive, with what they drive in their own
        // bits: shifted to the net's word below.
        let mut out: [(usize, u64, u64); 4] = [(0, 0, 0); 4];
        let mut n_out = 0;
        let mut put = |pin: usize, v: u64, en: u64| {
            out[n_out] = (pin, v, en);
            n_out += 1;
        };
        let part = &mut self.parts[pi];
        let core = self.code.core();
        let slots = &self.slots;
        let values = &*core.values;
        let floating = &*core.floating;
        // A pin's bits, with any above them of its net's word if it is in
        // a row there; and its floating bits.
        let input = |pin: usize| from_word::<RUNS>(values[part.nets[pin] as usize], part.shifts[pin], slots);
        let float =
            |pin: usize| from_word::<RUNS>(floating[part.nets[pin] as usize], part.shifts[pin], slots);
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
                put(*inputs, v, !0);
            }
            Body::Not => put(1, !input(0), !0),
            Body::Buffer => put(1, input(0), !0),
            Body::TriState => {
                let en = if input(1) & 1 == 1 { !0 } else { 0 };
                put(2, input(0), en);
            }
            Body::Split(fields) => {
                // Splits can have many fields: the changed ones wait in
                // `pending`, or are driven after.
                let v = input(0);
                let from = core.pending.len();
                let mut lo = 0;
                // Fields that share a driver are driven together: its
                // enabled bits are all of its bits, which it always
                // drives.
                let (mut at, mut value) = (NONE, 0u64);
                for (i, &w) in fields.iter().enumerate() {
                    let d = part.drivers[i + 1];
                    if d != at {
                        if at != NONE {
                            let en = self.driver_mask[at as usize];
                            if core.driver_value[at as usize] != value
                                || core.driver_enable[at as usize] != en
                            {
                                core.pending.push((at, value, en));
                            }
                        }
                        (at, value) = (d, 0);
                    }
                    value |= to_word::<RUNS>((v >> lo) & mask(w), part.shifts[i + 1], slots);
                    lo += w;
                }
                if at != NONE {
                    let en = self.driver_mask[at as usize];
                    if core.driver_value[at as usize] != value || core.driver_enable[at as usize] != en {
                        core.pending.push((at, value, en));
                    }
                }
                if !hold {
                    self.drain(from);
                }
                return;
            }
            Body::Tap(fields) => {
                // Each side carries what the other side's other drivers
                // drive, strong and weak apart, and lets go where nothing
                // else drives. Changed drives wait in `pending`, or are
                // made now.
                let all = Drivers {
                    value: core.driver_value,
                    enable: core.driver_enable,
                    mask: &self.driver_mask,
                    weak: &self.driver_weak,
                };
                let rest = |pin: usize| {
                    let (s, e) = self.driver_ranges[part.nets[pin] as usize];
                    all.others(part.drivers[pin], &self.net_drivers[s as usize..e as usize])
                        .map(|bits| from_word::<RUNS>(bits, part.shifts[pin], slots))
                };
                let bus = rest(0);
                let mut up = [0u64; 4];
                let from = core.pending.len();
                let mut lo = 0;
                for (i, &w) in fields.iter().enumerate() {
                    let field = rest(i + 1);
                    let m = mask(w);
                    for (u, f) in up.iter_mut().zip(field) {
                        *u |= (f & m) << lo;
                    }
                    let d = part.drivers[i + 1];
                    let at = part.shifts[i + 1];
                    let to_field = |k: usize| to_word::<RUNS>(bus[k] >> lo & m, at, slots);
                    let down = [(d, to_field(0), to_field(1)), (d + 1, to_field(2), to_field(3))];
                    for (d, v, en) in down {
                        if core.driver_value[d as usize] != v || core.driver_enable[d as usize] != en {
                            core.pending.push((d, v, en));
                        }
                    }
                    lo += w;
                }
                let (d, at) = (part.drivers[0], part.shifts[0]);
                let to_bus = |k: usize| to_word::<RUNS>(up[k], at, slots);
                for (d, v, en) in [(d, to_bus(0), to_bus(1)), (d + 1, to_bus(2), to_bus(3))] {
                    if core.driver_value[d as usize] != v || core.driver_enable[d as usize] != en {
                        core.pending.push((d, v, en));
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
                put(fields.len(), v, !0);
            }
            Body::Constant(v) | Body::Input(v) => put(0, *v, !0),
            Body::Clock { phase, level, .. } => {
                // Its timer toggles it (see `run_until`).
                if init {
                    *level = false;
                    self.timers.push(Reverse((self.now + *phase, p)));
                }
                put(0, *level as u64, !0);
            }
            Body::Dip { code, pins, outputs, open_collector, out, enabled, .. } => {
                let now = self.dip_now[pi];
                pins.before = if init { now } else { core.seen[pi] };
                core.seen[pi] = now;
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
                let from = core.pending.len();
                for (d, watch, pins) in outputs.iter() {
                    if !init && changed & watch == 0 {
                        continue;
                    }
                    let (mut v, mut en) = (0u64, 0u64);
                    for &(n, shift) in pins.iter() {
                        v |= (o >> n & 1) << shift;
                        en |= (e >> n & 1) << shift;
                    }
                    core.pending.push((*d, v, en));
                }
                if !hold {
                    self.drain(from);
                }
                return;
            }
            Body::Rom { mem } => {
                let (v, en) = if (input(1) | float(1)) & 1 == 1 {
                    let words = &core.memories[*mem as usize];
                    (words[input(0) as usize & (words.len() - 1)], mask(part.widths[2]))
                } else {
                    (0, 0)
                };
                put(2, v, en);
            }
            Body::Ram { mem } => {
                // Written on the rising edge of `clk` (pin 3), whose level
                // is kept in `seen` as the pin and one, so that a fall can
                // be noted there without computing the RAM at all.
                let now = input(3) & 1 == 1;
                let before = core.seen[pi] >> 4 & 1 == 1;
                core.seen[pi] = (now as u64) << 4;
                let words = &mut core.memories[*mem as usize];
                let addr = input(0) as usize & (words.len() - 1);
                if !init && !before && now && input(2) & 1 == 1 {
                    words[addr] = input(1) & mask(part.widths[1]);
                }
                let (v, en) =
                    if (input(4) | float(4)) & 1 == 1 { (words[addr], mask(part.widths[5])) } else { (0, 0) };
                put(5, v, en);
            }
            Body::Bits { component, values: pv, floating: pf, out: po, wakeup, clocks, .. } => {
                for (pin, &w) in part.widths.iter().enumerate() {
                    pv[pin] = input(pin) & mask(w);
                    pf[pin] = float(pin) & mask(w);
                }
                // Which of its clocks have risen since it was last
                // computed: their levels are kept as the pin and one, so
                // that a fall can be noted without computing the part.
                let rose = if *clocks == 0 {
                    0
                } else {
                    let mut now = 0;
                    let mut left = *clocks;
                    while left != 0 {
                        let pin = left.trailing_zeros() as usize;
                        left &= left - 1;
                        now |= (pv[pin] & 1) << (pin + 1);
                    }
                    let rose = now & !core.seen[pi] & (*clocks << 1);
                    core.seen[pi] = now;
                    rose >> 1
                };
                let mut io = BitIo::new(self.now, std::mem::take(wakeup), pv, pf, po).with_rose(rose);
                if init {
                    component.init_bits(&mut io);
                } else {
                    component.eval_bits(&mut io);
                }
                if let Some(t) = io.wake_at() {
                    self.timers.push(Reverse((t.max(self.now), p)));
                }
                // Changed drives wait in `pending`, or are made now. A held
                // drive waits even if its driver has it already: the drives
                // ahead of it may change that (a register computed twice in
                // a round).
                let from = core.pending.len();
                // Pins that share a driver are driven together.
                let (mut at, mut value, mut enable) = (NONE, 0u64, 0u64);
                for (((&d, &w), &shift), &(v, en)) in
                    part.drivers.iter().zip(&part.widths).zip(&part.shifts).zip(po.iter())
                {
                    if d == NONE {
                        continue;
                    }
                    if d != at {
                        if at != NONE
                            && (hold
                                || core.driver_value[at as usize] != value
                                || core.driver_enable[at as usize] != enable)
                        {
                            core.pending.push((at, value, enable));
                        }
                        (at, value, enable) = (d, 0, 0);
                    }
                    let m = mask(w);
                    value |= to_word::<RUNS>(v & m, shift, slots);
                    enable |= to_word::<RUNS>(en & m, shift, slots);
                }
                if at != NONE
                    && (hold
                        || core.driver_value[at as usize] != value
                        || core.driver_enable[at as usize] != enable)
                {
                    core.pending.push((at, value, enable));
                }
                if !hold {
                    self.drain(from);
                }
                return;
            }
            Body::Hosted { component, host, seen } => {
                // Every pin reads what its net carries (a bidirectional
                // pin reads the bus); the host is told of those that
                // changed.
                for ((pin, &w), seen) in part.widths.iter().enumerate().zip(seen) {
                    let now = (input(pin) & mask(w), float(pin) & mask(w));
                    if *seen != now {
                        *seen = now;
                        host.set_input(pin, Value::from_planes_u64(w, now.0, now.1));
                    }
                }
                let mut drives = std::mem::take(&mut self.hosted);
                drives.extend(host.evaluate(component.as_mut(), self.now, init).iter().map(|(pin, v)| {
                    let (val, en) = two_state(v);
                    let shift = part.shifts[*pin as usize];
                    (
                        part.drivers[*pin as usize],
                        to_word::<RUNS>(val, shift, slots),
                        to_word::<RUNS>(en, shift, slots),
                    )
                }));
                if let Some(t) = host.next_wake() {
                    self.timers.push(Reverse((t.max(self.now), p)));
                }
                for (d, v, en) in drives.drain(..) {
                    self.drive_or_hold(d, v, en, hold);
                }
                self.hosted = drives;
                return;
            }
        }
        for &(pin, v, en) in &out[..n_out] {
            let part = &self.parts[pi];
            let (d, shift) = (part.drivers[pin], part.shifts[pin]);
            let (v, en) = (to_word::<RUNS>(v, shift, &self.slots), to_word::<RUNS>(en, shift, &self.slots));
            self.drive_or_hold(d, v, en, hold);
        }
    }

    /// Makes the drives in `pending` from `from` on, in order. A drive
    /// its driver has already is dropped here: a held drive waits even
    /// when it changes nothing (the drives ahead of it may change that),
    /// and most of them turn out to change nothing, so it is cheaper to
    /// look before driving than to jump to the driver's code to find out.
    fn drain(&mut self, from: usize) {
        let mut i = from;
        while i < self.code.core().pending.len() {
            let (d, v, en) = self.code.core().pending[i];
            let core = self.code.core();
            if core.driver_value[d as usize] != v || core.driver_enable[d as usize] != en {
                self.drive(d, v, en);
            }
            i += 1;
        }
        self.code.core().pending.truncate(from);
    }

    fn drive_or_hold(&mut self, d: u32, v: u64, en: u64, hold: bool) {
        if hold {
            self.code.core().pending.push((d, v, en));
        } else {
            self.drive(d, v, en);
        }
    }

    /// Computes everything woken until nothing changes.
    /// Settles the combinational logic in one pass per round, each part
    /// reading what the parts driving it have already worked out, instead
    /// of a step of one gate delay at a time with every part reading the
    /// step before.
    ///
    /// This is faster -- a cone free of loops settles in one pass rather
    /// than one pass per gate it is deep -- but combinational logic then
    /// has no delay at all, so a glitch that the gate-delay steps would
    /// have carried never appears. A circuit that depends on one runs
    /// differently here than in the simulator.
    pub fn settle_at_once(&mut self, at_once: bool) {
        self.at_once = at_once;
    }

    /// Whether [`Kernel::settle_at_once`] is on.
    pub fn settles_at_once(&self) -> bool {
        self.at_once
    }

    /// Computes every combinational part waiting, each reading what the
    /// parts driving it worked out in this same pass: lowest rank first,
    /// taking up parts that computing dirties as it goes. A part dirtied
    /// behind the one being computed -- the feedback edges of a loop --
    /// waits for the next pass.
    fn settle_forwards(&mut self) -> u32 {
        let mut last = NONE;
        let words = self.code.core().dirty.len();
        let mut word = 0;
        while word < words {
            let bits = self.code.core().dirty[word];
            if bits == 0 {
                word += 1;
                continue;
            }
            let bit = bits.trailing_zeros() as usize;
            self.code.core().dirty[word] &= !(1 << bit);
            let entry = self.order[word * 64 + bit];
            last = entry & !HELD;
            self.compute(last, false, entry & HELD != 0);
        }
        last
    }

    fn settle(&mut self) -> Result<(), KernelError> {
        let mut last = NONE;
        let mut changes = std::mem::take(&mut self.later);
        let mut woken = std::mem::take(&mut self.scratch);
        let mut result = Ok(());
        // Every caller drives or only wakes, so nothing is waiting: the
        // step below moves what the sequential parts hold into `changes`
        // only when it has computed some.
        debug_assert!(self.code.core().pending.is_empty());
        'rounds: for _ in 0..SETTLE_LIMIT {
            // Steps of one gate delay: every part woken computes from the
            // values of the step before.
            let mut steps = 0;
            loop {
                let comb = self.code.core().dirty.iter().any(|&w| w != 0);
                if !comb && self.code.core().queued.is_empty() {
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
                // have settled, as a register is slower than a gate. Most
                // steps have none: only a clock edge queues them.
                if !self.code.core().queued.is_empty() {
                    let queued = std::mem::take(self.code.core().queued);
                    for &p in &queued {
                        self.code.core().in_queue[p as usize] = false;
                        self.compute(p, false, true);
                        last = p;
                    }
                    *self.code.core().queued = queued;
                    self.code.core().queued.clear();
                    changes.append(self.code.core().pending);
                }
                // Then the gates. A step of one gate delay takes them
                // last rank first: each reads its inputs before the parts
                // driving them, of lower ranks, change them. Settling at
                // once takes them the other way instead, so each reads
                // what drives it as it already is. Parts in loops drive at
                // the end of the step either way.
                if self.at_once {
                    let p = self.settle_forwards();
                    if p != NONE {
                        last = p;
                    }
                } else {
                    self.code.core().dirty.swap_with_slice(&mut woken);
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
                }
                self.drain(0);
            }
            if changes.is_empty() {
                break;
            }
            for &(d, v, en) in &changes {
                let core = self.code.core();
                if core.driver_value[d as usize] != v || core.driver_enable[d as usize] != en {
                    self.drive(d, v, en);
                }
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

    /// How many bits net `n` has.
    pub fn net_width(&self, n: u32) -> u32 {
        self.slots[n as usize].bits.count_ones()
    }

    /// The value of net `n`.
    pub fn value(&self, n: u32) -> u64 {
        let slot = &self.slots[n as usize];
        from_word::<true>(self.code.values()[slot.word as usize], slot.place, &self.slots) & slot.bits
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

    /// True if the kernel has a part `name` (it leaves out the bus taps
    /// whose nets it joins).
    #[cfg(test)]
    pub(crate) fn has_part(&self, name: &str) -> bool {
        self.part_index.contains_key(name)
    }

    /// How many runs of its word the bits of net `name` are in: one for a
    /// net whose bits are in a row there.
    #[cfg(test)]
    pub(crate) fn runs_of(&self, name: &str) -> usize {
        self.slots[self.net(name).expect("a net") as usize].runs.len().max(1)
    }

    /// The parts the kernel runs by their own code (see
    /// [`Kernel::component`]) whose type is `type_name` (see
    /// [`Component::type_name`]), by name.
    pub fn parts_of_type(&self, type_name: &str) -> Vec<String> {
        self.parts
            .iter()
            .filter(|p| match &p.body {
                Body::Hosted { component, .. } | Body::Bits { component, .. } => {
                    component.type_name() == type_name
                }
                _ => false,
            })
            .map(|p| p.name.clone())
            .collect()
    }

    /// The parts with something for the user to see or work (see
    /// [`Component::device`]), by name.
    pub fn devices(&mut self) -> Vec<String> {
        self.parts
            .iter_mut()
            .filter_map(|p| match &mut p.body {
                Body::Hosted { component, .. } | Body::Bits { component, .. } => {
                    component.device().is_some().then(|| p.name.clone())
                }
                _ => None,
            })
            .collect()
    }

    /// Each clock's first rising edge, and its period.
    pub fn clocks(&self) -> Vec<(Time, Time)> {
        self.parts
            .iter()
            .filter_map(|p| match p.body {
                Body::Clock { high, low, phase, .. } => Some((phase, high + low)),
                _ => None,
            })
            .collect()
    }

    /// The simulation code of part `name`, if the kernel runs it that way
    /// (to read a screen).
    pub fn component(&self, name: &str) -> Option<&dyn Component> {
        let p = *self.part_index.get(name)?;
        match &self.parts[p as usize].body {
            Body::Hosted { component, .. } | Body::Bits { component, .. } => Some(component.as_ref()),
            _ => None,
        }
    }

    /// Mutable form of [`Kernel::component`] (to type on a keyboard). Call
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
            Body::Rom { mem } | Body::Ram { mem, .. } => Some(&mut self.code.core().memories[*mem as usize]),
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
