//! A front panel in use, whatever runs the circuit (the editor's simulator
//! or a compiled program): which part is where, and what touching a switch
//! sets it to.

use dls_core::{Logic, Value};
use dls_format::{PartKind, PortDir};
use eframe::egui::{Pos2, Rect};

use crate::canvas::View;
use crate::model::Document;

/// The width of the value a switch or button takes.
pub fn input_width(kind: &PartKind) -> Option<u32> {
    match kind {
        PartKind::Input { width, .. } | PartKind::Port { dir: PortDir::In, width } => Some(*width),
        PartKind::Button { .. } | PartKind::Throw { .. } => Some(1),
        _ => None,
    }
}

/// A switch's or button's value before the user touches it.
pub fn initial_input(kind: &PartKind) -> Value {
    match kind {
        PartKind::Input { width, initial: Some(text) } => {
            Value::parse(text, *width).unwrap_or_else(|_| Value::from_u64(*width, 0))
        }
        PartKind::Throw { to_b, .. } => Value::from_u64(1, *to_b as u64),
        PartKind::Button { active_low } => Value::from_u64(1, *active_low as u64),
        _ => Value::from_u64(input_width(kind).unwrap_or(1), 0),
    }
}

/// True for a part that is held down rather than flipped: a push button,
/// with contacts or without.
pub fn momentary(kind: &PartKind) -> bool {
    matches!(kind, PartKind::Button { .. } | PartKind::Throw { momentary: true, .. })
}

/// What a push button gives while it is held down: the other of the two
/// values it gives.
pub fn held_input(kind: &PartKind) -> Value {
    Value::from_u64(1, (initial_input(kind).get(0) != Logic::One) as u64)
}

/// The front panel's part under `at` (the topmost, if parts overlap).
pub fn part_at(doc: &Document, view: &View, canvas: Rect, at: Pos2) -> Option<String> {
    let (x, y) = view.to_grid(canvas, at);
    doc.layout(true).into_iter().rev().find(|(_, placed)| placed.contains(x, y)).map(|(name, _)| name)
}

/// The bit of a styled row of switches under `at`, if part `name` is one;
/// `panel` for the part as placed on the front panel.
pub fn switch_bit_at(
    doc: &Document,
    view: &View,
    canvas: Rect,
    at: Pos2,
    name: &str,
    panel: bool,
) -> Option<u32> {
    let entry = doc.part(name)?;
    let row = crate::symbol::SwitchRow::of(entry)?;
    if row.bits < 2 {
        return None;
    }
    let (x, y) = view.to_grid(canvas, at);
    let placed = doc.placed_in(name, panel)?;
    let (lx, _) = placed.local(x, y);
    let w = if placed.symbol.quarters % 2 == 1 { placed.symbol.size.y } else { placed.symbol.size.x };
    Some(row.bit_at(w as f32, lx))
}

/// The key under `at` of part `name`, if it is a keypad; `panel` for the
/// part as placed on the front panel, which moves its keys to the middle.
pub fn keypad_key_at(
    doc: &Document,
    view: &View,
    canvas: Rect,
    at: Pos2,
    name: &str,
    panel: bool,
) -> Option<usize> {
    let entry = doc.part(name)?;
    let PartKind::Chip { name: chip, params } = &entry.kind else { return None };
    if chip != "keypad" {
        return None;
    }
    let (x, y) = view.to_grid(canvas, at);
    let placed = doc.placed_in(name, panel)?;
    let (lx, ly) = placed.local(x, y);
    let s = placed.symbol.size;
    let (w, h) = if placed.symbol.quarters % 2 == 1 { (s.y, s.x) } else { (s.x, s.y) };
    let (w, h) = (w as f32, h as f32);
    let shift = if panel { crate::symbol::face_shift(&entry.kind, w, h) } else { 0.0 };
    crate::symbol::keypad_key_at(params, w, h, lx - shift, ly)
}

/// True for a keypad.
pub fn is_keypad(kind: &PartKind) -> bool {
    matches!(kind, PartKind::Chip { name, .. } if name == "keypad")
}

/// What a click sets a switch of kind `kind` to from `current`: a one-bit
/// switch flips, a wider one counts up. None for a part that is no switch.
pub fn poked(kind: &PartKind, current: &Value) -> Option<Value> {
    let width = match kind {
        PartKind::Input { width, .. } | PartKind::Port { dir: PortDir::In, width } => *width,
        PartKind::Throw { momentary: false, .. } => 1,
        _ => return None,
    };
    Some(if width == 1 {
        Value::from_u64(1, (current.get(0) != Logic::One) as u64)
    } else {
        let n = current.to_u64().map_or(0, |v| v.wrapping_add(1));
        Value::from_u64(width, n & mask(width))
    })
}

/// `current` with bit `bit` flipped. An unknown bit becomes 1, like a
/// switch that was off; other unknown bits become 0.
pub fn flipped(current: &Value, bit: u32) -> Value {
    let mut next = current.clone();
    next.set(bit, if current.get(bit) == Logic::One { Logic::Zero } else { Logic::One });
    for b in 0..next.width() {
        if !next.get(b).is_known() {
            next.set(b, Logic::Zero);
        }
    }
    next
}

fn mask(width: u32) -> u64 {
    if width >= 64 { u64::MAX } else { (1u64 << width) - 1 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_flips_a_switch_or_counts_it_up() {
        let bit = PartKind::Input { width: 1, initial: None };
        assert_eq!(poked(&bit, &Value::from_u64(1, 0)), Some(Value::from_u64(1, 1)));
        assert_eq!(poked(&bit, &Value::x(1)), Some(Value::from_u64(1, 1)), "unknown counts as off");
        let nibble = PartKind::Input { width: 4, initial: None };
        assert_eq!(poked(&nibble, &Value::from_u64(4, 14)), Some(Value::from_u64(4, 15)));
        assert_eq!(poked(&nibble, &Value::from_u64(4, 15)), Some(Value::from_u64(4, 0)), "around");
        assert_eq!(poked(&PartKind::Led, &Value::from_u64(1, 0)), None, "not a switch");
    }

    #[test]
    fn a_flipped_bit_leaves_no_bit_unknown() {
        assert_eq!(flipped(&Value::from_u64(4, 0b1010), 0), Value::from_u64(4, 0b1011));
        assert_eq!(flipped(&Value::x(4), 1), Value::from_u64(4, 0b0010));
    }

    #[test]
    fn switches_start_as_set_in_the_file() {
        let kind = PartKind::Input { width: 8, initial: Some("0x15".into()) };
        assert_eq!(initial_input(&kind), Value::from_u64(8, 0x15));
        assert_eq!(initial_input(&PartKind::Button { active_low: false }), Value::from_u64(1, 0));
        assert_eq!(initial_input(&PartKind::Button { active_low: true }), Value::from_u64(1, 1));
    }
}
