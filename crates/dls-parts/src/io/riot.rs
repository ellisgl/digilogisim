//! The 6532 RIOT (RAM, I/O, timer): 128 bytes of RAM, two 8-bit ports,
//! an interval timer and an edge-detect interrupt on PA7, on a 6500 bus.
//!
//! The timer counts `phi2` cycles and PA7 is sampled once a cycle, as
//! `phi2` falls, so the other inputs never wake the part. See
//! [`Riot6532`].

use dls_core::{BitIo, Codegen, Component, Delay, EvalContext, Logic, NS, PinSpec};

use super::bus::{BusCycle, Pins, bus_cycle, drive_changed, drive_irq, high};

const PHI2: usize = 0;
const CS1: usize = 1;
const CS2: usize = 2;
const RS: usize = 3;
const RW: usize = 4;
const A: usize = 5;
const D: usize = 6;
const IRQ: usize = 7;
const PA: usize = 8;
const PB: usize = 9;
const RES: usize = 10;

const FLAG_TIMER: u8 = 0x80;
const FLAG_PA7: u8 = 0x40;

/// MOS 6532 RIOT.
///
/// Pins: `phi2` (the bus clock), `cs1` (high) and `cs2_n` (low) select it
/// (unconnected = selected), `rs_n` (low = the RAM, high = the I/O and the
/// timer), `rw` (1 = read), `a` (7 bits), `d` (8 bits), `irq_n` (open
/// drain), `pa` and `pb` (8 bits each; bits set in the data direction
/// register are driven, the rest read, and unconnected bits read 1), and
/// `res_n` (low clears the ports, their DDRs and the interrupt enables;
/// not the RAM or the timer).
///
/// With `rs_n` high, `a` picks: with bit 2 clear, bits 1..0 give 0 port A,
/// 1 DDRA, 2 port B, 3 DDRB. With bit 2 set, a write with bit 4 set loads
/// the timer, counting every 1, 8, 64 or 1024 cycles (bits 1..0), with its
/// interrupt on if bit 3 is set; a write with bit 4 clear sets PA7's edge
/// (bit 0, 1 = rising) and interrupt enable (bit 1). A read with bit 0
/// clear reads the timer (bit 3 sets its interrupt enable), and with bit 0
/// set the flags: timer in bit 7, PA7 in bit 6, which the read clears.
///
/// Loaded with N, the timer flags N × interval + 1 cycles later and then
/// counts down once a cycle, so the program can see how late it is, until
/// it is read or loaded again.
#[derive(Clone)]
pub struct Riot6532 {
    ram: [u8; 128],
    ora: u8,
    ddra: u8,
    orb: u8,
    ddrb: u8,
    timer: u8,
    /// The timer's interval in cycles: 1, 8, 64 or 1024.
    interval: u16,
    /// Cycles left until the timer's next count.
    wait: u16,
    timer_irq: bool,
    pa7_irq: bool,
    pa7_rising: bool,
    flags: u8,
    prev_pa7: bool,
    prev_phi2: Logic,
    irq: Option<bool>,
    /// The ports as they were last driven, so that the cycle that drives
    /// them every time drives only what has changed.
    shown: [Option<(u64, u64)>; 2],
}

impl Riot6532 {
    pub fn new() -> Riot6532 {
        Riot6532 {
            ram: [0; 128],
            ora: 0,
            ddra: 0,
            orb: 0,
            ddrb: 0,
            timer: 0xff,
            interval: 1024,
            wait: 1024,
            timer_irq: false,
            pa7_irq: false,
            pa7_rising: false,
            flags: 0,
            prev_pa7: true,
            prev_phi2: Logic::X,
            irq: None,
            shown: [None; 2],
        }
    }

    fn reset(&mut self) {
        (self.ora, self.ddra, self.orb, self.ddrb) = (0, 0, 0, 0);
        (self.timer_irq, self.pa7_irq, self.pa7_rising) = (false, false, false);
    }

    fn read(&mut self, ctx: &impl Pins, ram: bool, a: u8) -> u8 {
        if ram {
            return self.ram[a as usize & 0x7f];
        }
        if a & 4 == 0 {
            // A port's pins: unknown and floating bits read 1.
            return match a & 3 {
                0 => ctx.pulled_up(PA) as u8,
                1 => self.ddra,
                2 => (self.orb & self.ddrb) | (ctx.pulled_up(PB) as u8 & !self.ddrb),
                _ => self.ddrb,
            };
        }
        if a & 1 == 0 { self.timer } else { self.flags }
    }

    /// The end of a read: its side effects.
    fn read_done(&mut self, ram: bool, a: u8) {
        if ram || a & 4 == 0 {
            return;
        }
        if a & 1 == 0 {
            self.timer_irq = a & 8 != 0;
            if self.flags & FLAG_TIMER != 0 {
                // Back to the programmed interval.
                self.flags &= !FLAG_TIMER;
                self.wait = self.interval;
            }
        } else {
            self.flags &= !FLAG_PA7;
        }
    }

    /// A write. Returns true if it loaded the timer, which then does not
    /// count this cycle.
    fn write(&mut self, ram: bool, a: u8, v: u8) -> bool {
        if ram {
            self.ram[a as usize & 0x7f] = v;
            return false;
        }
        if a & 4 == 0 {
            match a & 3 {
                0 => self.ora = v,
                1 => self.ddra = v,
                2 => self.orb = v,
                _ => self.ddrb = v,
            }
            return false;
        }
        if a & 0x10 == 0 {
            self.pa7_rising = a & 1 != 0;
            self.pa7_irq = a & 2 != 0;
            return false;
        }
        self.timer = v;
        self.interval = [1, 8, 64, 1024][a as usize & 3];
        self.wait = 1;
        self.timer_irq = a & 8 != 0;
        self.flags &= !FLAG_TIMER;
        true
    }

    /// Once a cycle, as phi2 falls.
    fn cycle(&mut self, ctx: &impl Pins, timer_loaded: bool) {
        if !timer_loaded {
            if self.flags & FLAG_TIMER != 0 {
                self.timer = self.timer.wrapping_sub(1);
            } else {
                self.wait -= 1;
                if self.wait == 0 {
                    self.wait = self.interval;
                    if self.timer == 0 {
                        self.flags |= FLAG_TIMER;
                    }
                    self.timer = self.timer.wrapping_sub(1);
                }
            }
        }
        let pa7 = ctx.pulled_up(PA) & 0x80 != 0;
        if pa7 != self.prev_pa7 && pa7 == self.pa7_rising {
            self.flags |= FLAG_PA7;
        }
        self.prev_pa7 = pa7;
    }

    /// Drives the ports if they have changed: this runs every cycle, and
    /// they seldom do.
    fn drive_outputs(&mut self, ctx: &mut impl Pins) {
        drive_changed(ctx, PA, 8, &mut self.shown[0], self.ora.into(), self.ddra.into());
        drive_changed(ctx, PB, 8, &mut self.shown[1], self.orb.into(), self.ddrb.into());
        let irq =
            (self.flags & FLAG_TIMER != 0 && self.timer_irq) || (self.flags & FLAG_PA7 != 0 && self.pa7_irq);
        drive_irq(ctx, IRQ, &mut self.irq, irq);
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
        let ram = !high(ctx, RS, true);
        let a = ctx.number(A).unwrap_or(0) as u8;
        let falling = self.prev_phi2 == Logic::One && ctx.level(PHI2) == Logic::Zero;
        let mut loaded = false;
        match bus_cycle(ctx, &mut self.prev_phi2, PHI2, selected, read, D) {
            BusCycle::ReadStart => {
                let v = self.read(ctx, ram, a);
                ctx.put(D, 8, v.into(), 0xff);
            }
            BusCycle::ReadEnd => {
                self.read_done(ram, a);
                ctx.put(D, 8, 0, 0);
            }
            BusCycle::Write(v) => loaded = self.write(ram, a, v),
            BusCycle::None => {}
        }
        if !falling {
            return;
        }
        if !high(ctx, RES, true) {
            self.reset();
        }
        self.cycle(ctx, loaded);
        self.drive_outputs(ctx);
    }
}

impl Default for Riot6532 {
    fn default() -> Riot6532 {
        Riot6532::new()
    }
}

impl Component for Riot6532 {
    dls_core::snapshot_by_clone!();

    fn type_name(&self) -> &'static str {
        "6532"
    }

    fn pins(&self) -> Vec<PinSpec> {
        let sampled_io = |name: &'static str, width| PinSpec { sampled: true, ..PinSpec::inout(name, width) };
        vec![
            PinSpec::input("phi2", 1),
            PinSpec::sampled("cs1", 1),
            PinSpec::sampled("cs2_n", 1),
            PinSpec::sampled("rs_n", 1),
            PinSpec::sampled("rw", 1),
            PinSpec::sampled("a", 7),
            sampled_io("d", 8),
            PinSpec::output("irq_n", 1),
            sampled_io("pa", 8),
            sampled_io("pb", 8),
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
        Some(Codegen::new("dls_parts::io::Riot6532"))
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

    /// A RIOT on a bus driven by inputs (undriven unless set).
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
                ("rs_n", 1, Some(1)),
                ("rw", 1, Some(1)),
                ("a", 7, Some(0)),
                ("d", 8, None),
                ("pa", 8, None),
                ("pb", 8, None),
                ("res_n", 1, Some(1)),
            ] {
                let net = c.add_net(name, width).unwrap();
                let v = start.map_or(Value::z(width), |s| Value::from_u64(width, s));
                c.add_part(format!("{name}_in"), Box::new(Input::new(v)), &[("out", net)]).unwrap();
                pins.push((name, net));
            }
            let irq = c.add_net("irq_n", 1).unwrap();
            c.add_part("pull", Box::new(crate::Pull::up(1)), &[("out", irq)]).unwrap();
            pins.push(("irq_n", irq));
            c.add_part("riot", Box::new(Riot6532::new()), &pins).unwrap();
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

        fn irq(&self) -> bool {
            self.net("irq_n").get(0) == Logic::Zero
        }

        /// One bus cycle: phi2 high then low.
        fn cycle(&mut self, select: bool, ram: bool, a: u64, write: Option<u8>) -> u8 {
            self.set("cs1", Some(select as u64));
            self.set("rs_n", Some(!ram as u64));
            self.set("a", Some(a));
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

        fn write(&mut self, a: u64, v: u8) {
            self.cycle(true, false, a, Some(v));
        }

        fn read(&mut self, a: u64) -> u8 {
            self.cycle(true, false, a, None)
        }

        fn idle(&mut self, n: usize) {
            for _ in 0..n {
                self.cycle(false, false, 0, None);
            }
        }
    }

    #[test]
    fn the_ram_keeps_128_bytes() {
        let mut rig = Rig::new();
        for a in [0u64, 0x41, 0x7f] {
            rig.cycle(true, true, a, Some(a as u8 ^ 0xa5));
        }
        for a in [0u64, 0x41, 0x7f] {
            assert_eq!(rig.cycle(true, true, a, None), a as u8 ^ 0xa5);
        }
    }

    #[test]
    fn ports_drive_their_output_bits_and_read_their_pins() {
        let mut rig = Rig::new();
        rig.write(1, 0xf0);
        rig.write(0, 0x5a);
        assert_eq!(rig.net("pa").to_string(), "0b0101ZZZZ");
        rig.write(3, 0x0f);
        rig.write(2, 0x5a);
        rig.set("pb", None);
        assert_eq!(rig.read(2), 0xfa, "output bits, then unconnected inputs read 1");
        assert_eq!((rig.read(1), rig.read(3)), (0xf0, 0x0f));
    }

    #[test]
    fn the_timer_flags_after_n_intervals_and_one_cycle() {
        for (sel, interval) in [(0u64, 1usize), (1, 8), (2, 64)] {
            let mut rig = Rig::new();
            rig.write(0x1c | sel, 3); // interrupt on
            rig.idle(3 * interval);
            assert!(!rig.irq(), "interval {interval}");
            rig.idle(1);
            assert!(rig.irq(), "interval {interval}");
            assert_eq!(rig.read(5) & FLAG_TIMER, FLAG_TIMER);
            // Then it counts every cycle: 0xff, less the cycle of that
            // read (a read sees the count from before its own cycle).
            assert_eq!(rig.read(0x0c), 0xfe, "interval {interval}");
            assert!(!rig.irq(), "reading the timer clears it");
        }
    }

    #[test]
    fn pa7_interrupts_on_its_chosen_edge() {
        let mut rig = Rig::new();
        rig.set("pa", Some(0x00));
        rig.write(0x07, 0); // rising edge, interrupt on
        rig.idle(1);
        assert!(!rig.irq());
        rig.set("pa", Some(0x80));
        rig.idle(1);
        assert!(rig.irq());
        assert_eq!(rig.read(5), FLAG_PA7);
        assert!(!rig.irq(), "reading the flags clears PA7's");
        rig.set("pa", Some(0x00));
        rig.idle(1);
        assert!(!rig.irq(), "not on the falling edge");
    }

    #[test]
    fn reset_clears_the_ports_but_not_the_ram() {
        let mut rig = Rig::new();
        rig.cycle(true, true, 9, Some(0x42));
        rig.write(1, 0xff);
        rig.set("res_n", Some(0));
        rig.idle(1);
        rig.set("res_n", Some(1));
        assert_eq!(rig.read(1), 0);
        assert_eq!(rig.cycle(true, true, 9, None), 0x42);
    }

    /// The two-state code drives what the simulation code does through
    /// random bus cycles, RAM accesses, port levels and resets: with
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
            let (mut four, mut two) = (Riot6532::new(), Riot6532::new());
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
                    // read or a write of the RAM, a port or the timer.
                    values[CS1] = (random() % 8 != 0) as u64;
                    values[CS2] = (random() % 8 == 0) as u64;
                    values[RS] = (random() % 4 != 0) as u64;
                    values[RW] = random() & 1;
                    values[A] = random() & 0x7f;
                    (values[D], floating[D]) = (random() & 0xff, 0);
                    if random() % 8 == 0 {
                        floating[D] = random() & 0xff;
                    }
                    values[RES] = (random() % 5000 != 0) as u64;
                    // The ports change now and then, and some of their bits
                    // are driven by nothing.
                    for pin in [PA, PB] {
                        if random() % 4 == 0 {
                            values[pin] = random() & 0xff;
                            floating[pin] = if random() % 4 == 0 { random() & 0xff } else { 0 };
                        }
                    }
                    if float {
                        for pin in [CS1, CS2, RES] {
                            floating[pin] = 1;
                        }
                    }
                },
            );
            assert!(compared > 200_000, "{compared} known bits compared");
            assert!(reads > 2000, "{reads} reads");
            assert!(interrupts > 100, "{interrupts} interrupts");
        }
    }
}
