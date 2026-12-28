//! The 8255 programmable peripheral interface: three 8-bit ports, of which
//! the third can be the handshake lines of the others. See [`Ppi8255`].

use dls_core::{BitCode, Component, Delay, EvalContext, NS, PinBits, PinSpec};

use super::bus::{Access, Bits, Pins, Strobes, drive_changed, high};

const D: usize = 0;
const A: usize = 1;
const CS: usize = 2;
const RD: usize = 3;
const WR: usize = 4;
const RESET: usize = 5;
const PA: usize = 6;
const PB: usize = 7;
const PC: usize = 8;

/// Port C's bits as handshake lines. A port's strobe, or the peripheral's
/// acknowledge, comes in where its interrupt enable is read and written.
const INTR_B: u8 = 0x01;
const FULL_B: u8 = 0x02;
const STROBE_B: u8 = 0x04;
const INTR_A: u8 = 0x08;
const STB_A: u8 = 0x10;
const IBF_A: u8 = 0x20;
const ACK_A: u8 = 0x40;
const OBF_A: u8 = 0x80;

/// The mode after a reset: every port an input.
const RESET_MODE: u8 = 0x9b;

/// Intel 8255, as Intersil's 82C55A.
///
/// Pins: `d`, `a` (2 bits: port A, B, C, control), `cs_n`, `rd_n`, `wr_n`,
/// `reset` (high), and the ports `pa`, `pb` and `pc`. What is not driven
/// reads high; `reset` and `cs_n` left open are low.
///
/// Mode 0 has plain ports, mode 1 ports with a strobe, a full flag and an
/// interrupt request on port C, and mode 2, only for port A, one port both
/// ways. Written with bit 7 off, the control address sets or resets a bit
/// of port C, or an interrupt enable where a strobe comes in.
#[derive(Clone)]
pub struct Ppi8255 {
    strobes: Strobes,
    /// The address of a read or a write as it began.
    address: u8,
    mode: u8,
    /// What was written to the ports.
    out: [u8; 3],
    /// What was strobed into ports A and B.
    latched: [u8; 2],
    /// The interrupt enables, as the bits of the strobes they belong to.
    enables: u8,
    /// `IBF_A`, `OBF_A` and `FULL_B` while that buffer has a byte. The two
    /// output flags are low then on the pin.
    full: u8,
    /// The strobes as they last were.
    strobed: u8,
    /// A read or a write that takes back an interrupt request goes on.
    served: u8,
    shown: [Option<(u64, u64)>; 4],
}

/// How the bits of port C are used in a mode.
#[derive(Clone, Copy)]
struct Use {
    /// Handshake lines that go out, and those that come in.
    signals: u8,
    strobes: u8,
    /// The bits that are plain outputs.
    outputs: u8,
    /// Those of them that a write to port C reaches.
    written: u8,
}

impl Ppi8255 {
    pub fn new() -> Ppi8255 {
        Ppi8255 {
            strobes: Strobes::default(),
            address: 0,
            mode: RESET_MODE,
            out: [0; 3],
            latched: [0; 2],
            enables: 0,
            full: 0,
            strobed: 0,
            served: 0,
            shown: [None; 4],
        }
    }

    fn set_mode(&mut self, mode: u8) {
        *self = Ppi8255 {
            strobes: self.strobes,
            address: self.address,
            mode,
            shown: self.shown,
            ..Ppi8255::new()
        };
    }

    fn a_mode(&self) -> u8 {
        (self.mode >> 5 & 3).min(2)
    }

    fn a_in(&self) -> bool {
        self.mode & 0x10 != 0
    }

    fn b_strobed(&self) -> bool {
        self.mode & 0x04 != 0
    }

    fn b_in(&self) -> bool {
        self.mode & 0x02 != 0
    }

    #[inline]
    fn port_c(&self) -> Use {
        let (signals_a, strobes_a) = match (self.a_mode(), self.a_in()) {
            (0, _) => (0, 0),
            (1, true) => (INTR_A | IBF_A, STB_A),
            (1, false) => (INTR_A | OBF_A, ACK_A),
            _ => (INTR_A | IBF_A | OBF_A, STB_A | ACK_A),
        };
        let (signals_b, strobes_b) = if self.b_strobed() { (INTR_B | FULL_B, STROBE_B) } else { (0, 0) };
        let (signals, strobes) = (signals_a | signals_b, strobes_a | strobes_b);
        let upper = if self.mode & 0x08 == 0 { 0xf0 } else { 0 };
        let lower = if self.mode & 0x01 == 0 { 0x0f } else { 0 };
        let outputs = (upper | lower) & !signals & !strobes;
        // Beside handshake lines, bits are only set and reset one by one.
        let plain = if self.a_mode() == 0 { 0xf0 } else { 0 } | if self.b_strobed() { 0 } else { 0x0f };
        Use { signals, strobes, outputs, written: outputs & plain }
    }

    /// The handshake lines that go out.
    #[inline]
    fn signals(&self, strobed: u8) -> u8 {
        // A request: the buffer has a byte to read, or room for one, the
        // strobe is over and the request is neither masked nor served.
        let ready = |strobe: u8, full: bool| {
            full && self.enables & strobe != 0 && strobed & strobe == 0 && self.served & strobe == 0
        };
        let (into_a, from_a) = (self.a_mode() == 2 || self.a_in(), self.a_mode() == 2 || !self.a_in());
        let a =
            into_a && ready(STB_A, self.full & IBF_A != 0) || from_a && ready(ACK_A, self.full & OBF_A == 0);
        let b_full = self.full & FULL_B != 0;
        let b = ready(STROBE_B, b_full == self.b_in());
        let b_flag = if b_full == self.b_in() { FULL_B } else { 0 };
        let flags = self.full & IBF_A | !self.full & OBF_A | b_flag;
        flags | if a { INTR_A } else { 0 } | if b { INTR_B } else { 0 }
    }

    /// The strobes that are on: low, and in use as strobes.
    #[inline]
    fn strobes_on(&self, ctx: &impl Pins) -> u8 {
        !ctx.pulled_up(PC) as u8 & self.port_c().strobes
    }

    #[inline]
    fn read(&self, ctx: &impl Pins) -> u8 {
        let pins = |pin| ctx.pulled_up(pin) as u8;
        match self.address {
            0 => match (self.a_mode(), self.a_in()) {
                (0, true) => pins(PA),
                (1, true) | (2, _) => self.latched[0],
                _ => self.out[0],
            },
            1 => match (self.b_strobed(), self.b_in()) {
                (false, true) => pins(PB),
                (true, true) => self.latched[1],
                _ => self.out[1],
            },
            2 => {
                let c = self.port_c();
                let inputs = !(c.signals | c.strobes | c.outputs);
                self.signals(self.strobed) & c.signals
                    | self.enables & c.strobes
                    | self.out[2] & c.outputs
                    | pins(PC) & inputs
            }
            _ => self.mode | 0x80,
        }
    }

    /// The strobes whose requests a read or a write at `address` serves.
    fn serves(&self, write: bool) -> u8 {
        match (self.address, write) {
            (0, false) => STB_A,
            (0, true) => ACK_A,
            (1, write) if write != self.b_in() => STROBE_B,
            _ => 0,
        }
    }

    fn write(&mut self, byte: u8) {
        match self.address {
            0 => {
                self.out[0] = byte;
                if self.a_mode() == 2 || self.a_mode() == 1 && !self.a_in() {
                    self.full |= OBF_A;
                }
            }
            1 => {
                self.out[1] = byte;
                if self.b_strobed() && !self.b_in() {
                    self.full |= FULL_B;
                }
            }
            2 => {
                let written = self.port_c().written;
                self.out[2] = self.out[2] & !written | byte & written;
            }
            _ if byte & 0x80 != 0 => self.set_mode(byte & 0x7f | 0x80),
            _ => {
                let (bit, c) = (1u8 << (byte >> 1 & 7), self.port_c());
                let into = |word: &mut u8, on: bool| *word = *word & !bit | if on { bit } else { 0 };
                let on = byte & 1 != 0;
                if c.strobes & bit != 0 {
                    into(&mut self.enables, on);
                } else if c.outputs & bit != 0 {
                    into(&mut self.out[2], on);
                } else if c.signals & bit & (IBF_A | OBF_A | FULL_B) != 0 {
                    let low_if_full = bit == OBF_A || bit == FULL_B && !self.b_in();
                    into(&mut self.full, on != low_if_full);
                }
            }
        }
    }

    /// Takes in what comes with the strobes.
    #[inline]
    fn follow_strobes(&mut self, ctx: &impl Pins) {
        let on = self.strobes_on(ctx);
        // What is there as a strobe ends counts.
        let taken = on | self.strobed;
        if taken & STB_A != 0 {
            self.latched[0] = ctx.pulled_up(PA) as u8;
        }
        if taken & STROBE_B != 0 && self.b_in() {
            self.latched[1] = ctx.pulled_up(PB) as u8;
        }
        if on & STB_A != 0 {
            self.full |= IBF_A;
        }
        if on & ACK_A != 0 {
            self.full &= !OBF_A;
        }
        if on & STROBE_B != 0 {
            self.full = if self.b_in() { self.full | FULL_B } else { self.full & !FULL_B };
        }
        self.strobed = on;
    }

    #[inline]
    fn show(&mut self, ctx: &mut impl Pins) {
        let c = self.port_c();
        let a_on = match self.a_mode() {
            2 => self.strobed & ACK_A != 0,
            _ => !self.a_in(),
        };
        let levels = self.signals(self.strobed) & c.signals | self.out[2] & c.outputs;
        let all = |on: bool| if on { 0xff } else { 0 };
        drive_changed(ctx, PA, 8, &mut self.shown[0], self.out[0].into(), all(a_on));
        let b_out = all(!self.b_in());
        drive_changed(ctx, PB, 8, &mut self.shown[1], self.out[1].into(), b_out);
        drive_changed(ctx, PC, 8, &mut self.shown[2], levels.into(), (c.signals | c.outputs).into());
    }

    fn start(&mut self, ctx: &mut impl Pins) {
        drive_changed(ctx, D, 8, &mut self.shown[3], 0, 0);
        self.run(ctx);
    }

    #[inline(always)]
    fn run(&mut self, ctx: &mut impl Pins) {
        if high(ctx, RESET, false) {
            self.set_mode(RESET_MODE);
        }
        let selected = !high(ctx, CS, false);
        let (read, write) = (selected && !high(ctx, RD, true), selected && !high(ctx, WR, true));
        if (read || write) && !self.strobes.active() {
            self.address = ctx.pulled_up(A) as u8 & 3;
            self.served = self.serves(write && !read);
        }
        self.follow_strobes(ctx);
        match self.strobes.step(read, write) {
            Access::ReadStart => {
                let byte = self.read(ctx);
                drive_changed(ctx, D, 8, &mut self.shown[3], byte.into(), 0xff);
            }
            Access::ReadEnd => {
                drive_changed(ctx, D, 8, &mut self.shown[3], 0, 0);
                // The buffer that was read is empty, unless it is strobed.
                let emptied = match self.served & !self.strobed {
                    STB_A => IBF_A,
                    STROBE_B => FULL_B,
                    _ => 0,
                };
                self.full &= !emptied;
            }
            Access::Write => self.write(ctx.pulled_up(D) as u8),
            Access::None => {}
        }
        if !self.strobes.active() {
            self.served = 0;
        }
        self.show(ctx);
    }
}

impl Default for Ppi8255 {
    fn default() -> Ppi8255 {
        Ppi8255::new()
    }
}

impl Component for Ppi8255 {
    dls_core::snapshot_by_clone!();
    bit_code!("io::Ppi8255");

    fn is_timeless(&self) -> bool {
        true
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn type_name(&self) -> &'static str {
        "8255"
    }

    fn pins(&self) -> Vec<PinSpec> {
        let sampled_io = |name: &'static str| PinSpec { sampled: true, ..PinSpec::inout(name, 8) };
        vec![
            sampled_io("d"),
            PinSpec::sampled("a", 2),
            PinSpec::input("cs_n", 1),
            PinSpec::input("rd_n", 1),
            PinSpec::input("wr_n", 1),
            PinSpec::input("reset", 1),
            sampled_io("pa"),
            sampled_io("pb"),
            PinSpec::inout("pc", 8),
        ]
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

impl BitCode for Ppi8255 {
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
        let mut rig = Rig::new(|| Box::new(Ppi8255::new()));
        rig.set("rd_n", 1).set("wr_n", 1).set("cs_n", 0).set("reset", 1).set("reset", 0);
        rig
    }

    fn write(rig: &mut Rig, a: u64, byte: u64) {
        rig.set("a", a).set("d", byte).set("wr_n", 0).set("wr_n", 1).float("d");
    }

    fn read(rig: &mut Rig, a: u64) -> u64 {
        rig.set("a", a).set("rd_n", 0);
        let byte = rig.get("d").expect("the bus is driven");
        rig.set("rd_n", 1);
        assert_eq!(rig.get("d"), None);
        byte
    }

    /// A bit of port C, if it is driven.
    fn c(rig: &Rig, bit: u32) -> Option<u64> {
        rig.bit("pc", bit)
    }

    #[test]
    fn mode_0_has_sixteen_ways_of_ports() {
        for way in 0..16u64 {
            let mut rig = rig();
            assert_eq!((rig.get("pa"), rig.get("pb"), rig.get("pc")), (None, None, None), "inputs at reset");
            // D4 port A, D3 upper C, D1 port B, D0 lower C: 1 is an input.
            let mode = 0x80 | (way & 0b1100) << 1 | way & 0b11;
            write(&mut rig, 3, mode);
            assert_eq!(read(&mut rig, 3), mode);
            rig.set("pa", 0x12).set("pb", 0x34).set("pc", 0x56);
            for (port, byte) in [(0, 0xa9), (1, 0xb8), (2, 0xc7)] {
                write(&mut rig, port, byte);
            }
            for (port, name, bit, written, outside) in
                [(0, "pa", 0x10, 0xa9, 0x12), (1, "pb", 0x02, 0xb8, 0x34)]
            {
                let input = mode & bit != 0;
                assert_eq!(rig.get(name), (!input).then_some(written), "{name} in {mode:x}");
                assert_eq!(read(&mut rig, port), if input { outside } else { written }, "{name} in {mode:x}");
            }
            let (upper, lower) = (if mode & 8 == 0 { 0xf0 } else { 0 }, if mode & 1 == 0 { 0x0f } else { 0 });
            let out = upper | lower;
            assert_eq!(read(&mut rig, 2), 0xc7 & out | 0x56 & !out, "port C in {mode:x}");
            for bit in 0..8 {
                assert_eq!(c(&rig, bit), (out >> bit & 1 == 1).then_some(0xc7 >> bit & 1));
            }
        }
    }

    #[test]
    fn bits_of_port_c_are_set_and_reset() {
        let mut rig = rig();
        write(&mut rig, 3, 0x80);
        write(&mut rig, 3, 0x0b); // set bit 5
        write(&mut rig, 3, 0x05); // set bit 2
        assert_eq!(rig.get("pc"), Some(0x24));
        write(&mut rig, 3, 0x0a);
        assert_eq!(rig.get("pc"), Some(0x04));
        // A new mode clears the outputs.
        write(&mut rig, 0, 0xff);
        write(&mut rig, 3, 0x80);
        assert_eq!((rig.get("pa"), rig.get("pc")), (Some(0), Some(0)));
    }

    #[test]
    fn mode_1_strobes_into_both_ports() {
        // Port, mode, strobe, full flag, request.
        for (port, name, strobe, full, request) in [(0, "pa", 4, 5, 3), (1, "pb", 2, 1, 0)] {
            let mut rig = rig();
            rig.set("pc", 0xff);
            write(&mut rig, 3, 0xb7);
            assert_eq!((c(&rig, full), c(&rig, request), c(&rig, strobe)), (Some(0), Some(0), None));
            write(&mut rig, 3, strobe as u64 * 2 + 1);
            assert_eq!(read(&mut rig, 2) >> strobe & 1, 1, "the enable is read where the strobe is");
            rig.set(name, 0x5a).set("pc", 0xff & !(1 << strobe));
            assert_eq!((c(&rig, full), c(&rig, request)), (Some(1), Some(0)));
            rig.set(name, 0x5b).set("pc", 0xff).set(name, 0);
            assert_eq!((c(&rig, full), c(&rig, request)), (Some(1), Some(1)));
            // The request goes as the read begins, the flag as it ends.
            rig.set("a", port).set("rd_n", 0);
            assert_eq!((rig.get("d"), c(&rig, full), c(&rig, request)), (Some(0x5b), Some(1), Some(0)));
            rig.set("rd_n", 1);
            assert_eq!((c(&rig, full), c(&rig, request)), (Some(0), Some(0)));
        }
    }

    #[test]
    fn mode_1_hands_out_from_both_ports() {
        for (port, name, ack, full, request) in [(0, "pa", 6, 7, 3), (1, "pb", 2, 1, 0)] {
            let mut rig = rig();
            rig.set("pc", 0xff);
            write(&mut rig, 3, 0xa4);
            assert_eq!((c(&rig, full), c(&rig, request)), (Some(1), Some(0)), "empty, and masked");
            write(&mut rig, 3, ack as u64 * 2 + 1);
            assert_eq!(c(&rig, request), Some(1), "room for a byte");
            rig.set("a", port).set("d", 0x77).set("wr_n", 0);
            assert_eq!((c(&rig, full), c(&rig, request)), (Some(1), Some(0)));
            rig.set("wr_n", 1).float("d");
            assert_eq!((rig.get(name), c(&rig, full), c(&rig, request)), (Some(0x77), Some(0), Some(0)));
            rig.set("pc", 0xff & !(1 << ack));
            assert_eq!((c(&rig, full), c(&rig, request)), (Some(1), Some(0)));
            rig.set("pc", 0xff);
            assert_eq!((c(&rig, full), c(&rig, request)), (Some(1), Some(1)));
        }
    }

    #[test]
    fn beside_handshakes_the_rest_of_port_c_is_plain() {
        let mut rig = rig();
        rig.set("pc", 0xff);
        // Port A strobed in, C7 and C6 outputs; port B plain.
        write(&mut rig, 3, 0xb0);
        write(&mut rig, 2, 0xff);
        assert_eq!((c(&rig, 7), c(&rig, 6)), (Some(0), Some(0)), "not by a write");
        assert_eq!((c(&rig, 2), c(&rig, 1), c(&rig, 0)), (Some(1), Some(1), Some(1)));
        write(&mut rig, 3, 0x0f);
        assert_eq!((c(&rig, 7), c(&rig, 6)), (Some(1), Some(0)), "by set and reset");
    }

    #[test]
    fn mode_2_goes_both_ways() {
        let mut rig = rig();
        rig.set("pc", 0xff);
        write(&mut rig, 3, 0xc0);
        write(&mut rig, 3, 0x0d); // the enable of output, C6
        write(&mut rig, 3, 0x09); // and of input, C4
        write(&mut rig, 0, 0x99);
        assert_eq!((rig.get("pa"), c(&rig, 7), c(&rig, 3)), (None, Some(0), Some(0)));
        rig.set("pc", 0xbf);
        assert_eq!((rig.get("pa"), c(&rig, 7)), (Some(0x99), Some(1)), "out while acknowledged");
        rig.set("pc", 0xff);
        assert_eq!((rig.get("pa"), c(&rig, 3)), (None, Some(1)));
        write(&mut rig, 0, 0x98);
        rig.set("pa", 0x42).set("pc", 0xef).set("pc", 0xff);
        assert_eq!((c(&rig, 5), c(&rig, 3)), (Some(1), Some(1)));
        assert_eq!(read(&mut rig, 2) & 0xf8, 0x78, "both enables, the input's flag, the request");
        assert_eq!(read(&mut rig, 0), 0x42);
        assert_eq!((c(&rig, 5), c(&rig, 3)), (Some(0), Some(0)));
    }

    #[test]
    fn two_state_code_does_the_same() {
        let mut rig = rig();
        rig.random(0x8255, 60_000, &[("reset", 9), ("cs_n", 3)]);
    }
}
