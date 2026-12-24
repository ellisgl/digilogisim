//! The Intel 4003 shift register.

use crate::io::bus::{Bits, Pins, drive_changed, high};
use dls_core::{BitCode, Component, Delay, EvalContext, Logic, NS, PinBits, PinSpec};

const CP: usize = 0;
const DATA_IN: usize = 1;
const E: usize = 2;
const Q: usize = 3;
const SERIAL_OUT: usize = 4;

/// The Intel 4003: a 10-bit static shift register, serial in, parallel
/// and serial out, for widening the MCS-4's output ports to keyboards,
/// displays and printers.
///
/// Pins: `cp` (the clock), `data_in`, `e` (1 enables the parallel
/// outputs; unconnected is 1), `q` (10 bits, the parallel outputs) and
/// `serial_out`, for chaining.
///
/// As `cp` rises to 1, each bit moves along one, from `data_in` into q0
/// and from q9 out to `serial_out`, which is q9 whether or not the
/// parallel outputs are enabled; disabled, those are 0. It does not use
/// the processor's clock: an output port's line clocks it.
#[derive(Clone, Default)]
pub struct I4003 {
    bits: u16,
    cp: Option<Logic>,
    shown_q: Option<(u64, u64)>,
    shown_out: Option<(u64, u64)>,
}

impl I4003 {
    pub fn new() -> I4003 {
        I4003::default()
    }

    /// The register, q0 in bit 0.
    pub fn bits(&self) -> u16 {
        self.bits
    }

    #[inline(always)]
    fn drive(&mut self, pins: &mut impl Pins) {
        let q = if high(pins, E, true) { self.bits } else { 0 };
        drive_changed(pins, Q, 10, &mut self.shown_q, q as u64, 0x3ff);
        drive_changed(pins, SERIAL_OUT, 1, &mut self.shown_out, (self.bits >> 9) as u64, 1);
    }

    fn start(&mut self, pins: &mut impl Pins) {
        self.cp = Some(pins.level(CP));
        self.drive(pins);
    }

    #[inline(always)]
    fn run(&mut self, pins: &mut impl Pins) {
        let cp = pins.level(CP);
        if self.cp.replace(cp) == Some(Logic::Zero) && cp == Logic::One {
            let din = high(pins, DATA_IN, false) as u16;
            self.bits = (self.bits << 1 | din) & 0x3ff;
        }
        self.drive(pins);
    }
}

impl Component for I4003 {
    dls_core::snapshot_by_clone!();
    bit_code!("I4003");

    fn is_timeless(&self) -> bool {
        true
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn type_name(&self) -> &'static str {
        "i4003"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![
            PinSpec::input("cp", 1),
            PinSpec::sampled("data_in", 1),
            PinSpec::input("e", 1),
            PinSpec::output("q", 10),
            PinSpec::output("serial_out", 1),
        ]
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(250 * NS)
    }

    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        self.start(ctx);
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        self.run(ctx);
    }
}

impl BitCode for I4003 {
    #[inline]
    fn init_code(&mut self, io: &mut impl PinBits) {
        self.start(&mut Bits(io));
    }

    #[inline(always)]
    fn eval_code(&mut self, io: &mut impl PinBits) {
        self.run(&mut Bits(io));
    }
}
