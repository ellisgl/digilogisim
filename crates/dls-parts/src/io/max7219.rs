//! The MAX7219 LED display driver. See [`Max7219`].

use dls_core::{BitCode, Component, Delay, EvalContext, Logic, NS, PinBits, PinSpec, SEC, Time};

use super::bus::{Bits, Pins, drive_bit, high};

const DIN: usize = 0;
const CLK: usize = 1;
const LOAD: usize = 2;
const DOUT: usize = 3;
/// `a` to `g` and `dp`.
const SEG: usize = 4;
const DIG: usize = 12;

/// How long a digit's turn is: eight of them 800 times a second.
const TURN: Time = SEC / 800 / 8;
/// A turn has 32 parts, of which the last is always dark.
const PART: Time = TURN / 32;

/// The registers after the digits, 1 to 8.
const DECODE: usize = 9;
const INTENSITY: usize = 10;
const SCAN_LIMIT: usize = 11;
const SHUTDOWN: usize = 12;
const TEST: usize = 15;

/// Code B: the segments, `a` in bit 6 to `g` in bit 0, of 0 to 9, -, E, H,
/// L, P and a blank.
const CODE_B: [u8; 16] =
    [0x7e, 0x30, 0x6d, 0x79, 0x33, 0x5b, 0x5f, 0x70, 0x7f, 0x7b, 0x01, 0x4f, 0x37, 0x0e, 0x67, 0x00];

/// Maxim MAX7219.
///
/// Pins: `din`, `clk` and `load` take in 16 bits, the most significant
/// first; `dout` gives them on to the next chip. `a` to `g` and `dp` are
/// high for a lit segment, and `dig0` to `dig7` low for the digit whose
/// turn it is.
///
/// Bits 11 to 8 are the register: 1 to 8 a digit, 9 which digits are
/// decoded, 10 the brightness, 11 how many digits there are, 12 off (0) or
/// on, and 15 a test with everything lit.
#[derive(Clone)]
pub struct Max7219 {
    shift: u16,
    registers: [u8; 16],
    clk: Logic,
    load: Logic,
    dout: bool,
    /// The digit whose turn it is, and since when.
    digit: u8,
    since: Time,
    /// When it is to be woken.
    due: Option<Time>,
    shown: [Option<bool>; 17],
}

impl Max7219 {
    pub fn new() -> Max7219 {
        Max7219 {
            shift: 0,
            registers: [0; 16],
            clk: Logic::X,
            load: Logic::X,
            dout: false,
            digit: 0,
            since: 0,
            due: None,
            shown: [None; 17],
        }
    }

    /// Whether anything is lit.
    fn is_on(&self) -> bool {
        (self.registers[SHUTDOWN] | self.registers[TEST]) & 1 == 1
    }

    /// The last digit that has a turn, and how long each is lit.
    fn scan(&self) -> (u8, Time) {
        if self.registers[TEST] & 1 == 1 {
            return (7, 31 * PART);
        }
        (self.registers[SCAN_LIMIT] & 7, (2 * (self.registers[INTENSITY] & 15) as Time + 1) * PART)
    }

    /// Digit `n`'s segments: `dp` in bit 7, `a` in bit 6, `g` in bit 0.
    fn segments(&self, n: u8) -> u8 {
        if self.registers[TEST] & 1 == 1 {
            return 0xff;
        }
        let byte = self.registers[n as usize + 1];
        if self.registers[DECODE] >> n & 1 == 1 { byte & 0x80 | CODE_B[(byte & 15) as usize] } else { byte }
    }

    /// The registers as they are written.
    #[inline(always)]
    fn follow_bus(&mut self, ctx: &impl Pins, now: Time) {
        let clk = ctx.level(CLK);
        match (std::mem::replace(&mut self.clk, clk), clk) {
            (Logic::Zero, Logic::One) => self.shift = self.shift << 1 | high(ctx, DIN, true) as u16,
            (Logic::One, Logic::Zero) => self.dout = self.shift >> 15 == 1,
            _ => {}
        }
        let load = ctx.level(LOAD);
        if std::mem::replace(&mut self.load, load) == Logic::Zero && load == Logic::One {
            let was_on = self.is_on();
            self.registers[(self.shift >> 8 & 15) as usize] = self.shift as u8;
            if self.is_on() && !was_on {
                (self.digit, self.since) = (0, now);
            }
        }
    }

    #[inline(always)]
    fn run(&mut self, ctx: &mut impl Pins) {
        let now = ctx.now();
        self.follow_bus(ctx, now);
        let (mut segments, mut digit) = (0, None);
        if self.due.is_some_and(|due| due <= now) {
            self.due = None;
        }
        if self.is_on() {
            let (last, lit) = self.scan();
            while now - self.since >= TURN {
                self.since += TURN;
                self.digit = if self.digit >= last { 0 } else { self.digit + 1 };
            }
            let is_lit = now - self.since < lit;
            if is_lit {
                (segments, digit) = (self.segments(self.digit), Some(self.digit as usize));
            }
            let next = self.since + if is_lit { lit } else { TURN };
            if self.due.is_none_or(|due| next < due) {
                self.due = Some(next);
                ctx.wake_after(next - now);
            }
        }
        for n in 0..8 {
            // `a` to `g` from bit 6 down, and then `dp`.
            let bit = if n == 7 { 7 } else { 6 - n };
            drive_bit(ctx, SEG + n, &mut self.shown[n], segments >> bit & 1 == 1);
            drive_bit(ctx, DIG + n, &mut self.shown[8 + n], digit != Some(n));
        }
        drive_bit(ctx, DOUT, &mut self.shown[16], self.dout);
    }
}

impl Default for Max7219 {
    fn default() -> Max7219 {
        Max7219::new()
    }
}

impl Component for Max7219 {
    dls_core::snapshot_by_clone!();
    bit_code!("io::Max7219");

    fn type_name(&self) -> &'static str {
        "max7219"
    }

    fn pins(&self) -> Vec<PinSpec> {
        let mut pins = vec![
            PinSpec::sampled("din", 1),
            PinSpec::input("clk", 1),
            PinSpec::input("load", 1),
            PinSpec::output("dout", 1),
        ];
        pins.extend(["a", "b", "c", "d", "e", "f", "g", "dp"].map(|p| PinSpec::output(p, 1)));
        pins.extend((0..8).map(|n| PinSpec::output(format!("dig{n}"), 1)));
        pins
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(25 * NS)
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        self.run(ctx);
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        self.run(ctx);
    }
}

impl BitCode for Max7219 {
    #[inline]
    fn init_code(&mut self, io: &mut impl PinBits) {
        self.run(&mut Bits(io));
    }

    #[inline(always)]
    fn eval_code(&mut self, io: &mut impl PinBits) {
        self.run(&mut Bits(io));
    }
}

#[cfg(test)]
mod tests {
    use super::super::rig::Rig;
    use super::*;

    fn rig() -> Rig {
        let mut rig = Rig::new(|| Box::new(Max7219::new()));
        rig.set("clk", 0).set("load", 0);
        rig
    }

    /// Shifts in a word, and gives what comes out for the next chip.
    fn shift(rig: &mut Rig, word: u16) -> u16 {
        (0..16).rev().fold(0, |out, bit| {
            let next = rig.get("dout").unwrap() as u16;
            rig.set("din", (word >> bit & 1).into()).set("clk", 1).set("clk", 0);
            out << 1 | next
        })
    }

    fn write(rig: &mut Rig, register: u16, byte: u16) {
        shift(rig, register << 8 | byte);
        rig.set("load", 1).set("load", 0);
    }

    /// The segments now, `dp` in bit 7 and `a` in bit 6, and the digits
    /// that are on.
    fn now(rig: &Rig) -> (u8, Vec<usize>) {
        let names = ["dp", "a", "b", "c", "d", "e", "f", "g"];
        let segments = names.iter().fold(0, |all, name| all << 1 | rig.get(name).unwrap() as u8);
        (segments, (0..8).filter(|n| rig.get(&format!("dig{n}")) == Some(0)).collect())
    }

    /// What each digit shows, over the next turns: its segments, and how
    /// many of 32 parts it is lit.
    fn shown(rig: &mut Rig, turns: usize) -> Vec<(usize, u8, usize)> {
        let mut all: Vec<(usize, u8, usize)> = Vec::new();
        for _ in 0..32 * turns {
            let (segments, digits) = now(rig);
            match (&digits[..], all.last_mut()) {
                ([], _) => assert_eq!(segments, 0),
                ([n], Some(last)) if last.0 == *n && last.1 == segments => last.2 += 1,
                ([n], _) => all.push((*n, segments, 1)),
                _ => panic!("two digits at once"),
            }
            rig.wait(PART);
        }
        all
    }

    #[test]
    fn it_is_dark_until_it_is_turned_on() {
        let mut rig = rig();
        write(&mut rig, 1, 0xff);
        assert_eq!(now(&rig), (0, vec![]));
        for (register, byte) in [(11, 2), (2, 0x40), (3, 0x81), (10, 7), (12, 1)] {
            write(&mut rig, register, byte);
        }
        let all = shown(&mut rig, 4);
        assert_eq!(
            all.iter().map(|d| (d.0, d.1)).collect::<Vec<_>>(),
            [(0, 0xff), (1, 0x40), (2, 0x81), (0, 0xff)]
        );
        assert!(all[..3].iter().all(|d| (14..=15).contains(&d.2)), "{all:?}");
        write(&mut rig, 12, 0);
        assert_eq!(now(&rig), (0, vec![]));
    }

    #[test]
    fn it_decodes_digits_and_tests_them() {
        let mut rig = rig();
        // The first two are decoded, the third is not.
        for (register, byte) in [(9, 3), (11, 2), (10, 15), (1, 7), (2, 0x8b), (3, 7), (12, 1)] {
            write(&mut rig, register, byte);
        }
        let digits: Vec<_> = shown(&mut rig, 3).iter().map(|d| (d.0, d.1)).collect();
        assert_eq!(digits, [(0, 0x70), (1, 0xcf), (2, 0x07)]);
        write(&mut rig, 12, 0);
        write(&mut rig, 15, 1);
        let all = shown(&mut rig, 9);
        assert_eq!(all.len(), 9);
        assert!(all.iter().all(|d| d.1 == 0xff));
        write(&mut rig, 15, 0);
        assert_eq!(now(&rig), (0, vec![]));
    }

    #[test]
    fn words_go_on_to_the_next_chip() {
        let mut rig = rig();
        shift(&mut rig, 0x1234);
        assert_eq!(shift(&mut rig, 0xabcd), 0x1234);
        assert_eq!(shift(&mut rig, 0), 0xabcd);
    }

    #[test]
    fn two_state_code_does_the_same() {
        let mut rig = rig();
        write(&mut rig, 12, 1);
        rig.random(0x7219, 60_000, &[]);
    }
}
