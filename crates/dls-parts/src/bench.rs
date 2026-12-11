//! A test bench for single parts: every input pin is driven by its own
//! input part, every output can be read by pin name.

use std::collections::HashMap;

use dls_core::{Circuit, Component, NetId, NullObserver, PartId, Simulator, US, Value};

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
