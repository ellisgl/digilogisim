//! Digilogisim built-in parts.
//!
//! Logic gates, buffers, tri-state buffers, constants, external inputs,
//! clocks, pull resistors, an adder, a register, a counter, flip-flops and
//! latches,
//! multiplexers, decoders, a comparator, an ALU, bus splitters / mergers,
//! ROM and RAM,
//! and LED / probe indicators. Pin names are listed on each part.

use std::borrow::Cow;

use dls_core::{BitIo, Component, Delay, EvalContext, Logic, NS, PinSpec, Time, Value};

/// Inside `impl Component for` a part of this crate with two-state code:
/// lets a compiled program call that code as the type's own, written out
/// for the part's pins ([`Component::codegen`]).
macro_rules! bits_by_type {
    ($name:literal) => {
        fn codegen(&self) -> Option<dls_core::Codegen> {
            Some(dls_core::Codegen::new(concat!("dls_parts::", $name)))
        }

        fn as_any(&self) -> Option<&dyn std::any::Any> {
            Some(self)
        }

        fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
            Some(self)
        }
    };
}

/// Inside `impl Component for` a part of this crate that is a
/// [`dls_core::BitCode`]: that is its two-state code, always or if the
/// closure given says so.
macro_rules! bit_code {
    ($name:literal) => {
        bit_code!($name, |_: &Self| true);
    };
    ($name:literal, $has:expr) => {
        fn has_bits(&self) -> bool {
            ($has)(self)
        }

        fn init_bits(&mut self, io: &mut dls_core::BitIo<'_>) {
            dls_core::BitCode::init_code(self, io);
        }

        fn eval_bits(&mut self, io: &mut dls_core::BitIo<'_>) {
            dls_core::BitCode::eval_code(self, io);
        }

        fn codegen(&self) -> Option<dls_core::Codegen> {
            Some(dls_core::Codegen::bit_code(concat!("dls_parts::", $name)))
        }

        fn as_any(&self) -> Option<&dyn std::any::Any> {
            Some(self)
        }

        fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
            Some(self)
        }
    };
}

pub mod am2900;
pub mod analog;
mod arithmetic;
pub mod bits;
mod bus_memory;
pub mod cdp1802;
pub mod cdp1861;
mod combinational;
pub mod contact;
pub mod dip;
mod edge;
mod flipflop;
pub mod i8008;
pub mod i8080;
pub mod io;
pub mod library;
pub mod mcs4;
mod memory;
pub mod monostable;
pub mod mos6502;
mod random;
mod sequential;
pub mod sound;
pub mod storage;
pub mod timer555;
pub mod z80;

pub use am2900::{Am2901, Am2903, Am2904, Am2909, Am2910, Am2914, Am29705};
pub use arithmetic::{Divider, Multiplier, ShiftKind, Shifter};
pub use bus_memory::{BYTE_LOAD, BusRam, BusRom};
pub use cdp1802::Cdp1802;
pub use cdp1861::Cdp1861;
pub use combinational::{Alu, Comparator, Decoder, Encoder, Merge, Mux, Split};
pub use contact::{BusTap, Relay, Throw};
pub use flipflop::{FlipFlop, FlipFlopKind, Latch, LatchKind};
pub use i8008::I8008;
pub use i8080::I8080;
pub use mcs4::{I4001, I4002, I4003, I4004};
pub use memory::{MAX_ADDR_WIDTH, Ram, Rom};
pub use mos6502::Mos6502;
pub use random::Random;
pub use sequential::{Counter, Register, ShiftRegister};
pub use z80::Z80;

/// Default propagation delay for logic, roughly a 74LS gate.
pub const GATE_DELAY: Time = 10 * NS;

/// `in0`, `in1`, ... without allocating for common gate sizes.
fn input_name(i: usize) -> Cow<'static, str> {
    const NAMES: [&str; 16] = [
        "in0", "in1", "in2", "in3", "in4", "in5", "in6", "in7", "in8", "in9", "in10", "in11", "in12", "in13",
        "in14", "in15",
    ];
    match NAMES.get(i) {
        Some(n) => Cow::Borrowed(n),
        None => Cow::Owned(format!("in{i}")),
    }
}

// ---- Gates ---------------------------------------------------------------

/// The logic function of a [`Gate`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GateOp {
    And,
    Or,
    Xor,
    Nand,
    Nor,
    Xnor,
}

/// A multi-input, bitwise logic gate.
///
/// Pins: `in0` ... `in{n-1}` (inputs), `out`. All pins are `width` bits.
/// XOR / XNOR with more than two inputs compute parity.
#[derive(Clone)]
pub struct Gate {
    op: GateOp,
    inputs: usize,
    width: u32,
}

impl Gate {
    pub fn new(op: GateOp, inputs: usize, width: u32) -> Gate {
        assert!(inputs >= 1, "a gate needs at least one input");
        Gate { op, inputs, width }
    }

    /// An input that decides the output whatever the others are.
    #[inline(always)]
    fn decided_by(&self, ctx: &EvalContext<'_>) -> Option<usize> {
        let ones = !0 >> (64 - self.width.min(64));
        let wanted = match self.op {
            GateOp::And | GateOp::Nand => 0,
            GateOp::Or | GateOp::Nor => ones,
            GateOp::Xor | GateOp::Xnor => return None,
        };
        (0..self.inputs).find(|&i| {
            let v = ctx.input(i);
            self.width <= 64 && v.val_words()[0] == wanted && v.mask_words()[0] == 0
        })
    }
}

impl Component for Gate {
    dls_core::snapshot_by_clone!();

    fn is_timeless(&self) -> bool {
        true
    }

    fn type_name(&self) -> &'static str {
        match self.op {
            GateOp::And => "and",
            GateOp::Or => "or",
            GateOp::Xor => "xor",
            GateOp::Nand => "nand",
            GateOp::Nor => "nor",
            GateOp::Xnor => "xnor",
        }
    }

    fn pins(&self) -> Vec<PinSpec> {
        let mut pins: Vec<PinSpec> =
            (0..self.inputs).map(|i| PinSpec::input(input_name(i), self.width)).collect();
        pins.push(PinSpec::output("out", self.width));
        pins
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(GATE_DELAY)
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        if let Some(pin) = self.decided_by(ctx) {
            ctx.hold(pin, pin);
            let one = matches!(self.op, GateOp::Or | GateOp::Nand);
            ctx.drive(self.inputs, if one { Value::ones(self.width) } else { Value::zero(self.width) });
            return;
        }
        let mut acc = ctx.input(0).clone();
        for i in 1..self.inputs {
            let v = ctx.input(i);
            match self.op {
                GateOp::And | GateOp::Nand => acc.and_assign(v),
                GateOp::Or | GateOp::Nor => acc.or_assign(v),
                GateOp::Xor | GateOp::Xnor => acc.xor_assign(v),
            }
        }
        if matches!(self.op, GateOp::Nand | GateOp::Nor | GateOp::Xnor) {
            acc = acc.not();
        } else if self.inputs == 1 {
            // A one-input AND/OR/XOR is a buffer, which turns Z into X.
            acc.and_assign(&Value::ones(self.width));
        }
        ctx.drive(self.inputs, acc);
    }
}

/// Inverter. Pins: `in`, `out`.
#[derive(Clone)]
pub struct Not {
    width: u32,
}

impl Not {
    pub fn new(width: u32) -> Not {
        Not { width }
    }
}

impl Component for Not {
    dls_core::snapshot_by_clone!();

    fn is_timeless(&self) -> bool {
        true
    }

    fn type_name(&self) -> &'static str {
        "not"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![PinSpec::input("in", self.width), PinSpec::output("out", self.width)]
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(GATE_DELAY)
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let v = ctx.input(0).not();
        ctx.drive(1, v);
    }
}

/// Non-inverting buffer. `Z` and `X` inputs give `X`. Pins: `in`, `out`.
#[derive(Clone)]
pub struct Buffer {
    width: u32,
}

impl Buffer {
    pub fn new(width: u32) -> Buffer {
        Buffer { width }
    }
}

impl Component for Buffer {
    dls_core::snapshot_by_clone!();

    fn is_timeless(&self) -> bool {
        true
    }

    fn type_name(&self) -> &'static str {
        "buffer"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![PinSpec::input("in", self.width), PinSpec::output("out", self.width)]
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(GATE_DELAY)
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let mut v = ctx.input(0).clone();
        v.and_assign(&Value::ones(self.width));
        ctx.drive(1, v);
    }
}

/// Tri-state buffer: `out` follows `in` while `en` is `1`, and is `Z`
/// while `en` is `0`. An unknown `en` gives `X`.
///
/// Pins: `in`, `en` (1 bit), `out`.
#[derive(Clone)]
pub struct TriState {
    width: u32,
}

impl TriState {
    pub fn new(width: u32) -> TriState {
        TriState { width }
    }
}

impl Component for TriState {
    dls_core::snapshot_by_clone!();

    fn is_timeless(&self) -> bool {
        true
    }

    fn type_name(&self) -> &'static str {
        "tristate"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![PinSpec::input("in", self.width), PinSpec::input("en", 1), PinSpec::output("out", self.width)]
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(GATE_DELAY)
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let out = match ctx.input(1).get(0) {
            Logic::One => {
                let mut v = ctx.input(0).clone();
                v.and_assign(&Value::ones(self.width));
                v
            }
            Logic::Zero => {
                ctx.hold(1, 1);
                Value::z(self.width)
            }
            _ => Value::x(self.width),
        };
        ctx.drive(2, out);
    }
}

// ---- Sources -------------------------------------------------------------

/// A fixed value. Pin: `out`.
#[derive(Clone)]
pub struct Constant {
    value: Value,
}

impl Constant {
    pub fn new(value: Value) -> Constant {
        Constant { value }
    }
}

impl Component for Constant {
    dls_core::snapshot_by_clone!();

    fn is_timeless(&self) -> bool {
        true
    }

    fn type_name(&self) -> &'static str {
        "constant"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![PinSpec::output("out", self.value.width())]
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        ctx.drive_after(0, self.value.clone(), 0);
    }
}

/// A value set from outside the circuit: an input switch, or a test bench.
/// Pin: `out`.
#[derive(Clone)]
pub struct Input {
    value: Value,
}

impl Input {
    /// An input starting at `initial`.
    pub fn new(initial: Value) -> Input {
        Input { value: initial }
    }
}

impl Component for Input {
    dls_core::snapshot_by_clone!();

    fn type_name(&self) -> &'static str {
        "input"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![PinSpec::output("out", self.value.width())]
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn external_width(&self) -> Option<u32> {
        Some(self.value.width())
    }

    fn set_external(&mut self, value: &Value) {
        self.value = value.clone();
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        ctx.drive_after(0, self.value.clone(), 0);
    }
}

/// A free-running clock. It starts low and its first rising edge is at
/// `phase`. Pin: `out` (1 bit).
#[derive(Clone)]
pub struct Clock {
    high: Time,
    low: Time,
    phase: Time,
    level: bool,
}

impl Clock {
    /// A clock with the given period and duty cycle (fraction of the period
    /// spent high, 0..1), first rising edge at `phase`.
    pub fn new(period: Time, duty: f64, phase: Time) -> Result<Clock, String> {
        if period < 2 {
            return Err("clock period must be at least 2ps".into());
        }
        if !(duty > 0.0 && duty < 1.0) {
            return Err(format!("clock duty cycle must be between 0 and 1, got {duty}"));
        }
        let high = ((period as f64 * duty).round() as Time).clamp(1, period - 1);
        Ok(Clock { high, low: period - high, phase, level: false })
    }

    /// A clock whose first rising edge comes after one low phase.
    pub fn with_duty(period: Time, duty: f64) -> Result<Clock, String> {
        let mut c = Clock::new(period, duty, 0)?;
        c.phase = c.low;
        Ok(c)
    }

    /// A 50% duty clock whose first rising edge is half a period in.
    pub fn with_period(period: Time) -> Clock {
        Clock::with_duty(period.max(2), 0.5).unwrap()
    }

    pub fn period(&self) -> Time {
        self.high + self.low
    }

    /// How long the clock stays high and low, and when it first rises.
    pub fn timing(&self) -> (Time, Time, Time) {
        (self.high, self.low, self.phase)
    }
}

impl Component for Clock {
    dls_core::snapshot_by_clone!();

    fn type_name(&self) -> &'static str {
        "clock"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![PinSpec::output("out", 1)]
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn is_clock_source(&self) -> bool {
        true
    }

    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        self.level = false;
        ctx.drive_after(0, Value::bit(Logic::Zero), 0);
        ctx.wake_after(self.phase);
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        if !ctx.is_wakeup() {
            return;
        }
        self.level = !self.level;
        ctx.drive_after(0, Value::bit(Logic::from(self.level)), 0);
        ctx.wake_after(if self.level { self.high } else { self.low });
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
}

/// A pull-up or pull-down resistor: a weak driver that only sets bits no
/// other part is driving. Pin: `out`.
#[derive(Clone)]
pub struct Pull {
    value: Value,
}

impl Pull {
    pub fn up(width: u32) -> Pull {
        Pull { value: Value::ones(width) }
    }

    pub fn down(width: u32) -> Pull {
        Pull { value: Value::zero(width) }
    }
}

impl Component for Pull {
    dls_core::snapshot_by_clone!();

    fn type_name(&self) -> &'static str {
        if self.value.get(0) == Logic::One { "pull_up" } else { "pull_down" }
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![PinSpec::weak_output("out", self.value.width())]
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        ctx.drive_after(0, self.value.clone(), 0);
    }
}

// ---- Indicators ----------------------------------------------------------

/// Shows the value of a net: an LED (1 bit) or a value probe (any width).
/// It only reads its input; front ends display the net's value.
/// Pin: `in`.
#[derive(Clone)]
pub struct Indicator {
    width: u32,
    led: bool,
}

impl Indicator {
    /// A 1-bit LED.
    pub fn led() -> Indicator {
        Indicator { width: 1, led: true }
    }

    /// A value probe of any width.
    pub fn probe(width: u32) -> Indicator {
        Indicator { width, led: false }
    }
}

impl Component for Indicator {
    dls_core::snapshot_by_clone!();

    fn type_name(&self) -> &'static str {
        if self.led { "led" } else { "probe" }
    }

    fn pins(&self) -> Vec<PinSpec> {
        // Nothing to compute when the net changes.
        vec![PinSpec::sampled("in", self.width)]
    }

    fn init(&mut self, _ctx: &mut EvalContext<'_>) {}

    fn evaluate(&mut self, _ctx: &mut EvalContext<'_>) {}

    fn has_bits(&self) -> bool {
        self.width <= 64
    }
}

// ---- Arithmetic ----------------------------------------------------------

/// Binary adder: `sum = a + b + cin`, `cout` is the carry out. Any unknown
/// input bit makes both outputs `X`. An unconnected `cin` reads as `0`.
///
/// Pins: `a`, `b`, `cin` (1 bit), `sum`, `cout` (1 bit).
#[derive(Clone)]
pub struct Adder {
    width: u32,
}

impl Adder {
    pub fn new(width: u32) -> Adder {
        Adder { width }
    }
}

impl Component for Adder {
    dls_core::snapshot_by_clone!();
    bits_by_type!("Adder");

    fn is_timeless(&self) -> bool {
        true
    }

    fn type_name(&self) -> &'static str {
        "adder"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![
            PinSpec::input("a", self.width),
            PinSpec::input("b", self.width),
            PinSpec::input("cin", 1),
            PinSpec::output("sum", self.width),
            PinSpec::output("cout", 1),
        ]
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(2 * GATE_DELAY)
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let cin = match ctx.input(2).get(0) {
            Logic::Z => Logic::Zero,
            l => l,
        };
        let (sum, cout) = ctx.input(0).add(ctx.input(1), cin);
        ctx.drive(3, sum);
        ctx.drive(4, Value::bit(cout));
    }

    fn has_bits(&self) -> bool {
        self.width <= 64
    }

    #[inline]
    fn eval_bits(&mut self, io: &mut BitIo<'_>) {
        let sum = io.input(0) as u128 + io.input(1) as u128 + (io.input(2) & 1) as u128;
        io.drive(3, sum as u64 & ones(self.width));
        io.drive(4, (sum >> self.width) as u64 & 1);
    }
}

/// `width` one bits, for two-state code.
pub(crate) fn ones(width: u32) -> u64 {
    if width >= 64 { !0 } else { (1 << width) - 1 }
}

/// A value's bits for two-state code: an unknown bit reads 0.
pub(crate) fn known_bits(value: &Value) -> u64 {
    value.to_planes_u64().map_or(0, |(val, mask)| val & !mask)
}

#[cfg(test)]
mod bench;
#[cfg(test)]
mod tests;
