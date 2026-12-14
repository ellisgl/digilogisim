//! The 6522 VIA (versatile interface adapter): two 8-bit ports with
//! handshake lines, two timers and a shift register, on a 6500 bus.
//!
//! Everything runs on the bus clock, as in the chip: the timers count
//! `phi2` cycles, and the port and control lines are sampled once a cycle,
//! so the part is evaluated every cycle and the other inputs never wake
//! it. See [`Via6522`].

use dls_core::{BitIo, Codegen, Component, Delay, EvalContext, Logic, NS, PinSpec};

use super::bus::{BusCycle, Pins, bus_cycle, drive_bit, drive_changed, drive_irq, high};

const PHI2: usize = 0;
const CS1: usize = 1;
const CS2: usize = 2;
const RS: usize = 3;
const RW: usize = 4;
const D: usize = 5;
const IRQ: usize = 6;
const PA: usize = 7;
const PB: usize = 8;
const CA1: usize = 9;
const CA2: usize = 10;
const CB1: usize = 11;
const CB2: usize = 12;
const RES: usize = 13;

// Interrupt flag bits.
const IF_CA2: u8 = 0x01;
const IF_CA1: u8 = 0x02;
const IF_SR: u8 = 0x04;
const IF_CB2: u8 = 0x08;
const IF_CB1: u8 = 0x10;
const IF_T2: u8 = 0x20;
const IF_T1: u8 = 0x40;

/// MOS 6522 VIA, or the WDC W65C22S with a push-pull `irq_n`.
///
/// Pins: `phi2` (the bus clock), `cs1` (high) and `cs2_n` (low) select it
/// (unconnected = selected), `rs` (4 bits), `rw` (1 = read), `d`
/// (8 bits), `irq_n`, `pa` and `pb` (8 bits each; bits set in the data
/// direction register are driven, the rest read, and unconnected bits read
/// 1 as with the chip's pull-ups), `ca1`, `ca2`, `cb1`, `cb2`, and
/// `res_n` (low resets the registers, but not the timers or the shift
/// register).
///
/// Registers: 0 ORB / IRB, 1 ORA / IRA (with handshake), 2 DDRB, 3 DDRA,
/// 4 / 5 T1 counter, 6 / 7 T1 latches, 8 / 9 T2, 10 SR, 11 ACR, 12 PCR,
/// 13 IFR, 14 IER, 15 ORA / IRA without handshake. T1 counts down every
/// cycle, one-shot or free-running (N + 2 cycles a period), and can drive
/// PB7; T2 is one-shot, or counts falling edges on PB6. The shift register
/// shifts 8 bits, most significant first, in or out on CB2 with CB1 as the
/// clock, at the T2 rate, the bus rate, or an external CB1 clock.
#[derive(Clone)]
pub struct Via6522 {
    push_pull_irq: bool,
    ora: u8,
    orb: u8,
    ddra: u8,
    ddrb: u8,
    ira_latch: u8,
    irb_latch: u8,
    t1c: u16,
    t1l: u16,
    t1_armed: bool,
    t1_reload: bool,
    pb7: bool,
    t2c: u16,
    t2l_lo: u8,
    t2_armed: bool,
    sr: u8,
    /// Bits shifted since the shift started; 8 is done.
    sr_count: u8,
    sr_active: bool,
    /// Cycles to the next shift clock edge, at the T2 rate.
    sr_wait: u16,
    cb1_out: bool,
    cb2_shift: bool,
    acr: u8,
    pcr: u8,
    ifr: u8,
    ier: u8,
    ca2_out: bool,
    cb2_out: bool,
    /// Cycle ends left until a pulse-mode CA2 / CB2 goes high again: it
    /// is low for the cycle after the port access.
    ca2_pulse: u8,
    cb2_pulse: u8,
    prev: [bool; 5],
    prev_phi2: Logic,
    irq: Option<bool>,
    /// PA, PB, CA2, CB1 and CB2 as last driven.
    shown: [Option<(u64, u64)>; 5],
}

impl Via6522 {
    pub fn new(push_pull_irq: bool) -> Via6522 {
        Via6522 {
            push_pull_irq,
            ora: 0,
            orb: 0,
            ddra: 0,
            ddrb: 0,
            ira_latch: 0,
            irb_latch: 0,
            t1c: 0xffff,
            t1l: 0xffff,
            t1_armed: false,
            t1_reload: false,
            pb7: true,
            t2c: 0xffff,
            t2l_lo: 0xff,
            t2_armed: false,
            sr: 0,
            sr_count: 0,
            sr_active: false,
            sr_wait: 0,
            cb1_out: true,
            cb2_shift: true,
            acr: 0,
            pcr: 0,
            ifr: 0,
            ier: 0,
            ca2_out: true,
            cb2_out: true,
            ca2_pulse: 0,
            cb2_pulse: 0,
            prev: [true; 5],
            prev_phi2: Logic::X,
            irq: None,
            shown: [None; 5],
        }
    }

    fn reset(&mut self) {
        (self.ora, self.orb, self.ddra, self.ddrb) = (0, 0, 0, 0);
        (self.acr, self.pcr, self.ifr, self.ier) = (0, 0, 0, 0);
        self.t1_armed = false;
        self.t2_armed = false;
        self.sr_active = false;
        self.pb7 = true;
        self.cb1_out = true;
        (self.ca2_out, self.cb2_out, self.ca2_pulse, self.cb2_pulse) = (true, true, 0, 0);
    }

    /// A port's pins: unknown and floating bits read 1.
    fn pins(ctx: &impl Pins, pin: usize) -> u8 {
        ctx.pulled_up(pin) as u8
    }

    fn shift_mode(&self) -> u8 {
        (self.acr >> 2) & 7
    }

    /// CA2 / CB2 mode from the PCR: 0..3 inputs, 4 handshake, 5 pulse,
    /// 6 low, 7 high.
    fn ca2_mode(&self) -> u8 {
        (self.pcr >> 1) & 7
    }

    fn cb2_mode(&self) -> u8 {
        (self.pcr >> 5) & 7
    }

    fn read(&self, ctx: &impl Pins, rs: u8) -> u8 {
        match rs {
            0 => {
                let pins = if self.acr & 2 != 0 { self.irb_latch } else { Via6522::pins(ctx, PB) };
                (self.orb & self.ddrb) | (pins & !self.ddrb)
            }
            1 | 15 => {
                if self.acr & 1 != 0 {
                    self.ira_latch
                } else {
                    Via6522::pins(ctx, PA)
                }
            }
            2 => self.ddrb,
            3 => self.ddra,
            4 => self.t1c as u8,
            5 => (self.t1c >> 8) as u8,
            6 => self.t1l as u8,
            7 => (self.t1l >> 8) as u8,
            8 => self.t2c as u8,
            9 => (self.t2c >> 8) as u8,
            10 => self.sr,
            11 => self.acr,
            12 => self.pcr,
            13 => self.ifr | if self.irq_active() { 0x80 } else { 0 },
            _ => self.ier | 0x80,
        }
    }

    fn irq_active(&self) -> bool {
        self.ifr & self.ier & 0x7f != 0
    }

    /// Port A or B was read or written: clear its control flags, and
    /// start its handshake (a write only, for port B).
    fn port_access(&mut self, a: bool, write: bool) {
        if a {
            self.ifr &= !IF_CA1;
            if !matches!(self.ca2_mode(), 1 | 3) {
                self.ifr &= !IF_CA2;
            }
            match self.ca2_mode() {
                4 => self.ca2_out = false,
                5 => self.ca2_pulse = 2,
                _ => {}
            }
        } else {
            self.ifr &= !IF_CB1;
            if !matches!(self.cb2_mode(), 1 | 3) {
                self.ifr &= !IF_CB2;
            }
            match self.cb2_mode() {
                4 if write => self.cb2_out = false,
                5 if write => self.cb2_pulse = 2,
                _ => {}
            }
        }
    }

    fn start_shift(&mut self) {
        self.ifr &= !IF_SR;
        self.sr_count = 0;
        self.sr_active = self.shift_mode() != 0;
        self.sr_wait = self.t2l_lo as u16 + 2;
    }

    fn read_done(&mut self, rs: u8) {
        match rs {
            0 => self.port_access(false, false),
            1 => self.port_access(true, false),
            4 => self.ifr &= !IF_T1,
            8 => self.ifr &= !IF_T2,
            10 => self.start_shift(),
            _ => {}
        }
    }

    /// A register write. Returns which timers were loaded, so they do not
    /// count this cycle.
    fn write(&mut self, rs: u8, v: u8) -> (bool, bool) {
        match rs {
            0 => {
                self.orb = v;
                self.port_access(false, true);
            }
            1 => {
                self.ora = v;
                self.port_access(true, true);
            }
            15 => self.ora = v,
            2 => self.ddrb = v,
            3 => self.ddra = v,
            4 | 6 => self.t1l = (self.t1l & 0xff00) | v as u16,
            5 => {
                self.t1l = (self.t1l & 0x00ff) | (v as u16) << 8;
                self.t1c = self.t1l;
                self.ifr &= !IF_T1;
                self.t1_armed = true;
                self.t1_reload = false;
                if self.acr & 0x80 != 0 {
                    self.pb7 = false;
                }
                return (true, false);
            }
            7 => {
                self.t1l = (self.t1l & 0x00ff) | (v as u16) << 8;
                self.ifr &= !IF_T1;
            }
            8 => self.t2l_lo = v,
            9 => {
                self.t2c = (v as u16) << 8 | self.t2l_lo as u16;
                self.ifr &= !IF_T2;
                self.t2_armed = true;
                return (false, true);
            }
            10 => {
                self.sr = v;
                self.start_shift();
            }
            11 => self.acr = v,
            12 => self.pcr = v,
            13 => self.ifr &= !v,
            _ => {
                if v & 0x80 != 0 {
                    self.ier |= v & 0x7f;
                } else {
                    self.ier &= !v;
                }
            }
        }
        (false, false)
    }

    fn tick_t1(&mut self) {
        if self.t1_reload {
            self.t1c = self.t1l;
            self.t1_reload = false;
            return;
        }
        if self.t1c != 0 {
            self.t1c -= 1;
            return;
        }
        if self.t1_armed {
            self.ifr |= IF_T1;
            if self.acr & 0x40 != 0 {
                // Free-running: reload next cycle, and toggle PB7.
                self.t1_reload = true;
                self.pb7 = !self.pb7;
                return;
            }
            self.t1_armed = false;
            self.pb7 = true;
        }
        self.t1c = 0xffff;
    }

    /// One shift clock edge from the chip's own clock (T2 rate or the
    /// bus): CB1 falls and an output bit goes out, or rises and an input
    /// bit comes in.
    fn shift_edge(&mut self, cb2_in: bool) {
        self.cb1_out = !self.cb1_out;
        let mode = self.shift_mode();
        if !self.cb1_out {
            if mode >= 4 {
                self.cb2_shift = self.sr & 0x80 != 0;
                self.sr = self.sr.rotate_left(1);
            }
            return;
        }
        if mode < 4 {
            self.sr = self.sr << 1 | cb2_in as u8;
        }
        self.shift_counted();
    }

    fn shift_counted(&mut self) {
        self.sr_count += 1;
        if self.sr_count == 8 {
            if self.shift_mode() == 4 {
                // Free-running output: on and on, no interrupt.
                self.sr_count = 0;
            } else {
                self.ifr |= IF_SR;
                self.sr_active = false;
            }
        }
    }

    /// Everything that happens once a cycle, as phi2 falls.
    fn cycle(&mut self, ctx: &impl Pins, t1_loaded: bool, t2_loaded: bool) {
        let level = |pin| high(ctx, pin, true);
        let now = [level(CA1), level(CA2), level(CB1), level(CB2), Via6522::pins(ctx, PB) & 0x40 != 0];
        let prev = self.prev;
        let edge = |i: usize, positive: bool| now[i] != prev[i] && now[i] == positive;
        // CA1 / CB1: an interrupt flag, the input latch, and the end of
        // a handshake.
        if edge(0, self.pcr & 1 != 0) {
            self.ifr |= IF_CA1;
            self.ira_latch = Via6522::pins(ctx, PA);
            if self.ca2_mode() == 4 {
                self.ca2_out = true;
            }
        }
        let cb1_external = matches!(self.shift_mode(), 0 | 3 | 7);
        if cb1_external && edge(2, self.pcr & 0x10 != 0) {
            self.ifr |= IF_CB1;
            self.irb_latch = Via6522::pins(ctx, PB);
            if self.cb2_mode() == 4 {
                self.cb2_out = true;
            }
        }
        if self.ca2_mode() < 4 && edge(1, self.ca2_mode() >= 2) {
            self.ifr |= IF_CA2;
        }
        let cb2_input = self.shift_mode() < 4 && self.cb2_mode() < 4;
        if cb2_input && edge(3, self.cb2_mode() >= 2) {
            self.ifr |= IF_CB2;
        }

        // Timers.
        if !t1_loaded {
            self.tick_t1();
        }
        let t2_count = if self.acr & 0x20 != 0 { edge(4, false) } else { !t2_loaded };
        if t2_count {
            if self.acr & 0x20 != 0 {
                self.t2c = self.t2c.wrapping_sub(1);
                if self.t2c == 0 && self.t2_armed {
                    self.ifr |= IF_T2;
                    self.t2_armed = false;
                }
            } else if self.t2c == 0 {
                if self.t2_armed {
                    self.ifr |= IF_T2;
                    self.t2_armed = false;
                }
                self.t2c = 0xffff;
            } else {
                self.t2c -= 1;
            }
        }

        // The shift register.
        if self.sr_active || self.shift_mode() == 4 {
            match self.shift_mode() {
                1 | 4 | 5 => {
                    self.sr_wait = self.sr_wait.saturating_sub(1);
                    if self.sr_wait == 0 {
                        self.sr_wait = self.t2l_lo as u16 + 2;
                        self.shift_edge(now[3]);
                    }
                }
                2 | 6 => self.shift_edge(now[3]),
                3 | 7 if now[2] != prev[2] => {
                    // An external clock on CB1.
                    if !now[2] {
                        if self.shift_mode() == 7 {
                            self.cb2_shift = self.sr & 0x80 != 0;
                            self.sr = self.sr.rotate_left(1);
                        }
                    } else {
                        if self.shift_mode() == 3 {
                            self.sr = self.sr << 1 | now[3] as u8;
                        }
                        self.shift_counted();
                    }
                }
                _ => {}
            }
        }
        self.prev = now;
    }

    /// Drives the ports and control lines that have changed: this runs
    /// every cycle, and they seldom do.
    fn drive_outputs(&mut self, ctx: &mut impl Pins) {
        drive_changed(ctx, PA, 8, &mut self.shown[0], self.ora.into(), self.ddra.into());
        let (ddrb, orb) = if self.acr & 0x80 != 0 {
            (self.ddrb | 0x80, (self.orb & 0x7f) | (self.pb7 as u8) << 7)
        } else {
            (self.ddrb, self.orb)
        };
        drive_changed(ctx, PB, 8, &mut self.shown[1], orb.into(), ddrb.into());
        // A control line: its level, or let go as an input.
        let line = |level: Option<bool>| level.map_or((0, 0), |b| (b as u64, 1));
        let ca2 = line(match self.ca2_mode() {
            4 => Some(self.ca2_out),
            5 => Some(self.ca2_pulse == 0),
            6 => Some(false),
            7 => Some(true),
            _ => None,
        });
        drive_changed(ctx, CA2, 1, &mut self.shown[2], ca2.0, ca2.1);
        let cb1 = line(matches!(self.shift_mode(), 1 | 2 | 4 | 5 | 6).then_some(self.cb1_out));
        drive_changed(ctx, CB1, 1, &mut self.shown[3], cb1.0, cb1.1);
        let cb2 = line(if self.shift_mode() >= 4 {
            Some(self.cb2_shift)
        } else {
            match self.cb2_mode() {
                4 => Some(self.cb2_out),
                5 => Some(self.cb2_pulse == 0),
                6 => Some(false),
                7 => Some(true),
                _ => None,
            }
        });
        drive_changed(ctx, CB2, 1, &mut self.shown[4], cb2.0, cb2.1);
        let irq = self.irq_active();
        if self.push_pull_irq {
            drive_bit(ctx, IRQ, &mut self.irq, !irq);
        } else {
            drive_irq(ctx, IRQ, &mut self.irq, irq);
        }
    }

    /// [`Component::init`], four-state or two-state.
    fn start(&mut self, ctx: &mut impl Pins) {
        self.prev_phi2 = ctx.level(PHI2);
        ctx.put(D, 8, 0, 0);
        self.drive_outputs(ctx);
    }

    /// [`Component::evaluate`], four-state or two-state.
    #[inline]
    fn run(&mut self, ctx: &mut impl Pins) {
        let selected = high(ctx, CS1, true) && !high(ctx, CS2, false);
        let read = high(ctx, RW, true);
        let rs = ctx.number(RS).unwrap_or(0) as u8;
        let falling = self.prev_phi2 == Logic::One && ctx.level(PHI2) == Logic::Zero;
        let mut loaded = (false, false);
        match bus_cycle(ctx, &mut self.prev_phi2, PHI2, selected, read, D) {
            BusCycle::ReadStart => {
                let v = self.read(ctx, rs);
                ctx.put(D, 8, v.into(), 0xff);
            }
            BusCycle::ReadEnd => {
                self.read_done(rs);
                ctx.put(D, 8, 0, 0);
            }
            BusCycle::Write(v) => loaded = self.write(rs, v),
            BusCycle::None => {}
        }
        if !falling {
            return;
        }
        if !high(ctx, RES, true) {
            self.reset();
        } else {
            self.cycle(ctx, loaded.0, loaded.1);
            self.ca2_pulse = self.ca2_pulse.saturating_sub(1);
            self.cb2_pulse = self.cb2_pulse.saturating_sub(1);
        }
        self.drive_outputs(ctx);
    }
}

impl Component for Via6522 {
    dls_core::snapshot_by_clone!();

    fn type_name(&self) -> &'static str {
        "6522"
    }

    fn pins(&self) -> Vec<PinSpec> {
        let sampled_io = |name: &'static str, width| PinSpec { sampled: true, ..PinSpec::inout(name, width) };
        vec![
            PinSpec::input("phi2", 1),
            PinSpec::sampled("cs1", 1),
            PinSpec::sampled("cs2_n", 1),
            PinSpec::sampled("rs", 4),
            PinSpec::sampled("rw", 1),
            sampled_io("d", 8),
            PinSpec::output("irq_n", 1),
            sampled_io("pa", 8),
            sampled_io("pb", 8),
            PinSpec::sampled("ca1", 1),
            sampled_io("ca2", 1),
            sampled_io("cb1", 1),
            sampled_io("cb2", 1),
            PinSpec::sampled("res_n", 1),
        ]
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(40 * NS)
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        self.start(ctx);
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        self.run(ctx);
    }

    fn has_bits(&self) -> bool {
        true
    }

    fn init_bits(&mut self, io: &mut BitIo<'_>) {
        self.start(io);
    }

    #[inline]
    fn eval_bits(&mut self, io: &mut BitIo<'_>) {
        self.run(io);
    }

    fn codegen(&self) -> Option<Codegen> {
        Some(Codegen::new("dls_parts::io::Via6522"))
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
    use crate::Input;
    use dls_core::{Circuit, NullObserver, PartId, Simulator, Time, Value};

    const CYCLE: Time = 1000 * NS;

    /// A VIA on a bus driven by inputs, one input per port and control
    /// line (undriven unless set).
    struct Rig {
        sim: Simulator,
    }

    impl Rig {
        fn new() -> Rig {
            let mut c = Circuit::new("rig");
            let mut pins = Vec::new();
            for (name, width, start) in [
                ("phi2", 1, Some(0)),
                ("cs1", 1, Some(0)),
                ("rs", 4, Some(0)),
                ("rw", 1, Some(1)),
                ("d", 8, None),
                ("pa", 8, None),
                ("pb", 8, None),
                ("ca1", 1, None),
                ("ca2", 1, None),
                ("cb1", 1, None),
                ("cb2", 1, None),
            ] {
                let net = c.add_net(name, width).unwrap();
                let v = start.map_or(Value::z(width), |s| Value::from_u64(width, s));
                c.add_part(format!("{name}_in"), Box::new(Input::new(v)), &[("out", net)]).unwrap();
                pins.push((name, net));
            }
            let irq = c.add_net("irq_n", 1).unwrap();
            c.add_part("pull", Box::new(crate::Pull::up(1)), &[("out", irq)]).unwrap();
            pins.push(("irq_n", irq));
            c.add_part("via", Box::new(Via6522::new(false)), &pins).unwrap();
            let mut rig = Rig { sim: Simulator::new(c) };
            rig.idle(1);
            rig
        }

        fn input(&self, name: &str) -> PartId {
            self.sim.part(&format!("{name}_in")).unwrap()
        }

        /// Sets an input: a number, or `None` to leave the net undriven.
        fn set(&mut self, name: &str, v: Option<u64>) {
            let id = self.input(name);
            let w = self.sim.input_width(id).unwrap();
            let v = v.map_or(Value::z(w), |v| Value::from_u64(w, v));
            self.sim.set_input(id, v).unwrap();
        }

        fn run(&mut self, time: Time) {
            let end = self.sim.now() + time;
            self.sim.run_until(end, &mut NullObserver).unwrap();
        }

        fn net(&self, name: &str) -> Value {
            self.sim.value(self.sim.net(name).unwrap()).clone()
        }

        fn bit(&self, name: &str) -> bool {
            self.net(name).get(0) == Logic::One
        }

        /// One bus cycle: phi2 high then low.
        fn cycle(&mut self, select: bool, rs: u64, write: Option<u8>) -> u8 {
            self.set("cs1", Some(select as u64));
            self.set("rs", Some(rs));
            self.set("rw", Some(write.is_none() as u64));
            self.set("d", write.map(u64::from));
            self.run(CYCLE / 4);
            self.set("phi2", Some(1));
            self.run(CYCLE / 2);
            let v = self.net("d").to_u64().unwrap_or(0xff) as u8;
            self.set("phi2", Some(0));
            self.run(CYCLE / 4);
            self.set("d", None);
            v
        }

        fn write(&mut self, rs: u64, v: u8) {
            self.cycle(true, rs, Some(v));
        }

        fn read(&mut self, rs: u64) -> u8 {
            self.cycle(true, rs, None)
        }

        fn idle(&mut self, n: usize) {
            for _ in 0..n {
                self.cycle(false, 0, None);
            }
        }

        fn irq(&self) -> bool {
            self.net("irq_n").get(0) == Logic::Zero
        }
    }

    #[test]
    fn ports_drive_their_output_bits_and_read_their_pins() {
        let mut rig = Rig::new();
        rig.write(3, 0x0f);
        rig.write(1, 0xa5);
        assert_eq!(rig.net("pa").to_string(), "0bZZZZ0101");
        rig.set("pa", None);
        let id = rig.input("pa");
        let mut v = Value::z(8);
        for bit in 4..8 {
            v.set(bit, if 0xa0u8 >> bit & 1 == 1 { Logic::One } else { Logic::Zero });
        }
        rig.sim.set_input(id, v).unwrap();
        assert_eq!(rig.read(1), 0xa5, "IRA reads the pins");
        rig.write(2, 0xff);
        rig.write(0, 0x3c);
        assert_eq!(rig.net("pb").to_u64(), Some(0x3c));
        assert_eq!(rig.read(0), 0x3c);
        assert_eq!((rig.read(2), rig.read(3)), (0xff, 0x0f));
    }

    #[test]
    fn timer_1_one_shot_interrupts_after_n_plus_one_cycles() {
        let mut rig = Rig::new();
        rig.write(14, 0xc0);
        rig.write(4, 10);
        rig.write(5, 0);
        rig.idle(10);
        assert!(!rig.irq());
        rig.idle(1);
        assert!(rig.irq());
        assert_eq!(rig.read(13), 0xc0, "IRQ and T1 flags");
        rig.read(4);
        assert!(!rig.irq(), "reading T1C-L clears it");
        rig.idle(30);
        assert!(!rig.irq(), "one shot only");
    }

    #[test]
    fn timer_1_free_running_squares_pb7() {
        let mut rig = Rig::new();
        rig.write(11, 0xc0);
        rig.write(4, 3);
        rig.write(5, 0);
        let mut levels = Vec::new();
        for _ in 0..20 {
            rig.idle(1);
            levels.push(rig.net("pb").get(7) == Logic::One);
        }
        let changes: Vec<usize> = (1..levels.len()).filter(|&i| levels[i] != levels[i - 1]).collect();
        let gaps: Vec<usize> = changes.windows(2).map(|w| w[1] - w[0]).collect();
        assert!(gaps.len() >= 2 && gaps.iter().all(|&g| g == 5), "N + 2 cycles: {levels:?}");
    }

    #[test]
    fn timer_2_counts_pulses_on_pb6() {
        let mut rig = Rig::new();
        rig.write(11, 0x20);
        rig.write(8, 3);
        rig.write(9, 0);
        for pulse in 0..3 {
            assert_eq!(rig.read(13) & IF_T2, 0, "pulse {pulse}");
            rig.set("pb", Some(0x00));
            rig.idle(1);
            rig.set("pb", Some(0xff));
            rig.idle(1);
        }
        assert_eq!(rig.read(13) & IF_T2, IF_T2);
    }

    #[test]
    fn ca1_interrupts_and_latches_port_a() {
        let mut rig = Rig::new();
        rig.write(12, 0x01); // CA1 on rising edges
        rig.write(11, 0x01); // latch port A
        rig.write(14, 0x82);
        rig.set("pa", Some(0x5a));
        rig.set("ca1", Some(0));
        rig.idle(1);
        assert!(!rig.irq());
        rig.set("ca1", Some(1));
        rig.idle(1);
        assert!(rig.irq());
        rig.set("pa", Some(0x00));
        assert_eq!(rig.read(1), 0x5a, "the latched value");
        assert!(!rig.irq(), "reading port A clears CA1");
    }

    #[test]
    fn ca2_handshakes_and_pulses() {
        let mut rig = Rig::new();
        rig.set("ca1", Some(1));
        rig.write(12, 0x08); // CA2 handshake, CA1 on falling edges
        assert!(rig.bit("ca2"));
        rig.read(1);
        assert!(!rig.bit("ca2"), "data taken: CA2 low");
        rig.idle(3);
        assert!(!rig.bit("ca2"));
        rig.set("ca1", Some(0));
        rig.idle(1);
        assert!(rig.bit("ca2"), "CA1 answers: CA2 high");

        rig.write(12, 0x0a); // pulse mode
        rig.write(1, 0x00);
        assert!(!rig.bit("ca2"), "low for one cycle");
        rig.idle(1);
        assert!(rig.bit("ca2"));
    }

    #[test]
    fn the_shift_register_shifts_out_at_the_bus_rate() {
        let mut rig = Rig::new();
        rig.write(11, 0x18); // shift out under phi2
        rig.write(14, 0x84);
        rig.write(10, 0xa5);
        let mut bits = Vec::new();
        let mut clock = rig.bit("cb1");
        for _ in 0..20 {
            rig.idle(1);
            let now = rig.bit("cb1");
            if now && !clock {
                bits.push(rig.bit("cb2") as u8);
            }
            clock = now;
        }
        assert_eq!(bits, [1, 0, 1, 0, 0, 1, 0, 1], "most significant first");
        assert!(rig.irq(), "done after 8 bits");
    }

    #[test]
    fn the_shift_register_shifts_in_on_an_external_clock() {
        let mut rig = Rig::new();
        rig.write(11, 0x0c); // shift in under CB1
        rig.set("cb1", Some(1));
        rig.read(10); // start
        for i in (0..8).rev() {
            rig.set("cb2", Some((0x3c >> i) & 1));
            rig.set("cb1", Some(0));
            rig.idle(1);
            rig.set("cb1", Some(1));
            rig.idle(1);
        }
        assert_eq!(rig.read(13) & IF_SR, IF_SR);
        assert_eq!(rig.read(10), 0x3c);
    }

    #[test]
    fn interrupt_registers_and_reset() {
        let mut rig = Rig::new();
        rig.write(14, 0x7f);
        assert_eq!(rig.read(14), 0x80, "IER reads with bit 7 set");
        rig.write(14, 0xa0);
        assert_eq!(rig.read(14), 0xa0);
        rig.write(14, 0x20);
        assert_eq!(rig.read(14), 0x80);
        rig.write(8, 1);
        rig.write(9, 0);
        rig.idle(3);
        assert_eq!(rig.read(13), IF_T2, "flagged, but not enabled: no IRQ bit");
        rig.write(13, IF_T2);
        assert_eq!(rig.read(13), 0, "writing a 1 clears a flag");
    }

    /// The two-state code drives what the simulation code does through
    /// random bus cycles, port and control line levels and resets: with
    /// every input driven, then with the ones that may be left
    /// unconnected floating.
    #[test]
    fn two_state_code_matches_the_simulation() {
        for (push_pull, float) in [(false, false), (true, false), (false, true)] {
            let mut seed = 0x9e37_79b9_7f4a_7c15u64;
            let mut random = move || {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                seed
            };
            let (mut four, mut two) = (Via6522::new(push_pull), Via6522::new(push_pull));
            let (mut reads, mut interrupts) = (0, 0);
            let compared = crate::bench::check_two_state(
                &mut four,
                &mut two,
                40_000,
                0,
                |step, values, floating, out| {
                    values[PHI2] = (step & 1) as u64;
                    reads += (out[D].1 != 0) as u32;
                    interrupts += (out[IRQ] == (0, 1)) as u32;
                    if step & 1 == 0 {
                        return;
                    }
                    // A new bus cycle as the clock rises: mostly selected, a
                    // read or a write of any register.
                    values[CS1] = (random() % 8 != 0) as u64;
                    values[CS2] = (random() % 8 == 0) as u64;
                    values[RS] = random() & 15;
                    values[RW] = random() & 1;
                    (values[D], floating[D]) = (random() & 0xff, 0);
                    if random() % 8 == 0 {
                        floating[D] = random() & 0xff;
                    }
                    values[RES] = (random() % 5000 != 0) as u64;
                    // The ports and control lines change now and then, and
                    // some of their bits are driven by nothing.
                    for pin in [PA, PB, CA1, CA2, CB1, CB2] {
                        if random() % 4 == 0 {
                            let all = if pin == PA || pin == PB { 0xff } else { 1 };
                            values[pin] = random() & all;
                            floating[pin] = if random() % 4 == 0 { random() & all } else { 0 };
                        }
                    }
                    if float {
                        for pin in [CS1, CS2, RES, CA1, CA2, CB1, CB2] {
                            floating[pin] = 1;
                        }
                    }
                },
            );
            assert!(compared > 200_000, "{compared} known bits compared");
            assert!(reads > 2000 && interrupts > 100, "{reads} reads, {interrupts} interrupts");
        }
    }
}
