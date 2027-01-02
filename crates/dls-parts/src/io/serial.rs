//! Asynchronous serial lines: a UART's frame timing, and a serial port
//! that joins a circuit to the host (a terminal window, or a TCP client).
//!
//! A frame is a start bit (0), 5 to 8 data bits least significant first,
//! an optional parity bit, and 1 or 2 stop bits (1); the line idles at 1.
//! The receiver finds the falling edge of the start bit and samples each
//! bit in its middle, as a UART clocked at 16 times the baud rate does.
//!
//! A serial port can find the baud rate out by itself, from the first
//! characters that arrive, and can send a text no faster than the circuit
//! takes it: see [`SerialPort::set_baud`] and [`SerialPort::send_text`].

use std::collections::VecDeque;

use dls_core::{Component, EvalContext, Logic, MS, PinSpec, SEC, Time, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Parity {
    None,
    Even,
    Odd,
    /// Always 1; not checked on receipt.
    Mark,
    /// Always 0; not checked on receipt.
    Space,
}

/// Baud rate and frame format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UartConfig {
    pub baud: u32,
    pub data_bits: u8,
    pub parity: Parity,
    pub stop_bits: u8,
}

impl UartConfig {
    /// A baud rate and a format like `8N1`, `7E1` or `8N2`.
    pub fn parse(baud: u32, format: &str) -> Result<UartConfig, String> {
        let bad = || {
            format!("format {format:?} is not like 8N1: data bits 5-8, parity N, E or O, stop bits 1 or 2")
        };
        let mut chars = format.trim().chars();
        let (Some(d), Some(p), Some(s), None) = (chars.next(), chars.next(), chars.next(), chars.next())
        else {
            return Err(bad());
        };
        let data_bits = d.to_digit(10).filter(|d| (5..=8).contains(d)).ok_or_else(bad)? as u8;
        let parity = match p.to_ascii_uppercase() {
            'N' => Parity::None,
            'E' => Parity::Even,
            'O' => Parity::Odd,
            _ => return Err(bad()),
        };
        let stop_bits = s.to_digit(10).filter(|s| (1..=2).contains(s)).ok_or_else(bad)? as u8;
        if baud == 0 || baud > 10_000_000 {
            return Err(format!("baud {baud} is not 1 to 10000000"));
        }
        Ok(UartConfig { baud, data_bits, parity, stop_bits })
    }

    /// 8N1 at `baud`.
    pub fn n81(baud: u32) -> UartConfig {
        UartConfig { baud, data_bits: 8, parity: Parity::None, stop_bits: 1 }
    }

    /// When bit `k` of a frame starting at `start` begins, `half` halves
    /// of a bit later (so `2k + 1` is its middle). Exact, so a long frame
    /// does not drift.
    fn at(&self, start: Time, half_bits: u64) -> Time {
        start + (half_bits as u128 * SEC as u128 / (2 * self.baud as u128)) as Time
    }

    fn parity_bit(&self, byte: u8) -> Option<bool> {
        let ones = (byte & ((1u16 << self.data_bits) - 1) as u8).count_ones() % 2 == 1;
        match self.parity {
            Parity::None => None,
            Parity::Even => Some(ones),
            Parity::Odd => Some(!ones),
            Parity::Mark => Some(true),
            Parity::Space => Some(false),
        }
    }

    /// The levels of a whole frame for `byte`.
    fn frame(&self, byte: u8) -> Vec<bool> {
        let mut bits = vec![false];
        bits.extend((0..self.data_bits).map(|i| byte >> i & 1 == 1));
        bits.extend(self.parity_bit(byte));
        bits.extend(std::iter::repeat_n(true, self.stop_bits as usize));
        bits
    }

    /// Bits a receiver samples: start, data, parity, one stop bit.
    fn sampled_bits(&self) -> u8 {
        2 + self.data_bits + (self.parity != Parity::None) as u8
    }
}

/// What went wrong with a received frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RxError {
    Parity,
    /// The stop bit was 0.
    Framing,
}

/// The receiving half of a UART.
#[derive(Clone, Debug)]
pub struct Receiver {
    config: UartConfig,
    /// The frame being taken in: its start time and the bits so far.
    frame: Option<(Time, Vec<bool>)>,
    last: Logic,
}

impl Receiver {
    pub fn new(config: UartConfig) -> Receiver {
        Receiver { config, frame: None, last: Logic::X }
    }

    /// Follows the line at `now`. Returns a finished byte (or error), and
    /// when to call again to sample the next bit.
    pub fn step(
        &mut self,
        line: Logic,
        now: Time,
        woken: bool,
    ) -> (Option<Result<u8, RxError>>, Option<Time>) {
        let fell = self.last == Logic::One && line == Logic::Zero;
        self.last = line;
        let Some((start, bits)) = &mut self.frame else {
            if fell {
                self.frame = Some((now, Vec::new()));
                return (None, Some(self.config.at(now, 1)));
            }
            return (None, None);
        };
        let next = self.config.at(*start, 2 * bits.len() as u64 + 1);
        if !woken || now < next {
            return (None, Some(next));
        }
        let high = line == Logic::One;
        if bits.is_empty() && high {
            // A glitch, not a start bit.
            self.frame = None;
            return (None, None);
        }
        bits.push(high);
        if bits.len() < self.config.sampled_bits() as usize {
            let next = self.config.at(*start, 2 * bits.len() as u64 + 1);
            return (None, Some(next));
        }
        let bits = std::mem::take(bits);
        self.frame = None;
        let data = &bits[1..=self.config.data_bits as usize];
        let byte = data.iter().rev().fold(0u8, |acc, &b| acc << 1 | b as u8);
        let result = if !bits[bits.len() - 1] {
            Err(RxError::Framing)
        } else if matches!(self.config.parity, Parity::Even | Parity::Odd)
            && self.config.parity_bit(byte).is_some_and(|p| p != bits[bits.len() - 2])
        {
            Err(RxError::Parity)
        } else {
            Ok(byte)
        };
        (Some(result), None)
    }
}

/// The sending half of a UART.
#[derive(Clone, Debug)]
pub struct Transmitter {
    config: UartConfig,
    /// The configuration from the next frame on.
    next_config: UartConfig,
    queue: VecDeque<u8>,
    /// The frame going out: its start, levels, and the next bit.
    frame: Option<(Time, Vec<bool>, usize)>,
}

impl Transmitter {
    pub fn new(config: UartConfig) -> Transmitter {
        Transmitter { config, next_config: config, queue: VecDeque::new(), frame: None }
    }

    /// Changes the configuration. A frame going out is finished as it
    /// began.
    pub fn configure(&mut self, config: UartConfig) {
        self.next_config = config;
    }

    pub fn push(&mut self, byte: u8) {
        self.queue.push_back(byte);
    }

    /// Bytes not yet sent, counting the one going out.
    pub fn pending(&self) -> usize {
        self.queue.len() + self.frame.is_some() as usize
    }

    /// Bytes waiting behind the one going out.
    pub fn queued(&self) -> usize {
        self.queue.len()
    }

    /// True while a frame is going out.
    pub fn busy(&self) -> bool {
        self.frame.is_some()
    }

    /// Drops everything, the frame going out included.
    pub fn clear(&mut self) {
        self.queue.clear();
        self.frame = None;
    }

    /// At `now`: the level to drive, if it changes, and when to call again.
    pub fn step(&mut self, now: Time) -> (Option<bool>, Option<Time>) {
        if self.frame.is_none() {
            self.config = self.next_config;
            let Some(byte) = self.queue.pop_front() else { return (None, None) };
            self.frame = Some((now, self.config.frame(byte), 0));
        }
        let (start, bits, next) = self.frame.as_mut().unwrap();
        let due = self.config.at(*start, 2 * *next as u64);
        if now < due {
            return (None, Some(due));
        }
        if *next == bits.len() {
            // The last stop bit is done: on to the next byte.
            self.frame = None;
            return self.step(now);
        }
        let level = bits[*next];
        *next += 1;
        (Some(level), Some(self.config.at(*start, 2 * *next as u64)))
    }
}

/// The usual baud rates.
pub const BAUDS: [u32; 10] = [300, 600, 1200, 2400, 4800, 9600, 19_200, 38_400, 57_600, 115_200];

/// How long the line idles before [`Finder`] takes what came as whole:
/// longer than a frame at the slowest of [`BAUDS`].
const QUIET: Time = 40 * MS;

/// The changes of the line that are enough to go by without waiting for
/// it to idle: at least four characters.
const ENOUGH: usize = 40;

/// Finds the baud rate of what arrives: keeps the changes of the line
/// until a rate explains them.
#[derive(Clone, Debug, Default)]
struct Finder {
    /// When the line changed, and to what, from the fall of a start bit.
    edges: Vec<(Time, bool)>,
    last: Option<bool>,
}

impl Finder {
    /// Follows the line at `now`. True once there is enough to go by; and
    /// when to call again.
    fn step(&mut self, line: Logic, now: Time) -> (bool, Option<Time>) {
        let high = line == Logic::One;
        if self.last.replace(high).is_some_and(|last| last != high) && !(high && self.edges.is_empty()) {
            self.edges.push((now, high));
        }
        let Some(&(at, _)) = self.edges.last() else { return (false, None) };
        if high && self.edges.len() == 2 {
            // One pulse, such as 0x00 or 0xFF makes: at several rates that
            // is a character, so the next one has to tell.
            return (false, None);
        }
        let quiet = at + QUIET;
        let enough = self.edges.len() >= ENOUGH || (high && now >= quiet);
        (enough, (!enough).then_some(quiet))
    }

    /// Takes what came so far, and gives a receiver at the rate that
    /// explains it, with what it received.
    fn find(&mut self, config: UartConfig, now: Time) -> Option<Replay> {
        let edges = std::mem::take(&mut self.edges);
        // Of rates that all explain it, the slowest: at a multiple of the
        // right one, each bit looks like several. After an error the
        // first change may be in the middle of a frame, so with much to go
        // by, try from later ones too.
        let falls = edges.iter().enumerate().filter(|(_, e)| !e.1).map(|(i, _)| i);
        let falls = falls.take(if edges.len() < ENOUGH { 1 } else { 10 });
        // A chip's bits are exact. A program that makes them itself is a
        // little off.
        let tries = falls.flat_map(|from| [0.05, 0.3].map(|most| (from, most)));
        tries.into_iter().find_map(|(from, most)| {
            BAUDS.iter().find_map(|&baud| {
                let replay = Replay::new(UartConfig { baud, ..config }, &edges[from..], now);
                (replay.off < most && replay.errors == 0 && !replay.received.is_empty()).then_some(replay)
            })
        })
    }
}

/// A receiver after the changes of a line, as if it had been there.
struct Replay {
    rx: Receiver,
    received: Vec<u8>,
    errors: u64,
    /// How far from the start of a bit a change was, at most, in bits.
    off: f64,
    wake: Option<Time>,
}

impl Replay {
    fn new(config: UartConfig, edges: &[(Time, bool)], now: Time) -> Replay {
        let rx = Receiver { last: Logic::One, ..Receiver::new(config) };
        let mut replay = Replay { rx, received: Vec::new(), errors: 0, off: 0.0, wake: None };
        for &(at, high) in edges {
            replay.run_to(at);
            if let Some((start, _)) = replay.rx.frame {
                let bits = (at - start) as f64 * config.baud as f64 / SEC as f64;
                let off = if bits > 0.8 { (bits - bits.round()).abs() } else { 1.0 };
                replay.off = replay.off.max(off);
            }
            replay.step(if high { Logic::One } else { Logic::Zero }, at, false);
        }
        replay.run_to(now + 1);
        replay
    }

    /// Samples the bits due before `until`.
    fn run_to(&mut self, until: Time) {
        while let Some(at) = self.wake.filter(|&at| at < until) {
            self.wake = None;
            self.step(self.rx.last, at, true);
        }
    }

    fn step(&mut self, line: Logic, now: Time, woken: bool) {
        let (byte, wake) = self.rx.step(line, now, woken);
        match byte {
            Some(Ok(b)) => self.received.push(b),
            Some(Err(_)) => self.errors += 1,
            None => {}
        }
        self.wake = wake;
    }
}

/// How long [`SerialPort::send_text`] waits for the circuit to send a
/// character back.
const ECHO: Time = SEC;

/// After this many characters in a row that did not come back, the circuit
/// is taken not to echo.
const NO_ECHO: u32 = 3;

/// What a circuit that does not echo is given for a character, and for a
/// line.
const CHARACTER: Time = 20 * MS;
const LINE: Time = 500 * MS;

/// How long a circuit is quiet after a prompt, at least, and at least two
/// characters' time: more than between two that it prints.
const PAUSE: Time = 20 * MS;

/// After this long without a character, a line that was begun is a prompt,
/// though not one seen before.
const NEW_PROMPT: Time = 2 * SEC;

/// How long a circuit that shows prompts may be quiet at the start of a
/// line, as while it reads a disk, before it is taken to want a line
/// without having shown one.
const BUSY: Time = 15 * SEC;

/// Characters of a line kept to know a prompt by.
const PROMPT: usize = 80;

/// What the text waits for.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Waiting {
    #[default]
    Nothing,
    /// That this character comes back, or this time.
    Echo(u8, Time),
    /// The end of what the circuit sends for a control character.
    Pause,
    /// That the circuit is done with the last line, and wants the next.
    Prompt,
}

/// Text to send a character at a time, each once the circuit has sent the
/// one before back, and each line once it asks for one.
#[derive(Clone, Debug, Default)]
struct Text {
    left: VecDeque<u8>,
    waiting: Waiting,
    /// How many in a row did not come back.
    missed: u32,
    /// What the circuit has sent since the last line end, and when it sent
    /// something last.
    line: Vec<u8>,
    heard: Time,
    /// How long it is quiet when it is done.
    pause: Time,
    /// Something was typed since the last line end.
    typed: bool,
    /// The first character typed on this line, until it comes back, and the
    /// prompt it was typed at.
    first: Option<(u8, Vec<u8>)>,
    /// The prompts lines were typed at, as [`prompt`] has them, the latest
    /// last.
    prompts: Vec<Vec<u8>>,
    /// When the port will be woken to go on.
    alarm: Option<Time>,
}

/// Prompts kept.
const PROMPTS: usize = 16;

/// True if a circuit sends `byte` back for `sent`. Some have only capitals,
/// and some answer Enter with a line feed.
fn is_echo(byte: u8, sent: u8) -> bool {
    byte.eq_ignore_ascii_case(&sent) || (sent == b'\r' && byte == b'\n')
}

/// True if `byte` may be the start of what a circuit shows for the control
/// character `sent`: spaces for a tab, `^Z` for Ctrl-Z.
fn is_shown(byte: u8, sent: u8) -> bool {
    sent < 0x20 && sent != b'\r' && matches!(byte, b' ' | b'^')
}

/// `line` with each run of digits and spaces as one `0`, so that a prompt
/// with a line number in it is always the same.
fn prompt(line: &[u8]) -> Vec<u8> {
    let mut out: Vec<u8> =
        line.iter().map(|&b| if b == b' ' || b.is_ascii_digit() { b'0' } else { b }).collect();
    out.dedup_by(|a, b| (*a, *b) == (b'0', b'0'));
    out
}

impl Text {
    fn add(&mut self, text: &[u8]) {
        // Whoever adds text to none has seen that the circuit is ready.
        if self.left.is_empty() && self.waiting == Waiting::Prompt {
            self.waiting = Waiting::Nothing;
        }
        self.left.extend(text);
    }

    fn stop(&mut self) {
        self.left.clear();
        (self.waiting, self.missed) = (Waiting::Nothing, 0);
    }

    /// `byte` goes to the circuit, from the text or from someone typing.
    fn typed(&mut self, byte: u8) {
        if !self.typed {
            self.typed = true;
            self.first = Some((byte & 0x7f, prompt(&self.line)));
        }
    }

    /// The circuit sent `byte`, at `baud`.
    fn heard(&mut self, byte: u8, now: Time, baud: u32) {
        let byte = byte & 0x7f;
        if let Waiting::Echo(sent, _) = self.waiting {
            let sent = sent & 0x7f;
            let shown = is_shown(byte, sent);
            if shown || is_echo(byte, sent) {
                self.waiting = match sent {
                    b'\r' | b'\n' => Waiting::Prompt,
                    _ if shown => Waiting::Pause,
                    _ => Waiting::Nothing,
                };
                self.missed = 0;
            }
        }
        if let Some((_, prompt)) =
            self.first.take_if(|(sent, _)| is_echo(byte, *sent) || is_shown(byte, *sent))
        {
            self.prompts.retain(|p| *p != prompt);
            self.prompts.push(prompt);
            if self.prompts.len() > PROMPTS {
                self.prompts.remove(0);
            }
        }
        self.heard = now;
        self.pause = PAUSE.max(20 * SEC / baud as Time);
        match byte {
            b'\r' | b'\n' => {
                self.line.clear();
                (self.typed, self.first) = (false, None);
            }
            0x08 | 0x7f => _ = self.line.pop(),
            0x20.. if self.line.len() < PROMPT => self.line.push(byte),
            _ => {}
        }
    }

    /// When to go on, if the circuit sends nothing more.
    fn due(&self) -> Time {
        match self.waiting {
            Waiting::Nothing => 0,
            Waiting::Echo(_, until) => until,
            Waiting::Pause => self.heard + self.pause,
            // It answers Enter, but has not sent back what was typed.
            Waiting::Prompt if self.prompts.is_empty() => self.heard + LINE,
            Waiting::Prompt => {
                let prompt = prompt(&self.line);
                let known = self.prompts.contains(&prompt);
                let quiet = match (self.line.is_empty(), known) {
                    // At the start of a line, a circuit is ready if it
                    // was the last time, with no prompt shown.
                    (true, _) if self.prompts.last() == Some(&prompt) => self.pause,
                    (true, false) => BUSY,
                    (false, true) => self.pause,
                    (true, true) | (false, false) => NEW_PROMPT,
                };
                self.heard + quiet
            }
        }
    }

    /// The character to send at `now`, if it is time for one.
    fn step(&mut self, now: Time) -> Option<u8> {
        if now < self.due() {
            return None;
        }
        if let Waiting::Echo(..) = self.waiting {
            self.missed += 1;
            self.waiting = Waiting::Nothing;
        }
        let byte = self.left.pop_front()?;
        self.typed(byte);
        let wait = match (self.missed < NO_ECHO, byte) {
            (true, _) => ECHO,
            (false, b'\r' | b'\n') => LINE,
            (false, _) => CHARACTER,
        };
        self.waiting = Waiting::Echo(byte, now + wait);
        Some(byte)
    }

    /// When to wake the port, `now` being the time and `next` when it is
    /// woken for something else. Of the wakes asked for at once only the
    /// first is sure to come, so this is asked for only if it is that.
    fn wake(&mut self, now: Time, next: Option<Time>) -> Option<Time> {
        if self.waiting == Waiting::Nothing || (self.left.is_empty() && self.waiting == Waiting::Prompt) {
            return None;
        }
        let due = self.due();
        let asked = self.alarm.is_some_and(|at| at > now && at <= due);
        if asked || next.is_some_and(|at| at <= due) {
            return None;
        }
        self.alarm = Some(due);
        self.alarm
    }
}

/// The color of a text screen's characters, as 0xRRGGBB, by its name:
/// those of the phosphors old monitors had.
pub fn phosphor(name: &str) -> Option<u32> {
    match name {
        "green" => Some(0x33ff66),
        "amber" => Some(0xffb000),
        "white" => Some(0xe8e8e8),
        _ => None,
    }
}

/// Bytes kept for the host before the oldest are dropped.
const HOST_BUFFER: usize = 1 << 16;

/// The host end of a serial line: what the circuit sends on `rx` is kept
/// for the host, and what the host sends goes out on `tx`.
#[derive(Clone)]
pub struct SerialPort {
    config: UartConfig,
    /// Goes by the baud rate of what arrives.
    auto: bool,
    /// Looking for that rate, until it is found.
    finder: Option<Finder>,
    text: Text,
    rx: Receiver,
    tx: Transmitter,
    received: VecDeque<u8>,
    errors: u64,
    level: Option<bool>,
    /// What the host's terminal shows the text in, on black; `None` for
    /// its own colors.
    color: Option<u32>,
}

const RX: usize = 0;
const TX: usize = 1;

impl SerialPort {
    pub fn new(config: UartConfig) -> SerialPort {
        SerialPort {
            config,
            auto: false,
            finder: None,
            text: Text::default(),
            rx: Receiver::new(config),
            tx: Transmitter::new(config),
            received: VecDeque::new(),
            errors: 0,
            level: None,
            color: None,
        }
    }

    /// The color the host's terminal shows the text in, on black, as
    /// 0xRRGGBB. `None` leaves it to the terminal.
    pub fn color(&self) -> Option<u32> {
        self.color
    }

    /// Sets [`SerialPort::color`].
    pub fn set_color(&mut self, color: Option<u32>) {
        self.color = color;
    }

    /// The baud rate in use (with [`SerialPort::is_auto`], the one found
    /// last) and the frame format.
    pub fn config(&self) -> UartConfig {
        self.config
    }

    /// Sets the baud rate, for both ways. `None` goes by what arrives: the
    /// one of [`BAUDS`] that fits the first characters, and again when one
    /// comes that does not fit.
    pub fn set_baud(&mut self, baud: Option<u32>) {
        if let Some(baud) = baud {
            self.config.baud = baud.max(1);
        }
        self.auto = baud.is_none();
        // The next change of the line may be the start of a character.
        let last = self.rx.last;
        self.finder = self.auto.then(|| Finder { last: Some(last == Logic::One), ..Finder::default() });
        self.rx = Receiver { last, ..Receiver::new(self.config) };
        self.tx.configure(self.config);
    }

    /// True if the port goes by the baud rate of what arrives.
    pub fn is_auto(&self) -> bool {
        self.auto
    }

    /// True while [`SerialPort::is_auto`] has not found the rate.
    pub fn is_searching(&self) -> bool {
        self.finder.is_some()
    }

    /// Queues text for the circuit, sent as fast as the circuit takes it:
    /// each character once the one before has come back, as a machine's
    /// monitor or BASIC sends back what is typed. That gives it the time
    /// it needs. After a line, the text waits until the circuit is quiet at
    /// a prompt, as one may lose what comes while it prints or reads a
    /// disk. For a circuit that sends
    /// nothing back, there is a pause after each character, and a longer
    /// one after each line. Call [`dls_core::Simulator::wake`] for the
    /// part after.
    pub fn send_text(&mut self, text: &[u8]) {
        self.text.add(text);
    }

    /// Characters of [`SerialPort::send_text`] not yet sent.
    pub fn text_left(&self) -> usize {
        self.text.left.len()
    }

    /// Drops the rest of the text.
    pub fn stop_text(&mut self) {
        self.text.stop();
    }

    fn receive(&mut self, byte: u8, now: Time) {
        self.text.heard(byte, now, self.config.baud);
        if self.received.len() >= HOST_BUFFER {
            self.received.pop_front();
        }
        self.received.push_back(byte);
    }

    /// Follows the line at `now`, and says when to call again.
    fn follow(&mut self, line: Logic, now: Time, woken: bool) -> Option<Time> {
        if let Some(finder) = &mut self.finder {
            self.rx.last = line;
            let (enough, wake) = finder.step(line, now);
            if !enough {
                return wake;
            }
            let Some(replay) = finder.find(self.config, now) else {
                // Nothing usual: it counts as an error, and the next
                // characters may tell.
                self.errors += 1;
                return None;
            };
            self.finder = None;
            self.config = replay.rx.config;
            self.tx.configure(self.config);
            self.rx = replay.rx;
            for byte in replay.received {
                self.receive(byte, now);
            }
            return replay.wake;
        }
        let (byte, wake) = self.rx.step(line, now, woken);
        match byte {
            Some(Ok(b)) => self.receive(b, now),
            Some(Err(_)) => {
                self.errors += 1;
                if self.auto {
                    self.finder = Some(Finder { last: Some(line == Logic::One), ..Finder::default() });
                }
            }
            None => {}
        }
        wake
    }

    /// Queues bytes to send to the circuit. Call
    /// [`dls_core::Simulator::wake`] for the part after.
    pub fn send(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.text.typed(b);
            self.tx.push(b);
        }
    }

    /// Bytes waiting to go to the circuit.
    pub fn sending(&self) -> usize {
        self.tx.pending()
    }

    /// Takes the bytes the circuit has sent.
    pub fn take_received(&mut self) -> Vec<u8> {
        self.received.drain(..).collect()
    }

    /// Frames received with a parity or framing error.
    pub fn errors(&self) -> u64 {
        self.errors
    }
}

impl Component for SerialPort {
    dls_core::snapshot_by_clone!();

    fn type_name(&self) -> &'static str {
        "serial"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![PinSpec::input("rx", 1), PinSpec::output("tx", 1)]
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        ctx.drive(TX, Value::from_u64(1, 1));
        self.level = Some(true);
        self.follow(ctx.input(RX).get(0), ctx.now(), false);
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let now = ctx.now();
        let woken = ctx.is_wakeup();
        let mut wakes = Vec::from_iter(self.follow(ctx.input(RX).get(0), now, woken));
        if let Some(byte) = self.text.step(now) {
            self.tx.push(byte);
        }
        let (level, wake) = self.tx.step(now);
        wakes.extend(wake);
        if let Some(level) = level
            && self.level != Some(level)
        {
            self.level = Some(level);
            ctx.drive(TX, Value::from_u64(1, level as u64));
        }
        wakes.retain(|&t| t > now);
        wakes.extend(self.text.wake(now, wakes.iter().min().copied()));
        for t in wakes {
            if t > now {
                ctx.wake_after(t - now);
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
    use dls_core::{Circuit, NullObserver, Simulator, US};

    /// Two serial ports wired in a loop: each one's `tx` to the other's
    /// `rx`.
    fn pair(a: UartConfig, b: UartConfig) -> Simulator {
        let mut c = Circuit::new("pair");
        let ab = c.add_net("ab", 1).unwrap();
        let ba = c.add_net("ba", 1).unwrap();
        c.add_part("a", Box::new(SerialPort::new(a)), &[("tx", ab), ("rx", ba)]).unwrap();
        c.add_part("b", Box::new(SerialPort::new(b)), &[("tx", ba), ("rx", ab)]).unwrap();
        let mut sim = Simulator::new(c);
        sim.run_for(US, &mut NullObserver).unwrap();
        sim
    }

    fn port<'a>(sim: &'a mut Simulator, name: &str) -> &'a mut SerialPort {
        let id = sim.part(name).unwrap();
        sim.component_mut(id).unwrap().downcast_mut().unwrap()
    }

    fn send(sim: &mut Simulator, name: &str, bytes: &[u8]) {
        port(sim, name).send(bytes);
        let id = sim.part(name).unwrap();
        sim.wake(id);
    }

    #[test]
    fn parses_formats() {
        let c = UartConfig::parse(9600, "7E2").unwrap();
        assert_eq!((c.data_bits, c.parity, c.stop_bits), (7, Parity::Even, 2));
        assert!(UartConfig::parse(9600, "9N1").is_err());
        assert!(UartConfig::parse(9600, "8X1").is_err());
        assert!(UartConfig::parse(0, "8N1").is_err());
    }

    /// Sends `text` from a port at `baud` to one that goes by what
    /// arrives, and gives what that made of it.
    fn found(baud: u32, text: &[u8]) -> (u32, Vec<u8>, u64) {
        found_from(UartConfig::n81(baud), text)
    }

    fn found_from(from: UartConfig, text: &[u8]) -> (u32, Vec<u8>, u64) {
        let baud = from.baud;
        let mut sim = pair(from, UartConfig::n81(9600));
        port(&mut sim, "b").set_baud(None);
        send(&mut sim, "a", text);
        sim.run_for(SEC / 1000 * 60 + SEC / baud as u64 * 10 * text.len() as u64, &mut NullObserver).unwrap();
        let b = port(&mut sim, "b");
        assert!(!b.is_searching(), "{baud} {text:?}");
        (b.config().baud, b.take_received(), b.errors())
    }

    #[test]
    fn a_port_finds_the_baud_rate() {
        for baud in BAUDS {
            for text in
                [&b"\r"[..], b" ", b"\x0c", b"U", b"\r\n**** BEN EATER 6502 BASIC ****\r\n\r\nREADY.\r\n"]
            {
                assert_eq!(found(baud, text), (baud, text.to_vec(), 0), "{baud}");
            }
        }
        // From a program that takes 3% too long over each bit.
        let (baud, received, _) = found_from(UartConfig::n81(9320), b"Ready\r");
        assert_eq!((baud, received), (9600, b"Ready\r".to_vec()));
        // Any character of text on its own.
        for byte in 1..0x7f {
            assert_eq!(found(19_200, &[byte]), (19_200, vec![byte], 0));
        }
        // One that is a single pulse waits for the next.
        for byte in [0x00, 0x80, 0xf0, 0xff] {
            assert_eq!(found(19_200, &[byte, b'A']), (19_200, vec![byte, b'A'], 0));
        }
    }

    #[test]
    fn a_port_finds_a_baud_rate_that_changes_and_answers_at_it() {
        let mut sim = pair(UartConfig::n81(19_200), UartConfig::n81(9600));
        port(&mut sim, "b").set_baud(None);
        send(&mut sim, "a", b"first");
        sim.run_for(60 * MS, &mut NullObserver).unwrap();
        assert_eq!(port(&mut sim, "b").take_received(), b"first");
        send(&mut sim, "b", b"yes");
        sim.run_for(60 * MS, &mut NullObserver).unwrap();
        assert_eq!(port(&mut sim, "a").take_received(), b"yes");
        port(&mut sim, "a").set_baud(Some(2400));
        send(&mut sim, "a", b"something else, and then more of it, at the new rate");
        sim.run_for(400 * MS, &mut NullObserver).unwrap();
        let b = port(&mut sim, "b");
        assert_eq!(b.config().baud, 2400);
        assert!(b.take_received().ends_with(b"at the new rate"));
    }

    /// A machine that takes a while over each line, as a BASIC does, and
    /// loses what comes meanwhile but for one character.
    #[test]
    fn text_waits_for_the_circuit() {
        for echo in [true, false] {
            let mut sim = pair(UartConfig::n81(9600), UartConfig::n81(9600));
            let text = b"10 print\r20 goto 10\r";
            port(&mut sim, "a").send_text(text);
            let id = sim.part("a").unwrap();
            sim.wake(id);
            let (mut got, mut held, mut busy) = (Vec::new(), VecDeque::new(), 0);
            for ms in 0..8000 {
                sim.run_for(MS, &mut NullObserver).unwrap();
                held.extend(port(&mut sim, "b").take_received());
                assert!(held.len() <= 1, "more came than the machine takes");
                if ms < busy {
                    continue;
                }
                if let Some(byte) = held.pop_front() {
                    got.push(byte);
                    if echo {
                        send(&mut sim, "b", &[byte.to_ascii_uppercase()]);
                    }
                    busy = ms + if byte == b'\r' { 400 } else { 3 };
                }
            }
            assert_eq!(got, text, "echo {echo}");
            assert_eq!(port(&mut sim, "a").text_left(), 0);
        }
    }

    /// Runs a machine at the other end of `text`, sent to it by `a`, that
    /// takes in a line, showing it as it comes, does as `answer` says for
    /// it, which is to wait or to print, and prints the prompt for the
    /// next. It loses what comes meanwhile. Returns the lines it had and
    /// how many milliseconds it took for them.
    fn at_prompts(text: &[u8], answer: impl Fn(&[u8]) -> Vec<Answer>) -> (Vec<String>, u64) {
        let mut sim = pair(UartConfig::n81(9600), UartConfig::n81(9600));
        send(&mut sim, "b", b"Ready\r\nA>");
        sim.run_for(50 * MS, &mut NullObserver).unwrap();
        port(&mut sim, "a").send_text(text);
        let id = sim.part("a").unwrap();
        sim.wake(id);
        let (mut lines, mut line, mut doing) = (Vec::new(), Vec::new(), VecDeque::new());
        let (mut busy, mut last) = (0, 0);
        for ms in 0..60_000 {
            sim.run_for(MS, &mut NullObserver).unwrap();
            let got = port(&mut sim, "b").take_received();
            if ms < busy || port(&mut sim, "b").sending() > 0 {
                continue;
            }
            match doing.pop_front() {
                Some(Answer::Wait(time)) => busy = ms + time,
                Some(Answer::Print(text)) => send(&mut sim, "b", text.as_bytes()),
                None => {
                    for byte in got {
                        match byte {
                            b'\r' => {
                                send(&mut sim, "b", b"\r\n");
                                doing.extend(answer(&line));
                                lines.push(String::from_utf8(std::mem::take(&mut line)).unwrap());
                                last = ms;
                            }
                            b'\t' => send(&mut sim, "b", b"     "),
                            0x1a => send(&mut sim, "b", b"^Z"),
                            _ => send(&mut sim, "b", &[byte]),
                        }
                        if byte != b'\r' {
                            line.push(byte);
                        }
                    }
                }
            }
        }
        assert_eq!(port(&mut sim, "a").text_left(), 0);
        (lines, last)
    }

    enum Answer {
        Wait(u64),
        Print(&'static str),
    }

    /// As CP/M, a machine loses what comes while it prints or reads a disk:
    /// the text waits for its prompt, also over long silences. What it
    /// prints has the letters in it that come next.
    #[test]
    fn text_waits_for_the_prompt() {
        let text = b"DIR\rASM\tT\rDIR\r\x1a\rEND\r";
        let (lines, took) = at_prompts(text, |line| {
            let listing = Answer::Print("A: DUMP ASM : DIR ASM\r\nA: END COM\r\n");
            match line {
                b"DIR" => vec![Answer::Wait(300), listing, Answer::Print("A>")],
                b"ASM\tT" => vec![
                    Answer::Print("ASSEMBLER\r\n"),
                    Answer::Wait(10_000),
                    Answer::Print("END\r\n"),
                    Answer::Wait(500),
                    Answer::Print("\r\nA>"),
                ],
                _ => vec![Answer::Print("A>")],
            }
        });
        assert_eq!(lines, ["DIR", "ASM\tT", "DIR", "\x1a", "END"]);
        assert!(took < 12_000, "{took} ms: it knows the prompt");
    }

    /// A prompt not seen before takes a moment, and one that differs only
    /// in its line number is known.
    #[test]
    fn text_learns_new_prompts() {
        let count = std::cell::Cell::new(0);
        let prompts = ["    1:  ", "    2:  ", "   10:  ", "  123:  "];
        let (lines, took) = at_prompts(b"I\rone\rtwo\rten\rlast\r", |_| {
            let n = count.replace(count.get() + 1);
            vec![Answer::Wait(50), Answer::Print(prompts[n.min(3)])]
        });
        assert_eq!(lines, ["I", "one", "two", "ten", "last"]);
        assert!((2_000..3_000).contains(&took), "{took} ms: only the first is new");
    }

    /// Text can begin in the middle of a line, and where a machine shows no
    /// prompt, as most BASICs, no line waits for one.
    #[test]
    fn text_without_prompts_does_not_wait() {
        let mut sim = pair(UartConfig::n81(9600), UartConfig::n81(9600));
        send(&mut sim, "a", b"10 PRINT ");
        let id = sim.part("a").unwrap();
        for ms in 0..1000 {
            sim.run_for(MS, &mut NullObserver).unwrap();
            let got = port(&mut sim, "b").take_received();
            send(&mut sim, "b", &got);
            if ms == 50 {
                port(&mut sim, "a").send_text(b"1\r20 PRINT 2\r30 END\r");
                sim.wake(id);
            }
        }
        assert_eq!(port(&mut sim, "a").take_received(), b"10 PRINT 1\r20 PRINT 2\r30 END\r");
    }

    /// A machine that answers Enter, but shows nothing of what is typed.
    #[test]
    fn text_goes_on_without_an_echo() {
        let mut sim = pair(UartConfig::n81(9600), UartConfig::n81(9600));
        port(&mut sim, "a").send_text(b"ab\rcd\ref\r");
        let id = sim.part("a").unwrap();
        sim.wake(id);
        let mut got = Vec::new();
        for _ in 0..12_000 {
            sim.run_for(MS, &mut NullObserver).unwrap();
            let new = port(&mut sim, "b").take_received();
            if new.contains(&b'\r') {
                send(&mut sim, "b", b"\r\n");
            }
            got.extend(new);
        }
        assert_eq!(got, b"ab\rcd\ref\r");
    }

    #[test]
    fn a_frame_has_start_data_and_stop_bits() {
        let c = UartConfig::parse(9600, "8E1").unwrap();
        // 0x41: two ones, so even parity adds a 0.
        let bits: String = c.frame(0x41).iter().map(|&b| if b { '1' } else { '0' }).collect();
        assert_eq!(bits, "0_10000010_0_1".replace('_', ""));
    }

    #[test]
    fn bytes_cross_a_line_both_ways() {
        let mut sim = pair(UartConfig::n81(115_200), UartConfig::n81(115_200));
        send(&mut sim, "a", b"Hello");
        send(&mut sim, "b", b"world");
        // Ten bits a byte: 5 bytes take about 434 us.
        sim.run_for(500 * US, &mut NullObserver).unwrap();
        assert_eq!(port(&mut sim, "b").take_received(), b"Hello");
        assert_eq!(port(&mut sim, "a").take_received(), b"world");
        assert_eq!(port(&mut sim, "a").sending(), 0);
        assert_eq!(port(&mut sim, "b").errors(), 0);
    }

    #[test]
    fn a_small_baud_mismatch_still_works_a_large_one_does_not() {
        // 2% slow: within what a UART tolerates.
        let mut sim = pair(UartConfig::n81(9600), UartConfig::n81(9408));
        send(&mut sim, "a", b"OK?");
        sim.run_for(5_000 * US, &mut NullObserver).unwrap();
        assert_eq!(port(&mut sim, "b").take_received(), b"OK?");
        // Twice the speed: garbage, framing errors.
        let mut sim = pair(UartConfig::n81(9600), UartConfig::n81(19200));
        send(&mut sim, "a", &[0x00, 0x00]);
        sim.run_for(5_000 * US, &mut NullObserver).unwrap();
        let b = port(&mut sim, "b");
        assert!(b.errors() > 0, "received {:?}", b.take_received());
    }

    #[test]
    fn parity_errors_are_counted() {
        let mut sim = pair(UartConfig::parse(9600, "8O1").unwrap(), UartConfig::parse(9600, "8E1").unwrap());
        send(&mut sim, "a", b"x");
        sim.run_for(2_000 * US, &mut NullObserver).unwrap();
        let b = port(&mut sim, "b");
        assert_eq!(b.errors(), 1);
        assert!(b.take_received().is_empty());
    }
}
