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
//!
//! A keypad can also be a computer's keyboard, worked by typing: each key
//! typed is held down for a while, with the shift key if it needs that.
//! See [`Keypad::with_typing`].

use std::collections::VecDeque;

use dls_core::{BitCode, Component, Device, EvalContext, Logic, MS, PinBits, PinSpec, Time, Value};

/// How long a typed key is held, and then the time before the next: more
/// than a picture's 20 ms each, for a computer that looks at its keyboard
/// once a picture.
const TYPED: Time = 25 * MS;

/// Keys typed ahead, more than a pasted program's.
const BUFFER: usize = 4096;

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
    typing: Option<Typing>,
}

/// The keys typed on a keypad.
#[derive(Clone, Default)]
struct Typing {
    /// Each a key's place, and whether SHIFT is held with it.
    waiting: VecDeque<(usize, bool)>,
    held: Option<(usize, bool)>,
    /// When the next is due to go down, or the one held to come up.
    due: Option<Time>,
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
        Ok(Keypad { cols, rows, labels, wiring, codes, code_width, held: None, last: 0, typing: None })
    }

    /// Lets the keypad be typed on. A label of one character is that
    /// character's key, and one of two has the second with SHIFT. `ENTER`,
    /// `SPACE`, `DEL`, `BREAK` (Escape and Ctrl+C) and `SHIFT` are those
    /// keys; two such names with a `/` between them are a key's own and
    /// the one it has with SHIFT.
    pub fn with_typing(mut self) -> Keypad {
        self.typing = Some(Typing::default());
        self
    }

    /// The key that types ASCII code `code`, and whether SHIFT goes with it.
    fn key_for(&self, code: u8) -> Option<(usize, bool)> {
        let name = match code {
            b'\r' => "ENTER",
            b' ' => "SPACE",
            0x08 | 0x7f => "DEL",
            0x1b | 0x03 => "BREAK",
            _ => "",
        };
        let c = (code as char).to_ascii_uppercase();
        self.labels.iter().enumerate().find_map(|(place, label)| {
            let mut chars = label.chars();
            let shifted = match (chars.next(), chars.next(), chars.next()) {
                (Some(one), None, _) if name.is_empty() => (one == c).then_some(false),
                (Some(one), Some(two), None) if name.is_empty() => {
                    if one == c {
                        Some(false)
                    } else {
                        (two == c).then_some(true)
                    }
                }
                (Some(_), Some(_), Some(_)) if !name.is_empty() => {
                    label.split('/').position(|l| l == name).map(|i| i > 0)
                }
                _ => None,
            };
            shifted.map(|shift| (place, shift))
        })
    }

    /// Goes on with the typing at `now`; how long until there is more to
    /// do, if there is.
    fn type_on(&mut self, now: Time) -> Option<Time> {
        let t = self.typing.as_mut()?;
        if t.due.is_none_or(|due| due <= now) {
            if t.held.take().is_some() {
                // The gap before the next key.
                t.due = Some(now + TYPED);
            } else {
                t.held = t.waiting.pop_front();
                t.due = t.held.map(|_| now + TYPED);
                if let Some((key, _)) = t.held {
                    self.last = self.codes[key];
                }
            }
        }
        t.due.map(|due| due - now)
    }

    /// The keys down: the pointer's, or the one being typed and SHIFT.
    fn down(&self) -> [Option<usize>; 2] {
        match (self.held, self.typing.as_ref().and_then(|t| t.held)) {
            (None, Some((key, shift))) => {
                [Some(key), self.labels.iter().position(|l| l == "SHIFT").filter(|_| shift)]
            }
            (held, _) => [held, None],
        }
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
        self.down()[0]
    }
}

impl Component for Keypad {
    dls_core::snapshot_by_clone!();
    bit_code!("io::Keypad");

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
        if let Some(after) = self.type_on(ctx.now()) {
            ctx.wake_after(after);
        }
        match self.wiring {
            Wiring::Matrix => {
                let mut cols = Value::z(self.cols as u32);
                for k in self.down().into_iter().flatten() {
                    let level = ctx.input(0).get((k / self.cols) as u32);
                    let col = (k % self.cols) as u32;
                    // Of two rows on one column, the low one wins, as with
                    // a diode in each row.
                    if level.is_known() && level != Logic::Z && cols.get(col) != Logic::Zero {
                        cols.set(col, level);
                    }
                }
                ctx.drive(1, cols);
            }
            Wiring::Encoded => {
                ctx.drive(0, Value::from_u64(self.code_width, self.last));
                ctx.drive(1, Value::from_u64(1, self.held().is_some() as u64));
            }
        }
    }

    fn device(&mut self) -> Option<&mut dyn Device> {
        match self.typing {
            Some(_) => Some(self),
            None => None,
        }
    }
}

impl BitCode for Keypad {
    #[inline(always)]
    fn eval_code(&mut self, io: &mut impl PinBits) {
        if let Some(after) = self.type_on(io.now()) {
            io.wake_after(after);
        }
        match self.wiring {
            Wiring::Matrix => {
                let (mut cols, mut driven) = (0u64, 0u64);
                for k in self.down().into_iter().flatten() {
                    let (row, col) = (k / self.cols, 1 << (k % self.cols));
                    if io.floating(0) >> row & 1 == 1 {
                        continue;
                    }
                    // Of two rows on one column, the low one wins.
                    if io.input(0) >> row & 1 == 0 {
                        cols &= !col;
                    } else if driven & col == 0 {
                        cols |= col;
                    }
                    driven |= col;
                }
                io.drive_enabled(1, cols, driven);
            }
            Wiring::Encoded => {
                io.drive(0, self.last);
                io.drive(1, self.held().is_some() as u64);
            }
        }
    }
}

impl Device for Keypad {
    fn takes_keys(&self) -> bool {
        true
    }

    /// Types the key for `code`, if there is one and not too many are
    /// waiting.
    fn key(&mut self, code: u8) {
        let key = self.key_for(code);
        if let Some(t) = &mut self.typing
            && t.waiting.len() < BUFFER
        {
            t.waiting.extend(key);
        }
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
    fn typing_holds_keys_down_one_after_another() {
        let labels = "1! 2\" ENTER SHIFT A/ SPACE/BREAK".split(' ').map(str::to_string).collect();
        let pad = Keypad::new(3, 2, Some(labels), Wiring::Matrix, false).unwrap().with_typing();
        let mut b = Bench::new(pad, &[]);
        let id = b.sim.part("dut").unwrap();
        assert_eq!(b.sim.devices(), [id]);
        b.set(&[("row", "0b10")]);
        // `2`, a double quote, a letter that has no key, `A`, Escape.
        for code in *b"2\"xa\x1b" {
            b.sim.device(id).unwrap().key(code);
        }
        b.sim.wake(id);
        let mut seen = Vec::new();
        for _ in 0..9 {
            b.run(dls_core::MS);
            seen.push(b.get("col"));
            b.run(TYPED - dls_core::MS);
        }
        // The first column comes last. SHIFT is on it, on the high row.
        assert_eq!(seen, ["z0z", "zzz", "z01", "zzz", "z1z", "zzz", "1z1", "zzz", "zzz"]);
        assert!(Keypad::new(3, 2, None, Wiring::Matrix, false).unwrap().device().is_none());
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
