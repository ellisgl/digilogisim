//! MIDI: a synthesizer that plays what a circuit sends on a MIDI line, and
//! a source that sends notes into one.
//!
//! A MIDI line is a serial line at 31250 baud, 8N1 (in a real circuit, a
//! current loop through an opto-isolator; here, the logic level after
//! it). Messages follow the MIDI 1.0 rules, including running status;
//! system exclusive messages are skipped.
//!
//! The synthesizer is simple and sounds like it: a few waveforms (the
//! program number picks one), an envelope, pitch bend, channel volume and,
//! on channel 10, noise drums. Its samples come from simulation time, like
//! the speaker's, so it plays in tune at any simulation speed.

use std::collections::VecDeque;

use dls_core::{Component, EvalContext, MS, PinSpec, SEC, Time, Value};

use super::serial::{Receiver, Transmitter, UartConfig};

/// The MIDI line rate.
pub const BAUD: u32 = 31_250;

/// More than this much unplayed sound and the oldest is dropped.
const MAX_BACKLOG: Time = 250 * MS;
/// Notes sounding at once; the oldest makes way.
const VOICES: usize = 24;
/// Message log length.
const LOG: usize = 200;

/// Puts bytes together into whole MIDI messages.
#[derive(Clone, Debug, Default)]
pub struct Parser {
    running: Option<u8>,
    message: Vec<u8>,
    in_sysex: bool,
}

/// Data bytes that follow a status byte.
fn data_bytes(status: u8) -> usize {
    match status {
        0x80..=0xbf | 0xe0..=0xef | 0xf2 => 2,
        0xc0..=0xdf | 0xf1 | 0xf3 => 1,
        _ => 0,
    }
}

impl Parser {
    /// Takes a byte; returns a message when one is complete.
    pub fn feed(&mut self, byte: u8) -> Option<Vec<u8>> {
        if byte >= 0xf8 {
            // Real-time messages go between any bytes.
            return Some(vec![byte]);
        }
        if byte & 0x80 != 0 {
            self.in_sysex = byte == 0xf0;
            self.message.clear();
            if byte >= 0xf0 {
                // System common messages cancel running status.
                self.running = None;
                if self.in_sysex || byte == 0xf7 {
                    return None;
                }
                self.message.push(byte);
            } else {
                self.running = Some(byte);
                self.message.push(byte);
            }
        } else if self.in_sysex {
            return None;
        } else if self.message.is_empty() {
            // Running status: the status byte is left out.
            self.message.push(self.running?);
            self.message.push(byte);
        } else {
            self.message.push(byte);
        }
        if self.message.len() == 1 + data_bytes(self.message[0]) {
            return Some(std::mem::take(&mut self.message));
        }
        None
    }
}

/// A MIDI message as text, for the log: `ch1 note on C4 100`.
pub fn describe(message: &[u8]) -> String {
    let note = |n: u8| {
        const NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
        format!("{}{}", NAMES[n as usize % 12], n as i32 / 12 - 1)
    };
    let Some(&status) = message.first() else { return String::new() };
    let ch = (status & 15) + 1;
    let d = |i: usize| message.get(i).copied().unwrap_or(0);
    match status & 0xf0 {
        0x80 => format!("ch{ch} note off {}", note(d(1))),
        0x90 if d(2) == 0 => format!("ch{ch} note off {}", note(d(1))),
        0x90 => format!("ch{ch} note on {} {}", note(d(1)), d(2)),
        0xa0 => format!("ch{ch} pressure {} {}", note(d(1)), d(2)),
        0xb0 => format!("ch{ch} control {} = {}", d(1), d(2)),
        0xc0 => format!("ch{ch} program {}", d(1) as u32 + 1),
        0xd0 => format!("ch{ch} channel pressure {}", d(1)),
        0xe0 => format!("ch{ch} pitch bend {}", (d(1) as i32 | (d(2) as i32) << 7) - 8192),
        _ => message.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" "),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wave {
    Square,
    Saw,
    Triangle,
    Sine,
}

#[derive(Clone, Debug)]
struct Voice {
    channel: u8,
    note: u8,
    velocity: f32,
    phase: f64,
    /// Envelope level, 0 to 1.
    level: f32,
    held: bool,
    /// Noise state, for drums.
    noise: u32,
}

/// The synthesizer: messages stamped with simulation time, played into
/// samples.
#[derive(Clone, Debug)]
pub struct Synth {
    events: VecDeque<(Time, Vec<u8>)>,
    voices: Vec<Voice>,
    program: [u8; 16],
    volume: [f32; 16],
    /// Pitch bend in semitones.
    bend: [f32; 16],
    rendered: Time,
    master: f32,
}

impl Synth {
    pub fn new(volume: f32) -> Synth {
        Synth {
            events: VecDeque::new(),
            voices: Vec::new(),
            program: [0; 16],
            volume: [100.0 / 127.0; 16],
            bend: [0.0; 16],
            rendered: 0,
            master: volume,
        }
    }

    /// A message that arrived at `time`.
    pub fn play(&mut self, time: Time, message: Vec<u8>) {
        self.events.push_back((time, message));
    }

    /// Notes sounding now.
    pub fn sounding(&self) -> usize {
        self.voices.iter().filter(|v| v.held).count()
    }

    fn apply(&mut self, m: &[u8]) {
        let (status, ch) = (m[0] & 0xf0, (m[0] & 15) as usize);
        let d = |i: usize| m.get(i).copied().unwrap_or(0);
        match status {
            0x90 if d(2) > 0 => {
                if self.voices.len() >= VOICES {
                    self.voices.remove(0);
                }
                self.voices.push(Voice {
                    channel: ch as u8,
                    note: d(1),
                    velocity: d(2) as f32 / 127.0,
                    phase: 0.0,
                    level: 0.0,
                    held: true,
                    noise: 0x1234_5678 ^ d(1) as u32,
                });
            }
            0x80 | 0x90 => {
                for v in &mut self.voices {
                    if v.channel as usize == ch && v.note == d(1) {
                        v.held = false;
                    }
                }
            }
            0xb0 => match d(1) {
                7 => self.volume[ch] = d(2) as f32 / 127.0,
                // All sound off, all notes off.
                120 | 123 => {
                    self.voices.iter_mut().filter(|v| v.channel as usize == ch).for_each(|v| v.held = false)
                }
                _ => {}
            },
            0xc0 => self.program[ch] = d(1),
            0xe0 => {
                let value = (d(1) as i32 | (d(2) as i32) << 7) - 8192;
                self.bend[ch] = value as f32 / 8192.0 * 2.0;
            }
            _ => {}
        }
    }

    /// Appends samples at `rate` per second up to `until`.
    pub fn render(&mut self, until: Time, rate: u32, out: &mut Vec<f32>) {
        if until.saturating_sub(self.rendered) > MAX_BACKLOG {
            self.rendered = until - MAX_BACKLOG;
        }
        let dt = 1.0 / rate as f64;
        // Envelope rates per sample: 5 ms attack, 120 ms release.
        let attack = (1.0 / (0.005 * rate as f64)) as f32;
        let release = (1.0 / (0.12 * rate as f64)) as f32;
        // Sample `i` is at time `i / rate`, exactly.
        let index = |t: Time| t as u128 * rate as u128 / SEC as u128;
        for i in index(self.rendered) + 1..=index(until) {
            let t = (i * SEC as u128 / rate as u128) as Time;
            while let Some((at, _)) = self.events.front()
                && *at <= t
            {
                let (_, m) = self.events.pop_front().unwrap();
                self.apply(&m);
            }
            let mut sample = 0.0f32;
            for v in &mut self.voices {
                let ch = v.channel as usize;
                if ch == 9 {
                    // Drums: a noise burst, shorter and brighter for higher
                    // notes.
                    let decay = 0.00004 + (v.note as f32 - 35.0).max(0.0) * 0.000004;
                    if v.phase == 0.0 {
                        v.level = 1.0;
                        v.phase = 1.0;
                    }
                    v.level = (v.level - decay * 44100.0 / rate as f32).max(0.0);
                    v.noise ^= v.noise << 13;
                    v.noise ^= v.noise >> 17;
                    v.noise ^= v.noise << 5;
                    let noise = (v.noise as f32 / u32::MAX as f32) * 2.0 - 1.0;
                    sample += noise * v.level * v.level * v.velocity * self.volume[ch] * 0.5;
                    continue;
                }
                v.level = if v.held { (v.level + attack).min(1.0) } else { (v.level - release).max(0.0) };
                let freq = 440.0 * 2f64.powf((v.note as f64 - 69.0 + self.bend[ch] as f64) / 12.0);
                v.phase = (v.phase + freq * dt).fract();
                let p = v.phase as f32;
                let wave = match self.program[ch] % 4 {
                    0 => Wave::Square,
                    1 => Wave::Saw,
                    2 => Wave::Triangle,
                    _ => Wave::Sine,
                };
                let s = match wave {
                    Wave::Square => {
                        if p < 0.5 {
                            0.6
                        } else {
                            -0.6
                        }
                    }
                    Wave::Saw => (2.0 * p - 1.0) * 0.7,
                    Wave::Triangle => 1.0 - 4.0 * (p - 0.5).abs(),
                    Wave::Sine => (p * std::f32::consts::TAU).sin(),
                };
                sample += s * v.level * v.velocity * self.volume[ch] * 0.25;
            }
            self.voices.retain(|v| v.held || v.level > 0.0);
            out.push((sample * self.master).clamp(-1.0, 1.0));
        }
        self.rendered = until;
    }
}

/// A MIDI instrument on the circuit's MIDI out: pin `in`.
#[derive(Clone)]
pub struct MidiOut {
    /// Notes held, as channel and note, as of the latest message.
    held: std::collections::BTreeSet<(u8, u8)>,
    rx: Receiver,
    parser: Parser,
    synth: Synth,
    log: VecDeque<String>,
}

impl MidiOut {
    pub fn new(volume: f32) -> MidiOut {
        MidiOut {
            held: Default::default(),
            rx: Receiver::new(UartConfig::n81(BAUD)),
            parser: Parser::default(),
            synth: Synth::new(volume),
            log: VecDeque::new(),
        }
    }

    /// Notes held down now (whether or not their sound has been played).
    pub fn held(&self) -> usize {
        self.held.len()
    }

    /// See [`Synth::render`].
    pub fn render(&mut self, until: Time, rate: u32, out: &mut Vec<f32>) {
        self.synth.render(until, rate, out);
    }

    /// The latest messages, oldest first.
    pub fn log(&self) -> impl Iterator<Item = &str> {
        self.log.iter().map(String::as_str)
    }
}

impl Component for MidiOut {
    dls_core::snapshot_by_clone!();

    fn type_name(&self) -> &'static str {
        "midi_out"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![PinSpec::input("in", 1)]
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        self.rx.step(ctx.input(0).get(0), ctx.now(), false);
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let now = ctx.now();
        let (byte, wake) = self.rx.step(ctx.input(0).get(0), now, ctx.is_wakeup());
        if let Some(Ok(b)) = byte
            && let Some(m) = self.parser.feed(b)
        {
            // Clock and active sensing would fill the log.
            let (status, ch) = (m[0] & 0xf0, m[0] & 15);
            match (status, m.get(1).copied(), m.get(2).copied()) {
                (0x90, Some(n), Some(v)) if v > 0 => {
                    self.held.insert((ch, n));
                }
                (0x80 | 0x90, Some(n), _) => {
                    self.held.remove(&(ch, n));
                }
                (0xb0, Some(120 | 123), _) => self.held.retain(|&(c, _)| c != ch),
                _ => {}
            }
            if m[0] < 0xf8 {
                if self.log.len() >= LOG {
                    self.log.pop_front();
                }
                self.log.push_back(describe(&m));
            }
            self.synth.play(now, m);
        }
        if let Some(t) = wake
            && t > now
        {
            ctx.wake_after(t - now);
        }
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }
}

/// A MIDI source into the circuit: pin `out`, played from the host.
#[derive(Clone)]
pub struct MidiIn {
    tx: Transmitter,
    channel: u8,
    level: Option<bool>,
}

impl MidiIn {
    /// Sends on `channel` (1 to 16).
    pub fn new(channel: u8) -> Result<MidiIn, String> {
        if !(1..=16).contains(&channel) {
            return Err(format!("channel {channel} is not 1 to 16"));
        }
        Ok(MidiIn { tx: Transmitter::new(UartConfig::n81(BAUD)), channel: channel - 1, level: None })
    }

    /// Queues raw MIDI bytes. Call [`dls_core::Simulator::wake`] for the
    /// part after.
    pub fn send(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.tx.push(b);
        }
    }

    pub fn note_on(&mut self, note: u8, velocity: u8) {
        self.send(&[0x90 | self.channel, note & 0x7f, velocity.clamp(1, 127)]);
    }

    pub fn note_off(&mut self, note: u8) {
        self.send(&[0x80 | self.channel, note & 0x7f, 64]);
    }

    /// Bytes not yet sent.
    pub fn sending(&self) -> usize {
        self.tx.pending()
    }
}

impl Component for MidiIn {
    dls_core::snapshot_by_clone!();

    fn type_name(&self) -> &'static str {
        "midi_in"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![PinSpec::output("out", 1)]
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        ctx.drive(0, Value::from_u64(1, 1));
        self.level = Some(true);
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let now = ctx.now();
        let (level, wake) = self.tx.step(now);
        if let Some(level) = level
            && self.level != Some(level)
        {
            self.level = Some(level);
            ctx.drive(0, Value::from_u64(1, level as u64));
        }
        if let Some(t) = wake
            && t > now
        {
            ctx.wake_after(t - now);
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
    use dls_core::{Circuit, NullObserver, Simulator, US};

    #[test]
    fn parses_running_status_and_skips_sysex() {
        let mut p = Parser::default();
        let mut got = Vec::new();
        for b in [0x90, 60, 100, 64, 90, 0xf8, 67, 0, 0xf0, 1, 2, 3, 0xf7, 70, 0xc1, 5, 6] {
            got.extend(p.feed(b));
        }
        // After the sysex, running status is gone: the 70 alone is lost.
        let want = [
            vec![0x90, 60, 100],
            vec![0x90, 64, 90],
            vec![0xf8],
            vec![0x90, 67, 0],
            vec![0xc1, 5],
            vec![0xc1, 6],
        ];
        assert_eq!(got, want);
    }

    #[test]
    fn describes_messages() {
        assert_eq!(describe(&[0x90, 60, 100]), "ch1 note on C4 100");
        assert_eq!(describe(&[0x93, 69, 0]), "ch4 note off A4");
        assert_eq!(describe(&[0xe0, 0, 64]), "ch1 pitch bend 0");
    }

    /// The fundamental frequency of `samples`, from its rising zero
    /// crossings.
    fn pitch(samples: &[f32], rate: u32) -> f64 {
        let crossings: Vec<usize> =
            (1..samples.len()).filter(|&i| samples[i - 1] < 0.0 && samples[i] >= 0.0).collect();
        let span = (crossings[crossings.len() - 1] - crossings[0]) as f64;
        (crossings.len() - 1) as f64 * rate as f64 / span
    }

    #[test]
    fn plays_notes_in_tune() {
        let mut s = Synth::new(1.0);
        s.play(0, vec![0xc0, 3]); // sine
        s.play(0, vec![0x90, 69, 127]);
        let mut out = Vec::new();
        s.render(200 * MS, 48_000, &mut out);
        assert_eq!(out.len(), 9600);
        let f = pitch(&out[2400..], 48_000);
        assert!((f - 440.0).abs() < 1.0, "A4 at {f} Hz");
        assert_eq!(s.sounding(), 1);
        // Bent up a whole tone, then released.
        s.play(200 * MS, vec![0xe0, 0x7f, 0x7f]);
        let mut out = Vec::new();
        s.render(400 * MS, 48_000, &mut out);
        let f = pitch(&out[2400..], 48_000);
        assert!((f - 493.9).abs() < 2.0, "B4 at {f} Hz");
        s.play(400 * MS, vec![0x80, 69, 0]);
        let mut out = Vec::new();
        s.render(800 * MS, 48_000, &mut out);
        assert!(out[out.len() - 100..].iter().all(|x| x.abs() < 1e-6), "silent after the release");
        assert_eq!(s.sounding(), 0);
    }

    #[test]
    fn a_source_plays_a_synth_over_a_midi_line() {
        let mut c = Circuit::new("midi");
        let line = c.add_net("line", 1).unwrap();
        c.add_part("keys", Box::new(MidiIn::new(1).unwrap()), &[("out", line)]).unwrap();
        c.add_part("synth", Box::new(MidiOut::new(1.0)), &[("in", line)]).unwrap();
        let mut sim = Simulator::new(c);
        sim.run_for(US, &mut NullObserver).unwrap();
        let keys = sim.part("keys").unwrap();
        let midi_in: &mut MidiIn = sim.component_mut(keys).unwrap().downcast_mut().unwrap();
        midi_in.note_on(60, 100);
        midi_in.note_on(64, 100);
        sim.wake(keys);
        // Six bytes of ten bits at 31250 baud: 1.92 ms.
        sim.run_for(3 * MS, &mut NullObserver).unwrap();
        let synth = sim.part("synth").unwrap();
        let out: &mut MidiOut = sim.component_mut(synth).unwrap().downcast_mut().unwrap();
        let mut samples = Vec::new();
        out.render(3 * MS, 48_000, &mut samples);
        assert_eq!(out.log().collect::<Vec<_>>(), ["ch1 note on C4 100", "ch1 note on E4 100"]);
        assert_eq!(out.held(), 2);
        assert_eq!(out.synth.sounding(), 2);
    }
}
