//! The kernel: a two-state engine for running a circuit as fast as it can
//! go.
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
//! A kernel has one of two timings. With [`Timing::Steps`], the faster, time
//! moves from clock edge to clock edge (and to the wake-ups parts ask for).
//! At each, the parts woken are settled in steps of one gate delay until
//! nothing changes:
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
//! With [`Timing::Delays`], for a circuit that depends on which of two parts
//! is quicker, time moves from change to change: what a part drives reaches
//! its nets after the part's own delay, by the simulator's rules, and every
//! part that a time's changes wake is computed once they have all been made.
//!
//! Gates, buffers, splits, merges, constants, clocks, inputs, ROMs, RAMs
//! and the chips with [`ChipCode`] are computed by the kernel itself. Other
//! parts run their own two-state code ([`Component::eval_bits`]) if they
//! have it, or else their simulation code in a [`PartHost`].
//!
//! Two kinds of [`Code`] do the work. [`Interpreted`] runs any circuit, and
//! looks up what each part reads and drives. What [`emit_code`] writes runs
//! one circuit, many times faster: its state and its loop are its own, with
//! nothing left to look up. For either, the [`Host`] runs the parts with
//! code of their own, except those whose type generated code can name, and
//! so call itself. Both do the same, step for step, so that one can be
//! checked against the other.

use std::cmp::Reverse;
use std::collections::{BTreeSet, BinaryHeap, HashMap, HashSet};

use dls_core::analysis::strongly_connected_components;
use dls_core::groups::{Run, WireGroups};
use dls_core::rings::{contact_rings, joined_nets};
use dls_core::sim::host::PartHost;
use dls_core::{
    BitIo, Codegen, Component, Delay, IdleEdges, PinDir, PinSpec, Standing, Strength, Time, Value,
};
use dls_format::{Netlist, NetlistPart, PartKind};
use dls_parts::analog::AnalogSwitch;
use dls_parts::dip::bits::ChipCode;
use dls_parts::dip::{DipChip, DipPinKind};
use dls_parts::storage::Held;
use dls_parts::{FlipFlopKind, GateOp, LatchKind, Ram, Rom};

mod code;
mod delayed;
mod emit;
mod interpreted;
mod profile;
mod settled;

use delayed::Delayed;
pub use emit::{WEB_BUILD, WEB_MODULE, emit_code, emit_program, emit_web_program};
pub use interpreted::{Interpreted, Started};

const NONE: u32 = u32::MAX;

/// In a wake code: a sequential part (the low bits are its index; a
/// combinational part's are its rank).
const SEQUENTIAL: u32 = 1 << 31;
/// In a wake code: for a clock pin with an edge that changes nothing, the
/// reader's pin and one, and which edge; else 0.
const CLOCK_SHIFT: u32 = 22;
const INDEX: u32 = (1 << CLOCK_SHIFT) - 1;
const IDLE_FALL: u32 = 1 << 29;
const IDLE_RISE: u32 = 2 << 29;
/// In `order`: a part whose drives wait for the end of the step (see
/// [`Part::held`]).
const HELD: u32 = 1 << 31;
/// In a net's place in its word (see [`Slot::place`]): its bits are not
/// in a row there, but in its runs (see [`Slot::runs`]). Only a net of two
/// bits or more can be.
const IN_RUNS: u32 = 1 << 31;

const CHANGED: &str = "the circuit has changed since its code was generated: generate it again";

/// When what a part drives reaches its nets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Timing {
    /// In steps: every gate takes one, and no time.
    #[default]
    Steps,
    /// After the part's own delay, as in the simulator, where a pulse
    /// shorter than that is swallowed.
    Delays,
}

/// Steps of one gate delay at one instant before giving up on the circuit
/// settling (an oscillating loop, of gates or through sequential parts); in
/// generated code, turns of either of its loops. With [`Timing::Delays`],
/// times over that changes come at one instant.
pub const SETTLE_LIMIT: u32 = 10_000;

/// The most parts of one type whose own code ([`Component::codegen`])
/// generated code calls, each with code written for its pins. That is
/// faster for a few parts (about 10% for ten small clocked parts); with
/// many, a jump to different code for each costs more than it saves, and
/// the kernel computes them all with one copy of its own.
pub const CODEGEN_PARTS: usize = 16;

/// A DIP chip's output pins that share a driver: (driver, the bits of the
/// chip's code's outputs it drives, each one's (bit, bit of the net)).
type DipDrive = (u32, u64, Vec<(u32, u32)>);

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
    /// Contacts, each joining two pins while it is closed. Their pins drive
    /// and are woken as a bus tap's are.
    Contacts(Contacts),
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
    /// A DIP chip's two-state code, for all of the chip or for some of its
    /// sections.
    Dip {
        code: &'static ChipCode,
        /// The input pins, each with its bit of the word the code reads.
        inputs: Vec<(usize, u32)>,
        outputs: Vec<DipDrive>,
        /// The outputs that are open collectors.
        open_collector: u64,
        /// Whether floating inputs read high.
        ttl: bool,
        /// Its registers, its outputs as last driven, and which of them
        /// were.
        registers: u64,
        out: u64,
        enabled: u64,
    },
    /// A ROM: its words are memory `mem`. Pins `addr`, `oe`, `data`.
    Rom {
        mem: u32,
    },
    /// A RAM: its words are memory `mem`. Pins `addr`, `d`, `we`, `clk`,
    /// `oe`, `q`.
    Ram {
        mem: u32,
    },
    /// The part's own two-state code ([`Component::eval_bits`]), with
    /// its pins' words, and what it last drove on each. Generated code has
    /// the simplest parts' written out in it (`inline`), and takes the
    /// others whose type it can name ([`Component::codegen`]) to call.
    Bits {
        component: Box<dyn Component>,
        values: Vec<u64>,
        floating: Vec<u64>,
        out: Vec<(u64, u64)>,
        wakeup: bool,
        inline: Option<Inline>,
        codegen: Option<Codegen>,
    },
    /// The part's own simulation code, and each pin as its host last had
    /// it: (value, floating bits).
    Hosted {
        component: Box<dyn Component>,
        host: Box<PartHost>,
        seen: Vec<(u64, u64)>,
    },
    /// A part generated code has taken, to call it itself.
    Taken,
}

/// See [`Body::Contacts`].
struct Contacts {
    by: Closer,
    /// What closes them: the levels of the input pins that do, the first in
    /// bit 0, or whether the lever is at `b`.
    levels: u64,
    contacts: Vec<Contact>,
    /// The poles that could close a ring with others: each one's common pin,
    /// which its other two come after, its ring, and its number there.
    in_rings: Vec<(usize, usize, usize)>,
    /// What comes through to each pin, kept to be used again: as
    /// [`Drivers::others`] has it.
    through: Vec<[u64; 4]>,
}

/// What closes contacts.
enum Closer {
    /// A lever set from outside.
    Lever,
    /// So many input pins, before all others.
    Pins(usize),
    /// A relay's coil, between the first two pins, and the times that its
    /// contacts take to move.
    Coil(Box<dls_parts::Relay>, Delay),
}

/// Contacts of double-throw poles that could close a ring, as
/// [`contact_rings`] finds them. Each of their pins drives what drives the
/// nets that closed contacts join its net to, but for the ring's own
/// contacts, which would hold on to what each other pass on.
struct Ring {
    nets: Vec<RingNet>,
    /// Each pole's nets, among those, and the driver that tells the ring's
    /// parts where its part has it thrown.
    poles: Vec<([usize; 3], u32)>,
}

struct RingNet {
    word: u32,
    /// Its place in the word, as a pin's.
    shift: u32,
    width: u32,
    /// Its drivers but the ring's contacts.
    others: Vec<u32>,
}

/// The added output of a part with contacts in a ring: where they are.
const POSITION: &str = "position";

/// Joins pins `a` and `b` while the bits `matter` of what closes its part's
/// contacts are `on`.
struct Contact {
    a: usize,
    b: usize,
    matter: u64,
    on: u64,
}

impl Contacts {
    /// A switch's: each pole's `c` meets `a`, or `b` with the lever at 1.
    fn of_switch(switch: &dls_parts::Throw) -> Contacts {
        Contacts::of_poles(Closer::Lever, switch.to_b(), 0, switch.poles())
    }

    /// A relay's, which are moved after `delay`.
    fn of_relay(relay: &dls_parts::Relay, delay: Delay) -> Contacts {
        let (pulled_in, poles) = (relay.pulled_in(), relay.poles());
        let first = dls_parts::Relay::COIL.len();
        Contacts::of_poles(Closer::Coil(Box::new(relay.clone()), delay), pulled_in, first, poles)
    }

    /// Those of `poles` poles, whose pins are from `first` on.
    fn of_poles(by: Closer, to_b: bool, first: usize, poles: u32) -> Contacts {
        let poles = poles as usize;
        let pole = |c: usize| [(c + 1, 0), (c + 2, 1)].map(|(b, on)| Contact { a: c, b, matter: 1, on });
        Contacts {
            by,
            levels: to_b as u64,
            contacts: (0..poles).flat_map(|k| pole(first + k * 3)).collect(),
            in_rings: Vec::new(),
            through: vec![[0; 4]; first + poles * 3],
        }
    }

    /// An analog switch chip's.
    fn of_chip(chip: &AnalogSwitch, pins: usize) -> Contacts {
        let (controls, switches) = chip.switches();
        let contact = |(a, b, matter, on)| Contact { a, b, matter: u64::from(matter), on: u64::from(on) };
        Contacts {
            by: Closer::Pins(controls),
            levels: 0,
            contacts: switches.map(contact).collect(),
            in_rings: Vec::new(),
            through: vec![[0; 4]; pins],
        }
    }
}

/// A part simple enough for generated code to have its two-state code
/// written out in it, with what its code depends on; its pins are those of
/// [`Component::pins`].
#[derive(Clone, Copy, Debug)]
enum Inline {
    Mux { select: u32 },
    Decoder,
    Encoder { select: u32 },
    Comparator { signed: bool },
    Alu,
    Adder,
    Register,
    Counter,
    FlipFlop { kind: FlipFlopKind },
    Latch { kind: LatchKind },
}

impl Inline {
    /// The two-state code of a part of `kind`, if it is a simple one.
    fn of(kind: Option<&PartKind>, component: &dyn Component) -> Option<Inline> {
        if !component.has_bits() {
            return None;
        }
        Some(match *kind? {
            PartKind::Mux { select, .. } => Inline::Mux { select },
            // More outputs than a word has bits are left to the part.
            PartKind::Decoder { select } if select <= 6 => Inline::Decoder,
            PartKind::Encoder { select } if select <= 6 => Inline::Encoder { select },
            PartKind::Comparator { signed, .. } => Inline::Comparator { signed },
            PartKind::Alu { .. } => Inline::Alu,
            PartKind::Adder { .. } => Inline::Adder,
            PartKind::Register { .. } => Inline::Register,
            // Its carry is kept above its count.
            PartKind::Counter { width, .. } if width < 64 => Inline::Counter,
            PartKind::DFlipFlop { .. } => Inline::FlipFlop { kind: FlipFlopKind::D },
            PartKind::TFlipFlop { .. } => Inline::FlipFlop { kind: FlipFlopKind::T },
            PartKind::JkFlipFlop { .. } => Inline::FlipFlop { kind: FlipFlopKind::Jk },
            PartKind::DLatch => Inline::Latch { kind: LatchKind::D },
            PartKind::SrLatch => Inline::Latch { kind: LatchKind::Sr },
            _ => return None,
        })
    }
}

/// A part in the kernel.
struct Part {
    name: String,
    /// The part of the netlist that it is, or that it is a section of, and
    /// which of that one's pins its own are, but for its position.
    origin: usize,
    pins: Vec<usize>,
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
    /// The pins that are clocks acting on their rising edge only
    /// ([`Component::rising_clocks`]), by pin: the kernel notes a fall
    /// without computing the part, and tells it which have risen.
    clocks: u64,
    /// The other clock edges that change nothing, by pin
    /// ([`Component::idle_edges`]): the kernel notes them without computing
    /// the part, and tells it of them before it next does.
    idle: IdleEdges,
    sequential: bool,
    /// Place in the combinational order, or `NONE` for a sequential part.
    rank: u32,
    /// True for a combinational part whose drives wait for the end of each
    /// step: one in a loop, read by a part computed after it in the step.
    held: bool,
    /// Whether some of its inputs matter only at times (see
    /// [`Reader::care`]).
    cares: bool,
}

impl Body {
    /// True for a part whose pins pass on what others drive: each has a
    /// strong driver and a weak one after it.
    fn passes(&self) -> bool {
        matches!(self, Body::Tap(_) | Body::Contacts(_))
    }
}

impl Part {
    /// All its drivers, in order: each that a pin has, and the weak one
    /// after it for a pin that passes on what others drive. The position of
    /// contacts in a ring (see [`POSITION`]) is a plain output.
    fn all_drivers(&self) -> Vec<u32> {
        let passes = self.body.passes();
        let pins = self.drivers.iter().enumerate().filter(|&(_, &d)| d != NONE);
        let mut all: Vec<u32> =
            pins.flat_map(|(pin, &d)| d..=d + (passes && pin < self.pins.len()) as u32).collect();
        all.sort_unstable();
        all.dedup();
        all
    }

    /// True for a part that the [`Host`] computes for generated code too.
    fn hosted(&self) -> bool {
        matches!(
            self.body,
            Body::Hosted { .. }
                | Body::Tap(_)
                | Body::Contacts(_)
                | Body::Bits { inline: None, codegen: None, .. }
        )
    }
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

/// A part that a change of a net wakes.
#[derive(Clone, Copy)]
struct Reader {
    /// Its wake code (see [`SEQUENTIAL`]).
    code: u32,
    /// The bits of the net that do.
    bits: u64,
    /// Those of the part's inputs that read them, by pin, or for a DIP chip
    /// by the bit of the word its code reads: with [`Timing::Delays`] they
    /// wake it only while it says that one of these matters
    /// ([`PinBits::care`](dls_core::PinBits::care)). [`ALWAYS`] if they
    /// always do.
    care: u64,
}

/// See [`Reader::care`].
const ALWAYS: u64 = !0;

/// A drive: (driver, value, enabled bits).
pub type Drive = (u32, u64, u64);

/// The nets and drivers a part the [`Host`] computes reads.
#[derive(Clone, Copy)]
pub struct Nets<'a> {
    /// Each net's value, and its bits that nothing drives (read as 0).
    pub values: &'a [u64],
    pub floating: &'a [u64],
    /// Each driver's value and enabled bits: only a bus tap reads them,
    /// those of the drivers on its nets.
    pub driver_value: &'a [u64],
    pub driver_enable: &'a [u64],
}

/// What runs a circuit: [`Interpreted`], or the code [`emit_code`] writes
/// for one circuit. It keeps the state of the nets and of the parts it
/// computes, and leaves the rest to a [`Host`]. Both do the same, step for
/// step.
///
/// An error is the part last computed in a loop that does not settle.
pub trait Code {
    /// A hash of the generated code: the kernel refuses code generated for
    /// another circuit, or for an earlier version of this one. None for
    /// [`Interpreted`], which runs any.
    const FINGERPRINT: Option<u64>;

    /// When what a part drives reaches its nets.
    fn timing(&self) -> Timing {
        Timing::Steps
    }

    /// Each net's value.
    fn values(&self) -> &[u64];

    /// Starts every part and settles the circuit: from where it settled in
    /// the simulator, if it did.
    fn start(&mut self, host: &mut Host) -> Result<(), u32>;

    /// Settles what has been woken, and then, if `until` is given, runs
    /// until then.
    fn run(&mut self, host: &mut Host, until: Option<Time>) -> Result<(), u32>;

    /// Marks part `p` to be computed.
    fn wake(&mut self, host: &Host, p: u32);

    /// Drives `value` from input part `p`.
    fn set_input(&mut self, host: &mut Host, p: u32, value: u64);

    /// Part `p`, if the code has taken it from the host.
    fn component(&self, _p: u32) -> Option<&dyn Component> {
        None
    }

    /// Mutable form of [`Code::component`].
    fn component_mut(&mut self, _p: u32) -> Option<&mut dyn Component> {
        None
    }

    /// The words of memory `mem`, if the code has taken it from the host.
    fn memory_mut(&mut self, _mem: u32) -> Option<&mut [u64]> {
        None
    }
}

/// A circuit, running two-state, with generated code `C` if it has some.
pub struct Kernel<C: Code = Interpreted> {
    code: C,
    host: Host,
}

/// A circuit as laid out for the kernel, and what runs the same whatever
/// computes the rest: the parts with code of their own, and the times they
/// and the clocks wait for.
pub struct Host {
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
    /// The words of each ROM and RAM, but for those generated code has
    /// taken, and how many each has.
    memories: Vec<Vec<u64>>,
    memory_lens: Vec<usize>,
    /// Range into `net_drivers` of each net.
    driver_ranges: Vec<(u32, u32)>,
    net_drivers: Vec<u32>,
    /// Range into `net_readers`: the parts a change of each net wakes.
    reader_ranges: Vec<(u32, u32)>,
    net_readers: Vec<Reader>,
    /// Range into `watchers`: the bus taps and contacts a change of any driver of each
    /// net wakes, but a change of the tap's own (the driver given, and
    /// its weak twin), as (wake code, driver).
    watcher_ranges: Vec<(u32, u32)>,
    watchers: Vec<(u32, u32)>,
    rings: Vec<Ring>,
    /// Each part's wake code.
    codes: Vec<u32>,
    /// Each driver's net; true for a weak one; and the bits of the net's
    /// word it drives. A driver's value and enabled bits are those of the
    /// word, not of the pin: a pin above the word's first bit drives
    /// shifted up.
    driver_net: Vec<u32>,
    driver_weak: Vec<bool>,
    driver_mask: Vec<u64>,
    /// The pins it drives for, with [`Timing::Delays`]: the bits of each,
    /// which change together, and its delay.
    driver_pins: Vec<Vec<(u64, Delay)>>,
    /// True for a driver that never lets go of its bits.
    driver_sure: Vec<bool>,
    /// True for one of those that shares bits with other drivers, but for
    /// constants. It counts as driving 0 from the start, before its part is
    /// first computed.
    driver_early: Vec<bool>,
    parts: Vec<Part>,
    part_index: HashMap<String, u32>,
    /// Combinational parts by rank.
    order: Vec<u32>,
    /// Wake-ups: (time, part), and the time of the first.
    timers: BinaryHeap<Reverse<(Time, u32)>>,
    next: Time,
    /// With [`Timing::Delays`], the changes on their way that are not kept
    /// elsewhere, and the delay that a hosted part, if it was the last
    /// computed, asked for each of its drives, `None` for its own.
    delayed: Delayed,
    asked: Vec<Option<Time>>,
    /// The inputs that matter to the part that was last computed with
    /// two-state code of its own (see [`Reader::care`]).
    care: u64,
    /// Parts computed so far.
    evaluations: u64,
    /// How the circuit stood once it had settled in the simulator, for the
    /// start.
    standing: Option<Standing>,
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
fn native(
    kind: Option<&PartKind>,
    component: &mut dyn Component,
    delay: Option<Delay>,
    pins: &[PinSpec],
) -> Option<Body> {
    use PartKind::*;
    if component.is_clock_source() {
        let clock = component.as_any()?.downcast_ref::<dls_parts::Clock>()?;
        let (high, low, phase) = clock.timing();
        return Some(Body::Clock { high, low, phase, level: false });
    }
    if let Some(tap) = component.as_any().and_then(|a| a.downcast_ref::<dls_parts::BusTap>()) {
        return Some(Body::Tap(tap.fields().to_vec()));
    }
    if let Some(switch) = component.as_any().and_then(|a| a.downcast_ref::<dls_parts::Throw>()) {
        return Some(Body::Contacts(Contacts::of_switch(switch)));
    }
    if let Some(relay) = component.as_any().and_then(|a| a.downcast_ref::<dls_parts::Relay>()) {
        let delay = delay.unwrap_or_else(|| component.default_delay());
        return Some(Body::Contacts(Contacts::of_relay(relay, delay)));
    }
    if let Some(chip) = component.as_any().and_then(|a| a.downcast_ref::<AnalogSwitch>()) {
        return Some(Body::Contacts(Contacts::of_chip(chip, pins.len())));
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
        Constant { .. } | Vcc | Gnd | PullUp { .. } | PullDown { .. } => {
            Body::Constant(first_drive(component)?)
        }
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

/// A bus tap's (bus net, field net, the field's first bit in the bus).
type TapJoin = (usize, usize, u32);

/// Instead of a pass pin's driver, where there is none.
const NO_DRIVER: u32 = u32::MAX - 1;

/// What a part with one output drives when it starts, two-state.
fn first_drive(component: &mut dyn Component) -> Option<u64> {
    let mut host = PartHost::new(&component.pins());
    let drives = host.evaluate(component, 0, true);
    drives.first().map(|(_, v)| two_state(v).0)
}

/// The parts of a loop (`scc`) in an order with few edges back: at each
/// turn, a part no other part left leads to comes first, one that leads to
/// no other comes last, and otherwise one that leads to the most more than
/// lead to it comes next (Eades, Lin and Smyth).
fn loop_order(adjacency: &[Vec<u32>], mut scc: Vec<u32>) -> Vec<u32> {
    // Past this the search takes longer than it saves.
    if scc.len() < 3 || scc.len() > 2000 {
        return scc;
    }
    scc.sort_unstable();
    let (mut first, mut last) = (Vec::with_capacity(scc.len()), Vec::new());
    while !scc.is_empty() {
        let left: std::collections::HashSet<u32> = scc.iter().copied().collect();
        let mut into: HashMap<u32, i64> = HashMap::new();
        for &a in &scc {
            for &b in adjacency[a as usize].iter().filter(|&&b| b != a && left.contains(&b)) {
                *into.entry(b).or_default() += 1;
            }
        }
        let out =
            |a: u32| adjacency[a as usize].iter().filter(|&&b| b != a && left.contains(&b)).count() as i64;
        let score = |a: u32| (out(a), into.get(&a).copied().unwrap_or(0));
        // The first of the best, for the order to be the same every time.
        let sink = scc.iter().position(|&a| score(a).0 == 0);
        let at = sink.unwrap_or_else(|| {
            let best = |&(_, &a): &(usize, &u32)| {
                let (out, into) = score(a);
                (into == 0, out - into)
            };
            let mut all = scc.iter().enumerate();
            let start = all.next().expect("parts are left");
            all.fold(start, |b, x| if best(&x) > best(&b) { x } else { b }).0
        });
        let a = scc.remove(at);
        if sink.is_some() { &mut last } else { &mut first }.push(a);
    }
    first.extend(last.into_iter().rev());
    first
}

/// A part's 4-state drive as two-state: (value, enabled bits). `Z` bits
/// are let go; `X` bits drive 0.
fn two_state(value: &Value) -> (u64, u64) {
    let (val, m) = value.to_planes_u64().unwrap_or((0, 0));
    let z = m & !val;
    (val & !m, mask(value.width()) & !z)
}

impl Kernel {
    /// Builds a kernel for a flattened circuit and starts it.
    pub fn new(netlist: Netlist) -> Result<Kernel, KernelError> {
        Kernel::with_timing(netlist, Timing::Steps)
    }

    /// The same, with `timing`.
    pub fn with_timing(netlist: Netlist, timing: Timing) -> Result<Kernel, KernelError> {
        let standing = settled::standing(&netlist);
        let mut host = Host::build(netlist, timing)?;
        host.standing = standing;
        let code = Interpreted::new(&host, timing);
        Kernel::start(code, host)
    }
}

impl<C: Code> Kernel<C> {
    /// Builds a kernel for a flattened circuit that runs `code`, generated
    /// for it by [`emit_code`], and starts it.
    pub fn with_code(netlist: Netlist, code: C) -> Result<Kernel<C>, KernelError> {
        let standing = settled::standing(&netlist);
        let mut host = Host::build(netlist, code.timing())?;
        host.standing = standing;
        if C::FINGERPRINT.is_some_and(|f| f != host.fingerprint(code.timing())) {
            return Err(KernelError::Build(CHANGED.into()));
        }
        Kernel::start(code, host)
    }

    fn start(mut code: C, mut host: Host) -> Result<Kernel<C>, KernelError> {
        let started = code.start(&mut host);
        let k = Kernel { code, host };
        k.settled(started)?;
        Ok(k)
    }

    /// A run's result, with the part that does not settle by name.
    fn settled(&self, result: Result<(), u32>) -> Result<(), KernelError> {
        result.map_err(|p| KernelError::Unsettled {
            time: self.host.now,
            part: self.host.parts.get(p as usize).map_or_else(String::new, |p| p.name.clone()),
        })
    }

    /// Runs until `until`, or not at all if that has passed: a kernel starts
    /// at the time at which its circuit has settled.
    pub fn run_until(&mut self, until: Time) -> Result<(), KernelError> {
        let until = until.max(self.host.now);
        let result = self.code.run(&mut self.host, Some(until));
        self.settled(result)
    }

    /// Computes everything woken until nothing changes.
    fn settle(&mut self) -> Result<(), KernelError> {
        let result = self.code.run(&mut self.host, None);
        self.settled(result)
    }

    /// When what a part drives reaches its nets.
    pub fn timing(&self) -> Timing {
        self.code.timing()
    }

    /// Simulated time.
    pub fn now(&self) -> Time {
        self.host.now
    }

    /// Parts computed so far.
    pub fn evaluations(&self) -> u64 {
        self.host.evaluations
    }

    /// The net named `name`.
    pub fn net(&self, name: &str) -> Option<u32> {
        self.host.net_index.get(name).copied()
    }

    /// How many bits net `n` has.
    pub fn net_width(&self, n: u32) -> u32 {
        self.host.slots[n as usize].bits.count_ones()
    }

    /// The value of net `n`.
    pub fn value(&self, n: u32) -> u64 {
        let slots = &self.host.slots;
        let slot = &slots[n as usize];
        from_word::<true>(self.code.values()[slot.word as usize], slot.place, slots) & slot.bits
    }

    pub fn net_names(&self) -> &[String] {
        &self.host.net_names
    }

    /// Sets an input part (a switch or button) from outside.
    pub fn set_input(&mut self, part: &str, value: u64) -> Result<(), KernelError> {
        let p =
            *self.host.part_index.get(part).ok_or_else(|| KernelError::Build(format!("no part {part}")))?;
        match &mut self.host.parts[p as usize].body {
            Body::Input(v) => {
                *v = value;
                self.code.set_input(&mut self.host, p, value);
            }
            Body::Contacts(contacts) if matches!(contacts.by, Closer::Lever) => {
                contacts.levels = value;
                self.code.wake(&self.host, p);
            }
            _ => return Err(KernelError::Build(format!("{part} is not an input"))),
        }
        self.settle()
    }

    /// True if the kernel has a part `name` (it leaves out the bus taps
    /// whose nets it joins).
    #[cfg(test)]
    pub(crate) fn has_part(&self, name: &str) -> bool {
        self.host.part_index.contains_key(name)
    }

    /// How many runs of its word the bits of net `name` are in: one for a
    /// net whose bits are in a row there.
    #[cfg(test)]
    pub(crate) fn runs_of(&self, name: &str) -> usize {
        self.host.slots[self.net(name).expect("a net") as usize].runs.len().max(1)
    }

    /// Part `p`'s own code, wherever it is kept.
    fn part(&self, p: u32) -> Option<&dyn Component> {
        match &self.host.parts[p as usize].body {
            Body::Hosted { component, .. } | Body::Bits { component, .. } => Some(component.as_ref()),
            Body::Contacts(Contacts { by: Closer::Coil(relay, _), .. }) => Some(relay.as_ref()),
            Body::Taken => self.code.component(p),
            _ => None,
        }
    }

    fn part_mut(&mut self, p: u32) -> Option<&mut dyn Component> {
        match &mut self.host.parts[p as usize].body {
            Body::Hosted { component, .. } | Body::Bits { component, .. } => Some(component.as_mut()),
            Body::Taken => self.code.component_mut(p),
            _ => None,
        }
    }

    /// The parts the kernel runs by their own code (see
    /// [`Kernel::component`]) whose type is `type_name` (see
    /// [`Component::type_name`]), by name.
    pub fn parts_of_type(&self, type_name: &str) -> Vec<String> {
        (0..self.host.parts.len())
            .filter(|&p| self.part(p as u32).is_some_and(|c| c.type_name() == type_name))
            .map(|p| self.host.parts[p].name.clone())
            .collect()
    }

    /// The parts with something for the user to see or work (see
    /// [`Component::device`]), by name.
    pub fn devices(&mut self) -> Vec<String> {
        let device = |k: &mut Self, p: usize| k.part_mut(p as u32).is_some_and(|c| c.device().is_some());
        let mut names = Vec::new();
        for p in 0..self.host.parts.len() {
            if device(self, p) {
                names.push(self.host.parts[p].name.clone());
            }
        }
        names
    }

    /// Each clock's first rising edge, and its period.
    pub fn clocks(&self) -> Vec<(Time, Time)> {
        self.host
            .parts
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
        self.part(*self.host.part_index.get(name)?)
    }

    /// Mutable form of [`Kernel::component`] (to type on a keyboard). Call
    /// [`Kernel::wake_part`] after changing it.
    pub fn component_mut(&mut self, name: &str) -> Option<&mut dyn Component> {
        self.part_mut(*self.host.part_index.get(name)?)
    }

    /// The words of ROM or RAM `name`. Call [`Kernel::wake_part`] after
    /// changing them.
    pub fn memory_mut(&mut self, name: &str) -> Option<&mut [u64]> {
        let p = *self.host.part_index.get(name)?;
        let mem = match &self.host.parts[p as usize].body {
            Body::Rom { mem } | Body::Ram { mem } => *mem,
            _ => return None,
        };
        // Generated code keeps the words itself.
        match self.code.memory_mut(mem) {
            Some(words) => Some(words),
            None => Some(&mut self.host.memories[mem as usize]),
        }
    }

    /// What the RAM, EEPROM or card slot `name` holds, as
    /// [`dls_parts::storage::held`] gives it; `None` if there is no such
    /// part, or no card in it.
    pub fn held(&mut self, name: &str) -> Option<Held> {
        if let Some(part) = self.component(name) {
            return dls_parts::storage::held(part.as_any()?);
        }
        Some(Held::Words(self.memory_mut(name)?.iter().copied().map(Some).collect()))
    }

    /// Computes part `name` again, as after a change from outside.
    pub fn wake_part(&mut self, name: &str) -> Result<(), KernelError> {
        if let Some(&p) = self.host.part_index.get(name) {
            self.code.wake(&self.host, p);
        }
        self.settle()
    }
}

/// With no more inputs than this a DIP chip, such as a gate, is computed as
/// soon as it is asked whether they matter.
const GATE_INPUTS: usize = 2;

/// When each input of a chip matters ([`ChipStep`](dls_parts::dip::bits::ChipStep)),
/// by the bit of the word its code reads: a bit for each of 64 times that it
/// is run, with made-up inputs.
fn when_inputs_matter(code: &ChipCode) -> [u64; 64] {
    let (mut when, mut seed, mut registers) = ([0; 64], 0x9e37_79b9_7f4a_7c15u64, 0);
    let mut random = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let inputs = mask(code.inputs.len() as u32);
    for time in 0..64 {
        let (x, mut care) = (random() & inputs, 0);
        (code.step)(x, random() & code.clocks & x, &mut registers, &mut care);
        for (bit, when) in when.iter_mut().enumerate() {
            *when |= (care >> bit & 1) << time;
        }
    }
    when
}

/// What part `p` is to the kernel: itself, or if it is a DIP chip with
/// sections that work apart, such as the gates of a 7400, a part for each
/// of them. Those that drive bits of the same word stay together, to drive
/// them at once, and those that drive nothing are left out.
fn sections(p: NetlistPart, slots: &[Slot]) -> Vec<NetlistPart> {
    let chip = p.component.as_any().and_then(|a| a.downcast_ref::<DipChip>());
    let Some((chip, code)) = chip.and_then(|c| Some((c, c.bit_code()?))) else { return vec![p] };
    if code.sections.len() == 1 {
        return vec![p];
    }
    let wired = |name: &str| p.pins.iter().find(|(n, _)| n == name).map(|&(_, net)| net);
    // Each part: the words it drives, its name, and its bits of the code's
    // inputs and outputs.
    let mut parts: Vec<(Vec<u32>, String, u64, u64)> = Vec::new();
    for &(inputs, outputs) in code.sections {
        let bit = |number: u8| code.outputs.iter().position(|&n| n == number);
        let driven: Vec<(&str, u32)> = chip
            .package_pins()
            .iter()
            .filter(|pin| bit(pin.number).is_some_and(|bit| outputs >> bit & 1 == 1))
            .filter_map(|pin| Some((pin.name, slots[wired(pin.name)?].word)))
            .collect();
        let Some((first, _)) = driven.first() else { continue };
        let words: Vec<u32> = driven.iter().map(|d| d.1).collect();
        match parts.iter_mut().find(|part| part.0.iter().any(|w| words.contains(w))) {
            Some(part) => {
                part.0.extend(words);
                part.2 |= inputs;
                part.3 |= outputs;
            }
            None => parts.push((words, format!("{}.{first}", p.name), inputs, outputs)),
        }
    }
    parts
        .into_iter()
        .map(|(_, name, inputs, outputs)| {
            let component = chip.sections(inputs, outputs);
            let has = |name: &str| component.package_pins().iter().any(|pin| pin.name == name);
            NetlistPart {
                name,
                kind: p.kind.clone(),
                pins: p.pins.iter().filter(|(name, _)| has(name)).cloned().collect(),
                component: Box::new(component),
                delay: p.delay,
                saved: false,
            }
        })
        .collect()
}

impl Host {
    /// Lays out a flattened circuit, to be run with `timing`.
    fn build(netlist: Netlist, timing: Timing) -> Result<Host, KernelError> {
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
        let mut taps: Vec<(usize, Vec<TapJoin>)> = Vec::new();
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
            taps.push((i, fields));
        }
        // The double-throw contacts that could close a ring: each one's part
        // and number in it, with the nets of its pins. An unwired pin has
        // one of its own.
        let mut poles: Vec<(String, usize, [usize; 3])> = Vec::new();
        let mut unwired = net_widths.len()..;
        for p in &netlist.parts {
            let contacts = p.component.contacts();
            let pins = if contacts.is_empty() { Vec::new() } else { p.component.pins() };
            for (k, pole) in contacts.into_iter().enumerate() {
                let nets = pole.map(|pin| {
                    let wired = p.pins.iter().find(|(name, _)| *name == pins[pin].name).map(|&(_, net)| net);
                    wired.or_else(|| unwired.next()).expect("there is always another")
                });
                poles.push((p.name.clone(), k, nets));
            }
        }
        let all: Vec<[u32; 3]> = poles.iter().map(|(_, _, nets)| nets.map(|net| net as u32)).collect();
        let rings = contact_rings(&all);
        let in_rings: HashSet<&str> = rings.iter().flatten().map(|&k| poles[k].0.as_str()).collect();
        // With the parts' delays, so does one that a contact is on the wires
        // of, as in the simulator: what it passes on comes after what it is
        // from, and a part clocked in between takes what was there before.
        // Without them, only one that a ring of contacts is on.
        if timing == Timing::Delays || !rings.is_empty() {
            let is_tap = |i: usize| taps.iter().any(|t| t.0 == i);
            let mut contacts: Vec<usize> = Vec::new();
            for p in netlist.parts.iter().enumerate().filter(|&(i, _)| !is_tap(i)).map(|(_, p)| p) {
                let pins = p.component.pins();
                let pass = |name: &str| pins.iter().any(|s| s.dir == PinDir::Pass && s.name == name);
                contacts.extend(p.pins.iter().filter(|(name, _)| pass(name)).map(|&(_, net)| net));
            }
            if timing != Timing::Delays {
                let wired = |&net: &usize| net < net_widths.len();
                contacts = rings.iter().flatten().flat_map(|&k| poles[k].2).filter(wired).collect();
            }
            if !contacts.is_empty() {
                let mut all = WireGroups::new(&net_widths, None);
                taps.iter().for_each(|(_, fields)| _ = all.join_all(fields.iter().copied()));
                let layout = all.layout();
                let on: HashSet<usize> = contacts.iter().filter_map(|&net| layout.group(net)).collect();
                taps.retain(|(_, fields)| {
                    fields.first().and_then(|f| layout.group(f.0)).is_none_or(|group| !on.contains(&group))
                });
            }
        }
        let mut joins = WireGroups::new(&net_widths, Some(64));
        let mut left_out = vec![false; netlist.parts.len()];
        for (i, fields) in taps {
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
        let mut driver_pins: Vec<Vec<(u64, Delay)>> = Vec::new();
        let mut driver_sure: Vec<bool> = Vec::new();
        // The pins that wake their part, by net, those of a part together.
        let mut wakes: Vec<(u32, Reader)> = Vec::new();
        // Every input pin's (net, (part, its bits)), sampled or not.
        let mut reads: Vec<(u32, (u32, u64))> = Vec::new();
        // Every bus tap's pin: (net, (part, its driver)).
        let mut watches: Vec<(u32, (u32, u32))> = Vec::new();
        let mut left_out = left_out.into_iter();
        let kept: Vec<(usize, Vec<_>, NetlistPart)> = (netlist.parts.into_iter())
            .enumerate()
            .filter(|_| !left_out.next().unwrap_or(false))
            .flat_map(|(origin, p)| {
                let all: Vec<_> = p.component.pins().into_iter().map(|pin| pin.name).collect();
                sections(p, &slots).into_iter().map(move |p| (origin, all.clone(), p))
            })
            .collect();
        for (origin, all_pins, mut p) in kept {
            let mut pins = p.component.pins();
            if in_rings.contains(p.name.as_str()) {
                pins.push(PinSpec::output(POSITION, 1));
            }
            let pins = pins;
            let mut nets = Vec::with_capacity(pins.len());
            let mut shifts = Vec::with_capacity(pins.len());
            let mut drivers = Vec::with_capacity(pins.len());
            let body = native(p.kind.as_ref(), p.component.as_mut(), p.delay, &pins);
            let passes = body.as_ref().is_some_and(Body::passes);
            if !passes && pins.iter().any(|s| s.dir == PinDir::Pass) {
                return Err(err(format!("{}: the kernel does not run this part's switch contacts", p.name)));
            }
            let inline = match &body {
                Some(_) => None,
                None => Inline::of(p.kind.as_ref(), p.component.as_ref()),
            };
            let dip = p.component.as_any().and_then(|a| a.downcast_ref::<DipChip>());
            let dip = dip.filter(|c| c.bit_code().is_some());
            // A memory that is not told when to drive always does.
            let memory_drives = p.component.as_any().is_some_and(|a| a.is::<Rom>() || a.is::<Ram>())
                && !p.pins.iter().any(|(n, _)| n == "oe");
            // Whether a pin's driver never lets go of its net.
            let sure = |pin: usize| match &body {
                Some(Body::TriState | Body::Tap(_) | Body::Contacts(_)) => false,
                Some(_) => true,
                None => match dip {
                    Some(chip) => chip.package_pins()[pin].kind == DipPinKind::Output,
                    None => inline.is_some() || memory_drives,
                },
            };
            // A part whose code drives all its output pins at once can
            // drive the pins that land in one word of a net as one
            // driver: fewer drivers to resolve, and one update instead
            // of one a pin. A bus tap drives each side of a pin apart,
            // and a hosted part only the pins it says changed.
            let merge = match &body {
                Some(Body::Split(_)) => true,
                Some(_) => false,
                None => p.component.has_bits(),
            };
            // What comes from outside, or from a part's own clock, comes at
            // once.
            let delay = match &body {
                Some(Body::Clock { .. } | Body::Input(_) | Body::Constant(_)) => Delay::ZERO,
                // Signals pass through a relay at once: its delay is that
                // of its contacts.
                Some(Body::Contacts(Contacts { by: Closer::Coil(..), .. })) => Delay::ZERO,
                // Contacts take their own time, whatever the circuit says.
                Some(_) if passes => {
                    let own = p.component.default_delay();
                    Delay { mode: p.delay.map_or(own.mode, |d| d.mode), ..own }
                }
                _ => p.delay.unwrap_or_else(|| p.component.default_delay()),
            };
            let undelayed = p.component.undelayed();
            let delay = |pin: usize| if pin < 64 && undelayed >> pin & 1 == 1 { Delay::ZERO } else { delay };
            // The output pin before this one, if its driver can take more
            // bits: (net, weak, driver).
            let mut group: Option<(u32, bool, u32)> = None;
            // Its clocks that act on their rising edge only, and its other
            // edges that do nothing.
            let clocked = p.component.is_sequential() && p.component.has_bits();
            let rising = if clocked { p.component.rising_clocks() } else { 0 };
            let mut idle = if clocked { p.component.idle_edges() } else { IdleEdges::default() };
            let a_clock = |spec: &PinSpec| spec.is_input() && !spec.sampled && spec.width == 1;
            let clock_pins =
                pins.iter().take(64).enumerate().fold(0, |m, (i, s)| m | (a_clock(s) as u64) << i);
            idle.falls &= clock_pins & !rising;
            idle.rises &= clock_pins & !idle.falls;
            // When each input matters: the bit of it that its code says that
            // by, and a word that is the same for those that matter together.
            let waking = pins.iter().filter(|s| s.is_input() && !s.sampled).count();
            let when = dip.and_then(|chip| Some((chip, chip.bit_code()?))).filter(|_| waking > GATE_INPUTS);
            let when = when.map(|(chip, code)| (chip, code, when_inputs_matter(code)));
            let ignored = if p.component.has_bits() { p.component.may_ignore() } else { 0 };
            let when = |pin: usize| match when {
                Some((chip, code, when)) => {
                    let number = chip.package_pins()[pin].number;
                    let bit =
                        code.inputs.iter().position(|&n| n == number).expect("the code has all its pins");
                    if when[bit] == ALWAYS { (ALWAYS, ALWAYS) } else { (1 << bit, when[bit]) }
                }
                None if pin < 64 && ignored >> pin & 1 == 1 => (1 << pin, 1 << pin),
                None => (ALWAYS, ALWAYS),
            };
            // Its pins that wake it: (net, when they matter, reader).
            let mut waking: Vec<(u32, u64, Reader)> = Vec::new();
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
                    let d = match group {
                        // The pin before it drives the same word, as
                        // strongly, and not these bits: one driver does
                        // both.
                        Some((n, w, d))
                            if merge && n == net && w == weak && driver_mask[d as usize] & bits == 0 =>
                        {
                            driver_mask[d as usize] |= bits;
                            driver_pins[d as usize].push((bits, delay(pin)));
                            driver_sure[d as usize] &= sure(pin);
                            d
                        }
                        _ => {
                            driver_net.push(net);
                            driver_weak.push(weak);
                            driver_mask.push(bits);
                            driver_pins.push(vec![(bits, delay(pin))]);
                            driver_sure.push(sure(pin));
                            if spec.dir == PinDir::Pass {
                                // Its weak twin.
                                driver_net.push(net);
                                driver_weak.push(true);
                                driver_mask.push(bits);
                                driver_pins.push(vec![(bits, delay(pin))]);
                                driver_sure.push(false);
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
                if spec.dir == PinDir::Pass {
                    watches.push((net, (parts.len() as u32, drivers[pin])));
                } else if spec.is_input() && !spec.sampled {
                    let is = |edges: u64| pin < 64 && edges >> pin & 1 == 1;
                    let clock = (pin as u32 + 1) << CLOCK_SHIFT;
                    let clock = match () {
                        _ if is(rising) => clock,
                        _ if is(idle.falls) => clock | IDLE_FALL,
                        _ if is(idle.rises) => clock | IDLE_RISE,
                        _ => 0,
                    };
                    if clock != 0 && spec.width != 1 {
                        return Err(err(format!("{}: clock pin {} is not one bit wide", p.name, spec.name)));
                    }
                    let (code, (care, when)) = (parts.len() as u32 | clock, when(pin));
                    let same = |w: &&mut (u32, u64, Reader)| (w.0, w.1, w.2.code) == (net, when, code);
                    match waking.iter_mut().find(same) {
                        Some((_, _, reader)) if clock == 0 => {
                            reader.bits |= bits;
                            reader.care |= care;
                        }
                        _ => waking.push((net, when, Reader { code, bits, care })),
                    }
                }
            }
            let cares = waking.iter().any(|w| w.2.care != ALWAYS);
            wakes.extend(waking.into_iter().map(|(net, _, reader)| (net, reader)));
            let sequential = match &body {
                Some(Body::Clock { .. } | Body::Input(_) | Body::Constant(_)) => true,
                Some(_) => false,
                None => p.component.is_sequential(),
            };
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
                None if dip.is_some() => {
                    let chip = dip.unwrap();
                    let code = chip.bit_code().unwrap();
                    let bit = |list: &[u8], number: u8| {
                        list.iter().position(|&n| n == number).expect("the code has all its pins") as u32
                    };
                    let mut inputs = Vec::new();
                    let mut outputs: Vec<DipDrive> = Vec::new();
                    let mut open_collector = 0;
                    // A package pin is one bit, so always in a row: its
                    // place is its bit of the net's word.
                    for (i, pin) in chip.package_pins().iter().enumerate() {
                        debug_assert!(shifts[i] & IN_RUNS == 0, "a package pin is one bit");
                        if matches!(pin.kind, DipPinKind::Input | DipPinKind::Bidir) {
                            inputs.push((i, bit(code.inputs, pin.number)));
                        }
                        if pin.kind != DipPinKind::Input {
                            let (d, bit) = (drivers[i], bit(code.outputs, pin.number));
                            if outputs.last().is_none_or(|g| g.0 != d) {
                                outputs.push((d, 0, Vec::new()));
                            }
                            let g = outputs.last_mut().unwrap();
                            g.1 |= 1 << bit;
                            g.2.push((bit, shifts[i]));
                            if pin.kind == DipPinKind::OpenCollector {
                                open_collector |= 1 << bit;
                            }
                        }
                    }
                    Body::Dip {
                        code,
                        inputs,
                        outputs,
                        open_collector,
                        ttl: chip.ttl_inputs(),
                        registers: 0,
                        out: 0,
                        enabled: 0,
                    }
                }
                None if p.component.has_bits() => Body::Bits {
                    inline,
                    codegen: p.component.codegen(),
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
            let pins_there = pins.iter().filter_map(|pin| all_pins.iter().position(|n| *n == pin.name));
            parts.push(Part {
                name: p.name,
                origin,
                pins: pins_there.collect(),
                body,
                nets,
                shifts,
                drivers,
                widths: pins.iter().map(|s| s.width).collect(),
                clocks: rising,
                idle,
                sequential,
                rank: NONE,
                held: false,
                cares,
            });
        }
        // The rings of contacts, whose parts look at all of their ring's
        // nets, and at where each other's contacts are.
        let part_of: HashMap<&str, usize> =
            parts.iter().enumerate().map(|(i, p)| (p.name.as_str(), i)).collect();
        let ring_poles: Vec<Vec<(usize, usize)>> = rings
            .iter()
            .map(|ring| ring.iter().map(|&k| (part_of[poles[k].0.as_str()], k)).collect())
            .collect();
        let mut laid_rings: Vec<Ring> = Vec::new();
        for (r, ring) in ring_poles.iter().enumerate() {
            let mut own: HashSet<u32> = HashSet::new();
            let mut nets: Vec<RingNet> = Vec::new();
            let mut index: HashMap<usize, usize> = HashMap::new();
            let mut laid: Vec<([usize; 3], u32)> = Vec::new();
            for &(i, k) in ring {
                let (_, number, pole) = &poles[k];
                let part = &mut parts[i];
                let Body::Contacts(contacts) = &mut part.body else {
                    return Err(err(format!(
                        "{}: the kernel does not run this part's switch contacts",
                        part.name
                    )));
                };
                let first = contacts.contacts[number * 2].a;
                contacts.in_rings.push((first, r, laid.len()));
                let position = part.nets.len() - 1;
                let at = [0, 1, 2].map(|n| {
                    let pin = first + n;
                    own.extend([part.drivers[pin], part.drivers[pin] + 1]);
                    *index.entry(pole[n]).or_insert_with(|| {
                        let (word, shift, width) = (part.nets[pin], part.shifts[pin], part.widths[pin]);
                        nets.push(RingNet { word, shift, width, others: Vec::new() });
                        nets.len() - 1
                    })
                });
                laid.push((at, part.drivers[position]));
            }
            for net in &mut nets {
                let bits = to_word::<true>(mask(net.width), net.shift, &slots);
                net.others = (0..driver_net.len())
                    .filter(|&d| driver_net[d] == net.word && driver_mask[d] & bits != 0)
                    .map(|d| d as u32)
                    .filter(|d| !own.contains(d))
                    .collect();
            }
            let members: BTreeSet<usize> = ring.iter().map(|&(i, _)| i).collect();
            for &i in &members {
                let mut watch = |word: u32, bits: u64| {
                    reads.push((word, (i as u32, bits)));
                    if !watches.iter().any(|&(net, (part, _))| (net, part) == (word, i as u32)) {
                        watches.push((word, (i as u32, NO_DRIVER)));
                    }
                };
                for net in &nets {
                    watch(net.word, to_word::<true>(mask(net.width), net.shift, &slots));
                }
                for &m in &members {
                    watch(*parts[m].nets.last().expect("it has a position"), 1);
                }
            }
            laid_rings.push(Ring { nets, poles: laid });
        }
        // Generated code calls a part's own code by its type only for a
        // few parts of the type.
        let mut of_type: HashMap<String, usize> = HashMap::new();
        for p in &parts {
            if let Body::Bits { inline: None, codegen: Some(c), .. } = &p.body {
                *of_type.entry(c.path.to_string()).or_default() += 1;
            }
        }
        for p in &mut parts {
            if let Body::Bits { inline: None, codegen, .. } = &mut p.body
                && codegen.as_ref().is_some_and(|c| of_type[c.path.as_ref()] > CODEGEN_PARTS)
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
        let (reader_ranges, mut net_readers) = group(n_nets, &wakes);
        // The combinational parts in order: an edge from each to the
        // combinational parts reading its outputs.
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
            for k in loop_order(&adjacency, scc) {
                let i = comb[k as usize];
                parts[i as usize].rank = order.len() as u32;
                order.push(i);
            }
        }
        // A step computes the parts last rank first, so that each reads
        // its inputs as they were before the step, but for a part that
        // reads one of a higher rank, as some do in a loop: that one's
        // drives are held until the end of the step.
        for (rank, entry) in order.iter_mut().enumerate() {
            let i = *entry as usize;
            let read_after = |&k: &u32| parts[comb[k as usize] as usize].rank < rank as u32;
            if adjacency[place[i] as usize].iter().any(read_after) {
                parts[i].held = true;
                *entry |= HELD;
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
            r.code = codes[(r.code & INDEX) as usize] | (r.code & !INDEX);
        }
        let (watcher_ranges, mut watchers) = group(n_nets, &watches);
        for (part, _) in &mut watchers {
            *part = codes[*part as usize];
        }

        let mut constant = vec![false; driver_net.len()];
        for p in parts.iter().filter(|p| matches!(p.body, Body::Constant(_))) {
            constant[p.drivers[0] as usize] = true;
        }
        let shares = |d: usize| {
            let (s, e) = driver_ranges[driver_net[d] as usize];
            let mut others = net_drivers[s as usize..e as usize].iter().map(|&e| e as usize);
            others.any(|e| e != d && !constant[e] && driver_mask[e] & driver_mask[d] != 0)
        };
        let driver_early =
            (0..driver_net.len()).map(|d| driver_sure[d] && !constant[d] && shares(d)).collect();

        let part_index = parts.iter().enumerate().map(|(i, p)| (p.name.clone(), i as u32)).collect();
        Ok(Host {
            now: 0,
            slots,
            net_names,
            net_index,
            word_names,
            masks: widths.iter().map(|&w| mask(w)).collect(),
            memory_lens: memories.iter().map(|m| m.len()).collect(),
            memories,
            driver_ranges,
            net_drivers,
            reader_ranges,
            net_readers,
            watcher_ranges,
            watchers,
            rings: laid_rings,
            codes,
            driver_net,
            driver_weak,
            driver_mask,
            driver_pins,
            driver_sure,
            driver_early,
            parts,
            part_index,
            order,
            timers: BinaryHeap::new(),
            next: Time::MAX,
            delayed: Delayed::new(std::iter::empty()),
            asked: Vec::new(),
            care: ALWAYS,
            evaluations: 0,
            standing: None,
        })
    }

    /// The part with wake code `code`.
    fn part_of(&self, code: u32) -> u32 {
        let index = code & INDEX;
        if code & SEQUENTIAL == 0 { self.order[index as usize] & !HELD } else { index }
    }

    /// The time parts are computed at.
    #[inline]
    pub fn now(&self) -> Time {
        self.now
    }

    #[inline]
    pub fn set_now(&mut self, now: Time) {
        self.now = now;
    }

    /// Counts parts as computed (see [`Kernel::evaluations`]).
    #[inline]
    pub fn count(&mut self, evaluations: u64) {
        self.evaluations += evaluations;
    }

    /// The time of the first wake-up asked for, or [`Time::MAX`].
    #[inline]
    pub fn next_timer(&self) -> Time {
        self.next
    }

    /// Asks for part `p` to be computed at `at`, or now if that has passed.
    pub fn wake_at(&mut self, at: Time, p: u32) {
        let at = at.max(self.now);
        self.next = self.next.min(at);
        self.timers.push(Reverse((at, p)));
    }

    /// The next part whose wake-up is at `now`, if there is one, told so if
    /// the host computes it.
    pub fn due(&mut self) -> Option<u32> {
        if self.next != self.now {
            return None;
        }
        let Reverse((_, p)) = self.timers.pop()?;
        self.next = self.timers.peek().map_or(Time::MAX, |&Reverse((t, _))| t);
        match &mut self.parts[p as usize].body {
            Body::Hosted { host, .. } => host.set_wakeup(),
            Body::Bits { wakeup, .. } => *wakeup = true,
            _ => {}
        }
        Some(p)
    }

    /// For generated code: takes part `p`, whose own two-state code it
    /// calls as type `T`'s ([`Component::codegen`]).
    pub fn take<T: Component>(&mut self, p: u32) -> T {
        let part = &mut self.parts[p as usize];
        let Body::Bits { component, .. } = std::mem::replace(&mut part.body, Body::Taken) else {
            unreachable!("{} has no two-state code to take", part.name);
        };
        let component: Box<dyn std::any::Any> = component;
        match component.downcast::<T>() {
            Ok(component) => *component,
            Err(_) => {
                panic!("{}: its code names {}, which it is not", part.name, std::any::type_name::<T>())
            }
        }
    }

    /// For generated code: what part `p`, which it is about to take, last
    /// drove on each of its `N` pins.
    pub fn outputs<const N: usize>(&self, p: u32) -> [(u64, u64); N] {
        match &self.parts[p as usize].body {
            Body::Bits { out, .. } => out.as_slice().try_into().expect("a drive for each pin"),
            _ => unreachable!("{} has no two-state code to take", self.parts[p as usize].name),
        }
    }

    /// For generated code: the registers of DIP chip `p`.
    pub fn registers(&self, p: u32) -> u64 {
        match &self.parts[p as usize].body {
            Body::Dip { registers, .. } => *registers,
            _ => unreachable!("{} is not a chip with registers", self.parts[p as usize].name),
        }
    }

    /// For generated code: what DIP chip `p` drives, by the bits of its
    /// code's outputs, and which of them it does.
    pub fn chip_drives(&self, p: u32) -> (u64, u64) {
        match &self.parts[p as usize].body {
            Body::Dip { out, enabled, .. } => (*out, *enabled),
            _ => unreachable!("{} is not a chip", self.parts[p as usize].name),
        }
    }

    /// For generated code: what it keeps of part `p`, whose two-state code
    /// is written out in it: what the part drives, each output at its place
    /// in one word, below that a flip-flop's or a latch's own state.
    pub fn inline_state(&self, p: u32) -> u64 {
        let part = &self.parts[p as usize];
        let Body::Bits { inline: Some(inline), out, .. } = &part.body else {
            unreachable!("{} has no code written out", part.name);
        };
        let of = |pin: usize| out[pin].0 & mask(part.widths[pin]);
        // With both outputs alike, set and reset at once, it holds 0.
        let holds = |q: usize| (of(q) & !of(q + 1)) | of(q) << 1 | of(q + 1) << 2;
        match inline {
            Inline::Register => of(2),
            Inline::Counter => of(2) | of(3) << part.widths[0],
            Inline::FlipFlop { kind: FlipFlopKind::Jk, .. } => holds(5),
            Inline::FlipFlop { .. } => holds(4),
            Inline::Latch { .. } => holds(2),
            Inline::Decoder => (2..part.nets.len()).fold(0, |all, pin| all | of(pin) << (pin - 2)),
            _ => unreachable!("{} keeps nothing", part.name),
        }
    }

    /// For generated code: takes the words of memory `mem`, `N` of them.
    pub fn take_memory<const N: usize>(&mut self, mem: u32) -> Box<[u64; N]> {
        let words = std::mem::take(&mut self.memories[mem as usize]).into_boxed_slice();
        words.try_into().unwrap_or_else(|_| unreachable!("the memory has {N} words"))
    }

    /// Tells part `p`, which runs its own two-state code, of the edges that
    /// changed nothing since it was last computed.
    pub fn clocks_moved(&mut self, p: u32, fell: u64, rose: u64) {
        if let Body::Bits { component, .. } = &mut self.parts[p as usize].body {
            component.clocks_moved(fell, rose);
        }
    }

    /// Which inputs matter to the part that [`Host::compute`] computed last,
    /// if it runs two-state code of its own, by pin.
    #[inline]
    pub fn cares(&self) -> u64 {
        self.care
    }

    /// Computes part `p`, which runs its own code or is a bus tap, from
    /// `nets`, and adds its drives to `drives`, changed or not. `rose` are
    /// its clocks that have risen since it was last computed, by pin. False
    /// if it drove nothing, not even what it did before.
    pub fn compute(
        &mut self,
        p: u32,
        init: bool,
        rose: u64,
        nets: Nets<'_>,
        drives: &mut Vec<Drive>,
    ) -> bool {
        let before = drives.len();
        self.care = ALWAYS;
        let part = &mut self.parts[p as usize];
        let slots = &self.slots;
        let (widths, shifts, drivers) = (&part.widths, &part.shifts, &part.drivers);
        let input = |pin: usize| {
            from_word::<true>(nets.values[part.nets[pin] as usize], shifts[pin], slots) & mask(widths[pin])
        };
        let float = |pin: usize| {
            from_word::<true>(nets.floating[part.nets[pin] as usize], shifts[pin], slots) & mask(widths[pin])
        };
        match &mut part.body {
            Body::Bits { component, values, floating, out, wakeup, .. } => {
                for pin in 0..widths.len() {
                    values[pin] = input(pin);
                    floating[pin] = float(pin);
                }
                let mut io =
                    BitIo::new(self.now, std::mem::take(wakeup), values, floating, out).with_rose(rose);
                if init {
                    component.init_bits(&mut io);
                } else {
                    component.eval_bits(&mut io);
                }
                let (wake, driven) = (io.wake_at(), io.driven());
                self.care = io.cares();
                // Pins that share a driver are driven together.
                let from = drives.len();
                for (pin, &(v, en)) in out.iter().enumerate() {
                    let d = drivers[pin];
                    if d == NONE {
                        continue;
                    }
                    let m = mask(widths[pin]);
                    let v = to_word::<true>(v & m, shifts[pin], slots);
                    let en = to_word::<true>(en & m, shifts[pin], slots);
                    match drives[from..].last_mut() {
                        Some(last) if last.0 == d => {
                            last.1 |= v;
                            last.2 |= en;
                        }
                        _ => drives.push((d, v, en)),
                    }
                }
                if let Some(t) = wake {
                    self.wake_at(t, p);
                }
                return driven;
            }
            Body::Hosted { component, host, seen } => {
                // Every pin reads what its net carries (a bidirectional
                // pin reads the bus); the host is told of those that
                // changed.
                for (pin, seen) in seen.iter_mut().enumerate() {
                    let now = (input(pin), float(pin));
                    if *seen != now {
                        *seen = now;
                        host.set_input(pin, Value::from_planes_u64(widths[pin], now.0, now.1));
                    }
                }
                drives.extend(host.evaluate(component.as_mut(), self.now, init).iter().map(|(pin, v)| {
                    let (val, en) = two_state(v);
                    let pin = *pin as usize;
                    let word = |v| to_word::<true>(v, shifts[pin], slots);
                    (drivers[pin], word(val), word(en))
                }));
                self.asked.clear();
                self.asked.extend_from_slice(host.delays());
                if let Some(t) = host.next_wake() {
                    self.wake_at(t, p);
                }
            }
            Body::Tap(fields) => {
                // Each side carries what the other side's other drivers
                // drive, strong and weak apart, and lets go where nothing
                // else drives.
                let all = Drivers {
                    value: nets.driver_value,
                    enable: nets.driver_enable,
                    mask: &self.driver_mask,
                    weak: &self.driver_weak,
                };
                let rest = |pin: usize| {
                    let (s, e) = self.driver_ranges[part.nets[pin] as usize];
                    all.others(drivers[pin], &self.net_drivers[s as usize..e as usize])
                        .map(|bits| from_word::<true>(bits, shifts[pin], slots))
                };
                let bus = rest(0);
                let mut up = [0u64; 4];
                let mut lo = 0;
                for (i, &w) in fields.iter().enumerate() {
                    let field = rest(i + 1);
                    let m = mask(w);
                    for (u, f) in up.iter_mut().zip(field) {
                        *u |= (f & m) << lo;
                    }
                    let d = drivers[i + 1];
                    let down = |k: usize| to_word::<true>(bus[k] >> lo & m, shifts[i + 1], slots);
                    drives.extend([(d, down(0), down(1)), (d + 1, down(2), down(3))]);
                    lo += w;
                }
                let d = drivers[0];
                let to_bus = |k: usize| to_word::<true>(up[k], shifts[0], slots);
                drives.extend([(d, to_bus(0), to_bus(1)), (d + 1, to_bus(2), to_bus(3))]);
            }
            Body::Contacts(Contacts { by, levels, contacts, in_rings, through }) => {
                let mut wake = None;
                match by {
                    Closer::Lever => {}
                    Closer::Pins(n) => *levels = (0..*n).fold(0, |all, pin| all | input(pin) << pin),
                    Closer::Coil(relay, delay) => {
                        // With an end that floats, no current flows.
                        let on = float(0) | float(1) == 0 && input(0) != input(1);
                        wake = relay.work(self.now, Some(on), *delay).map(|time| self.now + time);
                        *levels = relay.pulled_in() as u64;
                    }
                }
                // Each pin carries what the others of the pins its closed
                // contacts join it to drive.
                let all = Drivers {
                    value: nets.driver_value,
                    enable: nets.driver_enable,
                    mask: &self.driver_mask,
                    weak: &self.driver_weak,
                };
                let rest = |pin: usize| {
                    let (s, e) = self.driver_ranges[part.nets[pin] as usize];
                    all.others(drivers[pin], &self.net_drivers[s as usize..e as usize])
                        .map(|bits| from_word::<true>(bits, shifts[pin], slots) & mask(widths[pin]))
                };
                through.fill([0; 4]);
                for c in contacts.iter().filter(|c| *levels & c.matter == c.on) {
                    for (from, to) in [(c.a, c.b), (c.b, c.a)] {
                        for (t, x) in through[to].iter_mut().zip(rest(from)) {
                            *t |= x;
                        }
                    }
                }
                // Those in a ring take where they are from what all of its
                // parts see, as they go by each other's.
                for &(first, r, own) in in_rings.iter() {
                    let ring = &self.rings[r];
                    let to = |position: u32| match nets.driver_enable[position as usize] & 1 {
                        0 => None,
                        _ => Some(1 + (nets.driver_value[position as usize] & 1) as usize),
                    };
                    let closed = ring.poles.iter().filter_map(|(at, d)| to(*d).map(|to| (at[0], at[to])));
                    let groups = joined_nets(ring.nets.len(), closed);
                    let (at, position) = &ring.poles[own];
                    for k in 0..3 {
                        let onto = &mut through[first + k];
                        *onto = [0; 4];
                        if to(*position).is_none_or(|to| k != 0 && k != to) {
                            continue;
                        }
                        let joined = |&n: &usize| n != at[k] && groups[n] == groups[at[k]];
                        for net in (0..ring.nets.len()).filter(joined).map(|n| &ring.nets[n]) {
                            let there = all
                                .others(NO_DRIVER, &net.others)
                                .map(|bits| from_word::<true>(bits, net.shift, slots) & mask(net.width));
                            onto.iter_mut().zip(there).for_each(|(t, x)| *t |= x);
                        }
                    }
                }
                if !in_rings.is_empty() {
                    let position = drivers.last().expect("it has a position");
                    drives.push((*position, *levels & 1, 1));
                }
                for (pin, t) in through.iter().enumerate().filter(|&(pin, _)| drivers[pin] != NONE) {
                    let word = |k: usize| to_word::<true>(t[k], shifts[pin], slots);
                    let d = drivers[pin];
                    drives.extend([(d, word(0), word(1)), (d + 1, word(2), word(3))]);
                }
                if let Some(at) = wake {
                    self.wake_at(at, p);
                }
            }
            _ => unreachable!("{} has no code of its own", part.name),
        }
        drives.len() > before
    }
}
