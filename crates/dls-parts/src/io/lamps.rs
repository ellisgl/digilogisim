//! Displays made of lamps: 7-segment digits and LED arrays.
//!
//! Each lamp remembers when it was last on, and counts as lit for a short
//! while after, as the eye sees it. A multiplexed display, scanned one
//! digit or row at a time, then shows every digit. How long that is in
//! simulated time depends on how fast the simulation is shown, so callers
//! pass the window: at real time, [`PERSISTENCE`].

use dls_core::{BitCode, Component, EvalContext, Logic, MS, PinBits, PinSpec, Time};

/// How long a lamp still looks lit after it goes off, at real time.
pub const PERSISTENCE: Time = 20 * MS;

/// Rows of lamps, up to 64 in each, and when each last went off.
#[derive(Clone, Debug)]
struct Lamps {
    /// Lamps to a row.
    cols: usize,
    /// Each row's lamps that are on right now, the first in bit 0.
    on: Vec<u64>,
    /// Simulation time each lamp last went off; `NEVER` if it has not.
    off: Vec<Time>,
}

const NEVER: Time = Time::MAX;

impl Lamps {
    fn new(cols: usize, rows: usize) -> Lamps {
        Lamps { cols, on: vec![0; rows], off: vec![NEVER; cols * rows] }
    }

    /// `lamps` in a line, 64 to a row.
    fn line(lamps: usize) -> Lamps {
        Lamps { cols: 64, on: vec![0; lamps.div_ceil(64)], off: vec![NEVER; lamps] }
    }

    /// Turns on the lamps `on` of row `row`, the first in bit 0, and the
    /// rest of it off.
    #[inline]
    fn set(&mut self, row: usize, on: u64, now: Time) {
        let mut went_off = self.on[row] & !on;
        self.on[row] = on;
        while went_off != 0 {
            self.off[row * self.cols + went_off.trailing_zeros() as usize] = now;
            went_off &= went_off - 1;
        }
    }

    /// Lamps that look lit at `now`: on, or on within `window` before.
    fn lit(&self, now: Time, window: Time) -> Vec<bool> {
        let on = |i: usize| self.on[i / self.cols] >> (i % self.cols) & 1 == 1;
        let glows = |off: Time| off != NEVER && now.saturating_sub(off) < window;
        self.off.iter().enumerate().map(|(i, &off)| on(i) || glows(off)).collect()
    }
}

/// The levels of a part's pins of one bit each, a bit for each pin: those
/// that are high, and those that are low. A pin that is floating or unknown
/// is neither.
#[derive(Clone, Copy, Default)]
struct Levels {
    high: u64,
    low: u64,
}

impl Levels {
    fn read(ctx: &EvalContext<'_>, pins: usize) -> Levels {
        let mut levels = Levels::default();
        for pin in 0..pins {
            match ctx.input(pin).get(0) {
                Logic::One => levels.high |= 1 << pin,
                Logic::Zero => levels.low |= 1 << pin,
                _ => {}
            }
        }
        levels
    }

    #[inline(always)]
    fn of_bits(io: &impl PinBits, pins: usize) -> Levels {
        let mut levels = Levels::default();
        for pin in 0..pins {
            levels.high |= io.input(pin) << pin;
            levels.low |= (!(io.input(pin) | io.floating(pin)) & 1) << pin;
        }
        levels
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
    /// A row of eight lamps for each digit, then one for the colon.
    lamps: Lamps,
}

impl SevenSegment {
    pub fn new(common_anode: bool, color: u32) -> SevenSegment {
        SevenSegment { common_anode, color, digits: 1, colon: false, lamps: Lamps::new(8, 1) }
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
        self.lamps = Lamps::new(8, digits + colon as usize);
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

    /// Its pins: the segments, a digit select each if it has more than one,
    /// and the colon.
    #[inline(always)]
    fn pin_count(&self) -> usize {
        8 + if self.digits > 1 { self.digits } else { 0 } + self.colon as usize
    }

    #[inline(always)]
    fn light(&mut self, pins: Levels, now: Time) {
        // A digit's common pin is at the opposite level of a lit segment's.
        let (lit, common) = if self.common_anode { (pins.low, pins.high) } else { (pins.high, pins.low) };
        for d in 0..self.digits {
            let selected = self.digits == 1 || common >> (8 + d) & 1 == 1;
            self.lamps.set(d, if selected { lit & 0xff } else { 0 }, now);
        }
        if self.colon {
            self.lamps.set(self.digits, lit >> (8 + self.digits) & 1, now);
        }
    }
}

const SEGMENT_PINS: [&str; 8] = ["a", "b", "c", "d", "e", "f", "g", "dp"];

impl Component for SevenSegment {
    dls_core::snapshot_by_clone!();
    bit_code!("io::SevenSegment");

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
        self.light(Levels::read(ctx, self.pin_count()), ctx.now());
    }
}

impl BitCode for SevenSegment {
    #[inline(always)]
    fn eval_code(&mut self, io: &mut impl PinBits) {
        self.light(Levels::of_bits(io, self.pin_count()), io.now());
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
        RgbLed { common_anode, lamps: Lamps::new(3, 1) }
    }

    /// The red, green and blue dies (bits 0, 1, 2) that look lit at `now`;
    /// see [`SevenSegment::lit`].
    pub fn lit(&self, now: Time, window: Time) -> u8 {
        self.lamps.lit(now, window).iter().enumerate().fold(0, |acc, (i, &l)| acc | (l as u8) << i)
    }

    #[inline(always)]
    fn light(&mut self, pins: Levels, now: Time) {
        self.lamps.set(0, if self.common_anode { pins.low } else { pins.high }, now);
    }
}

impl Component for RgbLed {
    dls_core::snapshot_by_clone!();
    bit_code!("io::RgbLed");

    fn type_name(&self) -> &'static str {
        "rgb_led"
    }

    fn pins(&self) -> Vec<PinSpec> {
        ["r", "g", "b"].iter().map(|&n| PinSpec::input(n, 1)).collect()
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        self.light(Levels::read(ctx, 3), ctx.now());
    }
}

impl BitCode for RgbLed {
    #[inline(always)]
    fn eval_code(&mut self, io: &mut impl PinBits) {
        self.light(Levels::of_bits(io, 3), io.now());
    }
}

/// The dots of each of the TIL311's characters, a row of four from the top
/// in each hex digit from the left, the leftmost dot in its top bit: 0 to F,
/// as its datasheet shows them.
const HEX_DOTS: [u32; 16] = [
    0x6999996, 0x1111111, 0xe11688f, 0xe11611e, 0x899f111, 0xf88e11e, 0x688e996, 0xf111111, 0x6996996,
    0x6997116, 0x699f999, 0xe99e99e, 0x7888887, 0xe99999e, 0xf88e88f, 0xf88e888,
];

/// A TIL311: a hexadecimal digit of LED dots, with a latch and a decoder.
///
/// Pins: `d` is the digit; `strobe` low lets it into the latch, high holds
/// it; `blank` high turns the character off; `dpl_n` and `dpr_n` are the
/// cathodes of the decimal points left and right, which light when low
/// whatever the rest does. What is not connected reads high, as on the real
/// chip, so `strobe` and `blank` need a level.
#[derive(Clone)]
pub struct HexDisplay {
    /// The digit in the latch, unless it is not known, as at the start.
    latch: Option<u8>,
    /// Seven rows of four dots, then the two decimal points.
    lamps: Lamps,
}

/// The rows and columns of a [`HexDisplay`]'s dots.
pub const HEX_ROWS: usize = 7;
pub const HEX_COLS: usize = 4;

impl Default for HexDisplay {
    fn default() -> HexDisplay {
        HexDisplay::new()
    }
}

impl HexDisplay {
    pub fn new() -> HexDisplay {
        HexDisplay { latch: None, lamps: Lamps::new(HEX_COLS, HEX_ROWS + 1) }
    }

    /// The color of its LEDs.
    pub fn color(&self) -> u32 {
        0xff3030
    }

    /// The dots that look lit at `now`, row by row from the top left in
    /// bits 0 to 27, then the left and the right decimal point; see
    /// [`SevenSegment::lit`].
    pub fn lit(&self, now: Time, window: Time) -> u32 {
        let lit = self.lamps.lit(now, window);
        lit.iter().enumerate().fold(0, |acc, (i, &l)| acc | (l as u32) << i)
    }

    /// `d`, `strobe` and `blank` as levels, `None` when unknown; `points`
    /// has a bit for each decimal point that is on.
    #[inline(always)]
    fn show(&mut self, d: Option<u8>, strobe: Option<bool>, blank: Option<bool>, points: u64, now: Time) {
        match strobe {
            Some(false) => self.latch = d,
            Some(true) => {}
            None if self.latch != d => self.latch = None,
            None => {}
        }
        let dots = match (self.latch, blank) {
            (Some(digit), Some(false)) => HEX_DOTS[digit as usize & 15],
            _ => 0,
        };
        for row in 0..HEX_ROWS {
            let from_left = dots >> (4 * (HEX_ROWS - 1 - row)) & 15;
            self.lamps.set(row, (from_left.reverse_bits() >> 28) as u64, now);
        }
        self.lamps.set(HEX_ROWS, points, now);
    }
}

impl Component for HexDisplay {
    dls_core::snapshot_by_clone!();
    bit_code!("io::HexDisplay");

    fn type_name(&self) -> &'static str {
        "til311"
    }

    fn pins(&self) -> Vec<PinSpec> {
        let mut pins = vec![PinSpec::input("d", 4)];
        pins.extend(["strobe", "blank", "dpl_n", "dpr_n"].map(|n| PinSpec::input(n, 1)));
        pins
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        // An open TTL input reads high.
        let level = |pin: usize, bit: u32| match ctx.input(pin).get(bit) {
            Logic::Zero => Some(false),
            Logic::One | Logic::Z => Some(true),
            Logic::X => None,
        };
        let d = (0..4).try_fold(0, |d, bit| Some(d | (level(0, bit)? as u8) << bit));
        let points = (0..2).fold(0, |on, i| on | ((ctx.input(3 + i).get(0) == Logic::Zero) as u64) << i);
        let (strobe, blank, now) = (level(1, 0), level(2, 0), ctx.now());
        self.show(d, strobe, blank, points, now);
    }
}

impl BitCode for HexDisplay {
    #[inline(always)]
    fn eval_code(&mut self, io: &mut impl PinBits) {
        let high = |pin: usize| io.input(pin) | io.floating(pin);
        let points = (!high(3) & 1) | (!high(4) & 1) << 1;
        let (d, strobe, blank) = (high(0) as u8 & 15, high(1) & 1 == 1, high(2) & 1 == 1);
        self.show(Some(d), Some(strobe), Some(blank), points, io.now());
    }
}

/// What the pins of an [`LedMatrix`] are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatrixWiring {
    /// `in` has a bit for each LED, row by row.
    Direct,
    /// `row` and `col` select LEDs: one lights while its row's bit is high
    /// and its column's is low, as in a common-row matrix.
    Scanned,
    /// The same, but the column's bit is high too.
    Crossed,
    /// `r0`, `r1`, ... each have a bit for each LED of a row, from the top.
    Rows,
    /// `c0`, `c1`, ... each have a bit for each LED of a column, from the
    /// left.
    Columns,
}

/// A grid of LEDs: a bar graph, or a dot matrix.
///
/// Of each pin, bit 0 is for the first LED, the top or left one, or with
/// [`LedMatrix::msb_first`] for the last.
#[derive(Clone)]
pub struct LedMatrix {
    cols: usize,
    rows: usize,
    wiring: MatrixWiring,
    msb_first: bool,
    color: u32,
    /// In the order of the pins' bits: in a line, by column if a pin has a
    /// column, or else by row.
    lamps: Lamps,
}

impl LedMatrix {
    pub fn new(cols: usize, rows: usize, wiring: MatrixWiring, color: u32) -> Result<LedMatrix, String> {
        if cols == 0 || rows == 0 || cols > 64 || rows > 64 {
            return Err("from 1 to 64 columns and rows".into());
        }
        let lamps = match wiring {
            MatrixWiring::Direct => Lamps::line(cols * rows),
            MatrixWiring::Columns => Lamps::new(rows, cols),
            _ => Lamps::new(cols, rows),
        };
        Ok(LedMatrix { cols, rows, wiring, msb_first: false, color, lamps })
    }

    /// Puts the most significant bits at the top and left.
    pub fn msb_first(mut self, msb_first: bool) -> LedMatrix {
        self.msb_first = msb_first;
        self
    }

    pub fn size(&self) -> (usize, usize) {
        (self.cols, self.rows)
    }

    /// Lights the LEDs that are in one of `rows` and one of `cols`.
    #[inline(always)]
    fn select(&mut self, rows: u64, cols: u64, now: Time) {
        for r in 0..self.rows {
            self.lamps.set(r, if rows >> r & 1 == 1 { cols } else { 0 }, now);
        }
    }

    /// LEDs that look lit at `now`, row by row; see [`SevenSegment::lit`].
    pub fn lit(&self, now: Time, window: Time) -> Vec<bool> {
        let lit = self.lamps.lit(now, window);
        let (cols, rows) = (self.cols, self.rows);
        let last_first = |i: usize, n: usize| if self.msb_first { n - 1 - i } else { i };
        let at = |i: usize| {
            let (row, col) = (i / cols, i % cols);
            match self.wiring {
                MatrixWiring::Rows => row * cols + last_first(col, cols),
                MatrixWiring::Columns => col * rows + last_first(row, rows),
                _ => last_first(i, cols * rows),
            }
        };
        (0..cols * rows).map(|i| lit[at(i)]).collect()
    }

    pub fn color(&self) -> u32 {
        self.color
    }
}

impl Component for LedMatrix {
    dls_core::snapshot_by_clone!();
    bit_code!("io::LedMatrix", |m: &LedMatrix| m.wiring != MatrixWiring::Direct || m.rows * m.cols <= 64);

    fn type_name(&self) -> &'static str {
        "led_matrix"
    }

    fn pins(&self) -> Vec<PinSpec> {
        let (cols, rows) = (self.cols as u32, self.rows as u32);
        let each = |name: char, n: u32, width: u32| -> Vec<PinSpec> {
            (0..n).map(|i| PinSpec::input(format!("{name}{i}"), width)).collect()
        };
        match self.wiring {
            MatrixWiring::Direct => vec![PinSpec::input("in", rows * cols)],
            MatrixWiring::Scanned | MatrixWiring::Crossed => {
                vec![PinSpec::input("row", rows), PinSpec::input("col", cols)]
            }
            MatrixWiring::Rows => each('r', rows, cols),
            MatrixWiring::Columns => each('c', cols, rows),
        }
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let now = ctx.now();
        // Those of `n` bits of a pin, from bit `from` up, that are at `level`.
        let bits = |pin: usize, from: usize, n: usize, level: Logic| {
            let v = ctx.input(pin);
            (0..n).fold(0, |bits, i| bits | ((v.get((from + i) as u32) == level) as u64) << i)
        };
        match self.wiring {
            MatrixWiring::Direct => {
                let leds = self.rows * self.cols;
                for from in (0..leds).step_by(64) {
                    self.lamps.set(from / 64, bits(0, from, (leds - from).min(64), Logic::One), now);
                }
            }
            MatrixWiring::Scanned | MatrixWiring::Crossed => {
                let lit = if self.wiring == MatrixWiring::Crossed { Logic::One } else { Logic::Zero };
                self.select(bits(0, 0, self.rows, Logic::One), bits(1, 0, self.cols, lit), now);
            }
            MatrixWiring::Rows | MatrixWiring::Columns => {
                for pin in 0..self.lamps.on.len() {
                    self.lamps.set(pin, bits(pin, 0, self.lamps.cols, Logic::One), now);
                }
            }
        }
    }
}

impl BitCode for LedMatrix {
    #[inline(always)]
    fn eval_code(&mut self, io: &mut impl PinBits) {
        let now = io.now();
        match self.wiring {
            MatrixWiring::Direct => self.lamps.set(0, io.input(0), now),
            MatrixWiring::Scanned => {
                let low = !(io.input(1) | io.floating(1)) & (!0 >> (64 - self.cols));
                self.select(io.input(0), low, now);
            }
            MatrixWiring::Crossed => self.select(io.input(0), io.input(1), now),
            MatrixWiring::Rows | MatrixWiring::Columns => {
                for pin in 0..self.lamps.on.len() {
                    self.lamps.set(pin, io.input(pin), now);
                }
            }
        }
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
        let mut b = Bench::new(LedMatrix::new(3, 2, MatrixWiring::Direct, 0).unwrap(), &[]);
        b.set(&[("in", "0b100001")]);
        let now = b.sim.now();
        assert_eq!(b.part::<LedMatrix>().lit(now, PERSISTENCE), [true, false, false, false, false, true]);

        let mut b = Bench::new(LedMatrix::new(3, 2, MatrixWiring::Scanned, 0).unwrap(), &[]);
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

    /// The dots of a [`HexDisplay`] that are on, a line for each row.
    fn dots(b: &mut Bench) -> String {
        let now = b.sim.now();
        let lit = b.part::<HexDisplay>().lit(now, 0);
        let dot = |i: usize| if lit >> i & 1 == 1 { '#' } else { '.' };
        (0..7).map(|r| (0..4).map(|c| dot(4 * r + c)).collect::<String>()).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn a_til311_shows_hex_digits() {
        let mut b = Bench::new(HexDisplay::new(), &[]);
        b.set(&[("strobe", "0"), ("blank", "0"), ("dpl_n", "1"), ("dpr_n", "1")]);
        for (d, shape) in [
            ("0x0", ".##. #..# #..# #..# #..# #..# .##."),
            ("0x1", "...# ...# ...# ...# ...# ...# ...#"),
            ("0x2", "###. ...# ...# .##. #... #... ####"),
            ("0x3", "###. ...# ...# .##. ...# ...# ###."),
            ("0x4", "#... #..# #..# #### ...# ...# ...#"),
            ("0x5", "#### #... #... ###. ...# ...# ###."),
            ("0x6", ".##. #... #... ###. #..# #..# .##."),
            ("0x7", "#### ...# ...# ...# ...# ...# ...#"),
            ("0x8", ".##. #..# #..# .##. #..# #..# .##."),
            ("0x9", ".##. #..# #..# .### ...# ...# .##."),
            ("0xa", ".##. #..# #..# #### #..# #..# #..#"),
            ("0xb", "###. #..# #..# ###. #..# #..# ###."),
            ("0xc", ".### #... #... #... #... #... .###"),
            ("0xd", "###. #..# #..# #..# #..# #..# ###."),
            ("0xe", "#### #... #... ###. #... #... ####"),
            ("0xf", "#### #... #... ###. #... #... #..."),
        ] {
            b.set(&[("d", d)]);
            assert_eq!(dots(&mut b), shape, "{d}");
        }
    }

    #[test]
    fn a_til311_holds_and_blanks() {
        let off = [".... "; 7].concat().trim_end().to_string();
        let one = ["...# "; 7].concat().trim_end().to_string();
        let mut b = Bench::new(HexDisplay::new(), &[]);
        b.set(&[("strobe", "0"), ("blank", "0"), ("d", "1")]);
        assert_eq!(dots(&mut b), one);
        // The latch holds, and takes a digit while the display is blank.
        b.set(&[("strobe", "1")]).set(&[("d", "2")]);
        assert_eq!(dots(&mut b), one, "held");
        b.set(&[("blank", "1")]);
        assert_eq!(dots(&mut b), off, "blank");
        b.set(&[("d", "1"), ("strobe", "0")]).set(&[("strobe", "1")]).set(&[("d", "3"), ("blank", "0")]);
        assert_eq!(dots(&mut b), one, "back with what is in the latch");
        // A digit that is not known shows as nothing, until the next.
        b.set(&[("d", "x"), ("strobe", "0")]).set(&[("strobe", "1")]);
        assert_eq!(dots(&mut b), off);
        b.set(&[("d", "1"), ("strobe", "0")]);
        assert_eq!(dots(&mut b), one);
        // The decimal points light by themselves.
        b.set(&[("blank", "1"), ("dpl_n", "0"), ("dpr_n", "1")]);
        let now = b.sim.now();
        assert_eq!(b.part::<HexDisplay>().lit(now, 0), 1 << 28);
        b.set(&[("dpl_n", "z"), ("dpr_n", "0")]);
        let now = b.sim.now();
        assert_eq!(b.part::<HexDisplay>().lit(now, 0), 1 << 29);
    }

    #[test]
    fn a_matrix_can_put_the_top_bit_first() {
        let mut b = Bench::new(LedMatrix::new(4, 1, MatrixWiring::Direct, 0).unwrap().msb_first(true), &[]);
        b.set(&[("in", "0b0011")]);
        let now = b.sim.now();
        assert_eq!(b.part::<LedMatrix>().lit(now, PERSISTENCE), [false, false, true, true]);

        let mut b = Bench::new(LedMatrix::new(3, 2, MatrixWiring::Scanned, 0).unwrap().msb_first(true), &[]);
        // Row bit 1 high, column bit 0 low: the top left LED.
        b.set(&[("row", "0b10"), ("col", "0b110")]);
        let now = b.sim.now();
        assert_eq!(b.part::<LedMatrix>().lit(now, PERSISTENCE), [false, false, true, false, false, false]);
    }

    #[test]
    fn a_matrix_can_have_a_pin_for_each_row_or_column() {
        let lit = |wiring, msb: bool, pins: &[(&str, &str)]| {
            let mut b = Bench::new(LedMatrix::new(3, 2, wiring, 0).unwrap().msb_first(msb), &[]);
            b.set(pins);
            let now = b.sim.now();
            let lit = b.part::<LedMatrix>().lit(now, 0);
            lit.iter().map(|&l| if l { '#' } else { '.' }).collect::<String>()
        };
        use MatrixWiring::*;
        assert_eq!(lit(Rows, false, &[("r0", "0b001"), ("r1", "0b110")]), "#...##");
        assert_eq!(lit(Rows, true, &[("r0", "0b001"), ("r1", "0b110")]), "..###.");
        assert_eq!(lit(Columns, false, &[("c0", "0b01"), ("c2", "0b10")]), "#....#");
        assert_eq!(lit(Columns, true, &[("c0", "0b01"), ("c2", "0b10")]), "..##..");
        assert_eq!(lit(Crossed, false, &[("row", "0b10"), ("col", "0b101")]), "...#.#");
        assert_eq!(lit(Crossed, true, &[("row", "0b10"), ("col", "0b100")]), "#.....");
    }
}
