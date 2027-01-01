//! The interface every part implements, built-in or plugin.

use std::borrow::Cow;

use crate::sim::EvalContext;
use crate::time::Time;
use crate::value::{Logic, Value};

/// Direction of a pin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinDir {
    /// Read by the part; a change wakes the part.
    In,
    /// Driven by the part.
    Out,
    /// Both read and driven (for example a bidirectional data bus).
    InOut,
    /// A switch contact: read, and driven both strong and weak, so a part
    /// can pass on what the rest of a net carries at the strength it has
    /// (see [`crate::EvalContext::others`] and
    /// [`crate::EvalContext::drive_pass`]). Both drivers start at `Z`.
    Pass,
}

/// Drive strength of an output pin.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Strength {
    /// A normal output.
    #[default]
    Strong,
    /// A pull-up / pull-down resistor: only takes effect on bits that no
    /// strong driver is driving.
    Weak,
}

/// A run of input bits carried to an output by a wiring part. See
/// [`Component::wiring`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wire {
    /// Index of the input pin in [`Component::pins`].
    pub input: usize,
    /// First bit of that pin.
    pub lo: u32,
    pub width: u32,
}

/// Two pins of a part that are the same wires: all of pin `field` is bits
/// `lo ..` of pin `bus`. See [`Component::joins`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Join {
    /// Index of the wider pin in [`Component::pins`].
    pub bus: usize,
    /// First bit of that pin.
    pub lo: u32,
    /// Index of the pin that is those bits.
    pub field: usize,
}

/// Description of one pin of a part.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinSpec {
    pub name: Cow<'static, str>,
    pub width: u32,
    pub dir: PinDir,
    pub strength: Strength,
    /// For inputs: true if a change does not evaluate the part. The part
    /// reads the pin only when something else wakes it, like the `d` input
    /// of a flip-flop, which matters only at a clock edge.
    pub sampled: bool,
}

impl PinSpec {
    pub fn input(name: impl Into<Cow<'static, str>>, width: u32) -> PinSpec {
        PinSpec { name: name.into(), width, dir: PinDir::In, strength: Strength::Strong, sampled: false }
    }

    /// An input read only when the part is evaluated for another reason
    /// (see [`PinSpec::sampled`]).
    pub fn sampled(name: impl Into<Cow<'static, str>>, width: u32) -> PinSpec {
        PinSpec { name: name.into(), width, dir: PinDir::In, strength: Strength::Strong, sampled: true }
    }
    pub fn output(name: impl Into<Cow<'static, str>>, width: u32) -> PinSpec {
        PinSpec { name: name.into(), width, dir: PinDir::Out, strength: Strength::Strong, sampled: false }
    }

    pub fn weak_output(name: impl Into<Cow<'static, str>>, width: u32) -> PinSpec {
        PinSpec { name: name.into(), width, dir: PinDir::Out, strength: Strength::Weak, sampled: false }
    }

    pub fn inout(name: impl Into<Cow<'static, str>>, width: u32) -> PinSpec {
        PinSpec { name: name.into(), width, dir: PinDir::InOut, strength: Strength::Strong, sampled: false }
    }

    /// An [`inout`](PinSpec::inout) pin that only drives what no strong
    /// driver does.
    pub fn weak_inout(name: impl Into<Cow<'static, str>>, width: u32) -> PinSpec {
        PinSpec { strength: Strength::Weak, ..PinSpec::inout(name, width) }
    }

    /// A switch contact (see [`PinDir::Pass`]).
    pub fn pass(name: impl Into<Cow<'static, str>>, width: u32) -> PinSpec {
        PinSpec { name: name.into(), width, dir: PinDir::Pass, strength: Strength::Strong, sampled: false }
    }

    /// True if the part reads this pin.
    pub fn is_input(&self) -> bool {
        matches!(self.dir, PinDir::In | PinDir::InOut | PinDir::Pass)
    }

    /// True if the part drives this pin.
    pub fn is_output(&self) -> bool {
        matches!(self.dir, PinDir::Out | PinDir::InOut | PinDir::Pass)
    }
}

/// How an output responds to input pulses shorter than its delay.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum DelayMode {
    /// Pulses shorter than the delay are swallowed, as in real gates. A new
    /// output change cancels any change still pending on that output.
    #[default]
    Inertial,
    /// Every change is passed through after the delay, however short the
    /// pulse (like an ideal delay line).
    Transport,
}

/// Propagation delay of a part's outputs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Delay {
    /// Delay for an output changing to `1`.
    pub rise: Time,
    /// Delay for an output changing to `0`.
    pub fall: Time,
    pub mode: DelayMode,
}

impl Delay {
    pub const ZERO: Delay = Delay { rise: 0, fall: 0, mode: DelayMode::Inertial };

    /// The same inertial delay for rising and falling outputs.
    pub const fn uniform(t: Time) -> Delay {
        Delay { rise: t, fall: t, mode: DelayMode::Inertial }
    }

    /// The delay for an output changing to `value`. Single bits use rise
    /// or fall; anything else uses the longer of the two.
    #[inline]
    pub fn for_value(&self, value: &Value) -> Time {
        if self.rise == self.fall {
            return self.rise;
        }
        if value.width() == 1 {
            match value.get(0) {
                Logic::One => return self.rise,
                Logic::Zero => return self.fall,
                _ => {}
            }
        }
        self.rise.max(self.fall)
    }
}

/// The pins of a part that takes them as the bits of two words: see
/// [`Component::word_pins`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WordPins {
    /// Every pin the part reads, by its index in [`Component::pins`], with
    /// its bit of the word of inputs (up to the 63rd).
    pub inputs: Vec<(usize, u32)>,
    /// Every pin it drives, with its bit of the word of outputs.
    pub outputs: Vec<(usize, u32)>,
    /// The inputs that are clocks, as bits of the word: nothing but their
    /// rise from 0 to 1 does anything, and the part learns of that from
    /// [`WordIo::rose`]. Their levels read 0.
    pub clocks: u64,
    /// An input that nothing drives reads 1, so that a clock that is let go
    /// at 0 rises. The part sees to its other inputs itself.
    pub open_high: bool,
    /// When a clock's rise does nothing: while the inputs that are the bits
    /// of a pair's first word are as in its second, for any of these pairs
    /// (up to three). A register that is not enabled, say.
    pub idle: Vec<(u64, u64)>,
}

/// What a part that takes its pins as words reads and drives: see
/// [`Component::evaluate_word`]. A word of levels is two planes, of which
/// the second is 0 for the bits that are known: see [`Value`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WordIo {
    /// The planes of its inputs. A [`PinSpec::sampled`] one is as it is now
    /// only if a clock rose.
    pub val: u64,
    pub mask: u64,
    /// The clocks that have risen.
    pub rose: u64,
    /// The clocks that may have risen: that went from 0 to an unknown level,
    /// or from one to 1, but for the first level a clock ever has.
    pub unsure: u64,
    /// The planes of its outputs, for the part to set.
    pub out: u64,
    pub off: u64,
    /// The inputs that matter until the part is evaluated again, for the
    /// part to set: while only others change, however often, it would drive
    /// and hold just what it does now, and it is not evaluated. A clock
    /// that rises evaluates it whatever this says.
    pub care: u64,
}

/// Edges that change nothing: see [`Component::idle_edges`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IdleEdges {
    /// Pins whose change to 0 does nothing.
    pub falls: u64,
    /// Pins whose change to 1 does nothing.
    pub rises: u64,
}

/// A simulated part.
///
/// Pins are addressed by their index in [`Component::pins`]. A part reads
/// its inputs and schedules output changes through the [`EvalContext`] it
/// is given; it never touches nets directly.
pub trait Component: std::any::Any + Send {
    /// Short type name used in messages, for example `"and"`.
    fn type_name(&self) -> &'static str;

    /// The part's pins. Called when the circuit is built, not during
    /// simulation, so it may allocate.
    fn pins(&self) -> Vec<PinSpec>;

    /// Delay used unless the circuit overrides it for this instance.
    fn default_delay(&self) -> Delay {
        Delay::ZERO
    }

    /// Output pins (a bit for each, in [`Component::pins`] order) that
    /// change at once, whatever the part's delay is: those it drives with
    /// [`EvalContext::drive_after`] and no delay, as what comes from its own
    /// clock and not from a pin. For compiled simulation, as two-state code
    /// has no way to say so.
    fn undelayed(&self) -> u64 {
        0
    }

    /// Called once at time 0, before any events. Defaults to
    /// [`Component::evaluate`], which suits combinational parts.
    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        self.evaluate(ctx);
    }

    /// Called when any input changes, or when a wake-up requested with
    /// [`EvalContext::wake_after`] arrives.
    fn evaluate(&mut self, ctx: &mut EvalContext<'_>);

    /// True if no output depends combinationally on an input (registers,
    /// flip-flops, clocks). Paths through such parts do not count as
    /// combinational loops.
    fn is_sequential(&self) -> bool {
        false
    }

    /// True if the part's outputs follow only from its inputs and its own
    /// state: it never asks to be woken ([`EvalContext::wake_after`]),
    /// reads the time, drives pass pins or takes a value from outside.
    /// Compiled simulation may then compute it in its block with no delay
    /// (see [`crate::gates`]).
    fn is_timeless(&self) -> bool {
        false
    }

    /// True if the part has two-state code for compiled simulation:
    /// [`Component::eval_bits`].
    fn has_bits(&self) -> bool {
        false
    }

    /// Two-state [`Component::evaluate`], for compiled simulation: reads
    /// the pins as words of bits and drives them the same way. Only called
    /// if [`Component::has_bits`] is true. State is shared with
    /// `evaluate`; a part is run one way or the other, not both.
    fn eval_bits(&mut self, _io: &mut BitIo<'_>) {}

    /// Input pins (a bit for each, in [`Component::pins`] order) whose
    /// falling edge changes nothing: an engine that remembers their level
    /// may leave the part alone when one of them falls, and compute it
    /// only when it rises. The pins must be one bit wide and not
    /// [`PinSpec::sampled`], and the part must be
    /// [`Component::is_sequential`]. A part that names one must read its
    /// edges with [`BitIo::rose`] rather than by remembering the level
    /// itself, since it is not told of the fall. (The interactive simulator
    /// does tell it, through [`Component::clocks_moved`].)
    fn rising_clocks(&self) -> u64 {
        0
    }

    /// Clean edges, from 1 to 0 or from 0 to 1, that do nothing to the
    /// part whatever its other inputs are, so that it need not be woken
    /// for them. The pins must be one bit wide and not
    /// [`PinSpec::sampled`]; a change from or to `X` or `Z` always wakes
    /// the part. By default the falls of [`Component::rising_clocks`]. A
    /// part that names any must have [`Component::clocks_moved`].
    fn idle_edges(&self) -> IdleEdges {
        IdleEdges { falls: self.rising_clocks(), rises: 0 }
    }

    /// Of the part's [`Component::idle_edges`], those in `fell` (a bit for
    /// each pin) have changed from 1 to 0 since the part was last
    /// evaluated, and those in `rose` from 0 to 1, without waking it.
    /// Called just before its next evaluation, for a part that remembers
    /// its clocks' levels to note the ones it missed: a clock may have
    /// moved back since. A rise the part was settled for
    /// ([`EvalContext::settle`]) is told of too, if its clock has not
    /// fallen again. Compiled simulation does not call it for the
    /// falls of [`Component::rising_clocks`], which two-state code reads
    /// with [`BitIo::rose`].
    fn clocks_moved(&mut self, _fell: u64, _rose: u64) {
        unimplemented!("{} names idle edges, and does not note them", self.type_name());
    }

    /// Two-state [`Component::init`]. Defaults to [`Component::eval_bits`].
    fn init_bits(&mut self, io: &mut BitIo<'_>) {
        self.eval_bits(io);
    }

    /// Input pins (a bit for each, in [`Component::pins`] order) that do not
    /// matter at times, as the part's two-state code says with
    /// [`PinBits::care`]: a memory's address while it is not selected.
    /// Compiled simulation need not compute the part for them then.
    fn may_ignore(&self) -> u64 {
        0
    }

    /// For compiled simulation of a part with two-state code
    /// ([`Component::has_bits`]): its type, as the compiled program can
    /// name it, so the program calls [`Component::eval_bits`] directly,
    /// written out for the part's pins, rather than through
    /// `dyn Component`. [`Component::as_any_mut`] must give the part
    /// itself, and the type's crate must be one the program depends on:
    /// Digilogisim's own, or a plugin whose chips the circuit uses. Mark
    /// `eval_bits` `#[inline]` so the program can inline it.
    fn codegen(&self) -> Option<Codegen> {
        None
    }

    /// True for clock sources. Each clock edge starts a new window for
    /// oscillation detection.
    fn is_clock_source(&self) -> bool {
        false
    }

    /// For parts whose value is set from outside the circuit (an input
    /// switch, a test bench): the width of that value.
    fn external_width(&self) -> Option<u32> {
        None
    }

    /// Sets the external value. The part is evaluated right after.
    fn set_external(&mut self, _value: &Value) {}

    /// For parts that only route bits from inputs to outputs, such as
    /// splitters and mergers: for each output pin, in pin order, the input
    /// bits it carries, least significant first. When such a part has no
    /// delay and nothing else drives its outputs, the simulator computes
    /// the outputs straight from the inputs and never evaluates the part.
    fn wiring(&self) -> Option<Vec<Vec<Wire>>> {
        None
    }

    /// For parts that only join wires, passing signals both ways with no
    /// delay, such as a two-way bus tap: the pins that are the same wires.
    /// The simulator then keeps the nets on them as one, each a run of its
    /// bits, and never evaluates the part, unless it cannot: the nets are
    /// joined another way round already, or have a switch contact on them.
    fn joins(&self) -> Option<Vec<Join>> {
        None
    }

    /// For a part with double-throw contacts, which signals pass through
    /// with no delay: the pins of each, the common one first, then those it
    /// meets. The part moves them with [`EvalContext::throw`].
    fn contacts(&self) -> Vec<[usize; 3]> {
        Vec::new()
    }

    /// For a part with many one-bit pins that go together, such as a chip:
    /// its pins as the bits of two words, one of its inputs and one of its
    /// outputs. Where it can, the simulator then calls
    /// [`Component::evaluate_word`] in the place of [`Component::init`] and
    /// [`Component::evaluate`], which costs much less than reading and
    /// driving pin by pin. The part must give the same results both ways,
    /// and must not ask to be woken.
    fn word_pins(&self) -> Option<WordPins> {
        None
    }

    /// [`Component::evaluate`] for a part whose pins are words
    /// ([`Component::word_pins`]).
    fn evaluate_word(&mut self, _io: &mut WordIo) {
        unimplemented!("{} says its pins are words, and does not take them so", self.type_name());
    }

    /// A copy of the part with all its state, for
    /// [`crate::Simulator::snapshot`]; `None` if it cannot be copied,
    /// and then the simulation cannot be snapshot. A part that is `Clone`
    /// implements it with [`crate::snapshot_by_clone`].
    fn snapshot(&self) -> Option<Box<dyn Component>> {
        None
    }

    /// For parts the user interface shows or drives itself, such as a
    /// screen or a keyboard: the part, to downcast to its own type. See
    /// [`crate::Simulator::component`].
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        None
    }

    /// Mutable form of [`Component::as_any`]. After changing a part this
    /// way, call [`crate::Simulator::wake`] so it can update its outputs.
    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        None
    }

    /// For a part with something for its user to see or work, such as a
    /// screen or a keyboard: that, as a [`Device`]. A program shows and
    /// works any part's device, whatever the part's type: see
    /// [`crate::Simulator::device`].
    fn device(&mut self) -> Option<&mut dyn Device> {
        None
    }
}

/// What a part shows its user or takes from them: see
/// [`Component::device`]. A part has what it says it has from the time
/// it is built.
pub trait Device {
    /// The picture of a screen, which a program shows in a window of its
    /// own.
    fn picture(&mut self) -> Option<Picture<'_>> {
        None
    }

    /// Whether it takes the keys its user types ([`Device::key`]).
    fn takes_keys(&self) -> bool {
        false
    }

    /// A key the user typed, as its ASCII code (13 for Enter, 8 for
    /// Backspace, 1 to 26 for Ctrl with a letter). The program then wakes
    /// the part ([`crate::Simulator::wake`]), which can so update its
    /// outputs.
    fn key(&mut self, _code: u8) {}
}

/// A screen's picture: see [`Device::picture`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Picture<'a> {
    pub width: usize,
    pub height: usize,
    /// The pixels, `0xRRGGBB`, row by row from the top: `width * height`
    /// of them.
    pub pixels: &'a [u32],
    /// A number that is different whenever the pixels are: a count of the
    /// pictures finished, say. `u64::MAX` is a picture still being drawn,
    /// which may differ each time it is asked for.
    pub frames: u64,
    /// The picture's width over its height as it is shown, whatever the
    /// shape of its pixels.
    pub aspect: f32,
}

/// How a compiled program names a part's type: see
/// [`Component::codegen`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Codegen {
    /// The type's path, such as `"my_parts::Lfsr"`.
    pub path: Cow<'static, str>,
    /// Whether the type's two-state code is a [`BitCode`].
    pub bit_code: bool,
}

impl Codegen {
    /// A type whose two-state code is its [`Component::eval_bits`].
    pub fn new(path: impl Into<Cow<'static, str>>) -> Codegen {
        Codegen { path: path.into(), bit_code: false }
    }

    /// A type whose two-state code is a [`BitCode`], which the program has
    /// compiled for each part's own pins.
    pub fn bit_code(path: impl Into<Cow<'static, str>>) -> Codegen {
        Codegen { path: path.into(), bit_code: true }
    }
}

/// Two-state code for any [`PinBits`]: a compiled program has it compiled
/// for each part's own pins, each read or driven where its net is kept.
/// That is faster than [`Component::eval_bits`], whose [`BitIo`] looks a pin
/// up as it runs, for a part that reads or drives many. A part that has it
/// calls it from [`Component::init_bits`] and [`Component::eval_bits`] too,
/// and says so with [`Codegen::bit_code`].
pub trait BitCode: Component {
    /// See [`Component::init_bits`].
    fn init_code(&mut self, io: &mut impl PinBits) {
        self.eval_code(io);
    }

    /// See [`Component::eval_bits`].
    fn eval_code(&mut self, io: &mut impl PinBits);
}

/// A part's pins as two-state words, for its two-state code to read and
/// drive: a [`BitIo`], or what a compiled program has for one part. Pins
/// are addressed by their index in [`Component::pins`]; a pin's bits are
/// the low bits of its word (pins are at most 64 bits).
pub trait PinBits {
    /// Current simulation time.
    fn now(&self) -> Time;

    /// True if this evaluation is a wake-up the part asked for.
    fn is_wakeup(&self) -> bool;

    /// True if pin `pin`, one of the part's
    /// [`Component::rising_clocks`], has risen since the part was last
    /// computed.
    fn rose(&self, pin: usize) -> bool;

    /// The bits on pin `pin`; floating bits read 0.
    fn input(&self, pin: usize) -> u64;

    /// The bits of pin `pin` that nothing drives.
    fn floating(&self, pin: usize) -> u64;

    /// Drives the `enabled` bits of output `pin` and lets go of the rest.
    fn drive_enabled(&mut self, pin: usize, value: u64, enabled: u64);

    /// Drives every bit of output `pin`.
    #[inline(always)]
    fn drive(&mut self, pin: usize, value: u64) {
        self.drive_enabled(pin, value, !0);
    }

    /// Asks to be evaluated again after `delay`, with
    /// [`PinBits::is_wakeup`] true. Of several asked for in one evaluation,
    /// only the first in time is sure to come: ask for the rest then.
    fn wake_after(&mut self, delay: Time);

    /// Says that only the input pins `pins` (a bit for each) matter until the
    /// part is computed again: while others change, to whatever levels, it
    /// would drive and hold just what it does now. It need not be computed
    /// for them then, though it may be. Those it leaves out must be among
    /// its [`Component::may_ignore`]. All matter if it says nothing.
    #[inline(always)]
    fn care(&mut self, _pins: u64) {}
}

/// A part's pins as two-state words, for [`Component::eval_bits`]. Pins
/// are addressed by their index in [`Component::pins`]; a pin's bits are
/// the low bits of its word (pins are at most 64 bits).
pub struct BitIo<'a> {
    now: Time,
    wakeup: bool,
    rose: u64,
    values: &'a [u64],
    floating: &'a [u64],
    out: &'a mut [(u64, u64)],
    driven: bool,
    wake_at: Option<Time>,
    care: u64,
}

impl<'a> BitIo<'a> {
    /// Pins reading `values`, with `floating` the bits nothing drives, and
    /// driving `out` as (value, enabled bits), which starts as each pin's
    /// last drive.
    pub fn new(
        now: Time,
        wakeup: bool,
        values: &'a [u64],
        floating: &'a [u64],
        out: &'a mut [(u64, u64)],
    ) -> BitIo<'a> {
        BitIo { now, wakeup, rose: 0, values, floating, out, driven: false, wake_at: None, care: !0 }
    }

    /// The same, told which of the part's [`Component::rising_clocks`]
    /// have risen since it was last computed (a bit for each pin).
    #[inline(always)]
    pub fn with_rose(mut self, rose: u64) -> BitIo<'a> {
        self.rose = rose;
        self
    }

    /// True if pin `pin`, one of the part's
    /// [`Component::rising_clocks`], has risen since the part was last
    /// computed.
    #[inline]
    pub fn rose(&self, pin: usize) -> bool {
        self.rose >> pin & 1 == 1
    }

    /// Current simulation time.
    pub fn now(&self) -> Time {
        self.now
    }

    /// True if this evaluation is a wake-up the part asked for.
    pub fn is_wakeup(&self) -> bool {
        self.wakeup
    }

    /// The bits on pin `pin`; floating bits read 0.
    #[inline]
    pub fn input(&self, pin: usize) -> u64 {
        self.values[pin]
    }

    /// The bits of pin `pin` that nothing drives.
    #[inline]
    pub fn floating(&self, pin: usize) -> u64 {
        self.floating[pin]
    }

    /// Drives every bit of output `pin`.
    #[inline]
    pub fn drive(&mut self, pin: usize, value: u64) {
        self.out[pin] = (value, !0);
        self.driven = true;
    }

    /// Drives the `enabled` bits of output `pin` and lets go of the rest.
    #[inline]
    pub fn drive_enabled(&mut self, pin: usize, value: u64, enabled: u64) {
        self.out[pin] = (value, enabled);
        self.driven = true;
    }

    /// True if any output was driven, changed or not.
    pub fn driven(&self) -> bool {
        self.driven
    }

    /// Asks to be evaluated again after `delay`, with
    /// [`BitIo::is_wakeup`] true. See [`PinBits::wake_after`].
    pub fn wake_after(&mut self, delay: Time) {
        let at = self.now + delay;
        self.wake_at = Some(self.wake_at.map_or(at, |t| t.min(at)));
    }

    /// The wake-up asked for, if any.
    pub fn wake_at(&self) -> Option<Time> {
        self.wake_at
    }

    /// The input pins that matter until the part is computed again. See
    /// [`PinBits::care`].
    pub fn cares(&self) -> u64 {
        self.care
    }
}

impl PinBits for BitIo<'_> {
    #[inline]
    fn now(&self) -> Time {
        BitIo::now(self)
    }

    #[inline]
    fn is_wakeup(&self) -> bool {
        BitIo::is_wakeup(self)
    }

    #[inline]
    fn rose(&self, pin: usize) -> bool {
        BitIo::rose(self, pin)
    }

    #[inline]
    fn input(&self, pin: usize) -> u64 {
        BitIo::input(self, pin)
    }

    #[inline]
    fn floating(&self, pin: usize) -> u64 {
        BitIo::floating(self, pin)
    }

    #[inline]
    fn drive_enabled(&mut self, pin: usize, value: u64, enabled: u64) {
        BitIo::drive_enabled(self, pin, value, enabled);
    }

    #[inline]
    fn wake_after(&mut self, delay: Time) {
        BitIo::wake_after(self, delay);
    }

    #[inline]
    fn care(&mut self, pins: u64) {
        self.care = pins;
    }
}

/// Implements [`Component::snapshot`] inside `impl Component for` a part
/// that is `Clone`: the copy is a clone.
#[macro_export]
macro_rules! snapshot_by_clone {
    () => {
        fn snapshot(&self) -> Option<Box<dyn $crate::Component>> {
            Some(Box::new(Clone::clone(self)))
        }
    };
}
