//! The Z80 CTC: four counters and timers that interrupt with a vector. See
//! [`Z80Ctc`].

use dls_core::{BitCode, Component, Delay, EvalContext, Logic, NS, PinBits, PinSpec};

use super::bus::{Access, Bits, Pins, Strobes, drive_bit, drive_changed, drive_irq, high};
use super::daisy::{Daisy, Lines};

const D: usize = 0;
const CS: usize = 1;
const CE: usize = 2;
const M1: usize = 3;
const IORQ: usize = 4;
const RD: usize = 5;
const CLK: usize = 6;
const RESET: usize = 7;
const IEI: usize = 8;
const TRG: usize = 9;
const IEO: usize = 13;
const INT: usize = 14;
const ZC: usize = 15;

const LINES: Lines = Lines { d: D, m1_n: M1, iorq_n: IORQ, rd_n: RD, iei: IEI };

/// Bits of a channel's control word.
const INTERRUPT: u8 = 0x80;
const COUNTER: u8 = 0x40;
const BY_256: u8 = 0x20;
const RISING: u8 = 0x10;
const TRIGGERED: u8 = 0x08;
const CONSTANT: u8 = 0x04;
const RESET_CHANNEL: u8 = 0x02;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// Reset, or not started yet.
    Stopped,
    /// A timer that starts with the next edge of its trigger.
    Waiting,
    Running,
}

#[derive(Clone)]
struct Channel {
    control: u8,
    /// The next byte written is the time constant.
    constant_next: bool,
    constant: u16,
    state: State,
    count: u16,
    prescaler: u16,
    /// An active edge has come since the clock last rose.
    edge: bool,
    trigger: bool,
    /// The clock pulse at which the count became zero.
    zero: bool,
}

impl Channel {
    fn new() -> Channel {
        Channel {
            control: 0,
            constant_next: false,
            constant: 256,
            state: State::Stopped,
            count: 0,
            prescaler: 0,
            edge: false,
            trigger: true,
            zero: false,
        }
    }

    fn prescale(&self) -> u16 {
        if self.control & BY_256 != 0 { 256 } else { 16 }
    }

    fn write_constant(&mut self, byte: u8) {
        self.constant_next = false;
        self.constant = if byte == 0 { 256 } else { byte as u16 };
        if self.state == State::Stopped {
            self.count = self.constant;
            self.prescaler = self.prescale();
            self.edge = false;
            let waits = self.control & (COUNTER | TRIGGERED) == TRIGGERED;
            self.state = if waits { State::Waiting } else { State::Running };
        }
    }

    fn write_control(&mut self, byte: u8) {
        self.control = byte;
        self.constant_next = byte & CONSTANT != 0;
        if byte & RESET_CHANNEL != 0 {
            self.state = State::Stopped;
        }
    }

    #[inline]
    fn follow_trigger(&mut self, trigger: bool) {
        if std::mem::replace(&mut self.trigger, trigger) != trigger && trigger == (self.control & RISING != 0)
        {
            self.edge = true;
        }
    }

    /// The clock rose; whether the count has become zero.
    #[inline]
    fn clock(&mut self) -> bool {
        let edge = std::mem::take(&mut self.edge);
        self.zero = false;
        match self.state {
            State::Stopped => return false,
            State::Waiting => {
                if edge {
                    self.state = State::Running;
                }
                return false;
            }
            State::Running if self.control & COUNTER != 0 => {
                if !edge {
                    return false;
                }
            }
            State::Running => {
                self.prescaler -= 1;
                if self.prescaler != 0 {
                    return false;
                }
                self.prescaler = self.prescale();
            }
        }
        self.count -= 1;
        if self.count == 0 {
            self.count = self.constant;
            self.zero = true;
        }
        self.zero
    }
}

/// Zilog Z80 CTC.
///
/// Pins: `d`, `cs` (2 bits: the channel), `ce_n`, `m1_n`, `iorq_n`, `rd_n`,
/// `clk`, `reset_n`, `iei` and `ieo` (the interrupts' daisy chain; open is
/// high), `int_n` (open drain), and for the channels `trg0` to `trg3` and
/// `zc0` to `zc2`: channel 3 has no output.
///
/// A channel counts the edges of its trigger, or 16 or 256 clock pulses at
/// a time, down from its time constant. At zero its output is high for one
/// clock pulse, it may interrupt, and it starts over.
#[derive(Clone)]
pub struct Z80Ctc {
    strobes: Strobes,
    address: u8,
    channels: [Channel; 4],
    vector: u8,
    daisy: Daisy,
    clk: Logic,
    shown: Option<(u64, u64)>,
    int: Option<bool>,
    ieo: Option<bool>,
    zero: [Option<bool>; 3],
}

impl Z80Ctc {
    pub fn new() -> Z80Ctc {
        Z80Ctc {
            strobes: Strobes::default(),
            address: 0,
            channels: [Channel::new(), Channel::new(), Channel::new(), Channel::new()],
            vector: 0,
            daisy: Daisy::new(),
            clk: Logic::X,
            shown: None,
            int: None,
            ieo: None,
            zero: [None; 3],
        }
    }

    /// The channels that may interrupt.
    #[inline]
    fn enabled(&self) -> u8 {
        self.channels.iter().rev().fold(0, |all, c| all << 1 | c.control >> 7)
    }

    fn write(&mut self, byte: u8) {
        let n = self.address;
        let channel = &mut self.channels[n as usize];
        if channel.constant_next {
            channel.write_constant(byte);
        } else if byte & 1 != 0 {
            channel.write_control(byte);
            if byte & INTERRUPT == 0 {
                self.daisy.withdraw(n);
            }
        } else if n == 0 {
            self.vector = byte & 0xf8;
        }
    }

    fn start(&mut self, ctx: &mut impl Pins) {
        for (n, channel) in self.channels.iter_mut().enumerate() {
            channel.trigger = high(ctx, TRG + n, true);
        }
        self.run(ctx);
    }

    #[inline(always)]
    fn run(&mut self, ctx: &mut impl Pins) {
        let rose = std::mem::replace(&mut self.clk, ctx.level(CLK)) == Logic::Zero && self.clk == Logic::One;
        if !high(ctx, RESET, true) {
            for channel in &mut self.channels {
                *channel = Channel { trigger: channel.trigger, ..Channel::new() };
            }
            self.daisy = Daisy::new();
        }
        for (n, channel) in self.channels.iter_mut().enumerate() {
            channel.follow_trigger(high(ctx, TRG + n, true));
            if rose && channel.clock() && channel.control & INTERRUPT != 0 {
                self.daisy.ask(n as u8);
            }
        }
        let selected = !high(ctx, CE, false) && !high(ctx, IORQ, true) && high(ctx, M1, true);
        let read = selected && !high(ctx, RD, true);
        if selected && !self.strobes.active() {
            self.address = ctx.pulled_up(CS) as u8 & 3;
        }
        let access = self.strobes.step(read, selected && !read);
        if access == Access::Write {
            self.write(ctx.pulled_up(D) as u8);
        }
        let enabled = self.enabled();
        self.daisy.follow(ctx, LINES, enabled);
        let byte = match self.daisy.answering() {
            Some(n) => Some(self.vector | n << 1),
            None if access == Access::ReadStart => Some(self.channels[self.address as usize].count as u8),
            // What was read stays as it was.
            None if read => self.shown.map(|(byte, _)| byte as u8),
            None => None,
        };
        let (byte, on) = byte.map_or((0, 0), |byte| (byte.into(), 0xff));
        drive_changed(ctx, D, 8, &mut self.shown, byte, on);
        let asks = self.daisy.asks(ctx, LINES, enabled);
        drive_irq(ctx, INT, &mut self.int, asks);
        let enables_next = self.daisy.enables_next(ctx, LINES, enabled);
        drive_bit(ctx, IEO, &mut self.ieo, enables_next);
        for n in 0..3 {
            drive_bit(ctx, ZC + n, &mut self.zero[n], self.channels[n].zero);
        }
    }
}

impl Default for Z80Ctc {
    fn default() -> Z80Ctc {
        Z80Ctc::new()
    }
}

impl Component for Z80Ctc {
    dls_core::snapshot_by_clone!();
    bit_code!("io::Z80Ctc");

    fn is_timeless(&self) -> bool {
        true
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn type_name(&self) -> &'static str {
        "z80ctc"
    }

    fn pins(&self) -> Vec<PinSpec> {
        let mut pins = vec![
            PinSpec { sampled: true, ..PinSpec::inout("d", 8) },
            PinSpec::sampled("cs", 2),
            PinSpec::input("ce_n", 1),
        ];
        pins.extend(["m1_n", "iorq_n", "rd_n", "clk", "reset_n", "iei"].map(|p| PinSpec::input(p, 1)));
        pins.extend(["trg0", "trg1", "trg2", "trg3"].map(|p| PinSpec::input(p, 1)));
        pins.extend(["ieo", "int_n", "zc0", "zc1", "zc2"].map(|p| PinSpec::output(p, 1)));
        pins
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(40 * NS)
    }

    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        self.start(ctx);
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        self.run(ctx);
    }
}

impl BitCode for Z80Ctc {
    #[inline]
    fn init_code(&mut self, io: &mut impl PinBits) {
        self.start(&mut Bits(io));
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
        let mut rig = Rig::new(|| Box::new(Z80Ctc::new()));
        for pin in ["m1_n", "iorq_n", "rd_n", "ce_n", "iei"] {
            rig.set(pin, 1);
        }
        rig.set("clk", 0).set("reset_n", 0).set("reset_n", 1);
        rig
    }

    fn write(rig: &mut Rig, channel: u64, byte: u64) {
        rig.set("cs", channel).set("d", byte).set("ce_n", 0).set("iorq_n", 0);
        rig.set("iorq_n", 1).set("ce_n", 1).float("d");
    }

    fn read(rig: &mut Rig, channel: u64) -> u64 {
        rig.set("cs", channel).set("ce_n", 0).set("iorq_n", 0).set("rd_n", 0);
        let byte = rig.get("d").expect("the bus is driven");
        rig.set("rd_n", 1).set("iorq_n", 1).set("ce_n", 1);
        byte
    }

    fn clocks(rig: &mut Rig, n: usize) {
        for _ in 0..n {
            rig.set("clk", 1).set("clk", 0);
        }
    }

    /// The processor fetches an opcode.
    fn fetch(rig: &mut Rig, opcode: u64) {
        rig.set("m1_n", 0).set("rd_n", 0).set("d", opcode).set("rd_n", 1).set("m1_n", 1).float("d");
    }

    /// It answers an interrupt: the vector it gets.
    fn acknowledge(rig: &mut Rig) -> Option<u64> {
        rig.set("m1_n", 0).set("iorq_n", 0);
        let vector = rig.get("d");
        rig.set("iorq_n", 1).set("m1_n", 1);
        vector
    }

    /// How many clock pulses there are to each of the next pulses of `zc0`.
    fn periods(rig: &mut Rig, n: usize) -> Vec<usize> {
        let mut periods = Vec::new();
        let mut since = 0;
        while periods.len() < n {
            clocks(rig, 1);
            since += 1;
            if rig.get("zc0") == Some(1) {
                periods.push(std::mem::take(&mut since));
            }
            assert!(since < 100_000);
        }
        periods
    }

    #[test]
    fn a_timer_divides_the_clock() {
        for (control, constant, period) in [(0x07, 3, 48), (0x27, 2, 512), (0x07, 0, 4096)] {
            let mut rig = rig();
            write(&mut rig, 0, control);
            clocks(&mut rig, 100);
            assert_eq!(rig.get("zc0"), Some(0), "waits for its constant");
            write(&mut rig, 0, constant);
            assert_eq!(periods(&mut rig, 3), [period; 3]);
        }
    }

    #[test]
    fn a_new_constant_waits_for_zero() {
        let mut rig = rig();
        write(&mut rig, 0, 0x07);
        write(&mut rig, 0, 4);
        clocks(&mut rig, 33);
        assert_eq!(read(&mut rig, 0), 2);
        write(&mut rig, 0, 0x05);
        write(&mut rig, 0, 1);
        assert_eq!(periods(&mut rig, 3), [31, 16, 16]);
        // Reset, it stands still until it is given a constant.
        write(&mut rig, 0, 0x03);
        clocks(&mut rig, 100);
        assert_eq!(read(&mut rig, 0), 1);
    }

    #[test]
    fn a_timer_can_wait_for_its_trigger() {
        let mut rig = rig();
        rig.set("trg0", 0);
        write(&mut rig, 0, 0x1f);
        write(&mut rig, 0, 1);
        clocks(&mut rig, 50);
        assert_eq!(rig.get("zc0"), Some(0));
        rig.set("trg0", 1);
        assert_eq!(periods(&mut rig, 2), [17, 16]);
    }

    #[test]
    fn a_counter_counts_edges() {
        for (control, first) in [(0x57, 1), (0x47, 0)] {
            let mut rig = rig();
            rig.set("trg3", 1 - first);
            write(&mut rig, 3, control);
            write(&mut rig, 3, 5);
            for n in 1..=12u64 {
                rig.set("trg3", first);
                clocks(&mut rig, 3);
                assert_eq!(read(&mut rig, 3), 5 - n % 5, "{n}");
                rig.set("trg3", 1 - first);
                clocks(&mut rig, 1);
            }
        }
    }

    #[test]
    fn channels_interrupt_by_priority() {
        let mut rig = rig();
        write(&mut rig, 0, 0x50); // the vector
        for channel in [1, 2] {
            rig.set(&format!("trg{channel}"), 0);
            write(&mut rig, channel, 0xd7);
            write(&mut rig, channel, 1);
        }
        assert_eq!((rig.get("int_n"), rig.get("ieo")), (None, Some(1)));
        rig.set("trg2", 1);
        clocks(&mut rig, 1);
        assert_eq!((rig.get("int_n"), rig.get("ieo")), (Some(0), Some(0)));
        assert_eq!(acknowledge(&mut rig), Some(0x54));
        assert_eq!((rig.get("int_n"), rig.get("ieo")), (None, Some(0)), "served");
        // Again: only after its service. Channel 1 comes between.
        rig.set("trg2", 0).set("trg2", 1);
        clocks(&mut rig, 1);
        assert_eq!(rig.get("int_n"), None);
        rig.set("trg1", 1);
        clocks(&mut rig, 1);
        assert_eq!(rig.get("int_n"), Some(0));
        assert_eq!(acknowledge(&mut rig), Some(0x52));
        // RETI ends channel 1, then another one channel 2.
        fetch(&mut rig, 0xed);
        fetch(&mut rig, 0x4d);
        assert_eq!((rig.get("int_n"), rig.get("ieo")), (None, Some(0)));
        // What only looks like one does nothing.
        fetch(&mut rig, 0xcb);
        fetch(&mut rig, 0xed);
        fetch(&mut rig, 0x4d);
        fetch(&mut rig, 0xed);
        fetch(&mut rig, 0x45);
        assert_eq!(rig.get("int_n"), None);
        fetch(&mut rig, 0xed);
        fetch(&mut rig, 0x4d);
        assert_eq!(rig.get("int_n"), Some(0), "channel 2 has waited");
        // Switched off, it no longer asks.
        write(&mut rig, 2, 0x51);
        assert_eq!((rig.get("int_n"), rig.get("ieo")), (None, Some(1)));
    }

    #[test]
    fn the_chain_goes_through() {
        let mut rig = rig();
        write(&mut rig, 0, 0xd7);
        rig.set("trg0", 0);
        write(&mut rig, 0, 1);
        rig.set("iei", 0);
        assert_eq!(rig.get("ieo"), Some(0));
        rig.set("trg0", 1);
        clocks(&mut rig, 1);
        assert_eq!((rig.get("int_n"), acknowledge(&mut rig)), (None, None), "someone before it is served");
        rig.set("iei", 1);
        assert_eq!(rig.get("int_n"), Some(0));
        // It waits: a RETI is let through to the chips after it.
        rig.set("m1_n", 0).set("rd_n", 0).set("d", 0xed).set("rd_n", 1);
        assert_eq!(rig.get("ieo"), Some(1));
        rig.set("m1_n", 1)
            .set("m1_n", 0)
            .set("rd_n", 0)
            .set("d", 0x4d)
            .set("rd_n", 1)
            .set("m1_n", 1)
            .float("d");
        assert_eq!((rig.get("ieo"), rig.get("int_n")), (Some(0), Some(0)));
    }

    #[test]
    fn two_state_code_does_the_same() {
        rig().random(0x8430, 80_000, &[("ce_n", 3)]);
    }
}
