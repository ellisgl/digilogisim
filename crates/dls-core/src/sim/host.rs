//! One part run on its own, outside a [`Simulator`](super::Simulator):
//! for engines that keep their nets another way, such as compiled
//! simulation, to run a part they have no code of their own for.
//!
//! The engine sets the part's inputs, evaluates it at a time, and reads
//! back what it drove and when it asked to be woken. Drives take effect
//! at once: delays are the engine's business.

use super::{Driver, EvalContext, EventKind, NONE, NetState, Scheduler};
use crate::component::{Component, Delay, PinDir, PinSpec, Strength};
use crate::queue::TimeQueue;
use crate::time::Time;
use crate::value::Value;

/// A part's surroundings: a net for each pin.
pub struct PartHost {
    sched: Scheduler,
    nets: Vec<NetState>,
    net_drivers: Vec<u32>,
    pin_nets: Vec<u32>,
    pin_drivers: Vec<u32>,
    /// The pin of each driver.
    driver_pins: Vec<u32>,
    captured: Vec<(u32, Value)>,
    /// Drives of the last evaluation, as (pin, value).
    drives: Vec<(u32, Value)>,
    wake: bool,
}

impl PartHost {
    /// Surroundings for a part with `pins`, every net `Z`.
    pub fn new(pins: &[PinSpec]) -> PartHost {
        let mut drivers = Vec::new();
        let mut nets = Vec::new();
        let mut net_drivers = Vec::new();
        let mut pin_drivers = Vec::new();
        let mut driver_pins = Vec::new();
        for (i, pin) in pins.iter().enumerate() {
            let first = net_drivers.len() as u32;
            let at = drivers.len() as u32;
            let mut add = |strength, pass, initial: Value| {
                net_drivers.push(drivers.len() as u32);
                driver_pins.push(i as u32);
                drivers.push(Driver {
                    net: i as u32,
                    strength,
                    value: initial.clone(),
                    scheduled: initial,
                    generation: 0,
                    pass,
                });
            };
            if pin.dir == PinDir::Pass {
                pin_drivers.push(at);
                add(Strength::Strong, false, Value::z(pin.width));
                add(Strength::Weak, true, Value::z(pin.width));
            } else if pin.is_output() {
                pin_drivers.push(at);
                add(pin.strength, false, Value::x(pin.width));
            } else {
                pin_drivers.push(NONE);
            }
            nets.push(NetState {
                value: Value::z(pin.width),
                drivers: (first, net_drivers.len() as u32),
                readers: (0, 0),
                passes: (0, 0),
                source: (0, 0),
                derived: (0, 0),
                wired_by: NONE,
                has_weak: pin.strength == Strength::Weak,
                dirty: false,
                watched: false,
                in_contention: false,
                contention_start: 0,
                contention: NONE,
                epoch: 0,
                changes: 0,
            });
        }
        PartHost {
            sched: Scheduler { now: 0, queue: TimeQueue::default(), drivers },
            nets,
            net_drivers,
            pin_nets: (0..pins.len() as u32).collect(),
            pin_drivers,
            driver_pins,
            captured: Vec::new(),
            drives: Vec::new(),
            wake: false,
        }
    }

    /// Sets what the part reads on pin `pin`.
    pub fn set_input(&mut self, pin: usize, value: Value) {
        self.nets[pin].value = value;
    }

    /// What the part reads on pin `pin`.
    pub fn input(&self, pin: usize) -> &Value {
        &self.nets[pin].value
    }

    /// Makes the next evaluation a wake-up the part asked for.
    pub fn set_wakeup(&mut self) {
        self.wake = true;
    }

    /// Evaluates `part` at time `now` (initializes it if `init`). Returns
    /// what it drove, as (pin, value), with any requested delay ignored.
    pub fn evaluate(&mut self, part: &mut dyn Component, now: Time, init: bool) -> &[(u32, Value)] {
        self.sched.now = now;
        let mut out = std::mem::take(&mut self.captured);
        out.clear();
        {
            let mut ctx = EvalContext {
                sched: &mut self.sched,
                nets: &self.nets,
                net_drivers: &self.net_drivers,
                pin_nets: &self.pin_nets,
                pin_drivers: &self.pin_drivers,
                delay: Delay::ZERO,
                part: 0,
                wake: std::mem::take(&mut self.wake),
                capture: Some(&mut out),
                hosted: true,
            };
            if init {
                part.init(&mut ctx);
            } else {
                part.evaluate(&mut ctx);
            }
        }
        self.drives.clear();
        for (driver, value) in out.drain(..) {
            self.sched.drivers[driver as usize].value = value.clone();
            self.drives.push((self.driver_pins[driver as usize], value));
        }
        self.captured = out;
        &self.drives
    }

    /// Takes the earliest wake-up the part has asked for, if any.
    pub fn next_wake(&mut self) -> Option<Time> {
        let mut first = None;
        while let Some((time, bucket)) = self.sched.queue.pop_bucket() {
            if bucket.iter().any(|e| matches!(e, EventKind::Wake { .. })) {
                first = Some(first.map_or(time, |t: Time| t.min(time)));
            }
            self.sched.queue.recycle(bucket);
        }
        first
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EvalContext, Logic};

    /// Drives the inverse of its input, and asks to be woken in 5.
    struct Inv;

    impl Component for Inv {
        fn type_name(&self) -> &'static str {
            "inv"
        }
        fn pins(&self) -> Vec<PinSpec> {
            vec![PinSpec::input("a", 1), PinSpec::output("y", 1)]
        }
        fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
            let a = ctx.input(0).get(0);
            ctx.drive(1, Value::bit(if a == Logic::One { Logic::Zero } else { Logic::One }));
            ctx.wake_after(5);
        }
    }

    #[test]
    fn a_hosted_part_reads_drives_and_asks_to_wake() {
        let mut part = Inv;
        let mut host = PartHost::new(&part.pins());
        host.set_input(0, Value::bit(Logic::One));
        assert_eq!(host.evaluate(&mut part, 10, false), [(1, Value::bit(Logic::Zero))]);
        assert_eq!(host.next_wake(), Some(15));
        assert_eq!(host.next_wake(), None);
    }
}
