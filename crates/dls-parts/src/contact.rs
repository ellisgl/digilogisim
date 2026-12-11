//! Switches with real contacts: a common pin thrown to one of two others,
//! passing signals either way.

use std::borrow::Cow;

use dls_core::{Component, EvalContext, Logic, PinSpec, Value};

/// A single- or multi-pole double-throw switch (SPDT, DPDT, ...).
///
/// Each pole has a common pin `c` thrown to `a` or `b` (with several
/// poles, `c1`, `a1`, `b1`, `c2`, ...; all poles are thrown together).
/// A closed contact passes on what the rest of each net drives, at the
/// strength it has, in both directions: a switch can pick one of two
/// signals for `c`, or send `c` to one of two places. The open throw is
/// left undriven. Its external value is the throw: 0 for `a`, 1 for `b`.
pub struct Throw {
    poles: u32,
    width: u32,
    to_b: bool,
}

impl Throw {
    pub fn new(poles: u32, width: u32, to_b: bool) -> Throw {
        Throw { poles: poles.max(1), width, to_b }
    }

    /// The pin names of a pole (from 0), as `[c, a, b]`.
    pub fn pole_pins(poles: u32, pole: u32) -> [Cow<'static, str>; 3] {
        if poles == 1 {
            ["c".into(), "a".into(), "b".into()]
        } else {
            let n = pole + 1;
            [format!("c{n}").into(), format!("a{n}").into(), format!("b{n}").into()]
        }
    }

    /// True while thrown to `b`.
    pub fn to_b(&self) -> bool {
        self.to_b
    }
}

impl Component for Throw {
    fn type_name(&self) -> &'static str {
        "switch"
    }

    fn pins(&self) -> Vec<PinSpec> {
        (0..self.poles)
            .flat_map(|p| Throw::pole_pins(self.poles, p).map(|name| PinSpec::pass(name, self.width)))
            .collect()
    }

    fn external_width(&self) -> Option<u32> {
        Some(1)
    }

    fn set_external(&mut self, value: &Value) {
        self.to_b = value.get(0) == Logic::One;
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let z = || Value::z(self.width);
        for pole in 0..self.poles as usize {
            let (c, a, b) = (pole * 3, pole * 3 + 1, pole * 3 + 2);
            let (closed, open) = if self.to_b { (b, a) } else { (a, b) };
            let (cs, cw) = ctx.others(c);
            let (ts, tw) = ctx.others(closed);
            ctx.drive_pass(closed, cs, cw, 0);
            ctx.drive_pass(c, ts, tw, 0);
            ctx.drive_pass(open, z(), z(), 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Input, Pull};
    use dls_core::analysis::combinational_loops;
    use dls_core::{Circuit, NullObserver, Simulator};

    fn bit(b: u64) -> Value {
        Value::from_u64(1, b)
    }

    fn value(sim: &Simulator, net: &str) -> String {
        sim.value(sim.net(net).unwrap()).to_string()
    }

    fn settle(sim: &mut Simulator) {
        sim.settle(1000, &mut NullObserver).unwrap();
    }

    #[test]
    fn picks_one_of_two_signals() {
        let mut c = Circuit::new("pick");
        let (n_a, n_b, n_c) =
            (c.add_net("a", 1).unwrap(), c.add_net("b", 1).unwrap(), c.add_net("c", 1).unwrap());
        c.add_part("low", Box::new(Input::new(bit(0))), &[("out", n_a)]).unwrap();
        c.add_part("high", Box::new(Input::new(bit(1))), &[("out", n_b)]).unwrap();
        c.add_part("sw", Box::new(Throw::new(1, 1, false)), &[("c", n_c), ("a", n_a), ("b", n_b)]).unwrap();
        let mut sim = Simulator::new(c);
        assert!(combinational_loops(&sim).is_empty());
        settle(&mut sim);
        assert_eq!(value(&sim, "c"), "0");
        let sw = sim.part("sw").unwrap();
        sim.set_input(sw, bit(1)).unwrap();
        settle(&mut sim);
        assert_eq!(value(&sim, "c"), "1");
        assert!(sim.diagnostics().is_empty(), "{:?}", sim.diagnostics());
    }

    #[test]
    fn sends_the_common_pin_one_way_and_leaves_the_other_open() {
        let mut c = Circuit::new("send");
        let (n_a, n_b, n_c) =
            (c.add_net("a", 4).unwrap(), c.add_net("b", 4).unwrap(), c.add_net("c", 4).unwrap());
        c.add_part("src", Box::new(Input::new(Value::from_u64(4, 0xA))), &[("out", n_c)]).unwrap();
        c.add_part("pull", Box::new(Pull::down(4)), &[("out", n_b)]).unwrap();
        c.add_part("sw", Box::new(Throw::new(1, 4, false)), &[("c", n_c), ("a", n_a), ("b", n_b)]).unwrap();
        let mut sim = Simulator::new(c);
        settle(&mut sim);
        assert_eq!((value(&sim, "a"), value(&sim, "b")), ("0b1010".into(), "0b0000".into()));
        let sw = sim.part("sw").unwrap();
        sim.set_input(sw, bit(1)).unwrap();
        settle(&mut sim);
        assert_eq!((value(&sim, "a"), value(&sim, "b")), ("0bZZZZ".into(), "0b1010".into()));
    }

    #[test]
    fn a_pull_up_passes_weakly_and_loses_to_a_strong_driver() {
        // A pull-up on `a`, a button that grounds `c` when pressed: the
        // classic switch input.
        let mut c = Circuit::new("pull");
        let (n_a, n_c) = (c.add_net("a", 1).unwrap(), c.add_net("c", 1).unwrap());
        c.add_part("pull", Box::new(Pull::up(1)), &[("out", n_a)]).unwrap();
        c.add_part("sw", Box::new(Throw::new(1, 1, false)), &[("c", n_c), ("a", n_a)]).unwrap();
        c.add_part("ground", Box::new(Input::new(Value::z(1))), &[("out", n_c)]).unwrap();
        let mut sim = Simulator::new(c);
        settle(&mut sim);
        assert_eq!((value(&sim, "a"), value(&sim, "c")), ("1".into(), "1".into()), "pulled up through");
        let ground = sim.part("ground").unwrap();
        sim.set_input(ground, bit(0)).unwrap();
        settle(&mut sim);
        assert_eq!((value(&sim, "a"), value(&sim, "c")), ("0".into(), "0".into()));
        assert!(sim.diagnostics().is_empty(), "no contention: {:?}", sim.diagnostics());
        sim.set_input(ground, Value::z(1)).unwrap();
        settle(&mut sim);
        assert_eq!(value(&sim, "a"), "1", "released");
    }

    #[test]
    fn contacts_in_series_and_poles_thrown_together() {
        let mut c = Circuit::new("series");
        let n: Vec<_> =
            ["src", "mid", "end", "x", "y", "p", "q"].iter().map(|n| c.add_net(*n, 1).unwrap()).collect();
        c.add_part("in", Box::new(Input::new(bit(1))), &[("out", n[0])]).unwrap();
        c.add_part("s1", Box::new(Throw::new(1, 1, false)), &[("c", n[0]), ("a", n[1])]).unwrap();
        c.add_part("s2", Box::new(Throw::new(1, 1, false)), &[("c", n[2]), ("a", n[1])]).unwrap();
        c.add_part("one", Box::new(Input::new(bit(1))), &[("out", n[3])]).unwrap();
        let dpdt = [("c1", n[0]), ("a1", n[4]), ("b1", n[5]), ("c2", n[3]), ("a2", n[6]), ("b2", n[4])];
        c.add_part("dpdt", Box::new(Throw::new(2, 1, false)), &dpdt).unwrap();
        let mut sim = Simulator::new(c);
        settle(&mut sim);
        assert_eq!(value(&sim, "end"), "1", "through two switches");
        let in_ = sim.part("in").unwrap();
        sim.set_input(in_, bit(0)).unwrap();
        settle(&mut sim);
        assert_eq!(value(&sim, "end"), "0");
        assert_eq!((value(&sim, "y"), value(&sim, "q")), ("0".into(), "1".into()));
        let dpdt = sim.part("dpdt").unwrap();
        sim.set_input(dpdt, bit(1)).unwrap();
        settle(&mut sim);
        assert_eq!(
            (value(&sim, "p"), value(&sim, "y"), value(&sim, "q")),
            ("0".into(), "1".into(), "Z".into())
        );
    }
}
