//! Keypads: a grid of push buttons, as on trainer boards and homebrew
//! computers, pressed with the pointer.
//!
//! - **Matrix** wiring, the bare keypad: inputs `row` (a bit per row, the
//!   top row bit 0) and outputs `col` (a bit per column, the left column
//!   bit 0). A held key joins its row to its column, so its column takes
//!   the level the circuit puts on its row; every other column floats,
//!   as on the real thing, where pull-up or pull-down resistors give it a
//!   level. A computer scans it by driving one row at a time and reading
//!   the columns.
//! - **Encoded** wiring, a keypad with an encoder such as the 74C922:
//!   `code`, the last key pressed (held after it is let go), and
//!   `pressed`, 1 while a key is held.
//!
//! One key is held at a time, as the pointer holds it. A test script
//! holds one by setting the keypad to the key's place plus 1, counting
//! from 0 at the top left, and lets go with 0.

use dls_core::{Component, EvalContext, Logic, PinSpec, Value};

/// How the keys reach the circuit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wiring {
    Matrix,
    Encoded,
}

#[derive(Clone)]
pub struct Keypad {
    cols: usize,
    rows: usize,
    labels: Vec<String>,
    wiring: Wiring,
    /// The code each key gives, encoded.
    codes: Vec<u64>,
    code_width: u32,
    held: Option<usize>,
    /// The code of the last key pressed.
    last: u64,
}

/// The labels a keypad of `cols` by `rows` has unless it is given some:
/// a telephone's for 3 by 4, a telephone's with A to D for 4 by 4, and
/// otherwise its keys counted in hex from the top left. With `hex`, for
/// a keypad whose labels are its codes, every label is a hex digit: a 4
/// by 4 is a trainer's hex keypad, 0 at the bottom left and F at the top
/// right.
pub fn default_labels(cols: usize, rows: usize, hex: bool) -> Vec<String> {
    let words = match (cols, rows, hex) {
        (3, 4, false) => "1 2 3 4 5 6 7 8 9 * 0 #",
        (4, 4, false) => "1 2 3 A 4 5 6 B 7 8 9 C * 0 # D",
        (4, 4, true) => "C D E F 8 9 A B 4 5 6 7 0 1 2 3",
        _ => return (0..cols * rows).map(|i| format!("{i:X}")).collect(),
    };
    words.split_whitespace().map(str::to_string).collect()
}

impl Keypad {
    /// A keypad `cols` keys across and `rows` down, labelled `labels`
    /// row by row from the top left (its defaults when `None`). Encoded,
    /// each key gives its label read as a hex number if `label_codes`,
    /// or else its place, counting from 0 at the top left.
    pub fn new(
        cols: usize,
        rows: usize,
        labels: Option<Vec<String>>,
        wiring: Wiring,
        label_codes: bool,
    ) -> Result<Keypad, String> {
        if !(1..=16).contains(&cols) || !(1..=16).contains(&rows) {
            return Err(format!("a keypad is 1 to 16 keys each way, not {cols} by {rows}"));
        }
        let labels = labels.unwrap_or_else(|| default_labels(cols, rows, label_codes));
        if labels.len() != cols * rows {
            return Err(format!("labels: {} of them for {} keys", labels.len(), cols * rows));
        }
        let codes = if label_codes {
            labels
                .iter()
                .map(|l| {
                    u64::from_str_radix(l, 16)
                        .map_err(|_| format!("codes: the label {l:?} is not a hex number"))
                })
                .collect::<Result<Vec<_>, _>>()?
        } else {
            (0..labels.len() as u64).collect()
        };
        let top = codes.iter().copied().max().unwrap_or(0);
        let code_width = (64 - top.leading_zeros()).max(1);
        Ok(Keypad { cols, rows, labels, wiring, codes, code_width, held: None, last: 0 })
    }

    /// Keys across and down.
    pub fn size(&self) -> (usize, usize) {
        (self.cols, self.rows)
    }

    pub fn labels(&self) -> &[String] {
        &self.labels
    }

    /// Holds key `key` (row by row from the top left) down, or lets go
    /// with `None`. Call [`dls_core::Simulator::wake`] for the part after.
    pub fn hold(&mut self, key: Option<usize>) {
        self.held = key.filter(|&k| k < self.labels.len());
        if let Some(k) = self.held {
            self.last = self.codes[k];
        }
    }

    /// The key held down, if any.
    pub fn held(&self) -> Option<usize> {
        self.held
    }
}

impl Component for Keypad {
    dls_core::snapshot_by_clone!();

    fn type_name(&self) -> &'static str {
        "keypad"
    }

    fn pins(&self) -> Vec<PinSpec> {
        match self.wiring {
            Wiring::Matrix => {
                vec![PinSpec::input("row", self.rows as u32), PinSpec::output("col", self.cols as u32)]
            }
            Wiring::Encoded => vec![PinSpec::output("code", self.code_width), PinSpec::output("pressed", 1)],
        }
    }

    /// The key held, for a test script: its place plus 1, or 0 for none.
    fn external_width(&self) -> Option<u32> {
        Some(64 - (self.labels.len() as u64).leading_zeros())
    }

    fn set_external(&mut self, value: &Value) {
        self.hold(value.to_u64().and_then(|v| (v as usize).checked_sub(1)));
    }

    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        self.evaluate(ctx);
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        match self.wiring {
            Wiring::Matrix => {
                let mut cols = Value::z(self.cols as u32);
                if let Some(k) = self.held {
                    let level = ctx.input(0).get((k / self.cols) as u32);
                    if level.is_known() && level != Logic::Z {
                        cols.set((k % self.cols) as u32, level);
                    }
                }
                ctx.drive(1, cols);
            }
            Wiring::Encoded => {
                ctx.drive(0, Value::from_u64(self.code_width, self.last));
                ctx.drive(1, Value::from_u64(1, self.held.is_some() as u64));
            }
        }
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::Bench;

    fn hold(b: &mut Bench, key: Option<usize>) {
        let id = b.sim.part("dut").unwrap();
        b.sim.component_mut(id).unwrap().downcast_mut::<Keypad>().unwrap().hold(key);
        b.sim.wake(id);
        b.run(dls_core::US);
    }

    #[test]
    fn a_held_key_joins_its_row_to_its_column() {
        let pad = Keypad::new(3, 4, None, Wiring::Matrix, false).unwrap();
        let mut b = Bench::new(pad, &[]);
        b.set(&[("row", "0b1101")]);
        assert_eq!(b.get("col"), "zzz", "no key held: every column floats");
        // "5" is row 1, column 1: row 1 is driven low.
        hold(&mut b, Some(4));
        assert_eq!(b.get("col"), "z0z");
        // "9", on row 2, which is high.
        hold(&mut b, Some(8));
        assert_eq!(b.get("col"), "1zz");
        hold(&mut b, None);
        assert_eq!(b.get("col"), "zzz");
    }

    #[test]
    fn an_encoded_keypad_gives_the_last_key_and_whether_one_is_held() {
        let pad = Keypad::new(4, 4, None, Wiring::Encoded, false).unwrap();
        let mut b = Bench::new(pad, &[]);
        assert_eq!((b.get("code"), b.get("pressed")), ("0000".into(), "0".into()));
        hold(&mut b, Some(13));
        assert_eq!((b.get("code"), b.get("pressed")), ("1101".into(), "1".into()));
        hold(&mut b, None);
        assert_eq!((b.get("code"), b.get("pressed")), ("1101".into(), "0".into()), "the code stays");
    }

    #[test]
    fn a_hex_keypad_gives_its_labels_as_codes() {
        let labels = "C D E F 8 9 A B 4 5 6 7 0 1 2 3".split(' ').map(str::to_string).collect();
        let pad = Keypad::new(4, 4, Some(labels), Wiring::Encoded, true).unwrap();
        let mut b = Bench::new(pad, &[]);
        // The bottom left key, labelled 0; then the top right, F.
        hold(&mut b, Some(12));
        assert_eq!(b.get("code"), "0000");
        hold(&mut b, Some(3));
        assert_eq!(b.get("code"), "1111");
    }

    #[test]
    fn a_test_script_holds_a_key_by_its_place_plus_one() {
        let pad = Keypad::new(4, 4, None, Wiring::Encoded, false).unwrap();
        let mut b = Bench::new(pad, &[]);
        let id = b.sim.part("dut").unwrap();
        // Sixteen keys and none: five bits.
        assert_eq!(b.sim.input_width(id), Some(5));
        b.sim.set_input(id, Value::from_u64(5, 14)).unwrap();
        b.run(dls_core::US);
        assert_eq!((b.get("code"), b.get("pressed")), ("1101".into(), "1".into()));
        b.sim.set_input(id, Value::from_u64(5, 0)).unwrap();
        b.run(dls_core::US);
        assert_eq!(b.get("pressed"), "0");
    }

    #[test]
    fn labels_must_fit_the_keys() {
        assert_eq!(default_labels(3, 4, false)[10], "0");
        assert_eq!(default_labels(2, 2, false), ["0", "1", "2", "3"]);
        assert_eq!(default_labels(4, 4, true)[12], "0", "a trainer's hex keypad");
        assert_eq!(default_labels(3, 4, true)[11], "B");
        assert!(Keypad::new(3, 4, Some(vec!["1".into()]), Wiring::Matrix, false).is_err());
        let star = default_labels(3, 4, false);
        assert!(Keypad::new(3, 4, Some(star), Wiring::Encoded, true).is_err(), "* is not hex");
    }
}
