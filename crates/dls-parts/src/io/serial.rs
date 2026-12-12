//! Asynchronous serial lines: a UART's frame timing, and a serial port
//! that joins a circuit to the host (a terminal window, or a TCP client).
//!
//! A frame is a start bit (0), 5 to 8 data bits least significant first,
//! an optional parity bit, and 1 or 2 stop bits (1); the line idles at 1.
//! The receiver finds the falling edge of the start bit and samples each
//! bit in its middle, as a UART clocked at 16 times the baud rate does.

use std::collections::VecDeque;

use dls_core::{Component, EvalContext, Logic, PinSpec, SEC, Time, Value};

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
    queue: VecDeque<u8>,
    /// The frame going out: its start, levels, and the next bit.
    frame: Option<(Time, Vec<bool>, usize)>,
}

impl Transmitter {
    pub fn new(config: UartConfig) -> Transmitter {
        Transmitter { config, queue: VecDeque::new(), frame: None }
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

/// Bytes kept for the host before the oldest are dropped.
const HOST_BUFFER: usize = 1 << 16;

/// The host end of a serial line: what the circuit sends on `rx` is kept
/// for the host, and what the host sends goes out on `tx`.
#[derive(Clone)]
pub struct SerialPort {
    config: UartConfig,
    rx: Receiver,
    tx: Transmitter,
    received: VecDeque<u8>,
    errors: u64,
    level: Option<bool>,
}

const RX: usize = 0;
const TX: usize = 1;

impl SerialPort {
    pub fn new(config: UartConfig) -> SerialPort {
        SerialPort {
            config,
            rx: Receiver::new(config),
            tx: Transmitter::new(config),
            received: VecDeque::new(),
            errors: 0,
            level: None,
        }
    }

    pub fn config(&self) -> UartConfig {
        self.config
    }

    /// Queues bytes to send to the circuit. Call
    /// [`dls_core::Simulator::wake`] for the part after.
    pub fn send(&mut self, bytes: &[u8]) {
        for &b in bytes {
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
        self.rx.step(ctx.input(RX).get(0), ctx.now(), false);
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let now = ctx.now();
        let woken = ctx.is_wakeup();
        let (byte, wake) = self.rx.step(ctx.input(RX).get(0), now, woken);
        match byte {
            Some(Ok(b)) => {
                if self.received.len() >= HOST_BUFFER {
                    self.received.pop_front();
                }
                self.received.push_back(b);
            }
            Some(Err(_)) => self.errors += 1,
            None => {}
        }
        let mut wakes = Vec::from_iter(wake);
        let (level, wake) = self.tx.step(now);
        wakes.extend(wake);
        if let Some(level) = level
            && self.level != Some(level)
        {
            self.level = Some(level);
            ctx.drive(TX, Value::from_u64(1, level as u64));
        }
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
