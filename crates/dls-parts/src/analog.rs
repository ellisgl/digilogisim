//! Analog switches of the 4000 series, for signals of two levels: the 4066
//! and the multiplexers 4051, 4052 and 4053.
//!
//! What they pass is what is driven at the other side, at its strength and
//! in both directions, as the contacts of a [`Throw`](crate::Throw) do.
//! There are no voltages between the levels.

use dls_core::{Component, Delay, EvalContext, Logic, NS, PinSpec, Time, Value};

use crate::dip::{DipDef, Family};

/// Pin numbers of the two sides of a switch, and the levels of the control
/// pins that close it: those that matter, and what they are then.
type Switch = (u8, u8, u8, u8);

/// One of the chips.
pub struct AnalogDef {
    pub dip: DipDef,
    /// Its control pins, the first in bit 0.
    controls: &'static [u8],
    switches: &'static [Switch],
}

const fn def(name: &'static str, description: &'static str, pinout: &'static str) -> DipDef {
    DipDef { name, description, pinout, delay_ns: 20, eval: |_| {} }
}

pub static ANALOG: &[AnalogDef] = &[
    AnalogDef {
        dip: def(
            "4051",
            "8-channel analog multiplexer / demultiplexer: COM joined to the channel picked, both ways",
            "=CH4 =CH6 =COM =CH7 =CH5 INH -VEE VSS C B A =CH3 =CH0 =CH1 =CH2 VDD",
        ),
        controls: &[11, 10, 9, 6],
        switches: &[
            (3, 13, 15, 0),
            (3, 14, 15, 1),
            (3, 15, 15, 2),
            (3, 12, 15, 3),
            (3, 1, 15, 4),
            (3, 5, 15, 5),
            (3, 2, 15, 6),
            (3, 4, 15, 7),
        ],
    },
    AnalogDef {
        dip: def(
            "4052",
            "Dual 4-channel analog multiplexer / demultiplexer: XCOM and YCOM joined to the channels picked, \
             both ways",
            "=Y0 =Y2 =YCOM =Y3 =Y1 INH -VEE VSS B A =X3 =X0 =XCOM =X1 =X2 VDD",
        ),
        controls: &[10, 9, 6],
        switches: &[
            (13, 12, 7, 0),
            (13, 14, 7, 1),
            (13, 15, 7, 2),
            (13, 11, 7, 3),
            (3, 1, 7, 0),
            (3, 5, 7, 1),
            (3, 2, 7, 2),
            (3, 4, 7, 3),
        ],
    },
    AnalogDef {
        dip: def(
            "4053",
            "Triple 2-channel analog multiplexer / demultiplexer: each common pin joined to its X or Y, both ways",
            "=BY =BX =CY =CCOM =CX INH -VEE VSS C B A =AX =AY =ACOM =BCOM VDD",
        ),
        controls: &[11, 10, 9, 6],
        switches: &[
            (14, 12, 0b1001, 0),
            (14, 13, 0b1001, 1),
            (15, 2, 0b1010, 0),
            (15, 1, 0b1010, 2),
            (4, 5, 0b1100, 0),
            (4, 3, 0b1100, 4),
        ],
    },
    AnalogDef {
        dip: def(
            "4066",
            "Quad bilateral switch: each joins its two pins, both ways, while its control is high",
            "=A1 =A2 =B1 =B2 CTLB CTLC VSS =C1 =C2 =D1 =D2 CTLD CTLA VDD",
        ),
        controls: &[13, 5, 6, 12],
        switches: &[(1, 2, 1, 1), (3, 4, 2, 2), (8, 9, 4, 4), (10, 11, 8, 8)],
    },
];

/// A chip of analog switches: see [`ANALOG`].
#[derive(Clone)]
pub struct AnalogSwitch {
    def: &'static AnalogDef,
    delay: Time,
    /// The index of each package pin among [`Component::pins`].
    index: [usize; 17],
}

impl AnalogSwitch {
    pub fn new(def: &'static AnalogDef, family: &Family) -> AnalogSwitch {
        let delay = ((def.dip.delay_ns as f64 * family.speed * NS as f64).round() as Time).max(1);
        let mut index = [usize::MAX; 17];
        for (i, pin) in AnalogSwitch::numbers(def).enumerate() {
            index[pin as usize] = i;
        }
        AnalogSwitch { def, delay, index }
    }

    /// The package pins that are simulated: the controls, then the sides
    /// of the switches.
    fn numbers(def: &AnalogDef) -> impl Iterator<Item = u8> + use<'_> {
        let sides = (1..=16u8).filter(|n| def.switches.iter().any(|s| s.0 == *n || s.1 == *n));
        def.controls.iter().copied().chain(sides)
    }

    /// Its control pins, which come first, and its switches: the two pins,
    /// by their places among [`Component::pins`], and the bits of the
    /// controls that matter with what they are when it is closed.
    pub fn switches(&self) -> (usize, impl Iterator<Item = (usize, usize, u8, u8)> + '_) {
        let index = |pin: u8| self.index[pin as usize];
        let switches =
            self.def.switches.iter().map(move |&(a, b, matter, on)| (index(a), index(b), matter, on));
        (self.def.controls.len(), switches)
    }

    /// Whether a switch is closed; `None` if that is not known.
    fn closed(&self, ctx: &EvalContext<'_>, (_, _, matter, on): Switch) -> Option<bool> {
        let mut closed = Some(true);
        for (bit, &control) in self.def.controls.iter().enumerate().filter(|(bit, _)| matter >> bit & 1 == 1)
        {
            match ctx.input(self.index[control as usize]).get(0) {
                level @ (Logic::Zero | Logic::One) if level != Logic::from(on >> bit & 1 == 1) => {
                    return Some(false);
                }
                Logic::Zero | Logic::One => {}
                _ => closed = None,
            }
        }
        closed
    }
}

/// Two drivers of a wire.
fn join(a: Logic, b: Logic) -> Logic {
    match (a, b) {
        (Logic::Z, other) | (other, Logic::Z) => other,
        (a, b) if a == b => a,
        _ => Logic::X,
    }
}

impl Component for AnalogSwitch {
    dls_core::snapshot_by_clone!();

    fn type_name(&self) -> &'static str {
        self.def.dip.name
    }

    fn pins(&self) -> Vec<PinSpec> {
        let names: Vec<&'static str> = self.def.dip.pins().iter().map(|p| p.name).collect();
        AnalogSwitch::numbers(self.def)
            .enumerate()
            .map(|(i, n)| {
                let name = names[n as usize - 1];
                if i < self.def.controls.len() { PinSpec::input(name, 1) } else { PinSpec::pass(name, 1) }
            })
            .collect()
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(self.delay)
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        // What comes through to each pin, strong and weak.
        let mut through = [(Logic::Z, Logic::Z); 17];
        for &switch in self.def.switches {
            let closed = self.closed(ctx, switch);
            if closed == Some(false) {
                continue;
            }
            for (from, to) in [(switch.0, switch.1), (switch.1, switch.0)] {
                let (strong, weak) = ctx.others(self.index[from as usize]);
                let pass = |level: Logic| match (closed, level) {
                    (None, level) if level != Logic::Z => Logic::X,
                    (_, level) => level,
                };
                let to = &mut through[to as usize];
                *to = (join(to.0, pass(strong.get(0))), join(to.1, pass(weak.get(0))));
            }
        }
        for n in AnalogSwitch::numbers(self.def).skip(self.def.controls.len()) {
            let (strong, weak) = through[n as usize];
            ctx.drive_pass(self.index[n as usize], Value::bit(strong), Value::bit(weak), self.delay);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dip::CMOS_SUPPLIES;
    use crate::{Input, Pull, TriState};
    use dls_core::{Circuit, NullObserver, Simulator, US};

    /// The chip with a driver on every pin, which lets go for `z`, and a
    /// pull-up on `pulled`.
    struct Dut(Simulator);

    impl Dut {
        fn new(name: &str, pulled: Option<&str>) -> Dut {
            let def = ANALOG.iter().find(|d| d.dip.name == name).unwrap();
            let chip = AnalogSwitch::new(def, &CMOS_SUPPLIES[0]);
            let mut c = Circuit::new(name);
            let mut nets = Vec::new();
            for pin in chip.pins() {
                let name = pin.name.to_string();
                let [net, value, on] =
                    ["", ".value", ".on"].map(|s| c.add_net(format!("{name}{s}"), 1).unwrap());
                let low = || Box::new(Input::new(Value::bit(Logic::Zero)));
                c.add_part(format!("in.{name}"), low(), &[("out", value)]).unwrap();
                c.add_part(format!("en.{name}"), low(), &[("out", on)]).unwrap();
                let pins = [("in", value), ("en", on), ("out", net)];
                c.add_part(format!("buf.{name}"), Box::new(TriState::new(1)), &pins).unwrap();
                if pulled == Some(&name) {
                    c.add_part("pull", Box::new(Pull::up(1)), &[("out", net)]).unwrap();
                }
                nets.push((name, net));
            }
            let pins: Vec<(&str, _)> = nets.iter().map(|(n, net)| (n.as_str(), *net)).collect();
            c.add_part("dut", Box::new(chip), &pins).unwrap();
            Dut(Simulator::new(c))
        }

        /// Sets pins to `0`, `1`, `x` or `z`.
        fn set(&mut self, levels: &str) -> &mut Dut {
            for (name, level) in levels.split_whitespace().map(|t| t.split_once('=').unwrap()) {
                let [value, on] = ["in", "en"].map(|p| self.0.part(&format!("{p}.{name}")).unwrap());
                let level = Logic::from_char(level.chars().next().unwrap()).unwrap();
                self.0.set_input(on, Value::bit(Logic::from(level != Logic::Z))).unwrap();
                self.0
                    .set_input(value, Value::bit(if level == Logic::Z { Logic::Zero } else { level }))
                    .unwrap();
            }
            self.0.run_for(US, &mut NullObserver).unwrap();
            self
        }

        fn get(&self, name: &str) -> char {
            self.0.value(self.0.net(name).unwrap()).get(0).to_char().to_ascii_lowercase()
        }
    }

    #[test]
    fn a_4066_passes_both_ways() {
        let mut dut = Dut::new("4066", Some("C2"));
        dut.set("CTLA=0 CTLB=0 CTLC=0 CTLD=0 A1=1 B2=0");
        assert_eq!((dut.get("A2"), dut.get("B1")), ('z', 'z'), "open");
        dut.set("CTLA=1 CTLB=1");
        assert_eq!((dut.get("A2"), dut.get("B1")), ('1', '0'), "closed");
        dut.set("A1=0");
        assert_eq!(dut.get("A2"), '0');
        // The other way, and nothing remembered.
        dut.set("A1=z A2=1");
        assert_eq!(dut.get("A1"), '1');
        dut.set("A2=z");
        assert_eq!((dut.get("A1"), dut.get("A2")), ('z', 'z'));
        // What is pulled up comes through as weak as it is.
        dut.set("CTLC=1");
        assert_eq!(dut.get("C1"), '1');
        dut.set("C1=0");
        assert_eq!(dut.get("C2"), '0');
        // An unknown control: what comes through is unknown.
        dut.set("D1=1 CTLD=x");
        assert_eq!(dut.get("D2"), 'x');
        dut.set("D1=z");
        assert_eq!(dut.get("D2"), 'z');
    }

    #[test]
    fn a_4051_joins_one_channel() {
        let mut dut = Dut::new("4051", None);
        for n in 0..8 {
            dut.set(&format!("INH=0 A={} B={} C={}", n & 1, n >> 1 & 1, n >> 2 & 1));
            dut.set("COM=1");
            for channel in 0..8 {
                let expected = if channel == n { '1' } else { 'z' };
                assert_eq!(dut.get(&format!("CH{channel}")), expected, "{channel} of {n}");
            }
            dut.set(&format!("COM=z CH{n}=0"));
            assert_eq!(dut.get("COM"), '0', "{n}");
            dut.set("INH=1");
            assert_eq!(dut.get("COM"), 'z', "{n}, inhibited");
            dut.set(&format!("CH{n}=z"));
        }
        // Channel 0 or 1.
        dut.set("INH=0 A=x B=0 C=0 COM=1");
        assert_eq!([0, 1, 2].map(|n| dut.get(&format!("CH{n}"))), ['x', 'x', 'z']);
    }

    #[test]
    fn a_4052_and_a_4053_pick_together_and_apart() {
        let mut dut = Dut::new("4052", None);
        for n in 0..4 {
            dut.set(&format!("INH=0 A={} B={} XCOM=1 YCOM=0", n & 1, n >> 1));
            for channel in 0..4 {
                let picked = |level| if channel == n { level } else { 'z' };
                assert_eq!(dut.get(&format!("X{channel}")), picked('1'), "X{channel} of {n}");
                assert_eq!(dut.get(&format!("Y{channel}")), picked('0'), "Y{channel} of {n}");
            }
        }
        let mut dut = Dut::new("4053", None);
        for n in 0..8 {
            dut.set(&format!("INH=0 A={} B={} C={} ACOM=1 BCOM=0 CCOM=1", n & 1, n >> 1 & 1, n >> 2));
            for (bit, (name, level)) in [("A", '1'), ("B", '0'), ("C", '1')].into_iter().enumerate() {
                let y = n >> bit & 1 == 1;
                assert_eq!(dut.get(&format!("{name}X")), if y { 'z' } else { level }, "{name}X at {n}");
                assert_eq!(dut.get(&format!("{name}Y")), if y { level } else { 'z' }, "{name}Y at {n}");
            }
        }
        dut.set("INH=1");
        assert_eq!((dut.get("AX"), dut.get("AY")), ('z', 'z'));
    }
}
