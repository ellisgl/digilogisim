//! Joysticks and game controllers.
//!
//! - **Digital joystick** (Atari and Commodore 9-pin): outputs `up`,
//!   `down`, `left`, `right` and `fire`. As on the real thing, a pressed
//!   switch pulls its line low; released lines read high (as the
//!   computer's pull-ups make them), unless `active_high` is chosen.
//! - **Analog joystick**: `x` and `y` as 8-bit values (0 left / up, 128
//!   centered, 255 right / down), as a game port's or an ADC's reading,
//!   with buttons `fire` and `fire2` (1 while pressed).
//! - **NES and SNES controllers**: a 4021-style shift register. While
//!   `latch` is high the buttons load; each rising edge of `clk` shifts
//!   the next onto `data`, low for pressed. NES order: A, B, Select,
//!   Start, Up, Down, Left, Right. SNES: B, Y, Select, Start, Up, Down,
//!   Left, Right, A, X, L, R, then four 1s. After the last, `data` stays 1.

use dls_core::{Component, EvalContext, Logic, PinSpec, Value};

/// What the host is pressing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PadState {
    pub up: bool,
    pub down: bool,
    pub left: bool,
    pub right: bool,
    pub a: bool,
    pub b: bool,
    pub x: bool,
    pub y: bool,
    pub l: bool,
    pub r: bool,
    pub select: bool,
    pub start: bool,
    /// For an analog stick: the position, -1 to 1 on each axis (right and
    /// down positive). `None`: from the direction buttons.
    pub stick: Option<(f32, f32)>,
}

impl PadState {
    fn stick(&self) -> (f32, f32) {
        self.stick.unwrap_or_else(|| {
            let axis = |neg: bool, pos: bool| pos as i32 as f32 - neg as i32 as f32;
            (axis(self.left, self.right), axis(self.up, self.down))
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Digital { active_high: bool },
    Analog,
    Nes,
    Snes,
}

#[derive(Clone)]
pub struct Joystick {
    kind: Kind,
    state: PadState,
    /// The shift register of a controller, and its clock.
    shift: u16,
    clk: Logic,
}

impl Joystick {
    pub fn new(kind: Kind) -> Joystick {
        Joystick { kind, state: PadState::default(), shift: 0xffff, clk: Logic::X }
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// Sets what is pressed. Call [`dls_core::Simulator::wake`] for the
    /// part after.
    pub fn set(&mut self, state: PadState) {
        self.state = state;
    }

    pub fn state(&self) -> PadState {
        self.state
    }

    /// The controller's buttons in shift order, as the register loads them
    /// (bit 0 first out; 0 for pressed).
    fn load(&self) -> u16 {
        let s = &self.state;
        let order: &[bool] = match self.kind {
            Kind::Nes => &[s.a, s.b, s.select, s.start, s.up, s.down, s.left, s.right],
            _ => &[s.b, s.y, s.select, s.start, s.up, s.down, s.left, s.right, s.a, s.x, s.l, s.r],
        };
        order
            .iter()
            .enumerate()
            .fold(0xffff, |acc, (i, &pressed)| if pressed { acc & !(1 << i) } else { acc })
    }
}

const LATCH: usize = 0;
const CLK: usize = 1;
const DATA: usize = 2;

impl Component for Joystick {
    dls_core::snapshot_by_clone!();

    fn type_name(&self) -> &'static str {
        "joystick"
    }

    fn pins(&self) -> Vec<PinSpec> {
        let out = |n: &'static str| PinSpec::output(n, 1);
        match self.kind {
            Kind::Digital { .. } => ["up", "down", "left", "right", "fire"].into_iter().map(out).collect(),
            Kind::Analog => {
                vec![PinSpec::output("x", 8), PinSpec::output("y", 8), out("fire"), out("fire2")]
            }
            Kind::Nes | Kind::Snes => vec![PinSpec::input("latch", 1), PinSpec::input("clk", 1), out("data")],
        }
    }

    fn is_sequential(&self) -> bool {
        matches!(self.kind, Kind::Nes | Kind::Snes)
    }

    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        if matches!(self.kind, Kind::Nes | Kind::Snes) {
            self.clk = ctx.input(CLK).get(0);
        }
        self.evaluate(ctx);
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let s = self.state;
        let bit = |b: bool| Value::from_u64(1, b as u64);
        match self.kind {
            Kind::Digital { active_high } => {
                for (pin, pressed) in [s.up, s.down, s.left, s.right, s.a].into_iter().enumerate() {
                    ctx.drive(pin, bit(pressed == active_high));
                }
            }
            Kind::Analog => {
                let (x, y) = s.stick();
                let level = |v: f32| ((v.clamp(-1.0, 1.0) + 1.0) * 127.5).round() as u64;
                ctx.drive(0, Value::from_u64(8, level(x)));
                ctx.drive(1, Value::from_u64(8, level(y)));
                ctx.drive(2, bit(s.a));
                ctx.drive(3, bit(s.b));
            }
            Kind::Nes | Kind::Snes => {
                let clk = ctx.input(CLK).get(0);
                let rose = self.clk == Logic::Zero && clk == Logic::One;
                self.clk = clk;
                if ctx.input(LATCH).get(0) == Logic::One {
                    self.shift = self.load();
                } else if rose {
                    // Ones shift in behind the buttons.
                    self.shift = self.shift >> 1 | 0x8000;
                }
                ctx.drive(DATA, bit(self.shift & 1 == 1));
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
    use crate::bench::Bench;

    fn press(b: &mut Bench, state: PadState) {
        let id = b.sim.part("dut").unwrap();
        b.sim.component_mut(id).unwrap().downcast_mut::<Joystick>().unwrap().set(state);
        b.sim.wake(id);
        b.run(dls_core::US);
    }

    #[test]
    fn digital_switches_pull_low() {
        let mut b = Bench::new(Joystick::new(Kind::Digital { active_high: false }), &[]);
        assert_eq!((b.get("up"), b.get("fire")), ("1".into(), "1".into()));
        press(&mut b, PadState { up: true, a: true, ..Default::default() });
        assert_eq!((b.get("up"), b.get("down"), b.get("fire")), ("0".into(), "1".into(), "0".into()));
    }

    #[test]
    fn an_analog_stick_reads_as_8_bits() {
        let mut b = Bench::new(Joystick::new(Kind::Analog), &[]);
        assert_eq!(b.get("x"), "10000000", "centered");
        press(&mut b, PadState { left: true, down: true, b: true, ..Default::default() });
        assert_eq!(
            (b.get("x"), b.get("y"), b.get("fire2")),
            ("00000000".into(), "11111111".into(), "1".into())
        );
        press(&mut b, PadState { stick: Some((0.5, -0.5)), ..Default::default() });
        assert_eq!(b.get("x"), format!("{:08b}", 191));
    }

    #[test]
    fn a_nes_controller_shifts_out_its_buttons() {
        let mut b = Bench::new(Joystick::new(Kind::Nes), &[]);
        press(&mut b, PadState { a: true, start: true, left: true, ..Default::default() });
        b.set(&[("latch", "1")]).set(&[("latch", "0")]);
        let mut bits = String::new();
        for _ in 0..10 {
            bits.push_str(&b.get("data"));
            b.clock("clk");
        }
        // A, B, Select, Start, Up, Down, Left, Right, then 1s; low is
        // pressed.
        assert_eq!(bits, "0110110111");
    }

    #[test]
    fn a_snes_controller_has_twelve_buttons() {
        let mut b = Bench::new(Joystick::new(Kind::Snes), &[]);
        press(&mut b, PadState { b: true, a: true, r: true, ..Default::default() });
        b.set(&[("latch", "1")]).set(&[("latch", "0")]);
        let mut bits = String::new();
        for _ in 0..17 {
            bits.push_str(&b.get("data"));
            b.clock("clk");
        }
        assert_eq!(bits, "01111111011011111");
    }
}
