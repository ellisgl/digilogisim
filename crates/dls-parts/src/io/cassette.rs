//! A cassette deck, for computers that keep programs as sound.
//!
//! Pins: `in`, what is recorded, `motor`, and `out`, the sound on the tape
//! as a comparator makes it: high while it is above the middle. A deck
//! made with a remote (see [`Deck::new`]) only turns while `motor` is high.
//!
//! The user presses the buttons ([`Deck::press`]). `Record` writes over
//! what is on the tape from where it is, as it does on a real one.
//!
//! A tape is a WAV file that is never changed: what is recorded is kept
//! beside it, a chunk at a time, so that a copy of a tape costs little.
//! Samples are few (22050 a second on a blank tape), but an edge between
//! two of them is not lost: the sample it is in has the average of its
//! time, and playing finds the edge again where the line between samples
//! crosses the middle, within a few microseconds.

use std::collections::BTreeMap;
use std::sync::Arc;

use dls_core::{Component, EvalContext, Logic, MS, PinSpec, SEC, Time, Value};

/// Samples in a chunk of a tape, each a byte.
pub const CHUNK: usize = 16384;

/// Samples a second of a blank tape.
const RATE: u32 = 22050;

/// No sound.
const MIDDLE: u8 = 128;

/// How far a recorded signal is from the middle.
const LOUD: f64 = 64.0;

/// How far from the middle the sound has to go to change `out`, so that
/// noise does not.
const NOISE: u8 = 8;

/// An edge this close is now: times are rounded.
const SLACK: Time = 1000;

/// How often a turning tape is looked at, at least.
const LOOK: Time = 100 * MS;

/// The samples recorded on a tape, by the number of their chunk.
pub type Chunks = BTreeMap<u32, Arc<[u8]>>;

/// A tape: a side of a cassette.
#[derive(Clone, Debug, PartialEq)]
pub struct Tape {
    /// The samples it had at first: 8 bits, one channel.
    image: Arc<[u8]>,
    rate: u32,
    /// The samples up to where it was last recorded.
    len: u32,
    /// The most samples it has room for.
    room: u32,
    recorded: Chunks,
    pub write_protected: bool,
}

impl Tape {
    /// A tape with nothing on it, `minutes` long.
    pub fn blank(minutes: u32) -> Tape {
        Tape::of(Vec::new(), RATE, minutes)
    }

    fn of(samples: Vec<u8>, rate: u32, minutes: u32) -> Tape {
        let len = samples.len() as u32;
        let room = (u64::from(minutes) * 60 * u64::from(rate)).min(1 << 31) as u32;
        Tape {
            image: samples.into(),
            rate,
            len,
            room: room.max(len),
            recorded: Chunks::new(),
            write_protected: false,
        }
    }

    /// The tape a WAV file holds, `minutes` long or as long as the sound.
    /// Its channels are mixed, and if it is quiet it is made louder.
    pub fn from_wav(bytes: &[u8], minutes: u32) -> Result<Tape, String> {
        let wav = Wav::parse(bytes)?;
        let samples = wav.samples()?;
        let peak = samples.iter().fold(0.0f32, |peak, s| peak.max(s.abs()));
        let gain = if peak < 0.5 { (0.5 / peak.max(0.001)).min(8.0) } else { 1.0 };
        let byte = |s: &f32| (f32::from(MIDDLE) + s * gain * 128.0).round().clamp(0.0, 255.0) as u8;
        Ok(Tape::of(samples.iter().map(byte).collect(), wav.rate, minutes))
    }

    /// The start of a WAV file of this tape; its samples come after.
    pub fn wav_header(&self) -> [u8; 44] {
        let mut out = [0; 44];
        let mut at = 0;
        let mut put = |bytes: &[u8]| {
            out[at..at + bytes.len()].copy_from_slice(bytes);
            at += bytes.len();
        };
        put(b"RIFF");
        put(&(36 + self.len + self.len % 2).to_le_bytes());
        put(b"WAVEfmt ");
        put(&16u32.to_le_bytes());
        put(&1u16.to_le_bytes()); // PCM
        put(&1u16.to_le_bytes()); // one channel
        put(&self.rate.to_le_bytes());
        put(&self.rate.to_le_bytes()); // bytes a second
        put(&1u16.to_le_bytes()); // bytes a sample
        put(&8u16.to_le_bytes()); // bits
        put(b"data");
        put(&self.len.to_le_bytes());
        out
    }

    /// All of it as a WAV file.
    pub fn to_wav(&self) -> Vec<u8> {
        let mut out = self.wav_header().to_vec();
        for n in 0..self.len.div_ceil(CHUNK as u32) {
            out.extend(&self.chunk(n)[..]);
        }
        out.truncate(44 + self.len as usize);
        // Chunks of a WAV file have an even length.
        if self.len % 2 == 1 {
            out.push(0);
        }
        out
    }

    /// What was recorded on it, given a WAV file that [`Tape::to_wav`] of
    /// this tape made then: its chunks and its length.
    pub fn recorded_in(&self, wav: &[u8]) -> Result<(Chunks, u32), String> {
        let wav = Wav::parse(wav)?;
        if (wav.format, wav.channels, wav.bits, wav.rate) != (1, 1, 8, self.rate) {
            return Err("it has another format".into());
        }
        let len = wav.data.len() as u32;
        if len > self.room || (len as usize) < self.image.len() {
            return Err("it has another length".into());
        }
        let first = self.at_first();
        let chunks = (0..).zip(wav.data.chunks(CHUNK)).filter_map(|(n, held)| {
            let mut chunk = [MIDDLE; CHUNK];
            chunk[..held.len()].copy_from_slice(held);
            (first.chunk(n) != chunk).then(|| (n, chunk.into()))
        });
        Ok((chunks.collect(), len))
    }

    /// The samples it had at first.
    pub fn image(&self) -> &Arc<[u8]> {
        &self.image
    }

    /// The tape as it was before anything was recorded.
    pub fn at_first(&self) -> Tape {
        Tape { recorded: Chunks::new(), len: self.image.len() as u32, ..self.clone() }
    }

    /// The chunks recorded since, and how many samples there are now.
    pub fn recorded(&self) -> (&Chunks, u32) {
        (&self.recorded, self.len)
    }

    /// Puts back what was recorded before.
    pub fn set_recorded(&mut self, recorded: Chunks, len: u32) {
        self.recorded = recorded;
        self.len = len.clamp(self.image.len() as u32, self.room);
    }

    /// How long the tape is, whether there is sound on it or not.
    pub fn minutes(&self) -> u32 {
        (self.room / self.rate).div_ceil(60)
    }

    /// Samples a second.
    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// How long the sound on it is.
    pub fn length(&self) -> Time {
        self.time_of(self.len)
    }

    /// The samples of chunk `n`; past the end there is no sound.
    pub fn chunk(&self, n: u32) -> [u8; CHUNK] {
        let mut out = [MIDDLE; CHUNK];
        if let Some(chunk) = self.recorded.get(&n) {
            out.copy_from_slice(chunk);
        } else {
            let start = (n as usize * CHUNK).min(self.image.len());
            let held = &self.image[start..(start + CHUNK).min(self.image.len())];
            out[..held.len()].copy_from_slice(held);
        }
        out
    }

    fn sample(&self, i: u32) -> u8 {
        match self.recorded.get(&(i / CHUNK as u32)) {
            Some(chunk) => chunk[i as usize % CHUNK],
            None => self.image.get(i as usize).copied().unwrap_or(MIDDLE),
        }
    }

    /// Records samples `from` up to `to`, all `value`.
    fn record(&mut self, mut from: u32, to: u32, value: u8) {
        let to = to.min(self.room);
        while from < to {
            let n = from / CHUNK as u32;
            let end = to.min((n + 1) * CHUNK as u32);
            if !self.recorded.contains_key(&n) {
                let chunk = self.chunk(n);
                self.recorded.insert(n, chunk.into());
            }
            let chunk = Arc::make_mut(self.recorded.get_mut(&n).expect("just put in"));
            chunk[(from - n * CHUNK as u32) as usize..(end - n * CHUNK as u32) as usize].fill(value);
            from = end;
            self.len = self.len.max(end);
        }
    }

    /// When on the tape sample `i` starts.
    fn time_of(&self, i: u32) -> Time {
        (u128::from(i) * u128::from(SEC)).div_ceil(u128::from(self.rate)) as Time
    }

    /// The sample at time `at` of the tape.
    fn sample_at(&self, at: Time) -> u32 {
        (u128::from(at) * u128::from(self.rate) / u128::from(SEC)).min(u128::from(self.room)) as u32
    }

    /// When after `from`, but before `until`, the sound next takes `out`
    /// to the other side than `high`.
    fn next_edge(&self, from: Time, until: Time, high: bool) -> Option<Time> {
        let line = f64::from(if high { MIDDLE - NOISE } else { MIDDLE + NOISE });
        let past = |v: f64| if high { v <= line } else { v >= line };
        let sample = |i: i64| f64::from(self.sample(i.max(0) as u32));
        // The sound goes in a straight line from the middle of one sample
        // to that of the next: from here on, in samples.
        let scale = f64::from(self.rate) / SEC as f64;
        let mut x = from as f64 * scale - 0.5;
        let mut i = x.floor() as i64;
        let mut before = sample(i) + (sample(i + 1) - sample(i)) * (x - i as f64);
        if past(before) {
            return Some(from);
        }
        let last = until as f64 * scale - 0.5;
        while x < last {
            i += 1;
            let v = sample(i);
            if past(v) {
                let at = x + (line - before) / (v - before) * (i as f64 - x);
                return Some((((at + 0.5) / scale) as Time).max(from + 1));
            }
            (x, before) = (i as f64, v);
        }
        None
    }
}

/// The parts of a WAV file.
struct Wav<'a> {
    format: u16,
    channels: u16,
    rate: u32,
    bits: u16,
    data: &'a [u8],
}

impl Wav<'_> {
    fn parse(bytes: &[u8]) -> Result<Wav<'_>, String> {
        if bytes.len() < 12 || !bytes.starts_with(b"RIFF") || &bytes[8..12] != b"WAVE" {
            return Err("it is not a WAV file".into());
        }
        let u16_at = |b: &[u8], i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
        let mut rest = &bytes[12..];
        let mut format = None;
        while rest.len() >= 8 {
            let size = u32::from_le_bytes(rest[4..8].try_into().expect("four bytes")) as usize;
            let body = &rest[8..rest.len().min(8 + size)];
            match &rest[..4] {
                b"fmt " if body.len() >= 16 => {
                    // An extensible format has the real one further on.
                    let tag = match u16_at(body, 0) {
                        0xfffe if body.len() >= 26 => u16_at(body, 24),
                        tag => tag,
                    };
                    let rate = u32::from_le_bytes(body[4..8].try_into().expect("four bytes"));
                    format = Some((tag, u16_at(body, 2), rate, u16_at(body, 14)));
                }
                b"data" => {
                    let (format, channels, rate, bits) = format.ok_or("the WAV file has no format")?;
                    if channels == 0 || !(4000..=192_000).contains(&rate) {
                        return Err(format!("{channels} channels at {rate} Hz are not supported"));
                    }
                    return Ok(Wav { format, channels, rate, bits, data: body });
                }
                _ => {}
            }
            rest = &rest[rest.len().min(8 + size + size % 2)..];
        }
        Err("the WAV file has no sound".into())
    }

    /// Its samples, -1 to 1, the channels mixed.
    fn samples(&self) -> Result<Vec<f32>, String> {
        let one: fn(&[u8]) -> f32 = match (self.format, self.bits) {
            (1, 8) => |b| (f32::from(b[0]) - 128.0) / 128.0,
            (1, 16) => |b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0,
            (1, 24) => |b| i32::from_le_bytes([0, b[0], b[1], b[2]]) as f32 / 2_147_483_648.0,
            (1, 32) => |b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32 / 2_147_483_648.0,
            (3, 32) => |b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            (1 | 3, bits) => return Err(format!("{bits}-bit WAV files are not supported")),
            _ => return Err("compressed WAV files are not supported".into()),
        };
        let bytes = usize::from(self.bits / 8);
        let frame = bytes * usize::from(self.channels);
        if self.data.len() / frame > 1 << 30 {
            return Err("the WAV file is too long".into());
        }
        let mix = |f: &[u8]| f.chunks_exact(bytes).map(one).sum::<f32>() / f32::from(self.channels);
        Ok(self.data.chunks_exact(frame).map(mix).collect())
    }
}

/// A deck's buttons.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Button {
    #[default]
    Stop,
    Play,
    Record,
}

/// What the user does to a deck.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Button(Button),
    /// Wind the tape to this time from its start.
    Wind(Time),
}

/// A cassette deck. See the module's documentation.
#[derive(Clone)]
pub struct Deck {
    tape: Option<Tape>,
    /// Whether `motor` has a say.
    remote: bool,
    button: Button,
    /// Pressed, but not yet seen by the simulation.
    pressed: Vec<Press>,
    /// Where the tape was at `since`, and whether it turns.
    at: Time,
    since: Time,
    turns: bool,
    /// What `in` is, and the sound of the sample being recorded so far:
    /// its average level (-1 to 1) times how long that was.
    level: f64,
    sum: f64,
    out: bool,
    /// The next time it asked to be woken.
    wake: Option<Time>,
}

const IN: usize = 0;
const MOTOR: usize = 1;
const OUT: usize = 2;

impl Deck {
    /// A deck with `tape` in it and `button` down. With `remote`, it turns
    /// only while its `motor` pin is high.
    pub fn new(tape: Option<Tape>, remote: bool, button: Button) -> Deck {
        Deck {
            tape,
            remote,
            button: Button::Stop,
            pressed: vec![Press::Button(button)],
            at: 0,
            since: 0,
            turns: false,
            level: -1.0,
            sum: 0.0,
            out: false,
            wake: None,
        }
    }

    pub fn tape(&self) -> Option<&Tape> {
        self.tape.as_ref()
    }

    pub fn tape_mut(&mut self) -> Option<&mut Tape> {
        self.tape.as_mut()
    }

    /// Puts `tape` in, wound to its start, or with `None` leaves the deck
    /// empty; the deck stops. Gives back the tape that was in. Wake the
    /// part afterwards.
    pub fn put(&mut self, tape: Option<Tape>) -> Option<Tape> {
        self.button = Button::Stop;
        self.pressed.clear();
        self.turns = false;
        self.at = 0;
        std::mem::replace(&mut self.tape, tape)
    }

    /// Does what the user asks. Wake the part afterwards.
    pub fn press(&mut self, press: Press) {
        self.pressed.push(press);
    }

    /// The button that is down.
    pub fn button(&self) -> Button {
        self.button
    }

    /// Whether the tape is turning.
    pub fn turns(&self) -> bool {
        self.turns
    }

    /// Where the tape is at `now`, as time from its start.
    pub fn position(&self, now: Time) -> Time {
        if self.turns { self.at + now.saturating_sub(self.since) } else { self.at }
    }

    /// Lets the tape turn until `now`, recording if it does.
    fn turn(&mut self, now: Time) {
        let to = self.position(now);
        let from = std::mem::replace(&mut self.at, to);
        self.since = now;
        let Some(tape) = &mut self.tape else { return };
        if !self.turns || self.button != Button::Record {
            return;
        }
        let (first, last) = (tape.sample_at(from), tape.sample_at(to));
        if first == last {
            self.sum += self.level * (to - from) as f64;
            return;
        }
        let period = SEC as f64 / f64::from(tape.rate);
        let value = |level: f64| (f64::from(MIDDLE) + level.clamp(-1.0, 1.0) * LOUD).round() as u8;
        self.sum += self.level * (tape.time_of(first + 1) - from) as f64;
        tape.record(first, first + 1, value(self.sum / period));
        tape.record(first + 1, last, value(self.level));
        self.sum = self.level * to.saturating_sub(tape.time_of(last)) as f64;
    }

    fn take_presses(&mut self) {
        for press in std::mem::take(&mut self.pressed) {
            match press {
                Press::Button(button) => {
                    let can = match (&self.tape, button) {
                        (_, Button::Stop) => true,
                        (None, _) => false,
                        (Some(tape), Button::Record) => !tape.write_protected,
                        (Some(_), Button::Play) => true,
                    };
                    self.button = if can { button } else { Button::Stop };
                }
                Press::Wind(to) => self.at = to.min(self.tape.as_ref().map_or(0, Tape::length)),
            }
        }
    }
}

impl Component for Deck {
    dls_core::snapshot_by_clone!();

    fn type_name(&self) -> &'static str {
        "cassette"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![PinSpec::input("in", 1), PinSpec::input("motor", 1), PinSpec::output("out", 1)]
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let now = ctx.now();
        self.turn(now);
        let pressed = !self.pressed.is_empty();
        self.take_presses();
        match ctx.input(IN).get(0) {
            Logic::One => self.level = 1.0,
            Logic::Zero => self.level = -1.0,
            _ => {}
        }

        // The end of the tape stops it: when playing, that of the sound.
        let end = self.tape.as_ref().map_or(0, |tape| match self.button {
            Button::Record => tape.time_of(tape.room),
            _ => tape.length(),
        });
        if self.button != Button::Stop && self.at >= end {
            self.at = end;
            self.button = Button::Stop;
        }
        let turned = self.turns;
        self.turns = self.button != Button::Stop && (!self.remote || ctx.input(MOTOR).get(0) == Logic::One);
        if let Some(tape) = &self.tape
            && self.turns
            && (!turned || pressed)
        {
            // As if the first sample had been like this from its start.
            self.sum = self.level * (self.at - tape.time_of(tape.sample_at(self.at)).min(self.at)) as f64;
        }

        let mut wake = None;
        match &self.tape {
            Some(tape) if self.turns && self.button == Button::Play => {
                let until = end.min(self.at + LOOK);
                let mut edge = tape.next_edge(self.at, until, self.out);
                if edge.is_some_and(|at| at <= self.at + SLACK) {
                    self.out = !self.out;
                    edge = tape.next_edge(self.at, until, self.out);
                }
                wake = Some(edge.unwrap_or(until).max(self.at + 1));
            }
            Some(_) if self.turns => wake = Some(end.min(self.at + LOOK)),
            _ => self.out = false,
        }
        ctx.drive(OUT, Value::bit(Logic::from(self.out && self.button == Button::Play)));
        // One wake-up at a time: those no longer needed still come.
        if let Some(at) = wake {
            let at = now + (at - self.at);
            if self.wake.is_none_or(|w| w <= now || at < w) {
                self.wake = Some(at);
                ctx.wake_after(at - now);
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
    use dls_core::US;

    fn deck(tape: Tape, remote: bool, button: Button) -> Bench {
        Bench::new(Deck::new(Some(tape), remote, button), &[])
    }

    fn press(b: &mut Bench, press: Press) {
        let id = b.sim.part("dut").unwrap();
        b.sim.component_mut(id).unwrap().downcast_mut::<Deck>().unwrap().press(press);
        b.sim.wake(id);
        b.run(US);
    }

    /// The times at which `out` changes, over `time` from now.
    fn edges(b: &mut Bench, time: Time) -> Vec<Time> {
        let (start, mut was, mut found) = (b.sim.now(), b.get("out"), Vec::new());
        while b.sim.now() < start + time {
            b.run(US);
            if b.get("out") != was {
                was = b.get("out");
                found.push(b.sim.now() - start);
            }
        }
        found
    }

    /// What is recorded plays back as it was, within a few microseconds,
    /// whatever its time between edges.
    #[test]
    fn a_recording_plays_back() {
        let mut b = deck(Tape::blank(1), false, Button::Record);
        let times = [1000, 313, 208, 417, 150, 209, 633, 100, 1200];
        for (i, t) in times.iter().enumerate() {
            b.run(t * US - US).set(&[("in", if i % 2 == 0 { "1" } else { "0" })]);
        }
        b.run(5 * MS);
        press(&mut b, Press::Wind(0));
        press(&mut b, Press::Button(Button::Play));
        let found = edges(&mut b, 9 * MS);
        assert_eq!(found.len(), times.len(), "{found:?}");
        for (pair, t) in found.windows(2).zip(&times[1..]) {
            let off = (pair[1] - pair[0]).abs_diff(t * US);
            assert!(off <= 8 * US, "{t} us came back {} us off", off / US);
        }
        b.run(20 * MS);
        assert_eq!(b.part::<Deck>().button(), Button::Stop, "at the end of what is on it");
    }

    #[test]
    fn a_remote_deck_turns_with_its_motor() {
        let mut b = deck(Tape::blank(1), true, Button::Record);
        b.run(10 * MS);
        assert_eq!(b.part::<Deck>().position(b.sim.now()), 0);
        b.set(&[("motor", "1")]).run(10 * MS).set(&[("motor", "0")]).run(30 * MS);
        let at = b.part::<Deck>().position(b.sim.now());
        assert!(at.abs_diff(10 * MS) < 3 * US, "{at}");
        assert_eq!(b.part::<Deck>().button(), Button::Record, "the button stays down");
    }

    #[test]
    fn a_recording_replaces_only_what_it_covers() {
        let mut tape = Tape::of(vec![200; 3 * CHUNK], RATE, 1);
        let image = tape.image().clone();
        tape.record(CHUNK as u32 - 2, CHUNK as u32 + 3, 7);
        assert_eq!(tape.recorded().0.keys().collect::<Vec<_>>(), [&0, &1]);
        assert_eq!(tape.sample(CHUNK as u32 - 3), 200);
        assert_eq!(tape.sample(CHUNK as u32 + 2), 7);
        assert_eq!(tape.sample(CHUNK as u32 + 3), 200);
        assert_eq!(tape.image(), &image);
        assert_eq!(tape.at_first(), Tape::of(vec![200; 3 * CHUNK], RATE, 1));
    }

    #[test]
    fn a_write_protected_tape_is_not_recorded_on() {
        let mut tape = Tape::blank(1);
        tape.write_protected = true;
        let mut b = deck(tape, false, Button::Record);
        b.run(10 * MS);
        assert_eq!(b.part::<Deck>().button(), Button::Stop);
        assert!(b.part::<Deck>().tape().unwrap().recorded().0.is_empty());
    }

    #[test]
    fn a_tape_goes_to_a_wav_file_and_back() {
        let mut tape = Tape::of(vec![100; CHUNK + 11], RATE, 1);
        tape.record(5, 9, 250);
        tape.record(CHUNK as u32 + 20, CHUNK as u32 + 32, 3);
        let wav = tape.to_wav();
        assert_eq!(wav.len() % 2, 0);
        let (chunks, len) = tape.at_first().recorded_in(&wav).unwrap();
        let mut again = tape.at_first();
        again.set_recorded(chunks, len);
        assert_eq!(again, tape);
        assert!(Tape::blank(1).at_first().recorded_in(&wav[..20]).is_err());
        assert_eq!(Tape::from_wav(&wav, 1).unwrap().len, tape.len);
    }

    /// A stereo file of 16 bits, quiet, with a chunk that says nothing of
    /// the sound.
    #[test]
    fn other_wav_files_are_tapes_too() {
        let mut wav = b"RIFF\0\0\0\0WAVELIST\x03\0\0\0abc\0fmt \x10\0\0\0\x01\0\x02\0".to_vec();
        wav.extend(44100u32.to_le_bytes());
        wav.extend([0, 0, 0, 0, 4, 0, 16, 0]);
        wav.extend(b"data\x08\0\0\0");
        for s in [8192i16, 0, -8192, -8192] {
            wav.extend(s.to_le_bytes());
        }
        let tape = Tape::from_wav(&wav, 1).unwrap();
        assert_eq!((tape.rate, &tape.image[..]), (44100, &[160, 64][..]));
        assert!(Tape::from_wav(b"RIFF", 1).is_err());
        wav[32] = 2; // a compressed format
        assert!(Tape::from_wav(&wav, 1).is_err());
    }
}
