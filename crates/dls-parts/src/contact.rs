//! Switches with real contacts: a common pin thrown to one of two others,
//! passing signals either way; worked by hand, or by a relay's coil.

use std::borrow::Cow;

use dls_core::{Component, Delay, EvalContext, Join, Logic, MS, PinSpec, Resolver, Time, Value};

/// A single- or multi-pole double-throw switch (SPDT, DPDT, ...).
///
/// Each pole has a common pin `c` thrown to `a` or `b` (with several
/// poles, `c1`, `a1`, `b1`, `c2`, ...; all poles are thrown together).
/// A closed contact passes on what the rest of each net drives, at the
/// strength it has, in both directions: a switch can pick one of two
/// signals for `c`, or send `c` to one of two places. The open throw is
/// left undriven. Its external value is the throw: 0 for `a`, 1 for `b`.
#[derive(Clone)]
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

    pub fn poles(&self) -> u32 {
        self.poles
    }

    /// True while thrown to `b`.
    pub fn to_b(&self) -> bool {
        self.to_b
    }
}

impl Component for Throw {
    dls_core::snapshot_by_clone!();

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
        poles_from(0, self.poles).for_each(|pole| ctx.throw(pole, self.to_b));
    }

    fn contacts(&self) -> Vec<[usize; 3]> {
        poles_from(0, self.poles).collect()
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
}

/// The pins of each of `poles` poles, whose pins are from pin `first` on,
/// as [`Component::contacts`] has them.
fn poles_from(first: usize, poles: u32) -> impl Iterator<Item = [usize; 3]> {
    (0..poles as usize).map(move |pole| [0, 1, 2].map(|k| first + pole * 3 + k))
}

/// A relay: the contacts of a [`Throw`], moved by a coil.
///
/// Pins: the coil's ends `coil1` and `coil2`, then the poles', as a
/// [`Throw`] has them. The coil is on while one end is high and the other
/// low, whichever is which; an end that nothing drives carries no current,
/// and one of unknown level leaves the contacts where they are. Each `c`
/// rests on `a` and meets `b` with the coil on. The part's delay is the
/// time the contacts take to move, a rise's to pull in and a fall's to let
/// go: they stay where they are if the coil changes back before. Signals
/// pass through them at once.
#[derive(Clone)]
pub struct Relay {
    poles: u32,
    width: u32,
    pulled_in: bool,
    /// When the contacts move, if they are about to.
    moves: Option<Time>,
}

impl Relay {
    /// The pins before those of the poles.
    pub const COIL: [&'static str; 2] = ["coil1", "coil2"];

    pub fn new(poles: u32, width: u32) -> Relay {
        Relay { poles: poles.max(1), width, pulled_in: false, moves: None }
    }

    pub fn poles(&self) -> u32 {
        self.poles
    }

    /// True while each `c` meets its `b`.
    pub fn pulled_in(&self) -> bool {
        self.pulled_in
    }

    /// Whether current flows through the coil, if that is known.
    pub fn current(ends: [Logic; 2]) -> Option<bool> {
        match ends {
            [Logic::Z, _] | [_, Logic::Z] => Some(false),
            [Logic::X, _] | [_, Logic::X] => None,
            [a, b] => Some(a != b),
        }
    }

    /// Moves the contacts if it is time, and has the coil on or off, or as
    /// it was. The contacts take `delay` to move: gives how long that is
    /// from now, if it was not known yet.
    pub fn work(&mut self, now: Time, on: Option<bool>, delay: Delay) -> Option<Time> {
        if self.moves.is_some_and(|at| at <= now) {
            self.pulled_in = !self.pulled_in;
            self.moves = None;
        }
        let on = on?;
        if on == self.pulled_in {
            self.moves = None;
        } else if self.moves.is_none() {
            let time = if on { delay.rise } else { delay.fall };
            if time > 0 {
                self.moves = Some(now + time);
                return Some(time);
            }
            self.pulled_in = on;
        }
        None
    }
}

impl Component for Relay {
    dls_core::snapshot_by_clone!();

    fn type_name(&self) -> &'static str {
        "relay"
    }

    fn pins(&self) -> Vec<PinSpec> {
        let coil = Relay::COIL.map(|name| PinSpec::input(name, 1));
        let poles = (0..self.poles)
            .flat_map(|p| Throw::pole_pins(self.poles, p).map(|name| PinSpec::pass(name, self.width)));
        coil.into_iter().chain(poles).collect()
    }

    /// Those of a small relay.
    fn default_delay(&self) -> Delay {
        Delay { fall: 3 * MS, ..Delay::uniform(5 * MS) }
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let on = Relay::current([0, 1].map(|pin| ctx.input(pin).get(0)));
        if let Some(time) = self.work(ctx.now(), on, ctx.delay()) {
            ctx.wake_after(time);
        }
        poles_from(Relay::COIL.len(), self.poles).for_each(|pole| ctx.throw(pole, self.pulled_in));
    }

    fn contacts(&self) -> Vec<[usize; 3]> {
        poles_from(Relay::COIL.len(), self.poles).collect()
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
}

/// Joins a bus to a net for each of its fields, both ways: what the rest
/// of the bus drives reaches the field nets, and what each field net
/// carries reaches its bits of the bus. Weak drivers (pull-ups) pass
/// through as weak.
///
/// Pins: `bus` (the sum of the field widths), then `f0` .. `f{n-1}`, low
/// field first. A circuit's bus taps are this part only where both sides
/// are driven; loading makes the others a split or a merge, which cost
/// nothing. Also joins a chip drawn as its package to its pins, a field
/// per bit.
#[derive(Clone)]
pub struct BusTap {
    fields: Vec<u32>,
    width: u32,
    /// What the field nets drive onto the bus, kept from one evaluation to
    /// the next. A tap is woken whenever any one of its nets moves, and
    /// usually only one has, so the fields that did not move are left as
    /// they were worked out last time. `None` before the first evaluation.
    onto_bus: Option<(Resolver, Resolver)>,
    /// The evaluation `onto_bus` was worked out at, to ask the engine what
    /// has moved since.
    mark: u64,
}

impl BusTap {
    /// A tap with a one-bit field for each bit of a `width`-bit bus.
    pub fn new(width: u32) -> BusTap {
        let width = width.max(1);
        BusTap { fields: vec![1; width as usize], width, onto_bus: None, mark: 0 }
    }

    /// A tap with fields of these widths, low field first.
    pub fn with_fields(fields: Vec<u32>) -> Result<BusTap, String> {
        let width = crate::combinational::check_fields(&fields)?;
        Ok(BusTap { fields, width, onto_bus: None, mark: 0 })
    }

    /// The widths of its fields, low field first.
    pub fn fields(&self) -> &[u32] {
        &self.fields
    }
}

impl Component for BusTap {
    dls_core::snapshot_by_clone!();

    fn type_name(&self) -> &'static str {
        "bus tap"
    }

    fn pins(&self) -> Vec<PinSpec> {
        let mut pins = vec![PinSpec::pass("bus", self.width)];
        pins.extend(self.fields.iter().enumerate().map(|(i, &w)| PinSpec::pass(format!("f{i}"), w)));
        pins
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        // The fields' side: only a field whose net has moved is worked out
        // again, in place in the accumulators the last evaluation left.
        let mark = self.mark;
        self.mark = ctx.mark();
        let fresh = self.onto_bus.is_none();
        let (mut strong, mut weak) =
            self.onto_bus.take().unwrap_or_else(|| (Resolver::new(self.width), Resolver::new(self.width)));
        let mut moved = fresh;
        let mut lo = 0;
        for (i, &w) in self.fields.iter().enumerate() {
            let pin = 1 + i;
            if fresh || ctx.changed_since(pin, mark) {
                strong.clear_range(lo, w);
                weak.clear_range(lo, w);
                ctx.others_into(pin, lo, &mut strong, &mut weak);
                moved = true;
            }
            lo += w;
        }
        // Keeping the fields between evaluations is only sound while the
        // engine tells the tap about every net of its that moves, so the
        // tests check it against the whole thing worked out afresh.
        #[cfg(debug_assertions)]
        {
            let (mut want_strong, mut want_weak) = (Resolver::new(self.width), Resolver::new(self.width));
            let mut lo = 0;
            for (i, &w) in self.fields.iter().enumerate() {
                ctx.others_into(1 + i, lo, &mut want_strong, &mut want_weak);
                lo += w;
            }
            assert_eq!(strong.finish(), want_strong.finish(), "a bus tap's kept fields drifted");
            assert_eq!(weak.finish(), want_weak.finish(), "a bus tap's kept weak fields drifted");
        }
        if moved {
            ctx.drive_pass(0, strong.finish().0, weak.finish().0, 0);
        }
        self.onto_bus = Some((strong, weak));

        // The bus's side reaches every field at once, so it is only worked
        // out again when the bus itself has moved.
        if fresh || ctx.changed_since(0, mark) {
            let (bus_strong, bus_weak) = ctx.others(0);
            let mut lo = 0;
            for (i, &w) in self.fields.iter().enumerate() {
                ctx.drive_pass(1 + i, bus_strong.slice(lo, w), bus_weak.slice(lo, w), 0);
                lo += w;
            }
        }
    }

    fn joins(&self) -> Option<Vec<Join>> {
        let mut lo = 0;
        Some(
            self.fields
                .iter()
                .enumerate()
                .map(|(i, &w)| {
                    let join = Join { bus: 0, lo, field: 1 + i };
                    lo += w;
                    join
                })
                .collect(),
        )
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Input, Pull};
    use dls_core::analysis::combinational_loops;
    use dls_core::{Circuit, Diagnostic, NullObserver, Simulator};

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

    #[test]
    fn contacts_side_by_side_let_go_of_what_is_gone() {
        // From `src` by one switch, then by either of two.
        let mut c = Circuit::new("ring");
        let n: Vec<_> = ["src", "mid", "end"].iter().map(|n| c.add_net(*n, 1).unwrap()).collect();
        c.add_part("in", Box::new(Input::new(bit(0))), &[("out", n[0])]).unwrap();
        c.add_part("stop", Box::new(Throw::new(1, 1, false)), &[("c", n[0]), ("a", n[1])]).unwrap();
        for name in ["one", "two"] {
            c.add_part(name, Box::new(Throw::new(1, 1, false)), &[("c", n[1]), ("a", n[2])]).unwrap();
        }
        c.add_part("pull", Box::new(Pull::down(1)), &[("out", n[2])]).unwrap();
        let mut sim = Simulator::new(c);
        assert!(combinational_loops(&sim).is_empty());
        settle(&mut sim);
        let mut set = |part: &str, to: u64| {
            let part = sim.part(part).unwrap();
            sim.set_input(part, bit(to)).unwrap();
            settle(&mut sim);
            assert!(sim.diagnostics().is_empty(), "{:?}", sim.diagnostics());
            value(&sim, "mid") + &value(&sim, "end")
        };
        assert_eq!(set("in", 1), "11");
        assert_eq!(set("in", 0), "00");
        assert_eq!(set("in", 1), "11");
        assert_eq!(set("stop", 1), "00", "nothing but the pull-down is left");
        assert_eq!(set("stop", 0), "11");
        assert_eq!(set("one", 1), "11", "by the other");
        assert_eq!(set("two", 1), "10");
    }

    /// Six switches between four nets, thrown every way: each net is what
    /// drives all that it is joined to.
    #[test]
    fn contacts_join_nets_whichever_way_round() {
        let ways = [[0, 1, 2], [1, 2, 3], [2, 0, 3], [3, 0, 1], [0, 1, 1], [2, 3, 3]];
        let mut c = Circuit::new("mesh");
        let n: Vec<_> = (0..4).map(|i| c.add_net(format!("n{i}"), 1).unwrap()).collect();
        for (i, &net) in n.iter().enumerate() {
            c.add_part(format!("d{i}"), Box::new(Input::new(Value::z(1))), &[("out", net)]).unwrap();
        }
        c.add_part("pull", Box::new(Pull::up(1)), &[("out", n[1])]).unwrap();
        for (i, way) in ways.iter().enumerate() {
            let [common, a, b] = way.map(|k: usize| n[k]);
            let pins = [("c", common), ("a", a), ("b", b)];
            c.add_part(format!("s{i}"), Box::new(Throw::new(1, 1, false)), &pins).unwrap();
        }
        let mut sim = Simulator::new(c);
        // Each net driven in turn, both ways, then two that may fight.
        let drives = ["ZZZZ", "0ZZZ", "1ZZZ", "ZZ0Z", "ZZZ1", "Z0ZZ", "0ZZZ", "0ZZ1", "ZZZZ"];
        for thrown in 0..64u64 {
            for i in 0..ways.len() {
                let switch = sim.part(&format!("s{i}")).unwrap();
                sim.set_input(switch, bit(thrown >> i & 1)).unwrap();
            }
            let closed = ways.iter().enumerate().map(|(i, w)| (w[0], w[1 + (thrown >> i & 1) as usize]));
            let groups = dls_core::rings::joined_nets(4, closed);
            for drive in drives {
                let levels: Vec<Value> =
                    drive.chars().map(|c| Value::bit(Logic::from_char(c).unwrap())).collect();
                for (i, level) in levels.iter().enumerate() {
                    let part = sim.part(&format!("d{i}")).unwrap();
                    sim.set_input(part, level.clone()).unwrap();
                }
                settle(&mut sim);
                for net in 0..4 {
                    let mut all = Resolver::new(1);
                    (0..4).filter(|&k| groups[k] == groups[net]).for_each(|k| all.add(&levels[k]));
                    let mut want = all.finish().0;
                    if groups[net] == groups[1] {
                        want.fill_z_from(&bit(1));
                    }
                    let is = value(&sim, &format!("n{net}"));
                    assert_eq!(is, want.to_string(), "n{net}, {thrown:06b}, {drive}");
                }
            }
        }
    }

    #[test]
    fn a_bus_tap_joins_a_bus_to_its_bit_nets_both_ways() {
        let mut c = Circuit::new("tap");
        let bus = c.add_net("bus", 3).unwrap();
        let bits: Vec<_> = (0..3).map(|i| c.add_net(format!("n{i}"), 1).unwrap()).collect();
        c.add_part("drv", Box::new(Input::new(Value::z(3))), &[("out", bus)]).unwrap();
        c.add_part("b1", Box::new(Input::new(Value::z(1))), &[("out", bits[1])]).unwrap();
        c.add_part("pull", Box::new(Pull::up(1)), &[("out", bits[2])]).unwrap();
        let pins = [("bus", bus), ("f0", bits[0]), ("f1", bits[1]), ("f2", bits[2])];
        c.add_part("tap", Box::new(BusTap::new(3)), &pins).unwrap();
        let mut sim = Simulator::new(c);
        assert!(combinational_loops(&sim).is_empty());
        settle(&mut sim);
        assert_eq!(value(&sim, "bus"), "0b1ZZ", "the pull-up reaches the bus");
        let b1 = sim.part("b1").unwrap();
        sim.set_input(b1, bit(0)).unwrap();
        settle(&mut sim);
        assert_eq!(value(&sim, "bus"), "0b10Z");
        sim.set_input(b1, Value::z(1)).unwrap();
        let drv = sim.part("drv").unwrap();
        sim.set_input(drv, Value::from_u64(3, 0b001)).unwrap();
        settle(&mut sim);
        assert_eq!(
            (value(&sim, "n0"), value(&sim, "n1"), value(&sim, "n2")),
            ("1".into(), "0".into(), "0".into()),
            "the bus drives its bits, over the pull-up"
        );
        assert!(sim.diagnostics().is_empty(), "{:?}", sim.diagnostics());
    }

    #[test]
    fn two_buses_meet_through_their_taps() {
        let mut c = Circuit::new("taps");
        let (x, y) = (c.add_net("x", 2).unwrap(), c.add_net("y", 2).unwrap());
        let bits: Vec<_> = (0..2).map(|i| c.add_net(format!("n{i}"), 1).unwrap()).collect();
        c.add_part("dx", Box::new(Input::new(Value::z(2))), &[("out", x)]).unwrap();
        c.add_part("dy", Box::new(Input::new(Value::z(2))), &[("out", y)]).unwrap();
        for (name, bus) in [("tx", x), ("ty", y)] {
            let pins = [("bus", bus), ("f0", bits[0]), ("f1", bits[1])];
            c.add_part(name, Box::new(BusTap::new(2)), &pins).unwrap();
        }
        let mut sim = Simulator::new(c);
        settle(&mut sim);
        assert_eq!(
            (value(&sim, "x"), value(&sim, "n0"), value(&sim, "y")),
            ("0bZZ".into(), "Z".into(), "0bZZ".into())
        );
        let dx = sim.part("dx").unwrap();
        sim.set_input(dx, Value::from_u64(2, 2)).unwrap();
        settle(&mut sim);
        assert_eq!((value(&sim, "n1"), value(&sim, "y")), ("1".into(), "0b10".into()));
        sim.set_input(dx, Value::z(2)).unwrap();
        let dy = sim.part("dy").unwrap();
        sim.set_input(dy, Value::from_u64(2, 1)).unwrap();
        settle(&mut sim);
        assert_eq!(value(&sim, "x"), "0b01");
    }

    #[test]
    fn a_tap_follows_other_drivers_even_when_its_net_holds_still() {
        // At time 0 the tap copies each side's X; both sides then go to Z
        // without either net changing, as the tap still drives X on both.
        let mut c = Circuit::new("split");
        let (x, y) = (c.add_net("x", 2).unwrap(), c.add_net("y", 2).unwrap());
        let bits: Vec<_> = (0..2).map(|i| c.add_net(format!("n{i}"), 1).unwrap()).collect();
        c.add_part("dx", Box::new(Input::new(Value::z(2))), &[("out", x)]).unwrap();
        c.add_part("dy", Box::new(Input::new(Value::z(2))), &[("out", y)]).unwrap();
        let pins = [("bus", x), ("f0", bits[0]), ("f1", bits[1])];
        c.add_part("tx", Box::new(BusTap::new(2)), &pins).unwrap();
        let split = crate::Split::new(vec![1, 1]).unwrap();
        c.add_part("split", Box::new(split), &[("in", y), ("out0", bits[0]), ("out1", bits[1])]).unwrap();
        let mut sim = Simulator::new(c);
        settle(&mut sim);
        assert_eq!((value(&sim, "x"), value(&sim, "n0")), ("0bZZ".into(), "Z".into()));
        let dy = sim.part("dy").unwrap();
        sim.set_input(dy, Value::from_u64(2, 2)).unwrap();
        settle(&mut sim);
        assert_eq!(value(&sim, "x"), "0b10");
    }

    /// The nets with contention so far, by name, and whether it goes on.
    fn contended(sim: &Simulator) -> Vec<(String, bool)> {
        let mut nets: Vec<_> = sim
            .diagnostics()
            .into_iter()
            .map(|d| match d {
                Diagnostic::Contention { net, ongoing, .. } => (net, ongoing),
            })
            .collect();
        nets.sort();
        nets
    }

    /// Evaluations made by setting input `part` to `value` and settling.
    fn evaluations(sim: &mut Simulator, part: &str, value: Value) -> u64 {
        let before = sim.stats().evaluations;
        let part = sim.part(part).unwrap();
        sim.set_input(part, value).unwrap();
        settle(sim);
        sim.stats().evaluations - before
    }

    #[test]
    fn the_nets_a_bus_tap_joins_are_kept_as_one() {
        let mut c = Circuit::new("joined");
        let bus = c.add_net("bus", 2).unwrap();
        let bits: Vec<_> = (0..2).map(|i| c.add_net(format!("n{i}"), 1).unwrap()).collect();
        c.add_part("drv", Box::new(Input::new(Value::z(2))), &[("out", bus)]).unwrap();
        c.add_part("d0", Box::new(Input::new(Value::z(1))), &[("out", bits[0])]).unwrap();
        c.add_part("tap", Box::new(BusTap::new(2)), &[("bus", bus), ("f0", bits[0]), ("f1", bits[1])])
            .unwrap();
        let mut sim = Simulator::new(c);
        settle(&mut sim);
        // The tap is not evaluated: only the input is.
        assert_eq!(evaluations(&mut sim, "drv", Value::from_u64(2, 0b10)), 1);
        assert_eq!((value(&sim, "n0"), value(&sim, "n1")), ("0".into(), "1".into()));
        assert!(sim.diagnostics().is_empty(), "{:?}", sim.diagnostics());
        // Two drivers of the same wire, on different nets, still clash,
        // under the nets they drive.
        assert_eq!(evaluations(&mut sim, "d0", bit(1)), 1);
        assert_eq!((value(&sim, "n0"), value(&sim, "bus")), ("X".into(), "0b1X".into()));
        assert_eq!(contended(&sim), [("bus".into(), true), ("n0".into(), true)]);
    }

    #[test]
    fn a_loop_through_joined_nets_is_still_found() {
        // An inverter whose output comes back to its input through a tap;
        // a second one, on the tap's other bit, is in no loop.
        let mut c = Circuit::new("loop");
        let bus = c.add_net("bus", 2).unwrap();
        let bits: Vec<_> = (0..2).map(|i| c.add_net(format!("n{i}"), 1).unwrap()).collect();
        let out = c.add_net("out", 1).unwrap();
        c.add_part("tap", Box::new(BusTap::new(2)), &[("bus", bus), ("f0", bits[0]), ("f1", bits[1])])
            .unwrap();
        let low = BusTap::with_fields(vec![1, 1]).unwrap();
        let back = c.add_net("back", 1).unwrap();
        c.add_part("low", Box::new(low), &[("bus", bus), ("f0", back)]).unwrap();
        c.add_part("ring", Box::new(crate::Not::new(1)), &[("in", bits[0]), ("out", back)]).unwrap();
        c.add_part("other", Box::new(crate::Not::new(1)), &[("in", bits[1]), ("out", out)]).unwrap();
        let sim = Simulator::new(c);
        let loops = combinational_loops(&sim);
        assert_eq!(loops, [vec![sim.part("ring").unwrap()]]);
    }

    #[test]
    fn taps_with_their_wires_crossed_are_kept_as_one() {
        // `x` has `a` then `b`, and `y` has `b` then `a`: one bus or the
        // other has its wires out of order in the net standing for them.
        let mut c = Circuit::new("crossed");
        let (x, y) = (c.add_net("x", 2).unwrap(), c.add_net("y", 2).unwrap());
        let (a, b) = (c.add_net("a", 1).unwrap(), c.add_net("b", 1).unwrap());
        c.add_part("dx", Box::new(Input::new(Value::z(2))), &[("out", x)]).unwrap();
        c.add_part("dy", Box::new(Input::new(Value::z(2))), &[("out", y)]).unwrap();
        c.add_part("tx", Box::new(BusTap::new(2)), &[("bus", x), ("f0", a), ("f1", b)]).unwrap();
        c.add_part("ty", Box::new(BusTap::new(2)), &[("bus", y), ("f0", b), ("f1", a)]).unwrap();
        let mut sim = Simulator::new(c);
        settle(&mut sim);
        // The taps are not evaluated: only the input is.
        assert_eq!(evaluations(&mut sim, "dx", Value::from_u64(2, 0b01)), 1);
        assert_eq!(
            (value(&sim, "a"), value(&sim, "b"), value(&sim, "y")),
            ("1".into(), "0".into(), "0b10".into())
        );
        evaluations(&mut sim, "dx", Value::z(2));
        evaluations(&mut sim, "dy", Value::from_u64(2, 0b01));
        assert_eq!(value(&sim, "x"), "0b10");
        // Each bus drives its own wires: driving them the same way, the
        // buses agree, and the other way they clash on both.
        evaluations(&mut sim, "dx", Value::from_u64(2, 0b10));
        assert_eq!((value(&sim, "a"), value(&sim, "b")), ("0".into(), "1".into()));
        assert!(sim.diagnostics().is_empty(), "{:?}", sim.diagnostics());
        evaluations(&mut sim, "dx", Value::from_u64(2, 0b01));
        assert_eq!((value(&sim, "x"), value(&sim, "y")), ("0bXX".into(), "0bXX".into()));
        assert_eq!(contended(&sim), [("x".into(), true), ("y".into(), true)]);
    }

    #[test]
    fn contention_on_joined_nets_is_reported_under_the_nets_that_fight() {
        // `x` drives `a` high and `y`, crossed, drives it low. `b` has a
        // driver of its own, on a wire nobody fights over.
        let mut c = Circuit::new("fight");
        let (x, y) = (c.add_net("x", 2).unwrap(), c.add_net("y", 2).unwrap());
        let (a, b) = (c.add_net("a", 1).unwrap(), c.add_net("b", 1).unwrap());
        c.add_part("dx", Box::new(Input::new(Value::z(2))), &[("out", x)]).unwrap();
        c.add_part("dy", Box::new(Input::new(Value::z(2))), &[("out", y)]).unwrap();
        c.add_part("db", Box::new(Input::new(bit(1))), &[("out", b)]).unwrap();
        c.add_part("tx", Box::new(BusTap::new(2)), &[("bus", x), ("f0", a), ("f1", b)]).unwrap();
        c.add_part("ty", Box::new(BusTap::new(2)), &[("bus", y), ("f0", b), ("f1", a)]).unwrap();
        let mut sim = Simulator::new(c);
        settle(&mut sim);
        evaluations(&mut sim, "dx", Value::parse("0bz1", 2).unwrap());
        evaluations(&mut sim, "dy", Value::parse("0b0z", 2).unwrap());
        assert_eq!((value(&sim, "a"), value(&sim, "b")), ("X".into(), "1".into()));
        assert_eq!(contended(&sim), [("x".into(), true), ("y".into(), true)]);
        // It ends when one of them lets go.
        evaluations(&mut sim, "dy", Value::z(2));
        assert_eq!(value(&sim, "a"), "1");
        assert_eq!(contended(&sim), [("x".into(), false), ("y".into(), false)]);
    }

    #[test]
    fn a_loop_through_crossed_taps_is_still_found() {
        // An inverter reads `y` and drives `a`, its high bit, back onto
        // it through a tap on its output, which also has a wire of its
        // own: `inv` and `y` share their high bit only, so one of them is
        // in two runs of the bits standing for them all.
        let mut c = Circuit::new("crossed loop");
        let (y, inv) = (c.add_net("y", 2).unwrap(), c.add_net("inv", 2).unwrap());
        let (a, b) = (c.add_net("a", 1).unwrap(), c.add_net("b", 1).unwrap());
        c.add_part("ty", Box::new(BusTap::new(2)), &[("bus", y), ("f0", b), ("f1", a)]).unwrap();
        let back = BusTap::with_fields(vec![1, 1]).unwrap();
        c.add_part("back", Box::new(back), &[("bus", inv), ("f1", a)]).unwrap();
        c.add_part("ring", Box::new(crate::Not::new(2)), &[("in", y), ("out", inv)]).unwrap();
        let sim = Simulator::new(c);
        assert_eq!(combinational_loops(&sim), [vec![sim.part("ring").unwrap()]]);
    }

    #[test]
    fn two_buses_sharing_one_wire_keep_their_other_wires_apart() {
        // `x` is `a` then `b`, and `y` is `a` then `c`: the buses share
        // their first wire only, so `b` and `c` are different wires.
        let mut c = Circuit::new("shared");
        let (x, y) = (c.add_net("x", 2).unwrap(), c.add_net("y", 2).unwrap());
        let nets: Vec<_> = ["a", "b", "c"].iter().map(|n| c.add_net(*n, 1).unwrap()).collect();
        c.add_part("da", Box::new(Input::new(Value::z(1))), &[("out", nets[0])]).unwrap();
        c.add_part("db", Box::new(Input::new(bit(1))), &[("out", nets[1])]).unwrap();
        c.add_part("dc", Box::new(Input::new(bit(0))), &[("out", nets[2])]).unwrap();
        c.add_part("tx", Box::new(BusTap::new(2)), &[("bus", x), ("f0", nets[0]), ("f1", nets[1])]).unwrap();
        c.add_part("ty", Box::new(BusTap::new(2)), &[("bus", y), ("f0", nets[0]), ("f1", nets[2])]).unwrap();
        let mut sim = Simulator::new(c);
        settle(&mut sim);
        assert_eq!((value(&sim, "b"), value(&sim, "c")), ("1".into(), "0".into()));
        assert_eq!((value(&sim, "x"), value(&sim, "y")), ("0b1Z".into(), "0b0Z".into()));
        assert!(sim.diagnostics().is_empty(), "{:?}", sim.diagnostics());
        // The shared wire is one wire, on both buses, and the taps are
        // not evaluated: only the input is.
        assert_eq!(evaluations(&mut sim, "da", bit(1)), 1);
        assert_eq!((value(&sim, "x"), value(&sim, "y")), ("0b11".into(), "0b01".into()));
    }

    #[test]
    fn a_tap_with_a_switch_contact_on_its_nets_is_simulated() {
        let mut c = Circuit::new("contact");
        let bus = c.add_net("bus", 2).unwrap();
        let bits: Vec<_> = (0..2).map(|i| c.add_net(format!("n{i}"), 1).unwrap()).collect();
        let (low, high) = (c.add_net("low", 1).unwrap(), c.add_net("high", 1).unwrap());
        c.add_part("zero", Box::new(Input::new(bit(0))), &[("out", low)]).unwrap();
        c.add_part("one", Box::new(Input::new(bit(1))), &[("out", high)]).unwrap();
        let contacts = [("c", bits[0]), ("a", low), ("b", high)];
        c.add_part("sw", Box::new(Throw::new(1, 1, false)), &contacts).unwrap();
        c.add_part("tap", Box::new(BusTap::new(2)), &[("bus", bus), ("f0", bits[0]), ("f1", bits[1])])
            .unwrap();
        let mut sim = Simulator::new(c);
        settle(&mut sim);
        assert_eq!(value(&sim, "bus"), "0bZ0");
        assert!(evaluations(&mut sim, "sw", bit(1)) > 1, "the tap is evaluated");
        assert_eq!(value(&sim, "bus"), "0bZ1");
    }

    #[test]
    fn a_bus_tap_with_wide_fields_passes_each_way() {
        let mut c = Circuit::new("tap");
        let bus = c.add_net("bus", 8).unwrap();
        let (lo, hi) = (c.add_net("lo", 4).unwrap(), c.add_net("hi", 4).unwrap());
        c.add_part("drv", Box::new(Input::new(Value::z(8))), &[("out", bus)]).unwrap();
        c.add_part("dhi", Box::new(Input::new(Value::z(4))), &[("out", hi)]).unwrap();
        let tap = BusTap::with_fields(vec![4, 4]).unwrap();
        c.add_part("tap", Box::new(tap), &[("bus", bus), ("f0", lo), ("f1", hi)]).unwrap();
        let mut sim = Simulator::new(c);
        let (drv, dhi) = (sim.part("drv").unwrap(), sim.part("dhi").unwrap());
        sim.set_input(drv, Value::from_u64(8, 0xa5)).unwrap();
        settle(&mut sim);
        assert_eq!((value(&sim, "lo"), value(&sim, "hi")), ("0b0101".into(), "0b1010".into()));
        sim.set_input(drv, Value::z(8)).unwrap();
        sim.set_input(dhi, Value::from_u64(4, 0x3)).unwrap();
        settle(&mut sim);
        assert_eq!(value(&sim, "bus"), "0b0011ZZZZ", "a field drives its bits of the bus");
        assert!(BusTap::with_fields(vec![]).is_err());
    }

    /// A relay of two poles; its nets by name.
    fn relay(delay: Option<Delay>) -> Simulator {
        let mut c = Circuit::new("relay");
        let names = ["coil1", "coil2", "c1", "a1", "b1", "c2", "a2", "b2"];
        let nets: Vec<_> = names.iter().map(|n| (*n, c.add_net(*n, 1).unwrap())).collect();
        for (name, value) in
            [("coil1", bit(0)), ("coil2", bit(0)), ("c1", bit(1)), ("a2", bit(0)), ("b2", bit(1))]
        {
            let net = nets.iter().find(|n| n.0 == name).unwrap().1;
            c.add_part(format!("in {name}"), Box::new(Input::new(value)), &[("out", net)]).unwrap();
        }
        let relay = c.add_part("relay", Box::new(Relay::new(2, 1)), &nets).unwrap();
        if let Some(delay) = delay {
            c.set_delay(relay, delay);
        }
        Simulator::new(c)
    }

    /// Sets the relay's coil, runs for `ms`, and gives `a1`, `b1` and `c2`.
    fn work(sim: &mut Simulator, coil: [Value; 2], ms: u64) -> String {
        for (name, value) in ["in coil1", "in coil2"].iter().zip(coil) {
            sim.set_input(sim.part(name).unwrap(), value).unwrap();
        }
        sim.run_for(ms * MS, &mut NullObserver).unwrap();
        ["a1", "b1", "c2"].map(|net| value(sim, net)).concat()
    }

    #[test]
    fn a_relay_moves_its_contacts_after_its_time() {
        let mut sim = relay(None);
        assert_eq!(work(&mut sim, [bit(0), bit(0)], 10), "1Z0", "at rest");
        assert_eq!(work(&mut sim, [bit(1), bit(0)], 4), "1Z0");
        assert_eq!(work(&mut sim, [bit(1), bit(0)], 2), "Z11", "5 ms to pull in");
        assert_eq!(work(&mut sim, [bit(1), bit(1)], 2), "Z11");
        assert_eq!(work(&mut sim, [bit(1), bit(1)], 2), "1Z0", "3 ms to let go");
        assert_eq!(work(&mut sim, [bit(0), bit(1)], 6), "Z11", "the other way round");
        // A short break is not noticed, and each starts over.
        for _ in 0..3 {
            assert_eq!(work(&mut sim, [bit(0), bit(0)], 2), "Z11");
            assert_eq!(work(&mut sim, [bit(0), bit(1)], 2), "Z11");
        }
        assert_eq!(work(&mut sim, [Value::x(1), bit(1)], 9), "Z11", "not known: they stay");
        assert_eq!(work(&mut sim, [Value::z(1), bit(1)], 9), "1Z0", "no current");
        assert!(sim.diagnostics().is_empty(), "{:?}", sim.diagnostics());
    }

    #[test]
    fn a_relay_takes_the_time_it_is_given() {
        let mut sim = relay(Some(Delay { fall: MS, ..Delay::uniform(2 * MS) }));
        assert_eq!(work(&mut sim, [bit(1), bit(0)], 1), "1Z0");
        assert_eq!(work(&mut sim, [bit(1), bit(0)], 2), "Z11");
        assert_eq!(work(&mut sim, [bit(0), bit(0)], 2), "1Z0");
        let mut sim = relay(Some(Delay::ZERO));
        assert_eq!(work(&mut sim, [bit(1), bit(0)], 1), "Z11");
        assert_eq!(work(&mut sim, [bit(0), bit(0)], 1), "1Z0");
    }
}
