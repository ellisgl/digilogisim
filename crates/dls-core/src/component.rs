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

/// A simulated part.
///
/// Pins are addressed by their index in [`Component::pins`]. A part reads
/// its inputs and schedules output changes through the [`EvalContext`] it
/// is given; it never touches nets directly.
pub trait Component: Send {
    /// Short type name used in messages, for example `"and"`.
    fn type_name(&self) -> &'static str;

    /// The part's pins. Called when the circuit is built, not during
    /// simulation, so it may allocate.
    fn pins(&self) -> Vec<PinSpec>;

    /// Delay used unless the circuit overrides it for this instance.
    fn default_delay(&self) -> Delay {
        Delay::ZERO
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
}
