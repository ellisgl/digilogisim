//! A mouse, as old computers read one.
//!
//! - **Quadrature** (Amiga, Atari ST, early Macintosh): each axis has two
//!   outputs, `xa`/`xb` and `ya`/`yb`, a quarter cycle apart; each step of
//!   movement moves them one state along 00, 01, 11, 10 (backwards for the
//!   other direction). Buttons `left`, `right`, `middle` are 1 while held.
//! - **Serial** (Microsoft mouse): pin `tx` sends a three-byte packet at
//!   1200 baud, 7N1, whenever the mouse moves or a button changes.
//!
//! The host moves it with [`Mouse::moved`] and [`Mouse::buttons`].

use dls_core::{Component, EvalContext, PinSpec, Time, US, Value};

use super::serial::{Parity, Transmitter, UartConfig};

/// Time between quadrature steps: fast enough to keep up with a hand,
/// slow enough for software that polls.
pub const STEP: Time = 200 * US;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protocol {
    Quadrature,
    Serial,
}

/// Quadrature states in order: (a, b).
const PHASES: [(bool, bool); 4] = [(false, false), (false, true), (true, true), (true, false)];

#[derive(Clone)]
pub struct Mouse {
    protocol: Protocol,
    /// Movement not yet sent, in steps (right and down are positive).
    dx: i32,
    dy: i32,
    buttons: [bool; 3],
    /// Buttons as last sent (serial).
    sent_buttons: [bool; 3],
    phase: (usize, usize),
    stepping: bool,
    tx: Transmitter,
    level: Option<bool>,
}

impl Mouse {
    pub fn new(protocol: Protocol) -> Mouse {
        let config = UartConfig { baud: 1200, data_bits: 7, parity: Parity::None, stop_bits: 1 };
        Mouse {
            protocol,
            dx: 0,
            dy: 0,
            buttons: [false; 3],
            sent_buttons: [false; 3],
            phase: (0, 0),
            stepping: false,
            tx: Transmitter::new(config),
            level: None,
        }
    }

    pub fn protocol(&self) -> Protocol {
        self.protocol
    }

    /// Moves the mouse. Call [`dls_core::Simulator::wake`] for the part
    /// after.
    pub fn moved(&mut self, dx: i32, dy: i32) {
        // Do not let a long backlog build up.
        self.dx = (self.dx + dx).clamp(-1000, 1000);
        self.dy = (self.dy + dy).clamp(-1000, 1000);
    }

    /// Sets the buttons: left, right, middle. Wake the part after.
    pub fn buttons(&mut self, buttons: [bool; 3]) {
        self.buttons = buttons;
    }

    /// Movement not yet sent.
    pub fn pending(&self) -> (i32, i32) {
        (self.dx, self.dy)
    }

    fn quadrature(&mut self, ctx: &mut EvalContext<'_>) {
        let woken = ctx.is_wakeup();
        for (i, b) in self.buttons.iter().enumerate() {
            ctx.drive(4 + i, Value::from_u64(1, *b as u64));
        }
        if self.stepping && !woken {
            return;
        }
        self.stepping = false;
        if self.dx == 0 && self.dy == 0 {
            return;
        }
        // One step on each axis that has movement left.
        let step = |d: &mut i32, phase: &mut usize| {
            if *d != 0 {
                *phase = (*phase + if *d > 0 { 1 } else { 3 }) % 4;
                *d -= d.signum();
            }
        };
        step(&mut self.dx, &mut self.phase.0);
        step(&mut self.dy, &mut self.phase.1);
        let (xa, xb) = PHASES[self.phase.0];
        let (ya, yb) = PHASES[self.phase.1];
        for (pin, level) in [xa, xb, ya, yb].into_iter().enumerate() {
            ctx.drive(pin, Value::from_u64(1, level as u64));
        }
        self.stepping = true;
        ctx.wake_after(STEP);
    }

    fn serial(&mut self, ctx: &mut EvalContext<'_>) {
        let now = ctx.now();
        if self.tx.pending() == 0 && (self.dx != 0 || self.dy != 0 || self.buttons != self.sent_buttons) {
            let (dx, dy) = (self.dx.clamp(-128, 127), self.dy.clamp(-128, 127));
            self.dx -= dx;
            self.dy -= dy;
            self.sent_buttons = self.buttons;
            let (x, y) = (dx as u8, dy as u8);
            let [l, r, _] = self.buttons;
            let first = 0x40 | (l as u8) << 5 | (r as u8) << 4 | (y >> 6) << 2 | x >> 6;
            for b in [first, x & 0x3f, y & 0x3f] {
                self.tx.push(b);
            }
        }
        let (level, wake) = self.tx.step(now);
        if let Some(level) = level
            && self.level != Some(level)
        {
            self.level = Some(level);
            ctx.drive(0, Value::from_u64(1, level as u64));
        }
        if let Some(t) = wake
            && t > now
        {
            ctx.wake_after(t - now);
        } else if self.tx.pending() == 0 && (self.dx != 0 || self.dy != 0) {
            // More movement waiting: the next packet.
            ctx.wake_after(1);
        }
    }
}

impl Component for Mouse {
    dls_core::snapshot_by_clone!();

    fn type_name(&self) -> &'static str {
        "mouse"
    }

    fn pins(&self) -> Vec<PinSpec> {
        match self.protocol {
            Protocol::Quadrature => ["xa", "xb", "ya", "yb", "left", "right", "middle"]
                .into_iter()
                .map(|n| PinSpec::output(n, 1))
                .collect(),
            Protocol::Serial => vec![PinSpec::output("tx", 1)],
        }
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        match self.protocol {
            Protocol::Quadrature => {
                for pin in 0..7 {
                    ctx.drive(pin, Value::zero(1));
                }
            }
            Protocol::Serial => {
                ctx.drive(0, Value::from_u64(1, 1));
                self.level = Some(true);
            }
        }
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        match self.protocol {
            Protocol::Quadrature => self.quadrature(ctx),
            Protocol::Serial => self.serial(ctx),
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
    use dls_core::{Circuit, Logic, MS, NullObserver, Observer, Simulator};

    fn rig(protocol: Protocol) -> Simulator {
        let mut c = Circuit::new("mouse");
        let mouse = Mouse::new(protocol);
        let mut conns = Vec::new();
        for spec in mouse.pins() {
            conns.push((spec.name.to_string(), c.add_net(spec.name.as_ref(), 1).unwrap()));
        }
        let conns: Vec<(&str, _)> = conns.iter().map(|(n, id)| (n.as_str(), *id)).collect();
        c.add_part("mouse", Box::new(mouse), &conns).unwrap();
        let mut sim = Simulator::new(c);
        sim.run_for(US, &mut NullObserver).unwrap();
        sim
    }

    fn mouse(sim: &mut Simulator) -> &mut Mouse {
        let id = sim.part("mouse").unwrap();
        sim.component_mut(id).unwrap().downcast_mut().unwrap()
    }

    fn poke(sim: &mut Simulator, f: impl FnOnce(&mut Mouse)) {
        f(mouse(sim));
        let id = sim.part("mouse").unwrap();
        sim.wake(id);
    }

    /// Records every change of the watched nets.
    struct Changes(Vec<(dls_core::NetId, Logic)>);
    impl Observer for Changes {
        fn net_changed(&mut self, _: Time, net: dls_core::NetId, value: &Value) {
            self.0.push((net, value.get(0)));
        }
    }

    #[test]
    fn quadrature_counts_steps_in_gray_code() {
        let mut sim = rig(Protocol::Quadrature);
        for n in ["xa", "xb", "ya", "yb"] {
            let id = sim.net(n).unwrap();
            sim.watch(id);
        }
        poke(&mut sim, |m| m.moved(3, -1));
        let mut seen = Changes(Vec::new());
        sim.run_for(5 * MS, &mut seen).unwrap();
        let level = |sim: &Simulator, n: &str| sim.value(sim.net(n).unwrap()).get(0) == Logic::One;
        // Right three steps: 00 -> 01 -> 11 -> 10; up one: 00 -> 10.
        assert_eq!((level(&sim, "xa"), level(&sim, "xb")), (true, false));
        assert_eq!((level(&sim, "ya"), level(&sim, "yb")), (true, false));
        let x_nets = [sim.net("xa").unwrap(), sim.net("xb").unwrap()];
        let x_changes = seen.0.iter().filter(|(n, _)| x_nets.contains(n)).count();
        assert_eq!(x_changes, 3, "one edge per step: {:?}", seen.0);
        assert_eq!(mouse(&mut sim).pending(), (0, 0));
        poke(&mut sim, |m| m.buttons([true, false, true]));
        sim.run_for(US, &mut NullObserver).unwrap();
        assert!(level(&sim, "left") && !level(&sim, "right") && level(&sim, "middle"));
    }

    #[test]
    fn serial_mice_send_microsoft_packets() {
        // The mouse's tx into a serial port set as a PC's for a mouse.
        let config = UartConfig { baud: 1200, data_bits: 7, parity: Parity::None, stop_bits: 1 };
        let mut c = Circuit::new("serial mouse");
        let line = c.add_net("line", 1).unwrap();
        c.add_part("mouse", Box::new(Mouse::new(Protocol::Serial)), &[("tx", line)]).unwrap();
        c.add_part("pc", Box::new(crate::io::SerialPort::new(config)), &[("rx", line)]).unwrap();
        let mut sim = Simulator::new(c);
        sim.run_for(US, &mut NullObserver).unwrap();
        poke(&mut sim, |m| {
            m.moved(5, -2);
            m.buttons([true, false, false]);
        });
        // Three 9-bit frames at 1200 baud: 22.5 ms.
        sim.run_for(30 * MS, &mut NullObserver).unwrap();
        let pc = sim.part("pc").unwrap();
        let port: &mut crate::io::SerialPort = sim.component_mut(pc).unwrap().downcast_mut().unwrap();
        // 0x40, left, Y bits 7-6 (11) and X bits 7-6 (00); then X = 5 and
        // Y = -2, six bits each.
        assert_eq!(port.take_received(), [0x40 | 0x20 | 0x0c, 5, 0x3e]);
        assert_eq!(port.errors(), 0);
    }
}
