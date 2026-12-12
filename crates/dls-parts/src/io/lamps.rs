//! Displays made of lamps: 7-segment digits and LED arrays.
//!
//! Each lamp remembers when it was last on, and counts as lit for a short
//! while after, as the eye sees it. A multiplexed display, scanned one
//! digit or row at a time, then shows every digit. How long that is in
//! simulated time depends on how fast the simulation is shown, so callers
//! pass the window: at real time, [`PERSISTENCE`].

use dls_core::{Component, EvalContext, Logic, MS, PinSpec, Time};

/// How long a lamp still looks lit after it goes off, at real time.
pub const PERSISTENCE: Time = 20 * MS;

/// Lamps with their last-on times.
#[derive(Clone, Debug)]
struct Lamps {
    /// Simulation time each lamp was last seen on; `None` if never.
    last_on: Vec<Option<Time>>,
    /// Lamps on right now.
    on: Vec<bool>,
}

impl Lamps {
    fn new(n: usize) -> Lamps {
        Lamps { last_on: vec![None; n], on: vec![false; n] }
    }

    fn set(&mut self, i: usize, on: bool, now: Time) {
        if self.on[i] || on {
            self.last_on[i] = Some(now);
        }
        self.on[i] = on;
    }

    /// Lamps that look lit at `now`: on, or on within `window` before.
    fn lit(&self, now: Time, window: Time) -> Vec<bool> {
        (0..self.on.len())
            .map(|i| self.on[i] || self.last_on[i].is_some_and(|t| now.saturating_sub(t) < window))
            .collect()
    }
}

/// Lamp colors, as `0xRRGGBB`.
pub fn lamp_color(name: &str) -> Option<u32> {
    Some(match name {
        "red" => 0xff3030,
        "green" => 0x30ff50,
        "yellow" => 0xffe030,
        "amber" => 0xffa000,
        "blue" => 0x4080ff,
        "white" => 0xf0f0f0,
        _ => return None,
    })
}

/// A 7-segment display with a decimal point per digit. Pins `a` .. `g`,
/// `dp`.
///
/// With more than one digit, the segment pins are shared and pins `dig1`
/// .. `digN` (left to right) select the digits, as in a multiplexed
/// display: a digit's common pin is low to light it (high for common
/// anode). A clock display adds a `colon` pin, lit as a segment is.
#[derive(Clone)]
pub struct SevenSegment {
    /// Common anode: a segment lights when its pin is low.
    common_anode: bool,
    color: u32,
    digits: usize,
    colon: bool,
    /// Eight lamps a digit, then the colon's.
    lamps: Lamps,
}

impl SevenSegment {
    pub fn new(common_anode: bool, color: u32) -> SevenSegment {
        SevenSegment { common_anode, color, digits: 1, colon: false, lamps: Lamps::new(8) }
    }

    /// A display of `digits` digits, with a colon between the middle two
    /// if `colon`.
    pub fn with_digits(mut self, digits: usize, colon: bool) -> Result<SevenSegment, String> {
        if !(1..=8).contains(&digits) {
            return Err("from 1 to 8 digits".into());
        }
        if colon && (digits < 2 || digits % 2 == 1) {
            return Err("a colon goes between the middle digits of an even number of them".into());
        }
        self.digits = digits;
        self.colon = colon;
        self.lamps = Lamps::new(8 * digits + colon as usize);
        Ok(self)
    }

    /// Segments a .. g and dp (bits 0 .. 7) of the first digit that look
    /// lit at `now`, with lamps on during the `window` before counted as
    /// lit.
    pub fn lit(&self, now: Time, window: Time) -> u8 {
        self.digits_lit(now, window)[0]
    }

    /// The lit segments of each digit, left to right; see [`Self::lit`].
    pub fn digits_lit(&self, now: Time, window: Time) -> Vec<u8> {
        let lit = self.lamps.lit(now, window);
        lit.chunks(8)
            .take(self.digits)
            .map(|d| d.iter().enumerate().fold(0, |acc, (i, &l)| acc | (l as u8) << i))
            .collect()
    }

    /// Whether the colon looks lit, if the display has one.
    pub fn colon_lit(&self, now: Time, window: Time) -> Option<bool> {
        self.colon.then(|| self.lamps.lit(now, window)[8 * self.digits])
    }

    pub fn color(&self) -> u32 {
        self.color
    }
}

const SEGMENT_PINS: [&str; 8] = ["a", "b", "c", "d", "e", "f", "g", "dp"];

impl Component for SevenSegment {
    dls_core::snapshot_by_clone!();

    fn type_name(&self) -> &'static str {
        "7seg"
    }

    fn pins(&self) -> Vec<PinSpec> {
        let mut pins: Vec<PinSpec> = SEGMENT_PINS.iter().map(|&n| PinSpec::input(n, 1)).collect();
        if self.digits > 1 {
            pins.extend((1..=self.digits).map(|d| PinSpec::input(format!("dig{d}"), 1)));
        }
        if self.colon {
            pins.push(PinSpec::input("colon", 1));
        }
        pins
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let lit_level = if self.common_anode { Logic::Zero } else { Logic::One };
        let now = ctx.now();
        for d in 0..self.digits {
            // A digit's common pin is the opposite of a lit segment's.
            let select_level = if self.common_anode { Logic::One } else { Logic::Zero };
            let selected = self.digits == 1 || ctx.input(8 + d).get(0) == select_level;
            for i in 0..8 {
                let on = selected && ctx.input(i).get(0) == lit_level;
                self.lamps.set(8 * d + i, on, now);
            }
        }
        if self.colon {
            let on = ctx.input(8 + self.digits).get(0) == lit_level;
            self.lamps.set(8 * self.digits, on, now);
        }
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }
}

/// An RGB LED: pins `r`, `g` and `b` light its three dies, which mix.
#[derive(Clone)]
pub struct RgbLed {
    /// Common anode: a die lights when its pin is low.
    common_anode: bool,
    lamps: Lamps,
}

impl RgbLed {
    pub fn new(common_anode: bool) -> RgbLed {
        RgbLed { common_anode, lamps: Lamps::new(3) }
    }

    /// The red, green and blue dies (bits 0, 1, 2) that look lit at `now`;
    /// see [`SevenSegment::lit`].
    pub fn lit(&self, now: Time, window: Time) -> u8 {
        self.lamps.lit(now, window).iter().enumerate().fold(0, |acc, (i, &l)| acc | (l as u8) << i)
    }
}

impl Component for RgbLed {
    dls_core::snapshot_by_clone!();

    fn type_name(&self) -> &'static str {
        "rgb_led"
    }

    fn pins(&self) -> Vec<PinSpec> {
        ["r", "g", "b"].iter().map(|&n| PinSpec::input(n, 1)).collect()
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let lit_level = if self.common_anode { Logic::Zero } else { Logic::One };
        for i in 0..3 {
            let on = ctx.input(i).get(0) == lit_level;
            self.lamps.set(i, on, ctx.now());
        }
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }
}

/// A grid of LEDs: a bar graph, or a dot matrix.
///
/// Wired directly, pin `in` has one bit per LED, row by row from the top
/// left. Scanned, pins `row` and `col` select LEDs: one lights while its
/// row bit is high and its column bit is low, as in a common-row matrix.
/// Bit 0 is the top left LED, or with [`LedMatrix::msb_first`] the
/// bottom right, so the top bit is first.
#[derive(Clone)]
pub struct LedMatrix {
    cols: usize,
    rows: usize,
    scanned: bool,
    msb_first: bool,
    color: u32,
    lamps: Lamps,
}

impl LedMatrix {
    pub fn new(cols: usize, rows: usize, scanned: bool, color: u32) -> Result<LedMatrix, String> {
        if cols == 0 || rows == 0 || cols > 64 || rows > 64 {
            return Err("from 1 to 64 columns and rows".into());
        }
        Ok(LedMatrix { cols, rows, scanned, msb_first: false, color, lamps: Lamps::new(cols * rows) })
    }

    /// Puts the most significant bit at the top left.
    pub fn msb_first(mut self, msb_first: bool) -> LedMatrix {
        self.msb_first = msb_first;
        self
    }

    pub fn size(&self) -> (usize, usize) {
        (self.cols, self.rows)
    }

    /// LEDs that look lit at `now`, row by row; see [`SevenSegment::lit`].
    pub fn lit(&self, now: Time, window: Time) -> Vec<bool> {
        self.lamps.lit(now, window)
    }

    pub fn color(&self) -> u32 {
        self.color
    }
}

impl Component for LedMatrix {
    dls_core::snapshot_by_clone!();

    fn type_name(&self) -> &'static str {
        "led_matrix"
    }

    fn pins(&self) -> Vec<PinSpec> {
        if self.scanned {
            vec![PinSpec::input("row", self.rows as u32), PinSpec::input("col", self.cols as u32)]
        } else {
            vec![PinSpec::input("in", (self.rows * self.cols) as u32)]
        }
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let now = ctx.now();
        for r in 0..self.rows {
            for c in 0..self.cols {
                let i = r * self.cols + c;
                // The bits for this LED, reversed when the top bit is first.
                let (br, bc, bi) = if self.msb_first {
                    (self.rows - 1 - r, self.cols - 1 - c, self.rows * self.cols - 1 - i)
                } else {
                    (r, c, i)
                };
                let on = if self.scanned {
                    ctx.input(0).get(br as u32) == Logic::One && ctx.input(1).get(bc as u32) == Logic::Zero
                } else {
                    ctx.input(0).get(bi as u32) == Logic::One
                };
                self.lamps.set(i, on, now);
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

    #[test]
    fn segments_light_by_their_common_pin() {
        let mut b = Bench::new(SevenSegment::new(false, 0xff0000), &[]);
        b.set(&[("a", "1"), ("g", "1")]);
        let now = b.sim.now();
        assert_eq!(b.part::<SevenSegment>().lit(now, PERSISTENCE), 0b0100_0001);
        let mut b = Bench::new(SevenSegment::new(true, 0xff0000), &[]);
        b.set(&[("a", "1"), ("b", "1"), ("c", "1"), ("d", "1"), ("e", "1"), ("f", "1"), ("g", "1")]);
        let now = b.sim.now();
        // The bench started every pin low (all lit); once they fade, only
        // dp, still low, is lit.
        let later = now + PERSISTENCE;
        assert_eq!(
            b.part::<SevenSegment>().lit(later, PERSISTENCE),
            0b1000_0000,
            "common anode: only dp (low) is lit"
        );
    }

    #[test]
    fn lamps_persist_for_a_moment() {
        let mut b = Bench::new(SevenSegment::new(false, 0), &[]);
        b.set(&[("a", "1")]).set(&[("a", "0")]);
        let now = b.sim.now();
        assert_eq!(b.part::<SevenSegment>().lit(now, PERSISTENCE) & 1, 1, "just went off: still looks lit");
        assert_eq!(b.part::<SevenSegment>().lit(now + PERSISTENCE, PERSISTENCE) & 1, 0, "faded");
    }

    #[test]
    fn matrices_wired_directly_or_scanned() {
        let mut b = Bench::new(LedMatrix::new(3, 2, false, 0).unwrap(), &[]);
        b.set(&[("in", "0b100001")]);
        let now = b.sim.now();
        assert_eq!(b.part::<LedMatrix>().lit(now, PERSISTENCE), [true, false, false, false, false, true]);

        let mut b = Bench::new(LedMatrix::new(3, 2, true, 0).unwrap(), &[]);
        // Row 1 high, column 0 low: only (row 1, col 0) lights.
        b.set(&[("row", "0b10"), ("col", "0b110")]);
        let now = b.sim.now();
        assert_eq!(b.part::<LedMatrix>().lit(now, PERSISTENCE), [false, false, false, true, false, false]);
    }

    #[test]
    fn a_multiplexed_display_lights_the_selected_digit() {
        let mut b = Bench::new(SevenSegment::new(false, 0).with_digits(4, true).unwrap(), &[]);
        // Common cathode: digit 2 low selects it; a and b high light them.
        b.set(&[
            ("dig1", "1"),
            ("dig2", "0"),
            ("dig3", "1"),
            ("dig4", "1"),
            ("a", "1"),
            ("b", "1"),
            ("colon", "1"),
        ]);
        let now = b.sim.now();
        let d = b.part::<SevenSegment>();
        assert_eq!(d.digits_lit(now, 0), [0, 0b11, 0, 0]);
        assert_eq!(d.colon_lit(now, 0), Some(true));
        // Then digit 4 with segment c; digit 2 still looks lit a moment.
        b.set(&[("dig2", "1"), ("dig4", "0"), ("a", "0"), ("b", "0"), ("c", "1")]);
        let now = b.sim.now();
        assert_eq!(b.part::<SevenSegment>().digits_lit(now, PERSISTENCE), [0, 0b11, 0, 0b100]);
        assert!(SevenSegment::new(false, 0).with_digits(3, true).is_err());
    }

    #[test]
    fn an_rgb_led_mixes_its_dies() {
        let mut b = Bench::new(RgbLed::new(false), &[]);
        b.set(&[("r", "1"), ("b", "1")]);
        let now = b.sim.now();
        assert_eq!(b.part::<RgbLed>().lit(now, 0), 0b101);
        let mut b = Bench::new(RgbLed::new(true), &[]);
        b.set(&[("r", "1"), ("g", "0"), ("b", "1")]);
        let now = b.sim.now();
        assert_eq!(b.part::<RgbLed>().lit(now, 0), 0b010, "common anode: low lights");
    }

    #[test]
    fn a_matrix_can_put_the_top_bit_first() {
        let mut b = Bench::new(LedMatrix::new(4, 1, false, 0).unwrap().msb_first(true), &[]);
        b.set(&[("in", "0b0011")]);
        let now = b.sim.now();
        assert_eq!(b.part::<LedMatrix>().lit(now, PERSISTENCE), [false, false, true, true]);

        let mut b = Bench::new(LedMatrix::new(3, 2, true, 0).unwrap().msb_first(true), &[]);
        // Row bit 1 high, column bit 0 low: the top left LED.
        b.set(&[("row", "0b10"), ("col", "0b110")]);
        let now = b.sim.now();
        assert_eq!(b.part::<LedMatrix>().lit(now, PERSISTENCE), [false, false, true, false, false, false]);
    }
}
