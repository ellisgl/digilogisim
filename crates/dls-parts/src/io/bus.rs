//! Bus helpers shared by the peripheral chips of 6500 / 6800 systems:
//! register reads and writes timed by the bus clock, chip selects, and
//! interrupt outputs.

use dls_core::{EvalContext, Logic, Value};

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
pub(crate) fn bus_cycle(
    ctx: &EvalContext<'_>,
    prev: &mut Logic,
    clk: usize,
    selected: bool,
    read: bool,
    d: usize,
) -> BusCycle {
    let now = ctx.input(clk).get(0);
    let was = std::mem::replace(prev, now);
    if !selected {
        return BusCycle::None;
    }
    match (was, now) {
        (Logic::Zero, Logic::One) if read => BusCycle::ReadStart,
        (Logic::One, Logic::Zero) if read => BusCycle::ReadEnd,
        (Logic::One, Logic::Zero) => {
            let v = ctx.input(d);
            // Unknown and floating bits read as 1.
            BusCycle::Write((v.val_words()[0] | v.mask_words()[0]) as u8)
        }
        _ => BusCycle::None,
    }
}

/// A 1-bit input: true when high. Unconnected reads as `default`.
pub(crate) fn high(ctx: &EvalContext<'_>, pin: usize, default: bool) -> bool {
    match ctx.input(pin).get(0) {
        Logic::One => true,
        Logic::Zero => false,
        _ => default,
    }
}

/// A port's pins as the chip drives them: the bits of `out` that `ddr`
/// makes outputs, and `Z` for the rest.
pub(crate) fn port(ddr: u8, out: u8) -> Value {
    Value::from_planes_u64(8, u64::from(out & ddr), u64::from(!ddr))
}

/// Drives `pin` with `value`, unless that is what it was last driven with
/// (`shown`).
pub(crate) fn drive_changed(ctx: &mut EvalContext<'_>, pin: usize, shown: &mut Option<Value>, value: Value) {
    if shown.as_ref() != Some(&value) {
        ctx.drive(pin, value.clone());
        *shown = Some(value);
    }
}

pub(crate) fn drive_irq(ctx: &mut EvalContext<'_>, pin: usize, shown: &mut Option<bool>, active: bool) {
    if *shown != Some(active) {
        *shown = Some(active);
        ctx.drive(pin, if active { Value::from_u64(1, 0) } else { Value::z(1) });
    }
}

pub(crate) fn drive_bit(ctx: &mut EvalContext<'_>, pin: usize, shown: &mut Option<bool>, level: bool) {
    if *shown != Some(level) {
        *shown = Some(level);
        ctx.drive(pin, Value::from_u64(1, level as u64));
    }
}
