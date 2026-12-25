//! A test bench for single parts: every input pin is driven by its own
//! input part, every output can be read by pin name.

use std::collections::HashMap;

use dls_core::{
    Circuit, Component, Delay, EvalContext, Logic, NS, NetId, NullObserver, PartId, PinSpec, Simulator, US,
    Value,
};

use crate::Input;

pub struct Bench {
    pub sim: Simulator,
    inputs: HashMap<String, PartId>,
    nets: HashMap<String, NetId>,
}

impl Bench {
    /// Wires up `part`. Input pins listed in `open` are left unconnected.
    pub fn new(part: impl Component + 'static, open: &[&str]) -> Bench {
        let mut c = Circuit::new("bench");
        let mut conns = Vec::new();
        let specs = part.pins();
        for spec in &specs {
            if open.contains(&spec.name.as_ref()) {
                continue;
            }
            let net = c.add_net(spec.name.as_ref(), spec.width).unwrap();
            if spec.is_input() && !spec.is_output() {
                c.add_part(
                    format!("drive_{}", spec.name),
                    Box::new(Input::new(Value::zero(spec.width))),
                    &[("out", net)],
                )
                .unwrap();
            }
            conns.push((spec.name.to_string(), net));
        }
        let conns: Vec<(&str, NetId)> = conns.iter().map(|(n, id)| (n.as_str(), *id)).collect();
        c.add_part("dut", Box::new(part), &conns).unwrap();
        let mut sim = Simulator::new(c);
        let mut inputs = HashMap::new();
        let mut nets = HashMap::new();
        for spec in &specs {
            if let Some(id) = sim.part(&format!("drive_{}", spec.name)) {
                inputs.insert(spec.name.to_string(), id);
            }
            if let Some(id) = sim.net(&spec.name) {
                nets.insert(spec.name.to_string(), id);
            }
        }
        sim.run_for(US, &mut NullObserver).unwrap();
        Bench { sim, inputs, nets }
    }

    /// Sets input pins (value text like `1`, `0b0101`, `x`) and lets the
    /// circuit settle for a microsecond.
    pub fn set(&mut self, pins: &[(&str, &str)]) -> &mut Bench {
        for (pin, text) in pins {
            let part = self.inputs[*pin];
            let width = self.sim.input_width(part).unwrap();
            self.sim.set_input(part, Value::parse(text, width).unwrap()).unwrap();
        }
        self.sim.run_for(US, &mut NullObserver).unwrap();
        self
    }

    /// A rising then falling clock edge on `pin`.
    pub fn clock(&mut self, pin: &str) -> &mut Bench {
        self.set(&[(pin, "1")]).set(&[(pin, "0")])
    }

    /// Runs for `time` with the inputs as they are.
    pub fn run(&mut self, time: dls_core::Time) -> &mut Bench {
        self.sim.run_for(time, &mut NullObserver).unwrap();
        self
    }

    /// The part under test, for parts that offer themselves through
    /// [`Component::as_any`].
    pub fn part<T: 'static>(&self) -> &T {
        let id = self.sim.part("dut").unwrap();
        self.sim.component(id).and_then(|c| c.downcast_ref::<T>()).expect("the part offers itself")
    }

    /// A pin's value as binary digits, most significant first.
    pub fn get(&self, pin: &str) -> String {
        self.sim.value(self.nets[pin]).to_binary_string()
    }
}

/// Runs `four` by its simulation code and `two`, a part made the same
/// way, by its two-state code, on the same inputs for `steps` steps,
/// `step_time` apart. Before each step `stimulus` sets the inputs: each
/// pin's bits and which of them nothing drives, given the step and what
/// `two` drives so far as (bits, enabled bits). After each step, every
/// bit `four` drives to a known level or lets go of must be driven the
/// same by `two`. Returns the number of such bits compared.
pub fn check_two_state(
    four: &mut dyn Component,
    two: &mut dyn Component,
    steps: usize,
    step_time: dls_core::Time,
    mut stimulus: impl FnMut(usize, &mut [u64], &mut [u64], &[(u64, u64)]),
) -> usize {
    use dls_core::sim::host::PartHost;
    use dls_core::{BitIo, Logic};
    assert!(two.has_bits(), "{} has two-state code", two.type_name());
    let pins = four.pins();
    let mut host = PartHost::new(&pins);
    let n = pins.len();
    let (mut values, mut floating) = (vec![0u64; n], vec![0u64; n]);
    // The engine's part: it tells the part which of its rising clocks
    // have risen, and notes a fall itself.
    let clocks = two.rising_clocks();
    let mut seen = 0u64;
    // The earliest wake-up the four-state part has asked for: both are
    // told of it, as the engine tells both.
    let mut wake: Option<dls_core::Time> = None;
    let mut out = vec![(0u64, 0u64); n];
    let mut driven: Vec<Option<Value>> = vec![None; n];
    let mut compared = 0;
    for step in 0..steps {
        stimulus(step, &mut values, &mut floating, &out);
        for (i, p) in pins.iter().enumerate().filter(|(_, p)| p.is_input()) {
            let all = if p.width == 64 { !0 } else { (1u64 << p.width) - 1 };
            floating[i] &= all;
            values[i] &= all & !floating[i];
            host.set_input(i, Value::from_planes_u64(p.width, values[i], floating[i]));
        }
        let now = step as dls_core::Time * step_time;
        let woken = wake.is_some_and(|t| t <= now);
        if woken {
            wake = None;
            host.set_wakeup();
        }
        for (pin, v) in host.evaluate(four, now, step == 0) {
            driven[*pin as usize] = Some(v.clone());
        }
        for t in host.wakes() {
            wake = Some(wake.map_or(t, |w: dls_core::Time| w.min(t)));
        }
        let level: u64 = (0..n as u32)
            .filter(|pin| clocks >> pin & 1 == 1)
            .fold(0, |m, pin| m | (values[pin as usize] & 1) << pin);
        let rose = level & !seen;
        seen = level;
        let mut io = BitIo::new(now, woken, &values, &floating, &mut out).with_rose(rose);
        if step == 0 {
            two.init_bits(&mut io);
        } else {
            two.eval_bits(&mut io);
        }
        for (pin, v) in driven.iter().enumerate().filter_map(|(pin, v)| Some((pin, v.as_ref()?))) {
            let (bits, enabled) = out[pin];
            for bit in 0..v.width() {
                let got = (bits >> bit & 1, enabled >> bit & 1);
                let what = || format!("{} pin {} bit {bit} step {step}", two.type_name(), pins[pin].name);
                match v.get(bit) {
                    Logic::Z => assert_eq!(got.1, 0, "{}", what()),
                    Logic::X => continue,
                    level => assert_eq!(got, ((level == Logic::One) as u64, 1), "{}", what()),
                }
                compared += 1;
            }
        }
    }
    compared
}

/// A part that has `before` done to it each time it is evaluated.
struct Prepared<T> {
    part: T,
    before: fn(&mut T),
}

impl<T: Component> Component for Prepared<T> {
    fn type_name(&self) -> &'static str {
        self.part.type_name()
    }

    fn pins(&self) -> Vec<PinSpec> {
        self.part.pins()
    }

    fn default_delay(&self) -> Delay {
        self.part.default_delay()
    }

    fn is_sequential(&self) -> bool {
        self.part.is_sequential()
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        (self.before)(&mut self.part);
        self.part.evaluate(ctx);
    }
}

/// Checks that `part` drives the same levels at the same times as a copy
/// of it that has `before` done to it each time it is evaluated. Their
/// inputs, also those of pins that go both ways, change at random, now and
/// then to unknown or floating levels: mostly the wide ones, as `controls`
/// change one time in four. The changes are from a nanosecond to some
/// hundred microseconds apart.
pub fn alike<T: Component + Clone + 'static>(part: T, before: fn(&mut T), controls: &[&str]) {
    let specs = part.pins();
    let mut c = Circuit::new("alike");
    let copy = Prepared { part: part.clone(), before };
    for (of, part) in [("a", Box::new(part) as Box<dyn Component>), ("b", Box::new(copy))] {
        let mut conns = Vec::new();
        for spec in &specs {
            let net = c.add_net(format!("{of}_{}", spec.name), spec.width).unwrap();
            if spec.is_input() {
                let input = Box::new(Input::new(Value::zero(spec.width)));
                c.add_part(format!("{of}_{}_in", spec.name), input, &[("out", net)]).unwrap();
            }
            conns.push((spec.name.to_string(), net));
        }
        let conns: Vec<(&str, NetId)> = conns.iter().map(|(n, id)| (n.as_str(), *id)).collect();
        c.add_part(of, part, &conns).unwrap();
    }
    let mut sim = Simulator::new(c);
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut random = move |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 20) % n
    };
    let inputs: Vec<&PinSpec> = specs.iter().filter(|s| s.is_input()).collect();
    let mut let_go = 0;
    for step in 0..20_000 {
        for spec in &inputs {
            if random(if controls.contains(&spec.name.as_ref()) { 4 } else { 2 }) != 0 {
                continue;
            }
            let value = match random(12) {
                0 => Value::x(spec.width),
                1 | 2 => Value::z(spec.width),
                _ => Value::from_u64(spec.width, random(1 << spec.width)),
            };
            for of in ["a", "b"] {
                let input = sim.part(&format!("{of}_{}_in", spec.name)).unwrap();
                sim.set_input(input, value.clone()).unwrap();
            }
        }
        let time = match random(50) {
            0 => random(400) * US,
            1..10 => random(1000) * NS,
            _ => (1 + random(30)) * NS,
        };
        sim.run_for(time, &mut NullObserver).unwrap();
        for spec in specs.iter().filter(|s| s.is_output()) {
            let [a, b] = ["a", "b"].map(|of| sim.value(sim.net(&format!("{of}_{}", spec.name)).unwrap()));
            assert_eq!(a, b, "{} at step {step}", spec.name);
            let_go += (a.get(0) == Logic::Z) as u32;
        }
    }
    assert!(let_go > 100, "it was hardly ever off: {let_go}");
}
