//! The AY-3-8910 sound generator of General Instrument, its smaller
//! packages, and Yamaha's YM2149: three tones, noise, an envelope and up to
//! two ports.
//!
//! The registers, the clock's dividers, the envelope's shapes and the levels
//! follow the datasheets. They do not say how the noise is made: that is a
//! shift register of 17 bits, as others have found from the chip.

use dls_core::{BitCode, Component, Delay, EvalContext, Logic, NS, PinBits, PinSpec, Value};

use super::{read, read_bits};
use crate::edge::{Clock, Edge};

/// The pins that every one of them has, in this order; the others follow.
const DA: usize = 0;
const BDIR: usize = 1;
const BC1: usize = 2;
const A8: usize = 3;
const RESET_N: usize = 4;
const CLK: usize = 5;

/// A channel's level by five bits of loudness, 1.5 dB each, and nothing at 0.
/// The registers and the AY's envelope have four bits, which are the odd ones.
const LEVELS: [u16; 32] = [
    0, 1, 2, 2, 2, 3, 3, 4, 5, 6, 7, 8, 9, 11, 13, 16, 19, 23, 27, 32, 38, 45, 54, 64, 76, 90, 107, 128, 152,
    180, 214, 255,
];

/// The bits that each register has. The YM2149 keeps the others too.
const BITS: [u8; 16] =
    [0xff, 0x0f, 0xff, 0x0f, 0xff, 0x0f, 0x1f, 0xff, 0x1f, 0x1f, 0x1f, 0xff, 0xff, 0x0f, 0xff, 0xff];

/// Which of the chips it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AyKind {
    /// 40 pins, with two ports.
    Ay8910,
    /// 28 pins, with one port and without `a9_n`.
    Ay8912,
    /// 24 pins, without ports and `bc2`, but with a chip select.
    Ay8913,
    /// 40 pins, with two ports, an envelope of 32 levels and `sel_n`, which
    /// halves the clock.
    Ym2149,
}

/// What the processor does with the chip, by BDIR, BC2 and BC1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Bus {
    Idle,
    Address,
    Read,
    Write,
}

#[inline(always)]
fn bus(bdir: bool, bc2: bool, bc1: bool) -> Bus {
    match (bdir, bc2, bc1) {
        (false, true, true) => Bus::Read,
        (true, true, false) => Bus::Write,
        (false, false, true) | (true, false, false) | (true, true, true) => Bus::Address,
        _ => Bus::Idle,
    }
}

/// The input pins, as the chip reads them.
#[derive(Clone, Copy)]
struct Inputs {
    da: u8,
    bus: Bus,
    /// The address lines beside `da` and the chip select.
    here: bool,
    reset: bool,
    /// The clock is halved.
    half: bool,
    ports: [u8; 2],
}

/// What it puts on its pins: a byte for `da`, one for each port, `None` where
/// it lets go, and the levels of its channels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Shown {
    da: Option<u8>,
    ports: [Option<u8>; 2],
    levels: [u16; 3],
}

/// The envelope: a count from 31 down, turned upside down for a rise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Envelope {
    count: u16,
    step: u8,
    rise: bool,
    /// After this ramp it stays where it is.
    hold: bool,
    /// The next ramp goes the other way, or what it holds is the other end.
    turn: bool,
    held: bool,
}

impl Envelope {
    fn new(shape: u8) -> Envelope {
        let rise = shape & 4 != 0;
        // Without "continue" there is one ramp, and then silence.
        let (turn, hold) = if shape & 8 == 0 { (rise, true) } else { (shape & 2 != 0, shape & 1 != 0) };
        Envelope { count: 0, step: 31, rise, hold, turn, held: false }
    }

    #[inline]
    fn clock(&mut self, period: u16) {
        self.count += 1;
        if self.count < period.max(1) {
            return;
        }
        self.count = 0;
        if self.held {
            return;
        }
        if self.step > 0 {
            self.step -= 1;
            return;
        }
        self.rise ^= self.turn;
        self.held = self.hold;
        self.step = if self.hold { 0 } else { 31 };
    }

    #[inline]
    fn level(&self) -> u8 {
        if self.rise { 31 - self.step } else { self.step }
    }
}

/// An AY-3-8910 or one of its relatives: see [`AyKind`].
///
/// Pins: `da`, the bus for addresses and data; `bdir`, `bc1` and `bc2`,
/// which say what is on it; `a8` high and `a9_n` low, which select the chip
/// as an address is given, and `cs_n` low on the AY-3-8913; `reset_n`;
/// `clk`; `sel_n` low on the YM2149 halves it; `ioa` and `iob`, the ports.
/// What is not connected reads as the chip pulls it: `a9_n` and `cs_n` low,
/// the others high.
///
/// Its sound is a number: `aout`, 10 bits, the sum of the channels, or
/// [`Ay::separate`] `a`, `b` and `c`, 8 bits each.
#[derive(Clone)]
pub struct Ay {
    kind: AyKind,
    separate: bool,
    clock: Clock,
    /// The register that was addressed, if it was one of this chip's.
    address: Option<u8>,
    /// What the bus did when last looked at.
    bus: (Bus, u8),
    registers: [u8; 16],
    /// Clock pulses, of which the lowest bits are the dividers.
    pulses: u8,
    halved: bool,
    counters: [u16; 3],
    high: [bool; 3],
    noise_count: u8,
    noise: u32,
    envelope: Envelope,
    shown: Shown,
}

impl Ay {
    pub fn new(kind: AyKind) -> Ay {
        Ay {
            kind,
            separate: false,
            clock: Clock::new(),
            address: None,
            bus: (Bus::Idle, 0),
            registers: [0; 16],
            pulses: 0,
            halved: false,
            counters: [0; 3],
            high: [false; 3],
            noise_count: 0,
            noise: 1,
            envelope: Envelope::new(0),
            shown: Shown::default(),
        }
    }

    /// With a pin for each channel instead of their sum.
    pub fn separate(mut self, separate: bool) -> Ay {
        self.separate = separate;
        self
    }

    /// Whether it has `bc2`, `a9_n`, `cs_n` and `sel_n`, and its ports.
    #[inline(always)]
    fn has(&self) -> ([bool; 4], usize) {
        match self.kind {
            AyKind::Ay8910 => ([true, true, false, false], 2),
            AyKind::Ay8912 => ([true, false, false, false], 1),
            AyKind::Ay8913 => ([false, true, true, false], 0),
            AyKind::Ym2149 => ([true, true, false, true], 2),
        }
    }

    /// The first pins of the ports and of the sound.
    #[inline(always)]
    fn outputs(&self) -> (usize, usize) {
        let (more, ports) = self.has();
        let first = CLK + 1 + more.into_iter().filter(|&has| has).count();
        (first, first + ports)
    }

    /// The input pins, read by `pin`, whose second argument is what an open
    /// one reads as.
    #[inline(always)]
    fn inputs(&self, pin: impl Fn(usize, bool) -> u64) -> Inputs {
        let (more, ports) = self.has();
        let mut next = CLK + 1;
        let mut optional = |has: bool, open: bool| {
            let level = if has { pin(next, open) & 1 == 1 } else { open };
            next += has as usize;
            level
        };
        let bc2 = optional(more[0], true);
        let a9_n = optional(more[1], false);
        let cs_n = optional(more[2], false);
        let sel_n = optional(more[3], true);
        let port = |n: usize| if n < ports { pin(next + n, true) as u8 } else { 0xff };
        let on = |n: usize| pin(n, true) & 1 == 1;
        Inputs {
            da: pin(DA, true) as u8,
            bus: if cs_n { Bus::Idle } else { bus(on(BDIR), bc2, on(BC1)) },
            here: on(A8) && !a9_n,
            reset: !on(RESET_N),
            half: !sel_n,
            ports: [port(0), port(1)],
        }
    }

    fn write(&mut self, register: u8, byte: u8) {
        self.registers[register as usize] = byte;
        if register == 13 {
            self.envelope = Envelope::new(byte);
        }
    }

    /// A register as it is read. A port that is an input reads its pins.
    #[inline]
    fn register(&self, n: u8, ports: [u8; 2]) -> u8 {
        let port = n.wrapping_sub(14) as usize;
        if port < 2 && self.registers[7] >> (6 + port) & 1 == 0 {
            return ports[port];
        }
        let bits = if self.kind == AyKind::Ym2149 { 0xff } else { BITS[n as usize] };
        self.registers[n as usize] & bits
    }

    #[inline(always)]
    fn period(&self, low: usize, bits: u8) -> u16 {
        u16::from_le_bytes([self.registers[low], self.registers[low + 1] & bits])
    }

    /// The generators, every 8 pulses of the master clock.
    fn count(&mut self) {
        for n in 0..3 {
            self.counters[n] += 1;
            if self.counters[n] >= self.period(2 * n, 15).max(1) {
                self.counters[n] = 0;
                self.high[n] = !self.high[n];
            }
        }
        if self.pulses & 8 == 0 {
            self.noise_count += 1;
            if self.noise_count >= (self.registers[6] & 31).max(1) {
                self.noise_count = 0;
                let bit = (self.noise ^ self.noise >> 3) & 1;
                self.noise = self.noise >> 1 | bit << 16;
            }
        }
        self.envelope.clock(self.period(11, 0xff));
    }

    #[inline]
    fn levels(&self) -> [u16; 3] {
        let envelope = match self.kind {
            AyKind::Ym2149 => self.envelope.level(),
            _ => self.envelope.level() | 1,
        };
        [0, 1, 2].map(|n| {
            let off = self.registers[7] >> n;
            let tone = self.high[n] || off & 1 == 1;
            let noise = self.noise & 1 == 1 || off & 8 != 0;
            let loudness = match self.registers[8 + n] {
                by if by & 16 != 0 => envelope,
                fixed => (fixed & 15) << 1 | 1,
            };
            // The lowest of the sixteen levels is none.
            let quiet = loudness == 1 && (self.kind != AyKind::Ym2149 || self.registers[8 + n] & 16 == 0);
            if tone && noise && !quiet { LEVELS[loudness as usize] } else { 0 }
        })
    }

    /// Takes in its pins, `rose` if its clock did, and says what is on them
    /// if that has changed.
    #[inline(always)]
    fn step(&mut self, i: Inputs, rose: bool) -> Option<Shown> {
        let mut sounds = false;
        if i.reset {
            *self = Ay { clock: self.clock, shown: self.shown, ..Ay::new(self.kind).separate(self.separate) };
            sounds = true;
        } else {
            // What is on the bus goes in for as long as it is there.
            if self.bus != (i.bus, i.da) {
                self.bus = (i.bus, i.da);
                match (i.bus, self.address) {
                    (Bus::Address, _) => self.address = (i.here && i.da < 16).then_some(i.da),
                    (Bus::Write, Some(register)) => {
                        self.write(register, i.da);
                        sounds = true;
                    }
                    _ => {}
                }
            }
            if rose {
                self.halved = !self.halved && i.half;
                if !self.halved {
                    self.pulses = self.pulses.wrapping_add(1) & 15;
                    if self.pulses & 7 == 0 {
                        self.count();
                        sounds = true;
                    }
                }
            }
        }
        let out = |n: usize| (self.registers[7] >> (6 + n) & 1 == 1).then_some(self.registers[14 + n]);
        let show = Shown {
            da: match (i.bus, self.address, i.reset) {
                (Bus::Read, Some(register), false) => Some(self.register(register, i.ports)),
                _ => None,
            },
            ports: [out(0), out(1)],
            levels: if sounds { self.levels() } else { self.shown.levels },
        };
        (std::mem::replace(&mut self.shown, show) != show).then_some(show)
    }

    /// Hands `drive` each pin, its width, and what is on it.
    #[inline(always)]
    fn drive(&self, shown: Shown, mut drive: impl FnMut(usize, u32, Option<u16>)) {
        let (ports, sound) = self.outputs();
        drive(DA, 8, shown.da.map(u16::from));
        for (n, pin) in (ports..sound).enumerate() {
            drive(pin, 8, shown.ports[n].map(u16::from));
        }
        if self.separate {
            for (n, level) in shown.levels.into_iter().enumerate() {
                drive(sound + n, 8, Some(level));
            }
        } else {
            drive(sound, 10, Some(shown.levels.iter().sum()));
        }
    }

    fn drive_values(&self, ctx: &mut EvalContext<'_>, shown: Shown) {
        self.drive(shown, |pin, width, value| {
            ctx.drive(pin, value.map_or(Value::z(width), |v| Value::from_u64(width, v as u64)));
        });
    }

    #[inline(always)]
    fn drive_bits(&self, io: &mut impl PinBits, shown: Shown) {
        self.drive(shown, |pin, width, value| match value {
            Some(v) => io.drive_enabled(pin, v as u64, (1 << width) - 1),
            None => io.drive_enabled(pin, 0, 0),
        });
    }

    fn read(&self, ctx: &EvalContext<'_>) -> Inputs {
        self.inputs(|pin, open| {
            if open {
                return read(ctx, pin);
            }
            (ctx.input(pin).get(0) == Logic::One) as u64
        })
    }

    #[inline(always)]
    fn read_bits(&self, io: &impl PinBits) -> Inputs {
        self.inputs(|pin, open| if open { read_bits(io, pin) } else { io.input(pin) & !io.floating(pin) })
    }
}

impl Component for Ay {
    dls_core::snapshot_by_clone!();
    bit_code!("sound::Ay");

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
        match self.kind {
            AyKind::Ay8910 => "ay-3-8910",
            AyKind::Ay8912 => "ay-3-8912",
            AyKind::Ay8913 => "ay-3-8913",
            AyKind::Ym2149 => "ym2149",
        }
    }

    fn pins(&self) -> Vec<PinSpec> {
        let mut pins = vec![PinSpec::inout("da", 8)];
        pins.extend(["bdir", "bc1", "a8", "reset_n", "clk"].map(|n| PinSpec::input(n, 1)));
        let (more, ports) = self.has();
        let names = ["bc2", "a9_n", "cs_n", "sel_n"];
        pins.extend(names.into_iter().zip(more).filter(|n| n.1).map(|n| PinSpec::input(n.0, 1)));
        pins.extend(["ioa", "iob"][..ports].iter().map(|&n| PinSpec::inout(n, 8)));
        if self.separate {
            pins.extend(["a", "b", "c"].map(|n| PinSpec::output(n, 8)));
        } else {
            pins.push(PinSpec::output("aout", 10));
        }
        pins
    }

    /// The time from a read to its byte.
    fn default_delay(&self) -> Delay {
        Delay::uniform(250 * NS)
    }

    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        self.clock.step(ctx.input(CLK).get(0));
        self.step(self.read(ctx), false);
        self.drive_values(ctx, self.shown);
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let rose = self.clock.step(ctx.input(CLK).get(0)) == Edge::Yes;
        if let Some(shown) = self.step(self.read(ctx), rose) {
            self.drive_values(ctx, shown);
        }
    }
}

impl BitCode for Ay {
    #[inline]
    fn init_code(&mut self, io: &mut impl PinBits) {
        self.step(self.read_bits(io), false);
        self.drive_bits(io, self.shown);
    }

    #[inline(always)]
    fn eval_code(&mut self, io: &mut impl PinBits) {
        let rose = io.rose(CLK);
        if let Some(shown) = self.step(self.read_bits(io), rose) {
            self.drive_bits(io, shown);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::check_two_state;

    const IDLE: Inputs =
        Inputs { da: 0, bus: Bus::Idle, here: true, reset: false, half: false, ports: [0xff; 2] };

    fn write(chip: &mut Ay, register: u8, byte: u8) {
        for (bus, da) in
            [(Bus::Address, register), (Bus::Idle, register), (Bus::Write, byte), (Bus::Idle, byte)]
        {
            chip.step(Inputs { da, bus, ..IDLE }, false);
        }
    }

    fn read_back(chip: &mut Ay, register: u8, ports: [u8; 2]) -> Option<u8> {
        chip.step(Inputs { da: register, bus: Bus::Address, ports, ..IDLE }, false);
        chip.step(Inputs { bus: Bus::Read, ports, ..IDLE }, false);
        let byte = chip.shown.da;
        chip.step(Inputs { ports, ..IDLE }, false);
        byte
    }

    /// A chip with these registers written.
    fn with(kind: AyKind, registers: &[(u8, u8)]) -> Ay {
        let mut chip = Ay::new(kind);
        for &(register, byte) in registers {
            write(&mut chip, register, byte);
        }
        chip
    }

    /// The level of channel A after each of `n` times 8 clock pulses.
    fn play(chip: &mut Ay, n: usize) -> Vec<u16> {
        let mut levels = Vec::new();
        for _ in 0..n {
            for _ in 0..8 {
                chip.step(IDLE, true);
            }
            levels.push(chip.shown.levels[0]);
        }
        levels
    }

    /// How many steps each level lasts, the first and last left out.
    fn runs(levels: &[u16]) -> Vec<usize> {
        let runs: Vec<usize> = levels.chunk_by(|a, b| a == b).map(<[u16]>::len).collect();
        runs[1..runs.len() - 1].to_vec()
    }

    #[test]
    fn a_tone_is_the_clock_by_16_and_its_period() {
        // Channel A alone, at its loudest: 0fe is 440 Hz from 1.79 MHz.
        for (low, high, period) in [(0xfe, 0, 0xfe), (0x34, 0xf2, 0x234), (1, 0, 1), (0, 0, 1)] {
            let mut chip = with(AyKind::Ay8910, &[(0, low), (1, high), (7, 0x3e), (8, 15)]);
            let levels = play(&mut chip, 10 * period);
            assert!(runs(&levels).iter().all(|&run| run == period), "{period}");
            assert_eq!(*levels.iter().max().unwrap(), 255);
            assert_eq!(*levels.iter().min().unwrap(), 0);
        }
    }

    #[test]
    fn levels_are_3_db_apart() {
        for n in (5..31).step_by(2) {
            let step = 20.0 * (LEVELS[n + 2] as f64 / LEVELS[n] as f64).log10();
            assert!((step - 3.0).abs() < 0.8, "{n}: {step} dB");
        }
        // With its tone and its noise off, a channel is at its level.
        let level = |kind, n| play(&mut with(kind, &[(7, 0x3f), (8, n)]), 1)[0];
        for kind in [AyKind::Ay8910, AyKind::Ym2149] {
            let levels: Vec<u16> = (0..16).map(|n| level(kind, n)).collect();
            assert_eq!(levels, [0, 2, 3, 4, 6, 8, 11, 16, 23, 32, 45, 64, 90, 128, 180, 255]);
        }
    }

    /// The envelope's levels over three ramps, as fast as it goes.
    fn envelope(kind: AyKind, shape: u8) -> Vec<u16> {
        play(&mut with(kind, &[(7, 0x3f), (8, 0x10), (11, 1), (13, shape)]), 96)
    }

    #[test]
    fn envelopes_have_the_ten_shapes() {
        // Down, up, and what is held between.
        for (shapes, ramps) in [
            (0..4, "\\__"),
            (4..8, "/__"),
            (8..9, "\\\\\\"),
            (9..10, "\\__"),
            (10..11, "\\/\\"),
            (11..12, "\\^^"),
            (12..13, "///"),
            (13..14, "/^^"),
            (14..15, "/\\/"),
            (15..16, "/__"),
        ] {
            for shape in shapes {
                let mut levels = envelope(AyKind::Ym2149, shape);
                // It has been written a step before the first of these.
                levels.insert(0, if shape & 4 == 0 { 255 } else { 0 });
                for (ramp, levels) in ramps.chars().zip(levels.chunks(32)) {
                    let expected = |n: usize| match ramp {
                        '\\' => LEVELS[31 - n],
                        '/' => LEVELS[n],
                        '^' => 255,
                        _ => 0,
                    };
                    assert_eq!(levels, (0..levels.len()).map(expected).collect::<Vec<_>>(), "{shape} {ramp}");
                }
            }
        }
        // The AY has sixteen levels for the same time.
        let levels = envelope(AyKind::Ay8910, 14);
        assert_eq!(levels[..9], [0, 2, 2, 3, 3, 4, 4, 6, 6]);
        assert_eq!(levels[28..35], [180, 255, 255, 255, 255, 180, 180]);
        // A period of 3 is three times as slow.
        let mut chip = with(AyKind::Ym2149, &[(7, 0x3f), (8, 0x10), (11, 3), (13, 13)]);
        assert!(runs(&play(&mut chip, 90))[2..].iter().all(|&run| run % 3 == 0));
    }

    #[test]
    fn noise_is_of_17_bits() {
        // At its fastest, a bit every 16 clock pulses.
        let mut chip = with(AyKind::Ay8910, &[(6, 1), (7, 0x37), (8, 15)]);
        let bits: Vec<u16> = play(&mut chip, 2 * 0x5_0000).into_iter().step_by(2).map(|l| l / 255).collect();
        let period = 0x1_ffff;
        assert!(bits[..bits.len() - period] == bits[period..], "as long as it can be");
        assert_eq!(bits[..period].iter().map(|&b| b as usize).sum::<usize>(), 0x1_0000);
        // A period of 5 is five times as slow.
        let mut chip = with(AyKind::Ay8910, &[(6, 5), (7, 0x37), (8, 15)]);
        assert!(runs(&play(&mut chip, 5000)).iter().all(|&run| run % 10 == 0));
    }

    #[test]
    fn the_ym2149_can_halve_its_clock() {
        let mut chip = with(AyKind::Ym2149, &[(0, 10), (7, 0x3e), (8, 15)]);
        let mut levels = Vec::new();
        for _ in 0..4000 {
            chip.step(Inputs { half: true, ..IDLE }, true);
            levels.push(chip.shown.levels[0]);
        }
        assert!(runs(&levels).iter().all(|&run| run == 160), "{:?}", runs(&levels));
    }

    #[test]
    fn registers_read_back() {
        for kind in [AyKind::Ay8910, AyKind::Ym2149] {
            let mut chip = with(kind, &[(7, 0xc0)]);
            for register in (0..16).filter(|&n| n != 7) {
                write(&mut chip, register, 0xff);
                let bits = if kind == AyKind::Ym2149 { 0xff } else { BITS[register as usize] };
                assert_eq!(read_back(&mut chip, register, [0; 2]), Some(bits), "{kind:?} {register}");
            }
            // An address of another chip's.
            assert_eq!(read_back(&mut chip, 0x17, [0; 2]), None);
            let elsewhere = Inputs { da: 1, bus: Bus::Address, here: false, ..IDLE };
            chip.step(elsewhere, false);
            chip.step(Inputs { da: 0, bus: Bus::Write, ..IDLE }, false);
            assert_eq!(read_back(&mut chip, 1, [0; 2]).map(|b| b & 15), Some(15), "not written");
            chip.step(Inputs { reset: true, ..IDLE }, false);
            assert_eq!(read_back(&mut chip, 1, [0; 2]), Some(0));
        }
    }

    #[test]
    fn ports_are_inputs_or_outputs() {
        let mut chip = with(AyKind::Ay8910, &[(14, 0x12), (15, 0x34)]);
        assert_eq!(chip.shown.ports, [None, None]);
        assert_eq!(read_back(&mut chip, 14, [0xa5, 0x5a]), Some(0xa5));
        write(&mut chip, 7, 0x80);
        assert_eq!(chip.shown.ports, [None, Some(0x34)]);
        assert_eq!(read_back(&mut chip, 15, [0xa5, 0x5a]), Some(0x34));
        write(&mut chip, 7, 0x40);
        assert_eq!(chip.shown.ports, [Some(0x12), None]);
    }

    #[test]
    fn the_bus_is_told_by_three_pins() {
        use Bus::*;
        let decoded: Vec<Bus> = (0..8).map(|n| bus(n & 4 != 0, n & 2 != 0, n & 1 != 0)).collect();
        assert_eq!(decoded, [Idle, Address, Idle, Read, Address, Idle, Write, Address]);
    }

    /// The two-state code does what the simulation's does while registers
    /// are written and read.
    #[test]
    fn two_state_code_plays_the_same() {
        for kind in [AyKind::Ay8910, AyKind::Ay8912, AyKind::Ay8913, AyKind::Ym2149] {
            for separate in [false, true] {
                let make = || Ay::new(kind).separate(separate);
                let (mut four, mut two) = (make(), make());
                let names: Vec<String> = four.pins().iter().map(|p| p.name.to_string()).collect();
                let pin = |name: &str| names.iter().position(|n| n == name);
                let (bc2, a9, cs, sel) = (pin("bc2"), pin("a9_n"), pin("cs_n"), pin("sel_n"));
                let ports = [pin("ioa"), pin("iob")];
                let mut seed = 0x9e37_79b9_7f4a_7c15u64;
                let compared =
                    check_two_state(&mut four, &mut two, 100_000, 100 * NS, |step, values, floating, _| {
                        values[CLK] = step as u64 & 1;
                        if step % 8 != 0 {
                            return;
                        }
                        seed ^= seed << 13;
                        seed ^= seed >> 7;
                        seed ^= seed << 17;
                        let bits = |at: u32, n: u32| seed >> at & ((1 << n) - 1);
                        // An address, a byte to write, a byte to read, and rest.
                        let phase = step / 8 % 6;
                        (values[BDIR], values[BC1]) = [(1, 1), (0, 0), (1, 0), (0, 0), (0, 1), (0, 0)][phase];
                        values[DA] = if phase == 0 { bits(8, 4) } else { bits(8, 8) };
                        floating[DA] = if phase == 4 { 0xff } else { 0 };
                        values[A8] = (bits(16, 4) != 0) as u64;
                        values[RESET_N] = (step > 100 && bits(20, 10) != 0) as u64;
                        for (n, often) in [(bc2, 0), (a9, 4), (cs, 4), (sel, 1)] {
                            let Some(pin) = n else { continue };
                            floating[pin] = (often == 0) as u64;
                            values[pin] = (often != 0 && bits(30, often) == 0) as u64;
                        }
                        for (n, pin) in ports.iter().enumerate().filter_map(|(n, p)| Some((n, (*p)?))) {
                            values[pin] = bits(40 + 8 * n as u32, 8);
                            floating[pin] = bits(34, 4);
                        }
                    });
                assert!(compared > 500_000, "{compared}");
                assert_eq!(four.registers, two.registers);
                assert_ne!(four.registers, [0; 16]);
            }
        }
    }
}
