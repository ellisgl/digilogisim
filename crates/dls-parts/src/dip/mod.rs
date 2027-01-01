//! Chips in dual in-line packages: the 7400 and 4000 series, and the small
//! chips of the Am2900 family.
//!
//! Each chip is a [`DipDef`]: its pinout, written as on the datasheet's
//! connection diagram, and a function that computes the outputs from the
//! pins, addressed by pin number. Every pin is one bit wide and named as
//! on the datasheet, with active-low names starting with `~`.

mod am2900;
pub mod bits;
pub mod bus;
mod cmos;
mod ttl;

use dls_core::{BitIo, Component, Delay, EvalContext, Logic, NS, PinSpec, Time, Value, WordIo, WordPins};

use crate::edge::Edge;

pub use am2900::AM2900;
pub use cmos::CMOS;
pub use ttl::TTL;

/// What a package pin does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DipPinKind {
    Input,
    Output,
    /// Output that is high impedance when disabled.
    TriState,
    /// Open-collector (open-drain) output: pulls low, or lets go; needs a
    /// pull-up resistor to go high.
    OpenCollector,
    /// Both an input and a tri-state output, like a bus transceiver's.
    Bidir,
    /// Supply pin: shown on the package, not simulated.
    Power,
    /// Not connected inside the chip.
    NoConnect,
}

/// One pin of a package.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DipPin {
    /// Pin number, from 1.
    pub number: u8,
    pub name: &'static str,
    pub kind: DipPinKind,
    /// It drives only what nothing else does, as a pull-up or pull-down
    /// resistor: any other output on the net wins.
    pub weak: bool,
}

/// The pins a chip's function reads and writes, by pin number.
#[derive(Clone)]
pub struct Pins {
    /// Input levels now. A TTL input left floating reads high.
    now: [Logic; 41],
    /// Input levels at the evaluation before this one, to find edges.
    before: [Logic; 41],
    /// The pins that have had a known level before this evaluation, a bit
    /// for each: see [`crate::edge`].
    seen: u64,
    /// Output levels to drive.
    out: [Logic; 41],
    /// Free for the chip's registers and counters.
    pub state: [u64; 8],
    /// Free for chips with memory.
    pub mem: Vec<u8>,
}

impl Pins {
    fn new() -> Pins {
        Pins {
            now: [Logic::X; 41],
            before: [Logic::X; 41],
            seen: 0,
            out: [Logic::X; 41],
            state: [0; 8],
            mem: Vec::new(),
        }
    }

    /// The level on pin `n`.
    pub fn get(&self, n: u8) -> Logic {
        self.now[n as usize]
    }

    /// Pin `n` as a known level, or `None` for X.
    pub fn level(&self, n: u8) -> Option<bool> {
        match self.now[n as usize] {
            Logic::Zero => Some(false),
            Logic::One => Some(true),
            _ => None,
        }
    }

    /// True if pin `n` is high now (an unknown level counts as neither
    /// high nor low: both `high` and `low` are false).
    pub fn high(&self, n: u8) -> bool {
        self.now[n as usize] == Logic::One
    }

    pub fn low(&self, n: u8) -> bool {
        self.now[n as usize] == Logic::Zero
    }

    /// Whether pin `n` went from low to high since the last evaluation.
    pub(crate) fn rose(&self, n: u8) -> Edge {
        Edge::rising(self.before[n as usize], self.now[n as usize], self.seen >> n & 1 == 1)
    }

    /// Whether pin `n` went from high to low since the last evaluation.
    pub(crate) fn fell(&self, n: u8) -> Edge {
        Edge::falling(self.before[n as usize], self.now[n as usize], self.seen >> n & 1 == 1)
    }

    /// Has the chip do what it does on a clock's edge, `act`, if there was
    /// one. That changes the number in `state[value]`, which is unknown
    /// while `state[unknown]` is not 0: as it is after an edge that may not
    /// have been, if it would have changed anything.
    pub(crate) fn on(&mut self, edge: Edge, [value, unknown]: [usize; 2], act: impl FnOnce(&mut Pins)) {
        let held = (self.state[value], self.state[unknown]);
        if edge != Edge::No {
            act(self);
        }
        if edge == Edge::Maybe && held != (self.state[value], self.state[unknown]) {
            self.state[unknown] = 1;
        }
    }

    /// [`Pins::on`] for a chip that knows of each bit of `state[value]`
    /// whether it is unknown: `state[unknown]` has the bits that are.
    pub(crate) fn on_bits(&mut self, edge: Edge, [value, unknown]: [usize; 2], act: impl FnOnce(&mut Pins)) {
        let held = (self.state[value], self.state[unknown]);
        if edge != Edge::No {
            act(self);
        }
        if edge == Edge::Maybe {
            self.state[unknown] |= held.1 | (held.0 ^ self.state[value]);
        }
    }

    /// Drives pins from the bits of a number, first pin least significant,
    /// of which those in `unknown` are not known.
    pub(crate) fn set_bits(&mut self, pins: &[u8], value: u64, unknown: u64) {
        for (i, &n) in pins.iter().enumerate() {
            let known = unknown >> i & 1 == 0;
            self.set(n, if known { Logic::from(value >> i & 1 == 1) } else { Logic::X });
        }
    }

    /// Pins as a number, first pin least significant; `None` if any is not
    /// a known level.
    pub fn bus(&self, pins: &[u8]) -> Option<u64> {
        let mut v = 0;
        for (i, &n) in pins.iter().enumerate() {
            v |= (self.level(n)? as u64) << i;
        }
        Some(v)
    }

    /// The levels on pins as a number, first pin least significant, and
    /// which of its bits are not known.
    pub(crate) fn bits(&self, pins: &[u8]) -> (u64, u64) {
        pins.iter().enumerate().fold((0, 0), |(value, unknown), (i, &n)| match self.level(n) {
            Some(high) => (value | (high as u64) << i, unknown),
            None => (value, unknown | 1 << i),
        })
    }

    /// Every number that the pins may be, as the unknown ones may be high
    /// or low: one if all are known.
    pub(crate) fn possible(&self, pins: &[u8]) -> impl Iterator<Item = u64> + use<> {
        let (value, unknown) = self.bits(pins);
        std::iter::successors(Some(unknown), move |&some| (some != 0).then(|| (some - 1) & unknown))
            .map(move |some| value | some)
    }

    /// Drives `outputs` with `f` of the pins `inputs`, as numbers with the
    /// first pin least significant: unknown where it depends on inputs
    /// that are not known.
    pub(crate) fn work_out(&mut self, inputs: &[u8], outputs: &[u8], f: impl Fn(u64) -> u64) {
        let (value, unknown) = agreed(self.possible(inputs).map(|x| (f(x), 0)));
        self.set_bits(outputs, value, unknown);
    }

    /// Drives pin `n`.
    pub fn set(&mut self, n: u8, level: Logic) {
        self.out[n as usize] = level;
    }

    pub fn set_bool(&mut self, n: u8, high: bool) {
        self.set(n, Logic::from(high));
    }

    /// Drives pins from a number, first pin least significant; `None`
    /// drives X on all of them.
    pub fn set_bus(&mut self, pins: &[u8], value: Option<u64>) {
        for (i, &n) in pins.iter().enumerate() {
            self.set(n, value.map_or(Logic::X, |v| Logic::from(v >> i & 1 == 1)));
        }
    }

    /// Drives the same level on several pins (such as Z on a bus).
    pub fn set_all(&mut self, pins: &[u8], level: Logic) {
        for &n in pins {
            self.set(n, level);
        }
    }
}

/// What numbers with their unknown bits, of which there is at least one,
/// have in common: a bit in which any two differ is unknown.
fn agreed(mut all: impl Iterator<Item = (u64, u64)>) -> (u64, u64) {
    let (value, unknown) = all.next().expect("at least one");
    (value, all.fold(unknown, |unknown, (v, u)| unknown | u | (v ^ value)))
}

/// The `n` low bits.
fn low(n: usize) -> u64 {
    !0 >> (64 - n)
}

/// NOT of a level; X and Z give X.
pub fn not(a: Logic) -> Logic {
    match a {
        Logic::Zero => Logic::One,
        Logic::One => Logic::Zero,
        _ => Logic::X,
    }
}

/// AND of levels: any 0 gives 0, all 1 gives 1, otherwise X.
pub fn and(levels: &[Logic]) -> Logic {
    if levels.contains(&Logic::Zero) {
        Logic::Zero
    } else if levels.iter().all(|&l| l == Logic::One) {
        Logic::One
    } else {
        Logic::X
    }
}

/// OR of levels: any 1 gives 1, all 0 gives 0, otherwise X.
pub fn or(levels: &[Logic]) -> Logic {
    if levels.contains(&Logic::One) {
        Logic::One
    } else if levels.iter().all(|&l| l == Logic::Zero) {
        Logic::Zero
    } else {
        Logic::X
    }
}

/// XOR of two levels; any unknown gives X.
pub fn xor(a: Logic, b: Logic) -> Logic {
    match (a, b) {
        (Logic::Zero | Logic::One, Logic::Zero | Logic::One) => {
            Logic::from((a == Logic::One) != (b == Logic::One))
        }
        _ => Logic::X,
    }
}

/// A flip-flop's held value when it is not known; 0 and 1 are known.
const FF_UNKNOWN: u64 = 2;

/// The values an input may have: both when it is unknown.
fn possible(level: Option<bool>) -> &'static [bool] {
    match level {
        Some(false) => &[false],
        Some(true) => &[true],
        None => &[false, true],
    }
}

/// Two possible flip-flop values as one: unknown unless they agree.
fn ff_merge(a: Option<u64>, b: u64) -> u64 {
    match a {
        Some(a) if a != b => FF_UNKNOWN,
        _ => b,
    }
}

/// Two possible levels as one: X unless they agree.
fn level_merge(a: Option<Logic>, b: Logic) -> Logic {
    match a {
        Some(a) if a != b => Logic::X,
        _ => b,
    }
}

/// Q and Q-bar for a flip-flop value.
fn ff_levels(value: u64) -> (Logic, Logic) {
    match value {
        0 => (Logic::Zero, Logic::One),
        1 => (Logic::One, Logic::Zero),
        _ => (Logic::X, Logic::X),
    }
}

/// Settles a flip-flop kept in `state[slot]` and drives its outputs.
/// `pre` and `clr` are its asynchronous preset and clear, `Some(true)` when
/// asserted and `None` when unknown; `clocked` is the value its clock and
/// data give it when neither is asserted. An unknown preset or clear may be
/// asserting, so each case is worked out, and where they disagree the
/// result is unknown.
fn ff_settle(
    p: &mut Pins,
    slot: usize,
    pre: Option<bool>,
    clr: Option<bool>,
    clocked: u64,
    [q, nq]: [u8; 2],
) {
    let held = p.state[slot];
    let (mut value, mut q_level, mut nq_level) = (None, None, None);
    for &pre_on in possible(pre) {
        for &clr_on in possible(clr) {
            let (v, levels) = match (pre_on, clr_on) {
                // Both asserted: both outputs high (not a stable state).
                (true, true) => (held, (Logic::One, Logic::One)),
                (true, false) => (1, ff_levels(1)),
                (false, true) => (0, ff_levels(0)),
                (false, false) => (clocked, ff_levels(clocked)),
            };
            value = Some(ff_merge(value, v));
            q_level = Some(level_merge(q_level, levels.0));
            nq_level = Some(level_merge(nq_level, levels.1));
        }
    }
    p.state[slot] = value.unwrap_or(held);
    p.set(q, q_level.unwrap_or(Logic::X));
    p.set(nq, nq_level.unwrap_or(Logic::X));
}

/// A J-K flip-flop's value after a clock edge, from its value before and
/// its J and K inputs (`None` when unknown).
fn jk_next(held: u64, j: Option<bool>, k: Option<bool>) -> u64 {
    let mut next = None;
    for &j_on in possible(j) {
        for &k_on in possible(k) {
            let v = match (j_on, k_on) {
                (false, false) => held,
                (false, true) => 0,
                (true, false) => 1,
                (true, true) if held == FF_UNKNOWN => FF_UNKNOWN,
                (true, true) => held ^ 1,
            };
            next = Some(ff_merge(next, v));
        }
    }
    next.unwrap_or(held)
}

/// A chip: name, pinout and function.
pub struct DipDef {
    /// Number without a family, such as `"7400"` or `"4011"`.
    pub name: &'static str,
    pub description: &'static str,
    /// Pin names from pin 1 up, separated by spaces. A name starting with
    /// `>` is an output, `}` a tri-state output, `%` an open-collector
    /// output, `=` a bidirectional pin, `&` one that drives weakly, and `-`
    /// a pin that is drawn but not simulated; the marker is not part of the
    /// name. `VCC`, `GND`,
    /// `VDD` and `VSS` are supply pins and `NC` is not connected. Anything
    /// else is an input.
    pub pinout: &'static str,
    /// Typical propagation delay in the reference family (74LS, or a 4000
    /// part at 5 V), in nanoseconds.
    pub delay_ns: u32,
    /// Sets the outputs from the inputs. Called when any input changes.
    pub eval: fn(&mut Pins),
}

impl DipDef {
    /// The logic families the chip comes in, the reference first.
    pub fn families(&self) -> &'static [Family] {
        if self.name.starts_with("74") {
            TTL_FAMILIES
        } else if self.name.starts_with("93") {
            FAIRCHILD_FAMILIES
        } else if self.name.starts_with("am") {
            AM2900_FAMILIES
        } else {
            CMOS_SUPPLIES
        }
    }

    /// The package pins in pin-number order.
    pub fn pins(&self) -> Vec<DipPin> {
        self.pinout
            .split_whitespace()
            .enumerate()
            .map(|(i, token)| {
                let number = i as u8 + 1;
                let (kind, name) = match token.as_bytes()[0] {
                    b'>' => (DipPinKind::Output, &token[1..]),
                    b'}' => (DipPinKind::TriState, &token[1..]),
                    b'%' => (DipPinKind::OpenCollector, &token[1..]),
                    b'=' | b'&' => (DipPinKind::Bidir, &token[1..]),
                    b'-' => (DipPinKind::NoConnect, &token[1..]),
                    _ => match token {
                        "VCC" | "GND" | "VDD" | "VSS" => (DipPinKind::Power, token),
                        "NC" => (DipPinKind::NoConnect, token),
                        _ => (DipPinKind::Input, token),
                    },
                };
                DipPin { number, name, kind, weak: token.starts_with('&') }
            })
            .collect()
    }
}

/// Logic family: how fast the chip is and how its inputs float.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Family {
    pub name: &'static str,
    /// Delay relative to the reference family.
    pub speed: f64,
    /// Bipolar TTL: an unconnected input reads high. CMOS inputs left
    /// floating read as unknown.
    pub ttl_inputs: bool,
}

/// 7400-series families, the reference (LS) first.
pub const TTL_FAMILIES: &[Family] = &[
    Family { name: "LS", speed: 1.0, ttl_inputs: true },
    Family { name: "std", speed: 1.0, ttl_inputs: true },
    Family { name: "S", speed: 0.35, ttl_inputs: true },
    Family { name: "ALS", speed: 0.5, ttl_inputs: true },
    Family { name: "F", speed: 0.35, ttl_inputs: true },
    Family { name: "HC", speed: 0.9, ttl_inputs: false },
    Family { name: "HCT", speed: 1.1, ttl_inputs: false },
    Family { name: "AC", speed: 0.5, ttl_inputs: false },
    Family { name: "ACT", speed: 0.55, ttl_inputs: false },
];

/// 4000-series supply voltages: higher is faster.
pub const CMOS_SUPPLIES: &[Family] = &[
    Family { name: "5V", speed: 1.0, ttl_inputs: false },
    Family { name: "10V", speed: 0.45, ttl_inputs: false },
    Family { name: "15V", speed: 0.32, ttl_inputs: false },
];

/// Fairchild's 9300 series is TTL of one speed.
pub const FAIRCHILD_FAMILIES: &[Family] = &[Family { name: "std", speed: 1.0, ttl_inputs: true }];

/// The Am2900 family is Schottky TTL of one speed.
pub const AM2900_FAMILIES: &[Family] = &[Family { name: "S", speed: 1.0, ttl_inputs: true }];

/// Edge-triggered chips and the input pins that can change their outputs
/// between clock edges: clocks, asynchronous clears and presets, output
/// enables and pins feeding outputs directly. Their other inputs (data,
/// synchronous enables) are only read at a clock edge, so a change on them
/// alone does not evaluate the chip.
const WAKES: &[(&str, &str)] = &[
    ("7474", "1CLK 2CLK ~1PRE ~1CLR ~2PRE ~2CLR"),
    ("74160", "CLK ~CLR ENT"),
    ("74161", "CLK ~CLR ENT"),
    ("74162", "CLK ENT"),
    ("74163", "CLK ENT"),
    ("74164", "CLK ~CLR"),
    ("74173", "CLK CLR ~M ~N"),
    ("74174", "CLK ~CLR"),
    ("74175", "CLK ~CLR"),
    ("74273", "CLK ~CLR"),
    ("74374", "CLK ~OE"),
    ("74377", "CLK"),
    ("74574", "CLK ~OE"),
    ("74595", "SRCLK RCLK ~SRCLR ~OE"),
    ("am2918", "CP ~OE"),
    ("am2920", "CP ~CLR ~OE"),
    ("am2922", "CP ~CLR ~ME ~OE D0 D1 D2 D3 D4 D5 D6 D7"),
];

/// A chip in a circuit.
#[derive(Clone)]
pub struct DipChip {
    def: &'static DipDef,
    delay: Time,
    ttl_inputs: bool,
    /// Simulated pins in [`Component::pins`] order.
    pins: Vec<DipPin>,
    /// For edge-triggered chips, the pins that wake it (see [`WAKES`]).
    wakes: Option<&'static str>,
    state: Pins,
    /// The last evaluation's mark ([`EvalContext::mark`]): an input whose
    /// net has not changed since still has the level `state` holds for it.
    mark: u64,
    /// The level last driven on each pin, by pin number.
    driven: [Option<Logic>; 41],
    /// Pins read and driven, as (index in [`Component::pins`], number).
    inputs: Vec<(u8, u8)>,
    outputs: Vec<(u8, u8, DipPinKind)>,
    /// Two-state code, for the chips that have it, and its registers.
    code: Option<&'static bits::ChipCode>,
    registers: u64,
    /// For [`Component::evaluate_word`]: false while what the registers
    /// hold is not known, and is in `state` instead; how it is there; and
    /// the code's outputs that are open-collector.
    known: bool,
    held: Held,
    open_collector: u64,
}

/// How [`Pins::state`] has the registers of a chip's two-state code.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Held {
    /// A value, and a word that is not 0 while it is unknown.
    Value,
    /// Two flip-flops, a word each: [`FF_UNKNOWN`] while unknown.
    FlipFlops,
}

impl DipChip {
    pub fn new(def: &'static DipDef, family: &Family) -> DipChip {
        let pins = def
            .pins()
            .into_iter()
            .filter(|p| !matches!(p.kind, DipPinKind::Power | DipPinKind::NoConnect))
            .collect();
        let mut chip = DipChip::with_pins(def, pins);
        chip.delay = ((def.delay_ns as f64 * family.speed * NS as f64).round() as Time).max(1);
        chip.ttl_inputs = family.ttl_inputs;
        chip
    }

    fn with_pins(def: &'static DipDef, pins: Vec<DipPin>) -> DipChip {
        let mut state = Pins::new();
        for p in &pins {
            if p.kind == DipPinKind::Bidir || p.kind == DipPinKind::TriState {
                state.out[p.number as usize] = Logic::Z;
            }
        }
        let wakes = WAKES.iter().find(|(n, _)| *n == def.name).map(|(_, w)| *w);
        DipChip {
            def,
            delay: 1,
            ttl_inputs: false,
            wakes,
            state,
            mark: 0,
            driven: [None; 41],
            inputs: pins
                .iter()
                .enumerate()
                .filter(|(_, p)| matches!(p.kind, DipPinKind::Input | DipPinKind::Bidir))
                .map(|(i, p)| (i as u8, p.number))
                .collect(),
            outputs: pins
                .iter()
                .enumerate()
                .filter(|(_, p)| p.kind != DipPinKind::Input)
                .map(|(i, p)| (i as u8, p.number, p.kind))
                .collect(),
            open_collector: bits::code(def.name).map_or(0, |code| {
                let open = |n: u8| pins.iter().any(|p| p.number == n && p.kind == DipPinKind::OpenCollector);
                code.outputs.iter().enumerate().fold(0, |bits, (i, &n)| bits | (open(n) as u64) << i)
            }),
            pins,
            code: bits::code(def.name),
            registers: 0,
            known: true,
            held: if def.name == "7474" { Held::FlipFlops } else { Held::Value },
        }
    }

    pub fn def(&self) -> &'static DipDef {
        self.def
    }

    /// The chip's two-state code, if it has some (see [`bits`]).
    pub fn bit_code(&self) -> Option<&'static bits::ChipCode> {
        self.code
    }

    /// The registers of its two-state code as they are after
    /// [`Component::evaluate`], with 0 for what is not known; 0 for a chip
    /// without that code.
    pub fn held_registers(&self) -> u64 {
        let [a, b] = [self.state.state[0], self.state.state[1]];
        match self.held {
            _ if self.code.is_none() => 0,
            // Which bits are not known, or 1 if none is: any do then.
            Held::Value => a & !b,
            Held::FlipFlops => (a & 1) | (b & 1) << 1,
        }
    }

    /// The chip with only the pins of some of the sections of its two-state
    /// code, which it must have: these bits of the code's inputs and
    /// outputs (see [`bits::ChipCode::sections`]).
    pub fn sections(&self, inputs: u64, outputs: u64) -> DipChip {
        let code = self.code.expect("a chip with two-state code");
        let among = |list: &[u8], bits: u64, number: u8| {
            list.iter().position(|&n| n == number).is_some_and(|bit| bits >> bit & 1 == 1)
        };
        let kept =
            |p: &DipPin| among(code.inputs, inputs, p.number) || among(code.outputs, outputs, p.number);
        let mut chip = DipChip::with_pins(self.def, self.pins.iter().filter(|p| kept(p)).cloned().collect());
        (chip.delay, chip.ttl_inputs) = (self.delay, self.ttl_inputs);
        chip
    }

    /// The simulated pins in [`Component::pins`] order.
    pub fn package_pins(&self) -> &[DipPin] {
        &self.pins
    }

    /// True if a floating input reads high (bipolar TTL).
    pub fn ttl_inputs(&self) -> bool {
        self.ttl_inputs
    }

    /// [`Component::evaluate_word`] when it matters that some of its
    /// inputs, whose planes are `val` and `mask`, or what it holds is not
    /// known: level by level.
    #[cold]
    #[inline(never)]
    fn evaluate_levels(&mut self, code: &bits::ChipCode, (val, mask): (u64, u64), io: &mut WordIo) {
        let s = &mut self.state;
        for (bit, &n) in code.inputs.iter().enumerate() {
            let of = |word: u64| word >> bit & 1 == 1;
            let level = if of(code.clocks & io.unsure) {
                Logic::X
            } else if of(code.clocks) {
                Logic::from(of(io.rose))
            } else {
                Logic::from_planes(of(val), of(mask))
            };
            s.now[n as usize] = level;
            s.before[n as usize] = if of(code.clocks) { Logic::Zero } else { level };
        }
        s.seen = !0;
        let (q, held) = (self.registers, self.held);
        if self.known {
            (s.state[0], s.state[1]) = match held {
                Held::Value => (q, 0),
                Held::FlipFlops => (q & 1, q >> 1),
            };
        }
        (self.def.eval)(s);
        (self.registers, self.known) = match held {
            Held::Value => (s.state[0], s.state[1] == 0),
            Held::FlipFlops => (s.state[0] | s.state[1] << 1, s.state[0].max(s.state[1]) < FF_UNKNOWN),
        };
        (io.out, io.off) = (0, 0);
        for &(_, n, kind) in &self.outputs {
            let bit = code.outputs.iter().position(|&o| o == n).expect("a pin of its code");
            let (v, m) = out_level(s.out[n as usize], kind).planes();
            io.out |= (v as u64) << bit;
            io.off |= (m as u64) << bit;
        }
        io.care = !0;
    }

    /// [`Component::eval_bits`] through the chip's two-state code; no level
    /// a clock starts at is an edge (`init`).
    fn eval_code(&mut self, code: &bits::ChipCode, io: &mut BitIo<'_>, init: bool) {
        let bit =
            |pins: &[u8], number: u8| pins.iter().position(|&n| n == number).expect("a pin of its code");
        let (mut x, mut rose) = (0, 0);
        for &(i, n) in &self.inputs {
            let (i, bit) = (i as usize, bit(code.inputs, n));
            let float = if self.ttl_inputs { io.floating(i) } else { 0 };
            x |= ((io.input(i) | float) & 1) << bit;
            rose |= ((io.rose(i) && !init) as u64) << bit;
        }
        let (v, en) = (code.eval)(x, rose, &mut self.registers);
        for &(i, n, kind) in &self.outputs {
            let bit = bit(code.outputs, n);
            let (high, on) = (v >> bit & 1, en >> bit & 1 == 1);
            if !on || (high == 1 && kind == DipPinKind::OpenCollector) {
                io.drive_enabled(i as usize, 0, 0);
            } else {
                io.drive(i as usize, high);
            }
        }
    }
}

/// What a pin of kind `kind` drives when the chip sets it to `level`.
#[inline]
fn out_level(level: Logic, kind: DipPinKind) -> Logic {
    match kind {
        DipPinKind::OpenCollector if level == Logic::One => Logic::Z,
        DipPinKind::Output | DipPinKind::OpenCollector if level == Logic::Z => Logic::X,
        _ => level,
    }
}

impl Component for DipChip {
    dls_core::snapshot_by_clone!();

    fn is_timeless(&self) -> bool {
        true
    }

    fn type_name(&self) -> &'static str {
        self.def.name
    }

    fn pins(&self) -> Vec<PinSpec> {
        self.pins
            .iter()
            .map(|p| match p.kind {
                DipPinKind::Input if self.wakes.is_some_and(|w| !w.split(' ').any(|n| n == p.name)) => {
                    PinSpec::sampled(p.name, 1)
                }
                DipPinKind::Input => PinSpec::input(p.name, 1),
                DipPinKind::Bidir if p.weak => PinSpec::weak_inout(p.name, 1),
                DipPinKind::Bidir => PinSpec::inout(p.name, 1),
                _ => PinSpec::output(p.name, 1),
            })
            .collect()
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(self.delay)
    }

    fn word_pins(&self) -> Option<WordPins> {
        let code = self.code?;
        let bit = |list: &[u8], n: u8| list.iter().position(|&p| p == n).expect("a pin of its code") as u32;
        Some(WordPins {
            inputs: self.inputs.iter().map(|&(i, n)| (i as usize, bit(code.inputs, n))).collect(),
            outputs: self.outputs.iter().map(|&(i, n, _)| (i as usize, bit(code.outputs, n))).collect(),
            clocks: code.clocks,
            open_high: self.ttl_inputs,
            idle: code.idle.to_vec(),
        })
    }

    #[inline]
    fn evaluate_word(&mut self, io: &mut WordIo) {
        let code = self.code.expect("only a chip with two-state code says that its pins are words");
        let (mut val, mut mask) = (io.val, io.mask);
        if self.ttl_inputs {
            // What floats reads high.
            let open = mask & !val;
            (val, mask) = (val | open, mask ^ open);
        }
        let (mut q, mut care) = (self.registers, 0);
        let (out, on) = (code.step)(val, io.rose, &mut q, &mut care);
        // An unknown level is no matter if the chip does not care for it;
        // when a clock rises, it may for any.
        if !self.known || io.unsure != 0 || mask != 0 && (io.rose != 0 || mask & care != 0) {
            return self.evaluate_levels(code, (val, mask), io);
        }
        self.registers = q;
        let on = on & !(out & self.open_collector);
        (io.out, io.off) = (out & on, !on & low(code.outputs.len()));
        io.care = care;
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let s = &mut self.state;
        s.before = s.now;
        let mark = std::mem::replace(&mut self.mark, ctx.mark());
        for &(i, n) in &self.inputs {
            if !ctx.changed_since(i as usize, mark) {
                continue;
            }
            let mut level = ctx.input(i as usize).get(0);
            if level == Logic::Z && self.ttl_inputs {
                level = Logic::One;
            }
            let before = std::mem::replace(&mut s.now[n as usize], level);
            s.seen |= (before.is_known() as u64) << n;
        }
        (self.def.eval)(s);
        for &(i, n, kind) in &self.outputs {
            let level = out_level(s.out[n as usize], kind);
            let driven = &mut self.driven[n as usize];
            if *driven != Some(level) {
                *driven = Some(level);
                ctx.drive(i as usize, Value::bit(level));
            }
        }
    }

    fn rising_clocks(&self) -> u64 {
        let Some(code) = self.code else { return 0 };
        let clock =
            |n: u8| code.inputs.iter().position(|&i| i == n).is_some_and(|bit| code.clocks >> bit & 1 == 1);
        self.pins.iter().enumerate().filter(|(_, p)| clock(p.number)).fold(0, |m, (i, _)| m | 1 << i)
    }

    fn clocks_moved(&mut self, fell: u64, _rose: u64) {
        let mut rest = fell;
        while rest != 0 {
            let number = self.pins[rest.trailing_zeros() as usize].number;
            self.state.now[number as usize] = Logic::Zero;
            rest &= rest - 1;
        }
    }

    fn has_bits(&self) -> bool {
        true
    }

    fn init_bits(&mut self, io: &mut BitIo<'_>) {
        match self.code {
            Some(code) => self.eval_code(code, io, true),
            None => self.eval_bits(io),
        }
    }

    fn eval_bits(&mut self, io: &mut BitIo<'_>) {
        if let Some(code) = self.code {
            return self.eval_code(code, io, false);
        }
        // This writes every input's level, from bits rather than nets: an
        // evaluation after it looks at all of them again.
        self.mark = 0;
        let s = &mut self.state;
        s.before = s.now;
        // A program of two levels has none that is unknown: an edge is one
        // or not, also of a pin that floats.
        s.seen = 0;
        let open = if self.ttl_inputs { Logic::One } else { Logic::X };
        for &(i, n) in &self.inputs {
            let i = i as usize;
            s.now[n as usize] = if io.floating(i) & 1 == 1 {
                open
            } else if io.input(i) & 1 == 1 {
                Logic::One
            } else {
                Logic::Zero
            };
        }
        (self.def.eval)(s);
        for &(i, n, kind) in &self.outputs {
            let i = i as usize;
            match (s.out[n as usize], kind) {
                (Logic::One, DipPinKind::OpenCollector) | (Logic::Z, _) => io.drive_enabled(i, 0, 0),
                (Logic::One, _) => io.drive(i, 1),
                _ => io.drive(i, 0),
            }
        }
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    /// Flip-flops, latches, registers, counters and memories: their
    /// outputs do not follow their inputs combinationally.
    fn is_sequential(&self) -> bool {
        let d = self.def.description.to_ascii_lowercase();
        ["flip-flop", "latch", "register", "counter", "ram"].iter().any(|w| d.contains(w))
    }
}

/// Every DIP chip: 7400 series, 4000 series, then the Am2900 family.
pub fn all() -> impl Iterator<Item = &'static DipDef> {
    TTL.iter().chain(CMOS).chain(AM2900)
}

#[cfg(test)]
mod tests;
