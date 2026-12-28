//! The SN76489 sound generator of Texas Instruments: three tones and noise,
//! each with an attenuator.
//!
//! What the datasheet leaves out, such as the noise's feedback and what a
//! byte without its top bit does to an attenuator, follows the notes of
//! <https://www.smspower.org/Development/SN76489>, which were measured on
//! real chips.

use dls_core::{BitCode, Component, Delay, EvalContext, Logic, NS, PinBits, PinSpec, Value};

use super::{read, read_bits};
use crate::edge::{Clock, Edge};

const D: usize = 0;
const CLK: usize = 1;
const WE_N: usize = 2;
const CE_N: usize = 3;
const READY: usize = 4;
const AOUT: usize = 5;

/// How wide `aout` is: the four channels at their loudest come to 1020.
const AOUT_BITS: u32 = 10;
/// A channel's level by its attenuation, 2 dB less each, and nothing at 15.
const LEVELS: [u16; 16] = [255, 203, 161, 128, 102, 81, 64, 51, 40, 32, 26, 20, 16, 13, 10, 0];
/// Clock pulses to a step of the counters, on the SN76489 and on the SN76494.
const DIVIDERS: [u8; 2] = [16, 2];

/// Which of the chips it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sn76489Kind {
    /// The chip of Texas Instruments.
    Ti,
    /// The one inside the video chips of Sega's Master System, Game Gear and
    /// Mega Drive: another noise, and a period of 0 is as short as 1, for
    /// which its output stands still.
    Sega,
}

/// Where the transfer of a byte is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Transfer {
    /// `ce_n` is high.
    Off,
    /// Selected, with nothing written yet: `ready` is low already.
    Selected,
    /// Loading a byte, for this many more clock pulses.
    Loading(u8),
    /// The byte is loaded, and `we_n` still low.
    Loaded,
    /// `we_n` is high again: the next byte may follow.
    Next,
}

/// An SN76489.
///
/// Pins: `d`, the byte written, its top bit the one that the datasheet calls
/// D0; `clk`, of which 16 pulses are a step of its counters; `we_n` and
/// `ce_n`, both low to write; `ready`, open collector, low from when it is
/// selected until the byte is loaded, 32 clock pulses after both are low;
/// and `aout`, 10 bits, the sum of its four channels.
///
/// The SN76494 is the same chip for a clock an eighth as fast, with only 2
/// pulses to a step: [`Sn76489::with_divider`].
///
/// A byte is lost if `we_n` or `ce_n` goes high before it is loaded. The
/// chip starts silent; a real one starts with whatever it finds in itself.
#[derive(Clone)]
pub struct Sn76489 {
    kind: Sn76489Kind,
    clock: Clock,
    transfer: Transfer,
    /// The register that a byte without its top bit goes to: channel, and
    /// whether it is its attenuator.
    latch: (usize, bool),
    /// Half the periods of the tones, in steps of the counters.
    periods: [u16; 3],
    attenuation: [u8; 4],
    /// Bits 0 and 1: how often the noise shifts; bit 2: white noise.
    noise: u8,
    /// Clock pulses to a step of the counters, and those left of this one.
    divider: u8,
    pulses: u8,
    counters: [u16; 4],
    /// The flip-flop behind each counter.
    high: [bool; 4],
    shift: u16,
    /// What is on `ready` (high) and `aout`.
    shown: (bool, u16),
}

impl Sn76489 {
    pub fn new(kind: Sn76489Kind) -> Sn76489 {
        let mut chip = Sn76489 {
            kind,
            clock: Clock::new(),
            transfer: Transfer::Off,
            latch: (0, false),
            periods: [0; 3],
            attenuation: [15; 4],
            noise: 0,
            divider: DIVIDERS[0],
            pulses: DIVIDERS[0],
            counters: [0; 4],
            high: [false; 4],
            shift: 0,
            shown: (true, 0),
        };
        chip.clear_shift();
        chip
    }

    /// With this many clock pulses to a step of its counters: 16, or 2 for
    /// an SN76494.
    pub fn with_divider(mut self, divider: u64) -> Result<Sn76489, String> {
        let known = DIVIDERS.into_iter().find(|&d| d as u64 == divider);
        self.divider = known.ok_or_else(|| format!("divider: {divider} is not 16 or 2"))?;
        self.pulses = self.divider;
        Ok(self)
    }

    /// Where the bits of the noise's shift register come in: it has 15 or 16.
    #[inline(always)]
    fn top(&self) -> u16 {
        if self.kind == Sn76489Kind::Sega { 1 << 15 } else { 1 << 14 }
    }

    fn clear_shift(&mut self) {
        self.shift = self.top();
    }

    fn write(&mut self, byte: u8) {
        if byte & 0x80 != 0 {
            self.latch = ((byte >> 5 & 3) as usize, byte & 0x10 != 0);
        }
        match self.latch {
            (channel, true) => self.attenuation[channel] = byte & 15,
            (3, false) => {
                self.noise = byte & 7;
                self.clear_shift();
            }
            (channel, false) => {
                let period = &mut self.periods[channel];
                *period = match byte & 0x80 {
                    0 => *period & 0xf | (byte as u16 & 0x3f) << 4,
                    _ => *period & 0x3f0 | byte as u16 & 0xf,
                };
            }
        }
    }

    /// What the counter of a tone starts from.
    #[inline(always)]
    fn reload(&self, tone: usize) -> u16 {
        match (self.periods[tone], self.kind) {
            (0, Sn76489Kind::Ti) => 0x400,
            (0, Sn76489Kind::Sega) => 1,
            (period, _) => period,
        }
    }

    /// A step of the counters.
    fn count(&mut self) {
        for channel in 0..4 {
            self.counters[channel] = self.counters[channel].saturating_sub(1);
            if self.counters[channel] != 0 {
                continue;
            }
            self.high[channel] = !self.high[channel];
            if channel < 3 {
                self.counters[channel] = self.reload(channel);
                if self.kind == Sn76489Kind::Sega && self.periods[channel] <= 1 {
                    self.high[channel] = true;
                }
            } else {
                self.counters[3] = match self.noise & 3 {
                    3 => self.reload(2),
                    rate => 0x10 << rate,
                };
                if self.high[3] {
                    self.shift_noise();
                }
            }
        }
    }

    fn shift_noise(&mut self) {
        let taps = match self.kind {
            _ if self.noise & 4 == 0 => 1,
            Sn76489Kind::Ti => 0b11,
            Sn76489Kind::Sega => 0b1001,
        };
        let odd = (self.shift & taps).count_ones() & 1 == 1;
        self.shift = self.shift >> 1 | if odd { self.top() } else { 0 };
    }

    fn output(&self) -> u16 {
        let on = [self.high[0], self.high[1], self.high[2], self.shift & 1 == 1];
        (0..4).filter(|&c| on[c]).map(|c| LEVELS[self.attenuation[c] as usize]).sum()
    }

    /// Takes in its pins, `rose` if its clock did, and says what `ready` and
    /// `aout` are to be if that has changed.
    #[inline(always)]
    fn step(&mut self, d: u8, we: bool, ce: bool, rose: bool) -> Option<(bool, u16)> {
        self.transfer = match (self.transfer, ce, we) {
            (_, false, _) => Transfer::Off,
            (Transfer::Off | Transfer::Selected | Transfer::Next, _, true) => {
                Transfer::Loading(2 * self.divider)
            }
            (Transfer::Off | Transfer::Loading(_), _, false) => Transfer::Selected,
            (Transfer::Loaded, _, false) => Transfer::Next,
            (same, ..) => same,
        };
        let (_, mut level) = self.shown;
        if rose {
            if let Transfer::Loading(left) = self.transfer {
                self.transfer = match left {
                    1 => {
                        self.write(d);
                        level = self.output();
                        Transfer::Loaded
                    }
                    _ => Transfer::Loading(left - 1),
                };
            }
            self.pulses -= 1;
            if self.pulses == 0 {
                self.pulses = self.divider;
                self.count();
                level = self.output();
            }
        }
        let ready = !matches!(self.transfer, Transfer::Selected | Transfer::Loading(_));
        let show = (ready, level);
        (std::mem::replace(&mut self.shown, show) != show).then_some(show)
    }

    fn drive(ctx: &mut EvalContext<'_>, (ready, level): (bool, u16)) {
        ctx.drive(READY, if ready { Value::z(1) } else { Value::from_u64(1, 0) });
        ctx.drive(AOUT, Value::from_u64(AOUT_BITS, level as u64));
    }

    #[inline(always)]
    fn drive_bits(io: &mut impl PinBits, (ready, level): (bool, u16)) {
        io.drive_enabled(READY, 0, !ready as u64);
        io.drive(AOUT, level as u64);
    }
}

impl Component for Sn76489 {
    dls_core::snapshot_by_clone!();
    bit_code!("sound::Sn76489");

    fn is_timeless(&self) -> bool {
        true
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn rising_clocks(&self) -> u64 {
        1 << CLK
    }

    fn clocks_moved(&mut self, _fell: u64, rose: u64) {
        self.clock = Clock::at(Logic::from(rose != 0)); // its one clock
    }

    fn type_name(&self) -> &'static str {
        "sn76489"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![
            PinSpec::sampled("d", 8),
            PinSpec::input("clk", 1),
            PinSpec::input("we_n", 1),
            PinSpec::input("ce_n", 1),
            PinSpec::output("ready", 1),
            PinSpec::output("aout", AOUT_BITS),
        ]
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(90 * NS)
    }

    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        self.clock.step(ctx.input(CLK).get(0));
        let (we, ce) = (read(ctx, WE_N) == 0, read(ctx, CE_N) == 0);
        self.step(0, we, ce, false);
        Sn76489::drive(ctx, self.shown);
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let rose = self.clock.step(ctx.input(CLK).get(0)) == Edge::Yes;
        let (d, we, ce) = (read(ctx, D) as u8, read(ctx, WE_N) == 0, read(ctx, CE_N) == 0);
        if let Some(show) = self.step(d, we, ce, rose) {
            Sn76489::drive(ctx, show);
        }
    }
}

impl BitCode for Sn76489 {
    #[inline]
    fn init_code(&mut self, io: &mut impl PinBits) {
        let (we, ce) = (read_bits(io, WE_N) & 1 == 0, read_bits(io, CE_N) & 1 == 0);
        self.step(0, we, ce, false);
        Sn76489::drive_bits(io, self.shown);
    }

    #[inline(always)]
    fn eval_code(&mut self, io: &mut impl PinBits) {
        let (d, rose) = (read_bits(io, D) as u8, io.rose(CLK));
        let (we, ce) = (read_bits(io, WE_N) & 1 == 0, read_bits(io, CE_N) & 1 == 0);
        if let Some(show) = self.step(d, we, ce, rose) {
            Sn76489::drive_bits(io, show);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::{Bench, check_two_state};

    /// A chip that has been written `bytes`.
    fn with(kind: Sn76489Kind, bytes: &[u8]) -> Sn76489 {
        let mut chip = Sn76489::new(kind);
        for &byte in bytes {
            for _ in 0..32 {
                chip.step(byte, true, true, true);
            }
            chip.step(byte, false, false, false);
        }
        chip
    }

    /// Its level after each of `n` steps of the counters.
    fn play(chip: &mut Sn76489, n: usize) -> Vec<u16> {
        let mut levels = Vec::new();
        for _ in 0..n {
            for _ in 0..chip.divider {
                chip.step(0xff, false, false, true);
            }
            levels.push(chip.shown.1);
        }
        levels
    }

    /// How many steps each level lasts, the first and last left out.
    fn runs(levels: &[u16]) -> Vec<usize> {
        let runs: Vec<usize> = levels.chunk_by(|a, b| a == b).map(<[u16]>::len).collect();
        runs[1..runs.len() - 1].to_vec()
    }

    #[test]
    fn a_tone_has_twice_the_period_written() {
        // 0fe on the first tone, at its loudest: 440 Hz from 3.58 MHz.
        let mut chip = with(Sn76489Kind::Ti, &[0x8e, 0x0f, 0x90]);
        let levels = play(&mut chip, 5000);
        assert!(runs(&levels).iter().all(|&run| run == 0xfe));
        assert_eq!(*levels.iter().max().unwrap(), 255);
        assert_eq!(*levels.iter().min().unwrap(), 0);
        // A second byte alone changes the upper six bits of what was last written.
        let mut chip = with(Sn76489Kind::Ti, &[0x90, 0x8e, 0x0f, 0x01]);
        play(&mut chip, 0x800);
        assert!(runs(&play(&mut chip, 500)).iter().all(|&run| run == 0x1e));
    }

    #[test]
    fn the_shortest_periods() {
        let tone = |kind, period: u8| {
            let mut chip = with(kind, &[0xa0 | period, 0x00, 0xb0]);
            play(&mut chip, 0x400);
            play(&mut chip, 0x1800)
        };
        assert!(runs(&tone(Sn76489Kind::Ti, 1)).iter().all(|&run| run == 1));
        assert!(runs(&tone(Sn76489Kind::Ti, 0)).iter().all(|&run| run == 0x400));
        for period in [0, 1] {
            assert!(tone(Sn76489Kind::Sega, period).iter().all(|&level| level == 255), "stands still");
        }
        assert!(runs(&tone(Sn76489Kind::Sega, 2)).iter().all(|&run| run == 2));
    }

    #[test]
    fn attenuators_take_2_db_each() {
        for (n, pair) in LEVELS[..15].windows(2).enumerate() {
            let step = 20.0 * (pair[0] as f64 / pair[1] as f64).log10();
            assert!((step - 2.0).abs() < 0.5, "{n}: {step} dB");
        }
        for attenuation in 0..16 {
            let mut chip = with(Sn76489Kind::Ti, &[0xc1, 0x00, 0xd0 | attenuation]);
            assert_eq!(*play(&mut chip, 4).iter().max().unwrap(), LEVELS[attenuation as usize]);
        }
        // Also by a byte without its top bit.
        let mut chip = with(Sn76489Kind::Ti, &[0xc1, 0x00, 0xdf, 0x00]);
        assert_eq!(*play(&mut chip, 4).iter().max().unwrap(), 255);
        // All four at once.
        let mut chip = with(Sn76489Kind::Ti, &[0x90, 0xb0, 0xd0, 0xf0, 0x81, 0, 0xa1, 0, 0xc1, 0, 0xe0]);
        assert_eq!(*play(&mut chip, 2000).iter().max().unwrap(), 1020);
    }

    /// The noise's bits, one for each shift.
    fn noise(kind: Sn76489Kind, control: u8, n: usize) -> Vec<u16> {
        let mut chip = with(kind, &[0xf0, 0xe0 | control]);
        let every = 2 * (0x10 << (control & 3));
        play(&mut chip, every * n).into_iter().skip(every - 1).step_by(every).map(|l| l / 255).collect()
    }

    /// After how many shifts the noise repeats, of `at_most`.
    fn period(bits: &[u16], at_most: usize) -> usize {
        (1..=at_most).find(|&p| bits[..bits.len() - p] == bits[p..]).expect("a period")
    }

    #[test]
    fn noise_is_of_the_chips_own_shift_register() {
        // Periodic noise is one pulse in as many as the register is long.
        for (kind, length) in [(Sn76489Kind::Ti, 15), (Sn76489Kind::Sega, 16)] {
            for rate in 0..3 {
                let bits = noise(kind, rate, 64);
                assert_eq!(period(&bits, 32), length, "{kind:?} {rate}");
                assert_eq!(bits[..length].iter().sum::<u16>(), 1);
            }
        }
        // White noise of 15 bits with the last two fed back is as long as it
        // can be; Sega's is not.
        assert_eq!(period(&noise(Sn76489Kind::Ti, 4, 66_000), 33_000), 0x7fff);
        assert_eq!(period(&noise(Sn76489Kind::Sega, 4, 120_000), 60_000), 57_337);
    }

    #[test]
    fn noise_can_go_by_the_third_tone() {
        let mut chip = with(Sn76489Kind::Ti, &[0xf0, 0xc3, 0x00, 0xe3]);
        play(&mut chip, 0x20);
        let levels = play(&mut chip, 2000);
        assert_eq!(runs(&levels)[..4], [6, 14 * 6, 6, 14 * 6], "shifts every six steps");
    }

    #[test]
    fn an_sn76494_takes_an_eighth_of_the_clock() {
        let mut chip = Sn76489::new(Sn76489Kind::Ti).with_divider(2).unwrap();
        for byte in [0x83, 0x00, 0x90] {
            for left in (0..4).rev() {
                chip.step(byte, true, true, true);
                assert_eq!(chip.shown.0, left == 0, "ready after four pulses");
            }
            chip.step(byte, false, false, false);
        }
        play(&mut chip, 0x400);
        assert!(runs(&play(&mut chip, 100)).iter().all(|&run| run == 3));
        assert!(Sn76489::new(Sn76489Kind::Ti).with_divider(8).is_err());
    }

    #[test]
    fn a_byte_takes_32_clock_pulses() {
        let mut b = Bench::new(Sn76489::new(Sn76489Kind::Ti), &[]);
        let ready = |b: &Bench| b.get("ready").to_string();
        let pulses = |b: &mut Bench, n: usize| {
            for _ in 0..n {
                b.set(&[("clk", "1")]).set(&[("clk", "0")]);
            }
        };
        b.set(&[("ce_n", "1"), ("we_n", "1")]);
        assert_eq!(ready(&b), "z");
        b.set(&[("d", "0x90"), ("ce_n", "0")]);
        assert_eq!(ready(&b), "0", "as soon as it is selected");
        // Written for too short a time, the byte is lost.
        b.set(&[("we_n", "0")]);
        pulses(&mut b, 31);
        assert_eq!(ready(&b), "0");
        b.set(&[("we_n", "1")]);
        assert_eq!(b.part::<Sn76489>().attenuation[0], 15);
        b.set(&[("we_n", "0")]);
        pulses(&mut b, 32);
        assert_eq!(ready(&b), "z");
        assert_eq!(b.part::<Sn76489>().attenuation[0], 0);
        // Another without letting go of `ce_n`.
        b.set(&[("we_n", "1"), ("d", "0x95")]);
        assert_eq!(ready(&b), "z");
        b.set(&[("we_n", "0")]);
        assert_eq!(ready(&b), "0");
        pulses(&mut b, 32);
        assert_eq!(b.part::<Sn76489>().attenuation[0], 5);
    }

    /// The two-state code does what the simulation's does while bytes are
    /// written, some of them for too short a time.
    #[test]
    fn two_state_code_plays_the_same() {
        for kind in [Sn76489Kind::Ti, Sn76489Kind::Sega] {
            let (mut four, mut two) = (Sn76489::new(kind), Sn76489::new(kind));
            let mut seed = 0x9e37_79b9_7f4a_7c15u64;
            let compared = check_two_state(&mut four, &mut two, 200_000, 100 * NS, |step, values, _, _| {
                values[CLK] = step as u64 & 1;
                if step % 40 == 0 {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    values[CE_N] = (seed >> 9 & 3 == 0) as u64;
                    values[WE_N] = (seed >> 11 & 3 == 0) as u64;
                    if values[WE_N] | values[CE_N] != 0 {
                        values[D] = seed >> 20 & 0xff;
                    }
                }
            });
            assert!(compared > 1_000_000);
            assert_eq!(
                (four.periods, four.attenuation, four.shift),
                (two.periods, two.attenuation, two.shift)
            );
            assert_ne!(four.periods, [0; 3], "bytes got through");
        }
    }
}
