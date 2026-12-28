//! Bus helpers shared by the peripheral chips of 6500 / 6800 systems:
//! register reads and writes timed by the bus clock, chip selects, and
//! interrupt outputs.

use dls_core::{EvalContext, Logic, PinBits, Time, Value};

/// A chip's pins as its code reads and drives them: four-state in the
/// simulator ([`EvalContext`]), or two-state in a compiled circuit
/// ([`Bits`]), so that one body of code serves both.
pub(crate) trait Pins {
    /// The level on 1-bit pin `pin`.
    fn level(&self, pin: usize) -> Logic;
    /// Pin `pin`'s bits; unknown and unconnected bits read as 1.
    fn pulled_up(&self, pin: usize) -> u64;
    /// The number on pin `pin`, if no bit of it is unknown or unconnected.
    fn number(&self, pin: usize) -> Option<u64>;
    /// Drives the `enabled` bits of pin `pin`, `width` bits wide, with
    /// those of `value`, and lets go of the rest.
    fn put(&mut self, pin: usize, width: u32, value: u64, enabled: u64);
    /// The same without the part's delay, for what comes from the chip's
    /// own clock and not from a pin: a compiled circuit has no such delays,
    /// and another clock's edge could fall in between.
    fn put_now(&mut self, pin: usize, width: u32, value: u64, enabled: u64);
    /// The time now.
    fn now(&self) -> Time;
    /// Whether this computation is a wake-up the part asked for.
    fn is_wakeup(&self) -> bool;
    /// Asks to be computed again `delay` from now.
    fn wake_after(&mut self, delay: Time);
}

impl Pins for EvalContext<'_> {
    #[inline]
    fn level(&self, pin: usize) -> Logic {
        self.input(pin).get(0)
    }

    #[inline]
    fn pulled_up(&self, pin: usize) -> u64 {
        let v = self.input(pin);
        v.val_words()[0] | v.mask_words()[0]
    }

    #[inline]
    fn number(&self, pin: usize) -> Option<u64> {
        self.input(pin).to_u64()
    }

    fn put(&mut self, pin: usize, width: u32, value: u64, enabled: u64) {
        self.drive(pin, Value::from_planes_u64(width, value & enabled, !enabled));
    }

    fn put_now(&mut self, pin: usize, width: u32, value: u64, enabled: u64) {
        self.drive_after(pin, Value::from_planes_u64(width, value & enabled, !enabled), 0);
    }

    fn now(&self) -> Time {
        EvalContext::now(self)
    }

    fn is_wakeup(&self) -> bool {
        EvalContext::is_wakeup(self)
    }

    fn wake_after(&mut self, delay: Time) {
        EvalContext::wake_after(self, delay);
    }
}

/// A chip's pins in a compiled circuit.
pub(crate) struct Bits<'a, P>(pub(crate) &'a mut P);

impl<P: PinBits> Pins for Bits<'_, P> {
    #[inline]
    fn level(&self, pin: usize) -> Logic {
        if self.0.floating(pin) & 1 == 1 { Logic::Z } else { Logic::from(self.0.input(pin) & 1 == 1) }
    }

    #[inline]
    fn pulled_up(&self, pin: usize) -> u64 {
        self.0.input(pin) | self.0.floating(pin)
    }

    #[inline]
    fn number(&self, pin: usize) -> Option<u64> {
        (self.0.floating(pin) == 0).then(|| self.0.input(pin))
    }

    #[inline]
    fn put(&mut self, pin: usize, _width: u32, value: u64, enabled: u64) {
        self.0.drive_enabled(pin, value & enabled, enabled);
    }

    #[inline]
    fn put_now(&mut self, pin: usize, width: u32, value: u64, enabled: u64) {
        self.put(pin, width, value, enabled);
    }

    #[inline]
    fn now(&self) -> Time {
        self.0.now()
    }

    #[inline]
    fn is_wakeup(&self) -> bool {
        self.0.is_wakeup()
    }

    #[inline]
    fn wake_after(&mut self, delay: Time) {
        self.0.wake_after(delay);
    }
}

/// What the bus asks of the chip this clock edge.
pub(crate) enum BusCycle {
    None,
    /// The clock rose on a read: drive the register's value.
    ReadStart,
    /// The clock fell, ending a read (side effects) or a write (the data).
    ReadEnd,
    Write(u8),
}

/// Follows the enable clock on pin `clk`. `selected` and `read` are taken
/// from the other pins only on an edge.
#[inline(always)]
pub(crate) fn bus_cycle<P: Pins>(
    pins: &P,
    prev: &mut Logic,
    clk: usize,
    selected: bool,
    read: bool,
    d: usize,
) -> BusCycle {
    let now = pins.level(clk);
    let was = std::mem::replace(prev, now);
    if !selected {
        return BusCycle::None;
    }
    match (was, now) {
        (Logic::Zero, Logic::One) if read => BusCycle::ReadStart,
        (Logic::One, Logic::Zero) if read => BusCycle::ReadEnd,
        // Unknown and floating bits read as 1.
        (Logic::One, Logic::Zero) => BusCycle::Write(pins.pulled_up(d) as u8),
        _ => BusCycle::None,
    }
}

/// A 1-bit input: true when high. Unconnected reads as `default`.
#[inline(always)]
pub(crate) fn high<P: Pins>(pins: &P, pin: usize, default: bool) -> bool {
    match pins.level(pin) {
        Logic::One => true,
        Logic::Zero => false,
        _ => default,
    }
}

/// Drives the `enabled` bits of `pin` with `value` and lets go of the
/// rest, unless that is how it was last driven (`shown`).
#[inline(always)]
pub(crate) fn drive_changed<P: Pins>(
    pins: &mut P,
    pin: usize,
    width: u32,
    shown: &mut Option<(u64, u64)>,
    value: u64,
    enabled: u64,
) {
    let now = (value & enabled, enabled);
    if *shown != Some(now) {
        pins.put(pin, width, now.0, now.1);
        *shown = Some(now);
    }
}

/// An open-drain interrupt output: low while `active`, let go otherwise.
#[inline(always)]
pub(crate) fn drive_irq<P: Pins>(pins: &mut P, pin: usize, shown: &mut Option<bool>, active: bool) {
    if *shown != Some(active) {
        *shown = Some(active);
        pins.put(pin, 1, 0, active as u64);
    }
}

#[inline(always)]
pub(crate) fn drive_bit<P: Pins>(pins: &mut P, pin: usize, shown: &mut Option<bool>, level: bool) {
    if *shown != Some(level) {
        *shown = Some(level);
        pins.put(pin, 1, level as u64, 1);
    }
}

/// What a bus with strobes for reading and writing, as the 8080's and the
/// Z80's, asks of a chip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Access {
    None,
    /// A read begins: drive what is read.
    ReadStart,
    /// It is over: let go of the bus, and do what reading does.
    ReadEnd,
    /// A write is over: take the byte.
    Write,
}

/// Follows the strobes of such a bus.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Strobes {
    reading: bool,
    writing: bool,
    /// A read is over, and the chip has been selected ever since: on a bus
    /// without a strobe for writing, that is not yet a write.
    was_read: bool,
}

impl Strobes {
    /// Whether a read or a write goes on.
    pub(crate) fn active(&self) -> bool {
        self.reading || self.writing
    }

    /// `read` and `write`: the chip is selected, and that strobe is on.
    #[inline(always)]
    pub(crate) fn step(&mut self, read: bool, write: bool) -> Access {
        let was = *self;
        self.reading = read;
        self.was_read = (was.reading || was.was_read) && write && !read;
        self.writing = write && !read && !self.was_read;
        match (was.reading, read) {
            (false, true) => Access::ReadStart,
            (true, false) => Access::ReadEnd,
            _ if was.writing && !write => Access::Write,
            _ => Access::None,
        }
    }
}
