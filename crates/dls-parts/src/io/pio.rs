//! The Z80 PIO: two 8-bit ports with handshakes that interrupt with a
//! vector. See [`Z80Pio`].

use dls_core::{BitCode, Component, Delay, EvalContext, Logic, NS, PinBits, PinSpec};

use super::bus::{Access, Bits, Pins, Strobes, drive_bit, drive_changed, drive_irq, high};
use super::daisy::{Daisy, Lines};

const D: usize = 0;
const BA: usize = 1;
const CD: usize = 2;
const CE: usize = 3;
const M1: usize = 4;
const IORQ: usize = 5;
const RD: usize = 6;
const CLK: usize = 7;
const IEI: usize = 8;
/// Port A's pins, and port B's.
const PORT: [usize; 2] = [9, 10];
const STROBE: [usize; 2] = [11, 12];
const IEO: usize = 13;
const INT: usize = 14;
const READY: [usize; 2] = [15, 16];

const LINES: Lines = Lines { d: D, m1_n: M1, iorq_n: IORQ, rd_n: RD, iei: IEI };

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Output,
    Input,
    /// Port A alone, with the handshake of both.
    Both,
    Control,
}

/// What the next control word is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Expects {
    Anything,
    Directions,
    Mask,
}

#[derive(Clone)]
struct Port {
    mode: Mode,
    expects: Expects,
    out: u8,
    latched: u8,
    /// In control mode, the pins that are inputs.
    inputs: u8,
    /// The pins that are not watched for an interrupt.
    masked: u8,
    interrupts: bool,
    /// Every watched pin must be active, not just one of them.
    all: bool,
    active_high: bool,
    /// Whether the pins last were as they are for an interrupt.
    matched: bool,
    vector: u8,
}

impl Port {
    fn new() -> Port {
        Port {
            mode: Mode::Input,
            expects: Expects::Anything,
            out: 0,
            latched: 0,
            inputs: 0xff,
            masked: 0xff,
            interrupts: false,
            all: false,
            active_high: false,
            matched: false,
            vector: 0,
        }
    }

    /// Whether the pins are as they are for an interrupt in control mode.
    #[inline]
    fn matches(&self, pins: u8) -> bool {
        let active = if self.active_high { pins } else { !pins };
        let watched = !self.masked;
        self.mode == Mode::Control
            && watched != 0
            && if self.all { active & watched == watched } else { active & watched != 0 }
    }
}

/// A ready line and its strobe. Port B's are those of port A's input when
/// that goes both ways.
#[derive(Clone)]
struct Handshake {
    strobe: bool,
    /// Ready as it is to be, and as it is: it follows a falling clock.
    wanted: bool,
    ready: bool,
}

/// Zilog Z80 PIO.
///
/// Pins: `d`, `ba` (port B, not A), `cd` (control, not data), `ce_n`,
/// `m1_n`, `iorq_n`, `rd_n`, `clk`, `iei` and `ieo` (the interrupts' daisy
/// chain; open is high), `int_n` (open drain), the ports `pa` and `pb`, and
/// for each its handshake, `astb_n` and `ardy`, `bstb_n` and `brdy`. What
/// is not driven reads high.
///
/// Modes 0 to 3 are output, input, both ways (port A alone) and control:
/// in that each pin has its direction, and the ones that are watched
/// interrupt. There is no reset pin: M1 without a read or an acknowledge
/// resets it.
#[derive(Clone)]
pub struct Z80Pio {
    strobes: Strobes,
    /// The port and whether it is its control word, as an access began.
    port: usize,
    control: bool,
    ports: [Port; 2],
    handshakes: [Handshake; 2],
    daisy: Daisy,
    clk: Logic,
    shown: Option<(u64, u64)>,
    shown_ports: [Option<(u64, u64)>; 2],
    shown_ready: [Option<bool>; 2],
    int: Option<bool>,
    ieo: Option<bool>,
}

impl Z80Pio {
    pub fn new() -> Z80Pio {
        let handshake = Handshake { strobe: false, wanted: false, ready: false };
        Z80Pio {
            strobes: Strobes::default(),
            port: 0,
            control: false,
            ports: [Port::new(), Port::new()],
            handshakes: [handshake.clone(), handshake],
            daisy: Daisy::new(),
            clk: Logic::X,
            shown: None,
            shown_ports: [None; 2],
            shown_ready: [None; 2],
            int: None,
            ieo: None,
        }
    }

    fn reset(&mut self) {
        self.ports = self.ports.clone().map(|p| Port { vector: p.vector, ..Port::new() });
        for handshake in &mut self.handshakes {
            (handshake.wanted, handshake.ready) = (false, false);
        }
        self.daisy = Daisy::new();
    }

    /// Which handshake a port's data has as it is written, or as it is
    /// read.
    fn handshake(&self, port: usize, write: bool) -> Option<usize> {
        match (self.ports[port].mode, write) {
            (Mode::Output, true) | (Mode::Input, false) => Some(port),
            (Mode::Both, write) => Some(!write as usize),
            _ => None,
        }
    }

    fn write_control(&mut self, byte: u8) {
        let n = self.port;
        let port = &mut self.ports[n];
        match std::mem::replace(&mut port.expects, Expects::Anything) {
            Expects::Directions => port.inputs = byte,
            Expects::Mask => port.masked = byte,
            Expects::Anything if byte & 1 == 0 => port.vector = byte,
            Expects::Anything => match byte & 0x0f {
                0x0f => {
                    port.mode = match byte >> 6 {
                        0 => Mode::Output,
                        1 => Mode::Input,
                        // Port B cannot.
                        2 if n == 1 => return,
                        2 => Mode::Both,
                        _ => {
                            port.expects = Expects::Directions;
                            Mode::Control
                        }
                    };
                    port.matched = false;
                    // Port B's handshake may be in use for port A.
                    if n == 0 || self.ports[0].mode != Mode::Both {
                        self.handshakes[n].wanted = false;
                    }
                }
                0x07 => {
                    port.interrupts = byte & 0x80 != 0;
                    port.all = byte & 0x40 != 0;
                    port.active_high = byte & 0x20 != 0;
                    if byte & 0x10 != 0 {
                        port.expects = Expects::Mask;
                        port.masked = 0xff;
                        port.matched = false;
                        self.daisy.withdraw(n as u8);
                    }
                }
                0x03 => port.interrupts = byte & 0x80 != 0,
                _ => {}
            },
        }
    }

    #[inline]
    fn read(&mut self, ctx: &impl Pins) -> u8 {
        let port = &self.ports[self.port];
        match port.mode {
            // Control words are not read; what comes is not specified.
            _ if self.control => 0xff,
            Mode::Output => port.out,
            Mode::Input | Mode::Both => port.latched,
            Mode::Control => ctx.pulled_up(PORT[self.port]) as u8 & port.inputs | port.out & !port.inputs,
        }
    }

    /// The handshake lines that come in.
    #[inline]
    fn follow_strobes(&mut self, ctx: &impl Pins) {
        let both = self.ports[0].mode == Mode::Both;
        for n in 0..2 {
            let on = !high(ctx, STROBE[n], true);
            let was = std::mem::replace(&mut self.handshakes[n].strobe, on);
            if !on && !was {
                continue;
            }
            // Which port it is for, and whether bytes come in with it.
            let (port, input) = match self.ports[n].mode {
                _ if both => (0, n == 1),
                Mode::Output => (n, false),
                Mode::Input => (n, true),
                _ => continue,
            };
            if input {
                self.ports[port].latched = ctx.pulled_up(PORT[port]) as u8;
            }
            if was && !on {
                self.handshakes[n].wanted = false;
                self.daisy.ask(n as u8);
            }
        }
    }

    fn start(&mut self, ctx: &mut impl Pins) {
        for n in 0..2 {
            self.handshakes[n].strobe = !high(ctx, STROBE[n], true);
        }
        self.run(ctx);
    }

    #[inline(always)]
    fn run(&mut self, ctx: &mut impl Pins) {
        let fell = std::mem::replace(&mut self.clk, ctx.level(CLK)) == Logic::One && self.clk == Logic::Zero;
        self.follow_strobes(ctx);

        let selected = !high(ctx, CE, false) && !high(ctx, IORQ, true) && high(ctx, M1, true);
        let read = selected && !high(ctx, RD, true);
        if selected && !self.strobes.active() {
            (self.port, self.control) = (high(ctx, BA, true) as usize, high(ctx, CD, true));
        }
        let access = self.strobes.step(read, selected && !read);
        // Not ready while the processor is at the port's data.
        let handshake =
            if self.control { None } else { self.handshake(self.port, !read && access != Access::ReadEnd) };
        let at_data = if self.strobes.active() { handshake } else { None };
        match access {
            Access::ReadEnd => {
                if let Some(n) = handshake {
                    self.handshakes[n].wanted = true;
                }
            }
            Access::Write => {
                let byte = ctx.pulled_up(D) as u8;
                if self.control {
                    self.write_control(byte);
                } else {
                    self.ports[self.port].out = byte;
                    if let Some(n) = handshake {
                        self.handshakes[n].wanted = true;
                    }
                }
            }
            _ => {}
        }

        for n in 0..2 {
            let matched = self.ports[n].matches(ctx.pulled_up(PORT[n]) as u8);
            if matched && !std::mem::replace(&mut self.ports[n].matched, matched) {
                self.daisy.ask(n as u8);
            }
            self.ports[n].matched = matched;
            let handshake = &mut self.handshakes[n];
            if at_data == Some(n) {
                handshake.ready = false;
            } else if fell {
                handshake.ready = handshake.wanted;
            }
        }
        let enabled = self.ports[0].interrupts as u8 | (self.ports[1].interrupts as u8) << 1;
        if self.daisy.follow(ctx, LINES, enabled).lone_m1 {
            self.reset();
        }

        let byte = match self.daisy.answering() {
            Some(n) => Some(self.ports[n as usize].vector),
            None if access == Access::ReadStart => Some(self.read(ctx)),
            // What was read stays as it was.
            None if read => self.shown.map(|(byte, _)| byte as u8),
            None => None,
        };
        let (byte, on) = byte.map_or((0, 0), |byte| (byte.into(), 0xff));
        drive_changed(ctx, D, 8, &mut self.shown, byte, on);
        for n in 0..2 {
            let on = match self.ports[n].mode {
                Mode::Output => 0xff,
                Mode::Both if self.handshakes[0].strobe => 0xff,
                Mode::Control if self.ports[n].expects != Expects::Directions => !self.ports[n].inputs,
                _ => 0,
            };
            drive_changed(ctx, PORT[n], 8, &mut self.shown_ports[n], self.ports[n].out.into(), on.into());
            drive_bit(ctx, READY[n], &mut self.shown_ready[n], self.handshakes[n].ready);
        }
        let asks = self.daisy.asks(ctx, LINES, enabled);
        drive_irq(ctx, INT, &mut self.int, asks);
        let enables_next = self.daisy.enables_next(ctx, LINES, enabled);
        drive_bit(ctx, IEO, &mut self.ieo, enables_next);
    }
}

impl Default for Z80Pio {
    fn default() -> Z80Pio {
        Z80Pio::new()
    }
}

impl Component for Z80Pio {
    dls_core::snapshot_by_clone!();
    bit_code!("io::Z80Pio");

    fn is_timeless(&self) -> bool {
        true
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn type_name(&self) -> &'static str {
        "z80pio"
    }

    fn pins(&self) -> Vec<PinSpec> {
        let mut pins = vec![
            PinSpec { sampled: true, ..PinSpec::inout("d", 8) },
            PinSpec::sampled("ba", 1),
            PinSpec::sampled("cd", 1),
        ];
        pins.extend(["ce_n", "m1_n", "iorq_n", "rd_n", "clk", "iei"].map(|p| PinSpec::input(p, 1)));
        pins.extend(["pa", "pb"].map(|p| PinSpec::inout(p, 8)));
        pins.extend(["astb_n", "bstb_n"].map(|p| PinSpec::input(p, 1)));
        pins.extend(["ieo", "int_n", "ardy", "brdy"].map(|p| PinSpec::output(p, 1)));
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

impl BitCode for Z80Pio {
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
        let mut rig = Rig::new(|| Box::new(Z80Pio::new()));
        for pin in ["m1_n", "iorq_n", "rd_n", "ce_n", "iei", "astb_n", "bstb_n"] {
            rig.set(pin, 1);
        }
        rig.set("clk", 0);
        rig
    }

    /// Port 0 or 1, `control` or data. The clock pulse after it is in it.
    fn write(rig: &mut Rig, port: u64, control: bool, byte: u64) {
        rig.set("ba", port).set("cd", control as u64).set("d", byte).set("ce_n", 0).set("iorq_n", 0);
        rig.set("iorq_n", 1).set("ce_n", 1).float("d").set("clk", 1).set("clk", 0);
    }

    fn read(rig: &mut Rig, port: u64) -> u64 {
        rig.set("ba", port).set("cd", 0).set("ce_n", 0).set("iorq_n", 0).set("rd_n", 0);
        let byte = rig.get("d").expect("the bus is driven");
        rig.set("rd_n", 1).set("iorq_n", 1).set("ce_n", 1).set("clk", 1).set("clk", 0);
        byte
    }

    fn strobe(rig: &mut Rig, name: &str) {
        rig.set(name, 0).set(name, 1).set("clk", 1).set("clk", 0);
    }

    fn acknowledge(rig: &mut Rig) -> Option<u64> {
        rig.set("m1_n", 0).set("iorq_n", 0);
        let vector = rig.get("d");
        rig.set("iorq_n", 1).set("m1_n", 1);
        vector
    }

    fn reti(rig: &mut Rig) {
        for opcode in [0xed, 0x4d] {
            rig.set("m1_n", 0).set("rd_n", 0).set("d", opcode).set("rd_n", 1).set("m1_n", 1).float("d");
        }
    }

    #[test]
    fn output_with_a_handshake() {
        for (port, pins, stb, rdy) in [(0, "pa", "astb_n", "ardy"), (1, "pb", "bstb_n", "brdy")] {
            let mut rig = rig();
            assert_eq!((rig.get(pins), rig.get(rdy)), (None, Some(0)), "an input at first");
            write(&mut rig, port, false, 0x3c); // before it is an output
            write(&mut rig, port, true, 0x40); // the vector
            write(&mut rig, port, true, 0x0f);
            write(&mut rig, port, true, 0x83); // may interrupt
            assert_eq!((rig.get(pins), rig.get(rdy)), (Some(0x3c), Some(0)));
            write(&mut rig, port, false, 0xc3);
            assert_eq!((rig.get(pins), rig.get(rdy)), (Some(0xc3), Some(1)));
            assert_eq!(read(&mut rig, port), 0xc3);
            assert_eq!(rig.get("int_n"), None);
            strobe(&mut rig, stb);
            assert_eq!((rig.get(rdy), rig.get("int_n")), (Some(0), Some(0)));
            assert_eq!(acknowledge(&mut rig), Some(0x40));
            assert_eq!((rig.get("int_n"), rig.get("ieo")), (None, Some(0)));
            reti(&mut rig);
            assert_eq!(rig.get("ieo"), Some(1));
        }
    }

    #[test]
    fn input_with_a_handshake() {
        for (port, pins, stb, rdy) in [(0, "pa", "astb_n", "ardy"), (1, "pb", "bstb_n", "brdy")] {
            let mut rig = rig();
            write(&mut rig, port, true, 0x4f);
            write(&mut rig, port, true, 0x87);
            read(&mut rig, port);
            assert_eq!(rig.get(rdy), Some(1), "ready once it has been read");
            rig.set(pins, 0x11).set(stb, 0).set(pins, 0x22).set(stb, 1).set(pins, 0x33);
            assert_eq!(rig.get(rdy), Some(1), "until the clock falls");
            rig.set("clk", 1).set("clk", 0);
            assert_eq!((rig.get(rdy), rig.get("int_n")), (Some(0), Some(0)));
            assert_eq!(read(&mut rig, port), 0x22);
            assert_eq!(rig.get(rdy), Some(1));
        }
    }

    #[test]
    fn port_a_goes_both_ways() {
        let mut rig = rig();
        write(&mut rig, 1, true, 0xcf); // port B for control, all inputs
        write(&mut rig, 1, true, 0xff);
        write(&mut rig, 0, true, 0x8f);
        write(&mut rig, 0, true, 0x10);
        write(&mut rig, 1, true, 0x20);
        write(&mut rig, 0, true, 0x83);
        write(&mut rig, 1, true, 0x83);
        write(&mut rig, 0, false, 0x5a);
        assert_eq!((rig.get("pa"), rig.get("ardy"), rig.get("brdy")), (None, Some(1), Some(0)));
        rig.set("astb_n", 0);
        assert_eq!(rig.get("pa"), Some(0x5a), "only with its strobe");
        rig.set("astb_n", 1);
        assert_eq!(rig.get("pa"), None);
        assert_eq!(acknowledge(&mut rig), Some(0x10));
        reti(&mut rig);
        rig.set("pa", 0x77);
        strobe(&mut rig, "bstb_n");
        rig.float("pa");
        assert_eq!(acknowledge(&mut rig), Some(0x20), "bytes that come in have port B's vector");
        assert_eq!((read(&mut rig, 0), rig.get("brdy")), (0x77, Some(1)));
    }

    #[test]
    fn control_mode_watches_pins() {
        let mut rig = rig();
        write(&mut rig, 1, true, 0xcf);
        write(&mut rig, 1, true, 0x0f); // the lower four are inputs
        write(&mut rig, 1, false, 0xa5);
        rig.set("pb", 0x06);
        assert_eq!((rig.bit("pb", 7), rig.bit("pb", 0)), (Some(1), None));
        assert_eq!((read(&mut rig, 1), rig.get("brdy")), (0xa6, Some(0)));
        // Any of bits 0 and 3, high.
        write(&mut rig, 1, true, 0xb7);
        write(&mut rig, 1, true, 0xf6);
        assert_eq!(rig.get("int_n"), None);
        rig.set("pb", 0x01);
        assert_eq!(rig.get("int_n"), Some(0));
        acknowledge(&mut rig);
        reti(&mut rig);
        rig.set("pb", 0x09).set("pb", 0x08);
        assert_eq!(rig.get("int_n"), None, "it has been so all along");
        rig.set("pb", 0x00).set("pb", 0x08);
        assert_eq!(rig.get("int_n"), Some(0));
        // Both of them, low.
        write(&mut rig, 1, true, 0xd7);
        write(&mut rig, 1, true, 0xf6);
        assert_eq!(rig.get("int_n"), None, "with a mask, what waited is dropped");
        rig.set("pb", 0x09).set("pb", 0x08);
        assert_eq!(rig.get("int_n"), None);
        rig.set("pb", 0x06);
        assert_eq!(rig.get("int_n"), Some(0));
    }

    #[test]
    fn port_a_goes_first_and_what_is_masked_waits() {
        let mut rig = rig();
        for port in [0, 1] {
            write(&mut rig, port, true, 0x60 + 2 * port);
            write(&mut rig, port, true, 0x4f);
        }
        write(&mut rig, 0, true, 0x83);
        strobe(&mut rig, "bstb_n");
        assert_eq!(rig.get("int_n"), None);
        write(&mut rig, 1, true, 0x83);
        assert_eq!(rig.get("int_n"), Some(0), "it was only waiting to be let");
        strobe(&mut rig, "astb_n");
        assert_eq!(acknowledge(&mut rig), Some(0x60));
        assert_eq!(rig.get("int_n"), None);
        reti(&mut rig);
        assert_eq!(acknowledge(&mut rig), Some(0x62));
        // M1 on its own resets all but the vectors.
        write(&mut rig, 0, true, 0x0f);
        rig.set("m1_n", 0).set("m1_n", 1);
        assert_eq!((rig.get("pa"), rig.get("ieo")), (None, Some(1)));
    }

    #[test]
    fn two_state_code_does_the_same() {
        rig().random(0x8420, 80_000, &[("ce_n", 3)]);
    }
}
