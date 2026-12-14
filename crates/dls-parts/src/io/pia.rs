//! The 6520 / 6821 PIA (peripheral interface adapter): two 8-bit ports,
//! each with two control lines, on a 6800 / 6500 bus.
//!
//! As in the VIA, the control lines are sampled once a bus cycle, as `e`
//! falls, so the part runs on the bus clock and the other inputs never
//! wake it. See [`Pia6821`].

use dls_core::{BitIo, Codegen, Component, Delay, EvalContext, Logic, NS, PinSpec};

use super::bus::{BusCycle, Pins, bus_cycle, drive_changed, drive_irq, high};

const E: usize = 0;
const CS0: usize = 1;
const CS1: usize = 2;
const CS2: usize = 3;
const RS: usize = 4;
const RW: usize = 5;
const D: usize = 6;
const IRQA: usize = 7;
const IRQB: usize = 8;
const PA: usize = 9;
const PB: usize = 10;
const CA1: usize = 11;
const CA2: usize = 12;
const CB1: usize = 13;
const CB2: usize = 14;
const RES: usize = 15;

/// One side of the PIA: a port and its two control lines.
#[derive(Clone, Default)]
struct Side {
    or: u8,
    ddr: u8,
    /// Control register, with the two flags in bits 7 (C1) and 6 (C2).
    cr: u8,
    /// The C2 output in handshake mode.
    c2_out: bool,
    /// Cycle ends until a pulse-mode C2 goes high again.
    c2_pulse: u8,
    prev_c1: bool,
    prev_c2: bool,
    irq: Option<bool>,
    /// The port and C2 as they were last driven, so that the cycle that
    /// drives them every time drives only what has changed.
    shown_port: Option<(u64, u64)>,
    shown_c2: Option<(u64, u64)>,
}

impl Side {
    fn new() -> Side {
        Side { c2_out: true, prev_c1: true, prev_c2: true, ..Side::default() }
    }

    fn reset(&mut self) {
        (self.or, self.ddr, self.cr) = (0, 0, 0);
        (self.c2_out, self.c2_pulse) = (true, 0);
    }

    fn c2_is_output(&self) -> bool {
        self.cr & 0x20 != 0
    }

    fn irq_active(&self) -> bool {
        let c1 = self.cr & 0x80 != 0 && self.cr & 0x01 != 0;
        let c2 = self.cr & 0x40 != 0 && self.cr & 0x08 != 0 && !self.c2_is_output();
        c1 || c2
    }

    /// The control register as read: C2's flag reads 0 while C2 is an output.
    fn cr_read(&self) -> u8 {
        if self.c2_is_output() { self.cr & !0x40 } else { self.cr }
    }

    fn cr_write(&mut self, v: u8) {
        self.cr = (self.cr & 0xc0) | (v & 0x3f);
        if self.c2_is_output() {
            self.cr &= !0x40;
        }
    }

    /// The peripheral register was read (port A) or written (port B):
    /// clear the flags, and start a handshake or a pulse.
    fn strobe(&mut self) {
        match (self.cr >> 3) & 7 {
            4 => self.c2_out = false,
            5 => self.c2_pulse = 2,
            _ => {}
        }
    }

    /// Once a cycle: watch C1 and C2 for their active edges.
    fn cycle(&mut self, c1: bool, c2: bool) {
        let rising = |was: bool, now: bool| !was && now;
        let falling = |was: bool, now: bool| was && !now;
        let c1_rise = self.cr & 0x02 != 0;
        let c1_edge = if c1_rise { rising(self.prev_c1, c1) } else { falling(self.prev_c1, c1) };
        if c1_edge {
            self.cr |= 0x80;
            if (self.cr >> 3) & 7 == 4 {
                self.c2_out = true;
            }
        }
        if !self.c2_is_output() {
            let c2_rise = self.cr & 0x10 != 0;
            if if c2_rise { rising(self.prev_c2, c2) } else { falling(self.prev_c2, c2) } {
                self.cr |= 0x40;
            }
        }
        (self.prev_c1, self.prev_c2) = (c1, c2);
        self.c2_pulse = self.c2_pulse.saturating_sub(1);
    }

    /// What C2 drives, or `None` as an input.
    fn c2_level(&self) -> Option<bool> {
        match (self.cr >> 3) & 7 {
            4 => Some(self.c2_out),
            5 => Some(self.c2_pulse == 0),
            6 => Some(false),
            7 => Some(true),
            _ => None,
        }
    }
}

/// Motorola 6821 or MOS 6520 PIA; the two behave the same.
///
/// Pins: `e` (the bus clock), `cs0` and `cs1` (high) and `cs2_n` (low)
/// select it (unconnected = selected), `rs` (2 bits), `rw` (1 = read), `d`
/// (8 bits), `irqa_n` and `irqb_n` (open drain), `pa` and `pb` (8 bits
/// each; bits set in the data direction register are driven, the rest
/// read, and unconnected bits read 1), `ca1`, `ca2`, `cb1`, `cb2`, and
/// `res_n` (low clears every register).
///
/// Registers: 0 port A or its DDR, 1 CRA, 2 port B or its DDR, 3 CRB;
/// bit 2 of a control register picks the port (1) or the DDR (0). Bits 0
/// and 1 enable C1's interrupt and choose its edge (1 = rising); bits 3 to
/// 5 set C2: an input with an interrupt enable (bit 3) and an edge (bit 4),
/// or an output (bit 5) that is a handshake (000), a pulse (001), or bit 3
/// itself (bit 4 set). Bits 7 and 6 are C1's and C2's flags, cleared by
/// reading the port. A handshake on CA2 starts when port A is read, on
/// CB2 when port B is written, and ends at C1's active edge; a pulse is
/// low for one cycle.
#[derive(Clone)]
pub struct Pia6821 {
    a: Side,
    b: Side,
    prev_e: Logic,
}

impl Pia6821 {
    pub fn new() -> Pia6821 {
        Pia6821 { a: Side::new(), b: Side::new(), prev_e: Logic::X }
    }

    fn read(&self, ctx: &impl Pins, rs: u8) -> u8 {
        // A port's pins: unknown and floating bits read 1.
        let pins = |pin| ctx.pulled_up(pin) as u8;
        match rs {
            0 if self.a.cr & 0x04 != 0 => pins(PA),
            0 => self.a.ddr,
            1 => self.a.cr_read(),
            2 if self.b.cr & 0x04 != 0 => (self.b.or & self.b.ddr) | (pins(PB) & !self.b.ddr),
            2 => self.b.ddr,
            _ => self.b.cr_read(),
        }
    }

    fn read_done(&mut self, rs: u8) {
        match rs {
            0 if self.a.cr & 0x04 != 0 => {
                self.a.cr &= !0xc0;
                self.a.strobe();
            }
            2 if self.b.cr & 0x04 != 0 => self.b.cr &= !0xc0,
            _ => {}
        }
    }

    fn write(&mut self, rs: u8, v: u8) {
        match rs {
            0 if self.a.cr & 0x04 != 0 => self.a.or = v,
            0 => self.a.ddr = v,
            1 => self.a.cr_write(v),
            2 if self.b.cr & 0x04 != 0 => {
                self.b.or = v;
                self.b.strobe();
            }
            2 => self.b.ddr = v,
            _ => self.b.cr_write(v),
        }
    }

    /// Drives the ports and control lines that have changed: this runs
    /// every cycle, and they seldom do.
    fn drive_outputs(&mut self, ctx: &mut impl Pins) {
        for (side, port, c2) in [(&mut self.a, PA, CA2), (&mut self.b, PB, CB2)] {
            drive_changed(ctx, port, 8, &mut side.shown_port, side.or.into(), side.ddr.into());
            // A control line: its level, or let go as an input.
            let (v, en) = side.c2_level().map_or((0, 0), |b| (b as u64, 1));
            drive_changed(ctx, c2, 1, &mut side.shown_c2, v, en);
        }
        let (a, b) = (self.a.irq_active(), self.b.irq_active());
        drive_irq(ctx, IRQA, &mut self.a.irq, a);
        drive_irq(ctx, IRQB, &mut self.b.irq, b);
    }

    /// [`Component::init`], four-state or two-state.
    fn start(&mut self, ctx: &mut impl Pins) {
        self.prev_e = ctx.level(E);
        ctx.put(D, 8, 0, 0);
        self.drive_outputs(ctx);
    }

    /// [`Component::evaluate`], four-state or two-state.
    #[inline]
    fn run(&mut self, ctx: &mut impl Pins) {
        let selected = high(ctx, CS0, true) && high(ctx, CS1, true) && !high(ctx, CS2, false);
        let read = high(ctx, RW, true);
        let rs = ctx.number(RS).unwrap_or(0) as u8;
        let falling = self.prev_e == Logic::One && ctx.level(E) == Logic::Zero;
        match bus_cycle(ctx, &mut self.prev_e, E, selected, read, D) {
            BusCycle::ReadStart => {
                let v = self.read(ctx, rs);
                ctx.put(D, 8, v.into(), 0xff);
            }
            BusCycle::ReadEnd => {
                self.read_done(rs);
                ctx.put(D, 8, 0, 0);
            }
            BusCycle::Write(v) => self.write(rs, v),
            BusCycle::None => {}
        }
        if !falling {
            return;
        }
        if !high(ctx, RES, true) {
            self.a.reset();
            self.b.reset();
        } else {
            let level = |pin| high(ctx, pin, true);
            self.a.cycle(level(CA1), level(CA2));
            self.b.cycle(level(CB1), level(CB2));
        }
        self.drive_outputs(ctx);
    }
}

impl Default for Pia6821 {
    fn default() -> Pia6821 {
        Pia6821::new()
    }
}

impl Component for Pia6821 {
    dls_core::snapshot_by_clone!();

    fn type_name(&self) -> &'static str {
        "6821"
    }

    fn pins(&self) -> Vec<PinSpec> {
        let sampled_io = |name: &'static str, width| PinSpec { sampled: true, ..PinSpec::inout(name, width) };
        vec![
            PinSpec::input("e", 1),
            PinSpec::sampled("cs0", 1),
            PinSpec::sampled("cs1", 1),
            PinSpec::sampled("cs2_n", 1),
            PinSpec::sampled("rs", 2),
            PinSpec::sampled("rw", 1),
            sampled_io("d", 8),
            PinSpec::output("irqa_n", 1),
            PinSpec::output("irqb_n", 1),
            sampled_io("pa", 8),
            sampled_io("pb", 8),
            PinSpec::sampled("ca1", 1),
            sampled_io("ca2", 1),
            PinSpec::sampled("cb1", 1),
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
        Some(Codegen::new("dls_parts::io::Pia6821"))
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
    use dls_core::{Circuit, NullObserver, Simulator, Time, Value};

    const CYCLE: Time = 1000 * NS;

    /// A PIA on a bus driven by inputs, one input per port and control
    /// line (undriven unless set).
    struct Rig {
        sim: Simulator,
    }

    impl Rig {
        fn new() -> Rig {
            let mut c = Circuit::new("rig");
            let mut pins = Vec::new();
            for (name, width, start) in [
                ("e", 1, Some(0)),
                ("cs0", 1, Some(0)),
                ("rs", 2, Some(0)),
                ("rw", 1, Some(1)),
                ("d", 8, None),
                ("pa", 8, None),
                ("pb", 8, None),
                ("ca1", 1, None),
                ("ca2", 1, None),
                ("cb1", 1, None),
                ("cb2", 1, None),
                ("res_n", 1, Some(1)),
            ] {
                let net = c.add_net(name, width).unwrap();
                let v = start.map_or(Value::z(width), |s| Value::from_u64(width, s));
                c.add_part(format!("{name}_in"), Box::new(Input::new(v)), &[("out", net)]).unwrap();
                pins.push((name, net));
            }
            for name in ["irqa_n", "irqb_n"] {
                let net = c.add_net(name, 1).unwrap();
                c.add_part(format!("{name}_pull"), Box::new(crate::Pull::up(1)), &[("out", net)]).unwrap();
                pins.push((name, net));
            }
            c.add_part("pia", Box::new(Pia6821::new()), &pins).unwrap();
            let mut rig = Rig { sim: Simulator::new(c) };
            rig.idle(1);
            rig
        }

        /// Sets an input: a number, or `None` to leave the net undriven.
        fn set(&mut self, name: &str, v: Option<u64>) {
            let id = self.sim.part(&format!("{name}_in")).unwrap();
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

        fn low(&self, name: &str) -> bool {
            self.net(name).get(0) == Logic::Zero
        }

        /// One bus cycle: e high then low.
        fn cycle(&mut self, select: bool, rs: u64, write: Option<u8>) -> u8 {
            self.set("cs0", Some(select as u64));
            self.set("rs", Some(rs));
            self.set("rw", Some(write.is_none() as u64));
            self.set("d", write.map(u64::from));
            self.run(CYCLE / 4);
            self.set("e", Some(1));
            self.run(CYCLE / 2);
            let v = self.net("d").to_u64().unwrap_or(0xff) as u8;
            self.set("e", Some(0));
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
    }

    #[test]
    fn control_bit_2_picks_the_ddr_or_the_port() {
        let mut rig = Rig::new();
        rig.write(0, 0x0f); // DDRA, as CRA starts at 0
        rig.write(1, 0x04);
        rig.write(0, 0xa5);
        assert_eq!(rig.net("pa").to_string(), "0bZZZZ0101");
        rig.set("pa", Some(0x30));
        assert_eq!(rig.read(0) & 0xf0, 0x30, "port A reads its pins");
        rig.write(1, 0x00);
        assert_eq!(rig.read(0), 0x0f, "the DDR again");

        rig.write(2, 0xf0);
        rig.write(3, 0x04);
        rig.write(2, 0x5a);
        rig.set("pb", Some(0x0c));
        assert_eq!(rig.read(2), 0x5c, "port B reads its outputs and its input pins");
    }

    #[test]
    fn c1_sets_its_flag_and_reading_the_port_clears_it() {
        let mut rig = Rig::new();
        rig.set("ca1", Some(1));
        rig.write(1, 0x05); // the port, CA1 on falling edges, interrupt on
        rig.idle(1);
        assert!(!rig.low("irqa_n"));
        rig.set("ca1", Some(0));
        rig.idle(1);
        assert!(rig.low("irqa_n"));
        assert_eq!(rig.read(1) & 0x80, 0x80);
        rig.read(0);
        assert!(!rig.low("irqa_n"));
        assert_eq!(rig.read(1) & 0x80, 0);

        // A flag with its interrupt off shows in CRB but not on irqb_n.
        rig.set("cb1", Some(0));
        rig.write(3, 0x06); // the port, CB1 on rising edges, interrupt off
        rig.set("cb1", Some(1));
        rig.idle(1);
        assert_eq!(rig.read(3) & 0x80, 0x80);
        assert!(!rig.low("irqb_n"));
    }

    #[test]
    fn c2_as_an_input_interrupts_on_its_edge() {
        let mut rig = Rig::new();
        rig.set("cb2", Some(0));
        rig.write(3, 0x1c); // the port, CB2 on rising edges, interrupt on
        rig.set("cb2", Some(1));
        rig.idle(1);
        assert!(rig.low("irqb_n"));
        assert_eq!(rig.read(3) & 0x40, 0x40);
        rig.read(2);
        assert!(!rig.low("irqb_n"));
    }

    #[test]
    fn ca2_handshakes_on_a_read_and_cb2_on_a_write() {
        let mut rig = Rig::new();
        rig.set("ca1", Some(1));
        rig.write(1, 0x24); // the port, CA2 handshake, CA1 falling
        assert!(!rig.low("ca2"));
        rig.read(0);
        assert!(rig.low("ca2"), "low after a read of port A");
        rig.idle(3);
        assert!(rig.low("ca2"), "until CA1");
        rig.set("ca1", Some(0));
        rig.idle(1);
        assert!(!rig.low("ca2"));

        rig.write(3, 0x2c); // the port, CB2 pulse
        rig.read(2);
        assert!(!rig.low("cb2"), "a read of port B does not pulse");
        rig.write(2, 0x00);
        assert!(rig.low("cb2"), "low for a cycle after a write");
        rig.idle(1);
        assert!(!rig.low("cb2"));
    }

    #[test]
    fn c2_can_be_set_by_hand_and_reset_clears_everything() {
        let mut rig = Rig::new();
        rig.write(1, 0x34);
        assert!(rig.low("ca2"));
        rig.write(1, 0x3c);
        assert!(!rig.low("ca2"));
        assert_eq!(rig.read(1), 0x3c);
        rig.write(0, 0xff);
        rig.set("res_n", Some(0));
        rig.idle(1);
        rig.set("res_n", Some(1));
        assert_eq!(rig.read(1), 0x00);
        assert_eq!(rig.read(0), 0x00, "the DDR, cleared");
        assert_eq!(rig.net("ca2").to_string(), "Z", "CA2 an input again");
    }

    /// The two-state code drives what the simulation code does through
    /// random bus cycles, port and control line levels and resets: with
    /// every input driven, then with the ones that may be left
    /// unconnected floating.
    #[test]
    fn two_state_code_matches_the_simulation() {
        for float in [false, true] {
            let mut seed = 0x9e37_79b9_7f4a_7c15u64;
            let mut random = move || {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                seed
            };
            let (mut four, mut two) = (Pia6821::new(), Pia6821::new());
            let (mut reads, mut interrupts) = (0, 0);
            let compared = crate::bench::check_two_state(
                &mut four,
                &mut two,
                40_000,
                0,
                |step, values, floating, out| {
                    values[E] = (step & 1) as u64;
                    reads += (out[D].1 != 0) as u32;
                    interrupts += (out[IRQA] == (0, 1) || out[IRQB] == (0, 1)) as u32;
                    if step & 1 == 0 {
                        return;
                    }
                    // A new bus cycle as the clock rises: mostly selected, a
                    // read or a write of any register.
                    values[CS0] = (random() % 8 != 0) as u64;
                    values[CS1] = (random() % 8 != 0) as u64;
                    values[CS2] = (random() % 8 == 0) as u64;
                    values[RS] = random() & 3;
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
                        for pin in [CS0, CS1, CS2, RES, CA1, CA2, CB1, CB2] {
                            floating[pin] = 1;
                        }
                    }
                },
            );
            assert!(compared > 200_000, "{compared} known bits compared");
            assert!(reads > 2000, "{reads} reads");
            // With the control lines unconnected they never have an edge,
            // and the PIA has no timer to interrupt on its own.
            assert!(float || interrupts > 100, "{interrupts} interrupts");
        }
    }
}
