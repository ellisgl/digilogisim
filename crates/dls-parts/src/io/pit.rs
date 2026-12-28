//! The 8253 and 8254 programmable interval timers: three counters of 16
//! bits. See [`Pit8254`].

use dls_core::{BitCode, Component, Delay, EvalContext, Logic, NS, PinBits, PinSpec};

use super::bus::{Access, Bits, Pins, Strobes, drive_changed, high};

const D: usize = 0;
const A: usize = 1;
const CS: usize = 2;
const RD: usize = 3;
const WR: usize = 4;
const CLK: usize = 5;
const GATE: usize = 8;
const OUT: usize = 11;

/// One of the three counters.
#[derive(Clone)]
struct Counter {
    /// The control word's bits 5 to 0, as they are read back.
    control: u8,
    /// The initial count as written, and whether it is all there: from
    /// then on the counter may be loaded.
    initial: u16,
    written: bool,
    /// Written, and not loaded yet.
    null: bool,
    /// The next byte, written or read, is the upper one of two.
    write_upper: bool,
    read_upper: bool,
    /// It has been loaded: it counts.
    loaded: bool,
    /// The count, up to 10000h or 10000: 0 as an initial count.
    count: u32,
    /// What it was loaded with, for the halves of a square wave.
    from: u32,
    /// Zero ends something: a pulse, or the wait for one.
    armed: bool,
    out: bool,
    gate: bool,
    /// The gate as sampled when the clock rose, and that it had risen.
    sampled: bool,
    risen: bool,
    trigger: bool,
    latched: Option<u16>,
    status: Option<u8>,
    clk: Logic,
}

impl Counter {
    fn new() -> Counter {
        Counter {
            control: 0,
            initial: 0,
            written: false,
            null: true,
            write_upper: false,
            read_upper: false,
            loaded: false,
            count: 0,
            from: 0,
            armed: false,
            out: false,
            gate: true,
            sampled: true,
            risen: false,
            trigger: false,
            latched: None,
            status: None,
            clk: Logic::X,
        }
    }

    fn mode(&self) -> u8 {
        // Bit 2 of the two periodic modes does not matter.
        match self.control >> 1 & 7 {
            mode @ 6.. => mode - 4,
            mode => mode,
        }
    }

    fn both_bytes(&self) -> bool {
        self.control >> 4 == 3
    }

    fn set_control(&mut self, control: u8) {
        *self = Counter { control, gate: self.gate, sampled: self.sampled, clk: self.clk, ..Counter::new() };
        self.out = self.mode() != 0;
    }

    /// How many counts there are.
    fn modulus(&self) -> u32 {
        if self.control & 1 != 0 { 10_000 } else { 0x1_0000 }
    }

    /// The count as it is read: decimal digits, if it counts so.
    fn shown(&self) -> u16 {
        let count = self.count % self.modulus();
        if self.control & 1 == 0 {
            return count as u16;
        }
        [1, 10, 100, 1000].iter().rev().fold(0, |digits, unit| digits << 4 | (count / unit % 10) as u16)
    }

    fn write(&mut self, byte: u8) {
        let last = match self.control >> 4 {
            1 => {
                self.initial = byte as u16;
                true
            }
            2 => {
                self.initial = (byte as u16) << 8;
                true
            }
            _ if self.write_upper => {
                self.initial = self.initial & 0xff | (byte as u16) << 8;
                true
            }
            _ => {
                self.initial = self.initial & 0xff00 | byte as u16;
                false
            }
        };
        self.write_upper = !last;
        if last {
            (self.written, self.null) = (true, true);
        }
        // The first byte stops counting, and either puts the output low.
        if self.mode() == 0 {
            self.out = false;
            self.armed = false;
        }
    }

    fn latch_count(&mut self) {
        if self.latched.is_none() {
            self.latched = Some(self.shown());
        }
    }

    fn latch_status(&mut self) {
        if self.status.is_none() {
            self.status = Some((self.out as u8) << 7 | (self.null as u8) << 6 | self.control);
        }
    }

    /// The byte that a read gives.
    fn read(&self) -> u8 {
        if let Some(status) = self.status {
            return status;
        }
        let count = self.latched.unwrap_or_else(|| self.shown());
        let upper = self.control >> 4 == 2 || self.both_bytes() && self.read_upper;
        if upper { (count >> 8) as u8 } else { count as u8 }
    }

    /// What a read does, once it is over.
    fn read_done(&mut self) {
        if self.status.take().is_some() {
            return;
        }
        if self.both_bytes() {
            self.read_upper = !self.read_upper;
        }
        if !self.read_upper {
            self.latched = None;
        }
    }

    fn load(&mut self) {
        let digits = |n: u32| [12, 8, 4, 0].iter().fold(0, |count, shift| count * 10 + (n >> shift & 15));
        let initial = self.initial as u32;
        let initial = if self.control & 1 != 0 { digits(initial) } else { initial };
        self.count = if initial == 0 { self.modulus() } else { initial };
        self.from = self.count;
        (self.null, self.loaded, self.armed) = (false, true, true);
    }

    /// Counts down; whether that made it zero.
    fn count_down(&mut self, by: u32) -> bool {
        self.count = match self.count {
            0 => self.modulus() - 1,
            count => count.saturating_sub(by),
        };
        self.count == 0
    }

    /// The clock fell: the counter is loaded, or counts.
    #[inline]
    fn clock(&mut self) {
        let trigger = std::mem::take(&mut self.trigger);
        if !self.written {
            return;
        }
        match self.mode() {
            0 => {
                // The upper byte of a new count is still to come.
                if self.write_upper && self.both_bytes() {
                    return;
                }
                if self.null {
                    self.load();
                } else if self.sampled && self.count_down(1) && std::mem::take(&mut self.armed) {
                    self.out = true;
                }
            }
            1 => {
                if trigger {
                    self.load();
                    self.out = false;
                } else if self.loaded && self.count_down(1) && std::mem::take(&mut self.armed) {
                    self.out = true;
                }
            }
            2 => {
                if trigger || !self.loaded {
                    self.load();
                    self.out = true;
                } else if self.sampled {
                    if self.count_down(1) {
                        self.load();
                    }
                    self.out = self.count != 1;
                }
            }
            3 => {
                if trigger || !self.loaded {
                    self.load();
                    self.out = true;
                } else if self.sampled {
                    // An odd count is high for one clock more than low.
                    let odd = self.count == self.from && self.from % 2 == 1;
                    let by = match (odd, self.out) {
                        (false, _) => 2,
                        (true, true) => 1,
                        (true, false) => 3,
                    };
                    if self.count_down(by) {
                        self.load();
                        self.out = !self.out;
                    }
                }
            }
            mode => {
                // A strobe is one clock long.
                self.out = true;
                let load = if mode == 4 { self.null } else { trigger };
                if load {
                    self.load();
                } else if self.loaded
                    && (mode == 5 || self.sampled)
                    && self.count_down(1)
                    && std::mem::take(&mut self.armed)
                {
                    self.out = false;
                }
            }
        }
    }

    #[inline(always)]
    fn follow(&mut self, clk: Logic, gate: bool) {
        self.risen |= gate && !self.gate;
        self.gate = gate;
        if !gate && matches!(self.mode(), 2 | 3) {
            self.out = true;
        }
        match (std::mem::replace(&mut self.clk, clk), clk) {
            (Logic::Zero, Logic::One) => {
                self.sampled = gate;
                self.trigger |= std::mem::take(&mut self.risen);
            }
            (Logic::One, Logic::Zero) => self.clock(),
            _ => {}
        }
    }
}

/// Intel 8254, as Intersil's 82C54, or the 8253, which cannot read back
/// how its counters are set.
///
/// Pins: `d`, `a` (2 bits: counter 0, 1, 2, control), `cs_n`, `rd_n`,
/// `wr_n`, and for each counter `clk0`, `gate0` and `out0`. A gate left
/// open is high.
///
/// The modes: 0 goes high at the end of the count, 1 gives a pulse as long
/// as the count for each rise of the gate, 2 one low clock in as many, 3 a
/// square wave, 4 a low clock at the end of the count, and 5 the same after
/// a rise of the gate. Counts are binary or decimal; 0 is the longest.
#[derive(Clone)]
pub struct Pit8254 {
    reads_back: bool,
    strobes: Strobes,
    address: u8,
    counters: [Counter; 3],
    shown: Option<(u64, u64)>,
    shown_out: [Option<(u64, u64)>; 3],
}

impl Pit8254 {
    /// `reads_back`: an 8254, and not an 8253.
    pub fn new(reads_back: bool) -> Pit8254 {
        Pit8254 {
            reads_back,
            strobes: Strobes::default(),
            address: 0,
            counters: [Counter::new(), Counter::new(), Counter::new()],
            shown: None,
            shown_out: [None; 3],
        }
    }

    fn control(&mut self, word: u8) {
        match (word >> 6, word >> 4 & 3) {
            (3, _) if self.reads_back => {
                let picked = |n: &usize| word >> (n + 1) & 1 == 1;
                for counter in self.counters.iter_mut().enumerate().filter(|(n, _)| picked(n)).map(|c| c.1) {
                    if word & 0x10 == 0 {
                        counter.latch_status();
                    }
                    if word & 0x20 == 0 {
                        counter.latch_count();
                    }
                }
            }
            (3, _) => {}
            (n, 0) => self.counters[n as usize].latch_count(),
            (n, _) => self.counters[n as usize].set_control(word & 0x3f),
        }
    }

    fn start(&mut self, ctx: &mut impl Pins) {
        drive_changed(ctx, D, 8, &mut self.shown, 0, 0);
        self.run(ctx);
    }

    #[inline(always)]
    fn run(&mut self, ctx: &mut impl Pins) {
        let selected = !high(ctx, CS, false);
        let (read, write) = (selected && !high(ctx, RD, true), selected && !high(ctx, WR, true));
        if (read || write) && !self.strobes.active() {
            self.address = ctx.pulled_up(A) as u8 & 3;
        }
        for (n, counter) in self.counters.iter_mut().enumerate() {
            counter.follow(ctx.level(CLK + n), high(ctx, GATE + n, true));
        }
        let counter = self.counters.get_mut(self.address as usize);
        match (self.strobes.step(read, write), counter) {
            (Access::ReadStart, Some(counter)) => {
                let byte = counter.read();
                drive_changed(ctx, D, 8, &mut self.shown, byte.into(), 0xff);
            }
            (Access::ReadEnd, Some(counter)) => {
                counter.read_done();
                drive_changed(ctx, D, 8, &mut self.shown, 0, 0);
            }
            (Access::Write, Some(counter)) => counter.write(ctx.pulled_up(D) as u8),
            (Access::Write, None) => {
                let word = ctx.pulled_up(D) as u8;
                self.control(word);
            }
            _ => {}
        }
        for (n, counter) in self.counters.iter().enumerate() {
            drive_changed(ctx, OUT + n, 1, &mut self.shown_out[n], counter.out.into(), 1);
        }
    }
}

impl Component for Pit8254 {
    dls_core::snapshot_by_clone!();
    bit_code!("io::Pit8254");

    fn is_timeless(&self) -> bool {
        true
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn type_name(&self) -> &'static str {
        if self.reads_back { "8254" } else { "8253" }
    }

    fn pins(&self) -> Vec<PinSpec> {
        let mut pins = vec![
            PinSpec { sampled: true, ..PinSpec::inout("d", 8) },
            PinSpec::sampled("a", 2),
            PinSpec::input("cs_n", 1),
            PinSpec::input("rd_n", 1),
            PinSpec::input("wr_n", 1),
        ];
        pins.extend(["clk0", "clk1", "clk2", "gate0", "gate1", "gate2"].map(|p| PinSpec::input(p, 1)));
        pins.extend(["out0", "out1", "out2"].map(|p| PinSpec::output(p, 1)));
        pins
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(60 * NS)
    }

    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        self.start(ctx);
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        self.run(ctx);
    }
}

impl BitCode for Pit8254 {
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

    /// A timer with its counters' clocks low and their gates high.
    fn rig() -> Rig {
        let mut rig = Rig::new(|| Box::new(Pit8254::new(true)));
        rig.set("rd_n", 1).set("wr_n", 1).set("cs_n", 0);
        for n in 0..3 {
            rig.set(&format!("clk{n}"), 0).set(&format!("gate{n}"), 1);
        }
        rig
    }

    fn write(rig: &mut Rig, a: u64, byte: u64) {
        rig.set("a", a).set("d", byte).set("wr_n", 0).set("wr_n", 1).float("d");
    }

    fn read(rig: &mut Rig, a: u64) -> u64 {
        rig.set("a", a).set("rd_n", 0);
        let byte = rig.get("d").expect("the bus is driven");
        rig.set("rd_n", 1);
        byte
    }

    /// `n` clock pulses for counter 0: after each its output, and the count.
    fn clocks(rig: &mut Rig, n: usize) -> (String, Vec<u64>) {
        let mut levels = String::new();
        let mut counts = Vec::new();
        for _ in 0..n {
            rig.set("clk0", 1).set("clk0", 0);
            levels.push(if rig.get("out0") == Some(1) { '-' } else { '_' });
            counts.push(read(rig, 0));
        }
        (levels, counts)
    }

    /// The datasheet's waveforms: control word, the lower byte of the count.
    fn set(rig: &mut Rig, control: u64, count: u64) {
        write(rig, 3, control);
        write(rig, 0, count);
    }

    #[test]
    fn mode_0_goes_high_at_the_end() {
        let mut rig = rig();
        set(&mut rig, 0x10, 4);
        assert_eq!(rig.get("out0"), Some(0));
        let (out, counts) = clocks(&mut rig, 7);
        assert_eq!((out.as_str(), &counts[..]), ("____---", &[4, 3, 2, 1, 0, 0xff, 0xfe][..]));
        // The gate holds the count, not the loading.
        write(&mut rig, 0, 3);
        assert_eq!(rig.get("out0"), Some(0));
        rig.set("gate0", 0);
        assert_eq!(clocks(&mut rig, 3), ("___".into(), vec![3, 3, 3]));
        rig.set("gate0", 1);
        assert_eq!(clocks(&mut rig, 3), ("__-".into(), vec![2, 1, 0]));
        // A new count on the way.
        set(&mut rig, 0x10, 3);
        clocks(&mut rig, 3);
        write(&mut rig, 0, 2);
        assert_eq!(clocks(&mut rig, 3), ("__-".into(), vec![2, 1, 0]));
    }

    #[test]
    fn mode_1_gives_a_pulse_for_each_rise_of_the_gate() {
        let mut rig = rig();
        rig.set("gate0", 0);
        set(&mut rig, 0x12, 3);
        assert_eq!(clocks(&mut rig, 3).0, "---");
        // The rise counts, however short it is.
        rig.set("gate0", 1).set("gate0", 0);
        assert_eq!(clocks(&mut rig, 5), ("___--".into(), vec![3, 2, 1, 0, 0xff]));
        rig.set("gate0", 1).set("gate0", 0);
        assert_eq!(clocks(&mut rig, 2).0, "__");
        // Again in time, with a new count.
        write(&mut rig, 0, 2);
        rig.set("gate0", 1);
        assert_eq!(clocks(&mut rig, 4), ("__--".into(), vec![2, 1, 0, 0xff]));
    }

    #[test]
    fn mode_2_divides() {
        let mut rig = rig();
        set(&mut rig, 0x14, 3);
        assert_eq!(rig.get("out0"), Some(1));
        assert_eq!(clocks(&mut rig, 8), ("--_--_--".into(), vec![3, 2, 1, 3, 2, 1, 3, 2]));
        // The gate puts the output high at once, and starts it over.
        clocks(&mut rig, 1);
        assert_eq!(rig.get("out0"), Some(0));
        rig.set("gate0", 0);
        assert_eq!(rig.get("out0"), Some(1));
        assert_eq!(clocks(&mut rig, 2), ("--".into(), vec![1, 1]));
        rig.set("gate0", 1);
        assert_eq!(clocks(&mut rig, 4), ("--_-".into(), vec![3, 2, 1, 3]));
        // A new count waits for the end of the period.
        write(&mut rig, 0, 5);
        assert_eq!(clocks(&mut rig, 6), ("-_----".into(), vec![2, 1, 5, 4, 3, 2]));
    }

    #[test]
    fn mode_3_is_a_square_wave() {
        let mut rig = rig();
        set(&mut rig, 0x16, 4);
        assert_eq!(clocks(&mut rig, 9), ("--__--__-".into(), vec![4, 2, 4, 2, 4, 2, 4, 2, 4]));
        set(&mut rig, 0x16, 5);
        let (out, counts) = clocks(&mut rig, 10);
        assert_eq!((out.as_str(), &counts[..]), ("---__---__", &[5, 4, 2, 5, 2, 5, 4, 2, 5, 2][..]));
        // The gate, while low, as in mode 2.
        clocks(&mut rig, 4);
        assert_eq!(rig.get("out0"), Some(0));
        rig.set("gate0", 0);
        assert_eq!(rig.get("out0"), Some(1));
        rig.set("gate0", 1);
        assert_eq!(clocks(&mut rig, 5).0, "---__");
        // Mode 7 is mode 3, and a count of 2 the shortest.
        set(&mut rig, 0x1e, 2);
        assert_eq!(clocks(&mut rig, 6).0, "-_-_-_");
    }

    #[test]
    fn modes_4_and_5_strobe_once() {
        let mut rig = rig();
        set(&mut rig, 0x18, 3);
        let (out, counts) = clocks(&mut rig, 7);
        assert_eq!((out.as_str(), &counts[..]), ("---_---", &[3, 2, 1, 0, 0xff, 0xfe, 0xfd][..]));
        rig.set("gate0", 0);
        write(&mut rig, 0, 2);
        assert_eq!(clocks(&mut rig, 3).1, [2, 2, 2]);
        rig.set("gate0", 1);
        assert_eq!(clocks(&mut rig, 3).0, "-_-");

        rig.set("gate0", 0);
        set(&mut rig, 0x1a, 3);
        assert_eq!(clocks(&mut rig, 3).0, "---");
        rig.set("gate0", 1).set("gate0", 0);
        assert_eq!(clocks(&mut rig, 6), ("---_--".into(), vec![3, 2, 1, 0, 0xff, 0xfe]));
        rig.set("gate0", 1).set("gate0", 0);
        clocks(&mut rig, 2);
        rig.set("gate0", 1);
        assert_eq!(clocks(&mut rig, 5).0, "---_-", "started over");
    }

    #[test]
    fn counts_are_of_one_byte_or_two_binary_or_decimal() {
        let two = |rig: &mut Rig| read(rig, 0) | read(rig, 0) << 8;
        let mut rig = rig();
        // Both bytes, and 0 for the most.
        write(&mut rig, 3, 0x30);
        write(&mut rig, 0, 0);
        clocks_only(&mut rig, 1);
        write(&mut rig, 0, 0);
        clocks_only(&mut rig, 2);
        assert_eq!(two(&mut rig), 0xffff);
        write(&mut rig, 0, 0x34);
        clocks_only(&mut rig, 2);
        assert_eq!(two(&mut rig), 0xffff, "held between the bytes");
        write(&mut rig, 0, 0x12);
        clocks_only(&mut rig, 1);
        assert_eq!(two(&mut rig), 0x1234);
        // Decimal.
        write(&mut rig, 3, 0x31);
        write(&mut rig, 0, 0);
        write(&mut rig, 0, 0x10);
        clocks_only(&mut rig, 1);
        assert_eq!(two(&mut rig), 0x1000);
        clocks_only(&mut rig, 1);
        assert_eq!(two(&mut rig), 0x0999);
        write(&mut rig, 0, 0);
        write(&mut rig, 0, 0);
        clocks_only(&mut rig, 2);
        assert_eq!(two(&mut rig), 0x9999);
        // The upper byte alone.
        write(&mut rig, 3, 0x20);
        write(&mut rig, 0, 0x02);
        clocks_only(&mut rig, 2);
        assert_eq!(read(&mut rig, 0), 0x01);
    }

    fn clocks_only(rig: &mut Rig, n: usize) {
        for _ in 0..n {
            rig.set("clk0", 1).set("clk0", 0);
        }
    }

    #[test]
    fn counts_and_status_are_latched() {
        let mut rig = rig();
        write(&mut rig, 3, 0x34);
        write(&mut rig, 0, 0x00);
        write(&mut rig, 0, 0x02);
        // Read back: not loaded yet, high, as it was set.
        write(&mut rig, 3, 0xe2);
        assert_eq!(read(&mut rig, 0), 0xf4);
        clocks_only(&mut rig, 3);
        write(&mut rig, 3, 0x00);
        clocks_only(&mut rig, 5);
        write(&mut rig, 3, 0x00); // no other one before it is read
        assert_eq!((read(&mut rig, 0), read(&mut rig, 0)), (0xfe, 0x01));
        assert_eq!((read(&mut rig, 0), read(&mut rig, 0)), (0xf9, 0x01), "it goes on");
        // Count and status at once: the status first.
        write(&mut rig, 3, 0xc2);
        clocks_only(&mut rig, 1);
        assert_eq!([0; 4].map(|a| read(&mut rig, a)), [0xb4, 0xf9, 0x01, 0xf8]);
        // An 8253 takes no notice.
        let mut old = Rig::new(|| Box::new(Pit8254::new(false)));
        old.set("rd_n", 1).set("wr_n", 1).set("cs_n", 0);
        write(&mut old, 3, 0x14);
        write(&mut old, 0, 7);
        write(&mut old, 3, 0xe2);
        old.set("clk0", 0).set("clk0", 1).set("clk0", 0);
        assert_eq!(read(&mut old, 0), 7);
    }

    #[test]
    fn the_counters_are_apart() {
        let mut rig = rig();
        for (n, mode) in [(0, 0x14u64), (1, 0x56), (2, 0x90)] {
            write(&mut rig, 3, mode);
            write(&mut rig, n, 2 + n);
        }
        rig.set("clk1", 1).set("clk1", 0);
        rig.set("clk2", 1).set("clk2", 0).set("clk2", 1).set("clk2", 0);
        assert_eq!((read(&mut rig, 1), read(&mut rig, 2)), (3, 3));
        assert_eq!((rig.get("out0"), rig.get("out1"), rig.get("out2")), (Some(1), Some(1), Some(0)));
    }

    #[test]
    fn two_state_code_does_the_same() {
        rig().random(0x8254, 60_000, &[("cs_n", 3)]);
    }
}
