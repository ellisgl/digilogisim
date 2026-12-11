//! Running one part on its own, outside a [`Simulator`]: for compiled
//! circuits, which compute the gates themselves and call the library's
//! parts through a harness.
//!
//! Each pin of the part has a private net. The caller sets what each net
//! carries, evaluates the part, and takes back what it drove and when,
//! exactly as the part would in a circuit: its delays and wake-ups keep
//! their times.

use super::*;
use crate::component::PinSpec;

/// What a part did, due at the time [`Harness::take`] returns.
#[derive(Clone, Debug, PartialEq)]
pub enum HarnessEvent {
    /// Pin `pin` now drives `value` (on its weak driver, for a pass pin's
    /// weak twin).
    Drive { pin: usize, value: Value, weak: bool },
    /// The part asked to be woken: call [`Harness::evaluate`] with `wake`.
    Wake,
}

/// One part, run on its own.
pub struct Harness {
    component: Box<dyn Component>,
    pins: Vec<PinSpec>,
    nets: Vec<NetState>,
    net_drivers: Vec<u32>,
    pin_nets: Vec<u32>,
    pin_drivers: Vec<u32>,
    /// The pin each driver belongs to.
    driver_pins: Vec<u32>,
    sched: Scheduler,
    delay: Delay,
    bucket: Vec<EventKind>,
}

impl Harness {
    /// A harness for `component`, with its default delay. Every pin's net
    /// starts at `Z`.
    pub fn new(component: Box<dyn Component>) -> Harness {
        let pins = component.pins();
        let delay = component.default_delay();
        let mut drivers = Vec::new();
        let mut driver_pins = Vec::new();
        let mut pin_drivers = Vec::new();
        let mut nets = Vec::with_capacity(pins.len());
        for (i, pin) in pins.iter().enumerate() {
            let start = drivers.len() as u32;
            let mut add = |strength, value: Value, pass| {
                drivers.push(Driver {
                    net: i as u32,
                    strength,
                    scheduled: value.clone(),
                    value,
                    generation: 0,
                    pass,
                });
                driver_pins.push(i as u32);
            };
            if pin.dir == PinDir::Pass {
                pin_drivers.push(start);
                add(Strength::Strong, Value::z(pin.width), false);
                add(Strength::Weak, Value::z(pin.width), true);
            } else if pin.is_output() {
                pin_drivers.push(start);
                let initial = match pin.strength {
                    Strength::Strong => Value::x(pin.width),
                    Strength::Weak => Value::z(pin.width),
                };
                add(pin.strength, initial, false);
            } else {
                pin_drivers.push(NONE);
            }
            nets.push(NetState {
                value: Value::z(pin.width),
                drivers: (start, drivers.len() as u32),
                readers: (0, 0),
                passes: (0, 0),
                source: (0, 0),
                derived: (0, 0),
                wired_by: NONE,
                has_weak: false,
                dirty: false,
                watched: false,
                in_contention: false,
                contention_start: 0,
                contention: NONE,
                epoch: 0,
                changes: 0,
            });
        }
        let net_drivers = (0..drivers.len() as u32).collect();
        Harness {
            component,
            pin_nets: (0..pins.len() as u32).collect(),
            pins,
            nets,
            net_drivers,
            pin_drivers,
            driver_pins,
            sched: Scheduler { now: 0, queue: TimeQueue::default(), drivers },
            delay,
            bucket: Vec::new(),
        }
    }

    /// Uses `delay` in place of the part's default delay.
    pub fn with_delay(mut self, delay: Delay) -> Harness {
        self.delay = delay;
        self
    }

    pub fn pins(&self) -> &[PinSpec] {
        &self.pins
    }

    pub fn component(&self) -> &dyn Component {
        self.component.as_ref()
    }

    pub fn component_mut(&mut self) -> &mut dyn Component {
        self.component.as_mut()
    }

    /// What pin `pin`'s net carries.
    pub fn net(&self, pin: usize) -> &Value {
        &self.nets[pin].value
    }

    /// Sets what pin `pin`'s net carries: for a pin the part drives too,
    /// the net's resolved value, its own drive included.
    pub fn set(&mut self, pin: usize, value: Value) {
        assert_eq!(value.width(), self.pins[pin].width, "pin {pin} is {} bit(s)", self.pins[pin].width);
        self.nets[pin].value = value;
    }

    /// What pin `pin` drives now (its strong driver, for a pass pin), or
    /// `None` if the part does not drive it.
    pub fn driven(&self, pin: usize) -> Option<&Value> {
        let d = self.pin_drivers[pin];
        (d != NONE).then(|| &self.sched.drivers[d as usize].value)
    }

    /// Initializes the part at time `now`.
    pub fn init(&mut self, now: Time) {
        self.call(now, false, true);
    }

    /// Evaluates the part at time `now`; `wake` if it is answering a
    /// [`HarnessEvent::Wake`].
    pub fn evaluate(&mut self, now: Time, wake: bool) {
        self.call(now, wake, false);
    }

    fn call(&mut self, now: Time, wake: bool, init: bool) {
        self.sched.now = now;
        let mut ctx = EvalContext {
            sched: &mut self.sched,
            nets: &self.nets,
            net_drivers: &self.net_drivers,
            pin_nets: &self.pin_nets,
            pin_drivers: &self.pin_drivers,
            delay: self.delay,
            part: 0,
            wake,
        };
        if init {
            self.component.init(&mut ctx);
        } else {
            self.component.evaluate(&mut ctx);
        }
    }

    /// When the part's next drive or wake-up is due.
    pub fn next_time(&self) -> Option<Time> {
        self.sched.queue.peek_time()
    }

    /// Takes everything due at the next time into `out`, in order, and
    /// returns that time. Drives that change nothing are left out.
    pub fn take(&mut self, out: &mut Vec<HarnessEvent>) -> Option<Time> {
        let (time, mut bucket) = self.sched.queue.pop_bucket()?;
        self.sched.now = time;
        for ev in bucket.drain(..) {
            match ev {
                EventKind::Drive { driver, generation, value } => {
                    let d = &mut self.sched.drivers[driver as usize];
                    if d.generation != generation || d.value == value {
                        continue;
                    }
                    d.value = value.clone();
                    let weak = d.pass;
                    out.push(HarnessEvent::Drive {
                        pin: self.driver_pins[driver as usize] as usize,
                        value,
                        weak,
                    });
                }
                EventKind::Wake { .. } => out.push(HarnessEvent::Wake),
                EventKind::External { .. } => {}
            }
        }
        self.sched.queue.recycle(std::mem::replace(&mut self.bucket, bucket));
        Some(time)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NS;

    /// Inverts `a` onto `y` after 5 ns, and counts wake-ups every 10 ns
    /// once `a` is high.
    struct Inverter {
        ticks: u32,
    }

    impl Component for Inverter {
        fn type_name(&self) -> &'static str {
            "inverter"
        }

        fn pins(&self) -> Vec<PinSpec> {
            vec![PinSpec::input("a", 1), PinSpec::output("y", 1)]
        }

        fn default_delay(&self) -> Delay {
            Delay::uniform(5 * NS)
        }

        fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
            if ctx.is_wakeup() {
                self.ticks += 1;
            } else if ctx.input(0).get(0) == crate::Logic::One {
                ctx.wake_after(10 * NS);
            }
            let y = ctx.input(0).not();
            ctx.drive(1, y);
        }
    }

    #[test]
    fn a_part_drives_and_wakes_at_its_own_times() {
        let mut h = Harness::new(Box::new(Inverter { ticks: 0 }));
        h.set(0, Value::from_u64(1, 0));
        h.init(0);
        let mut out = Vec::new();
        assert_eq!(h.take(&mut out), Some(5 * NS));
        assert_eq!(out, [HarnessEvent::Drive { pin: 1, value: Value::from_u64(1, 1), weak: false }]);
        assert_eq!(h.driven(1), Some(&Value::from_u64(1, 1)));

        h.set(0, Value::from_u64(1, 1));
        h.evaluate(20 * NS, false);
        out.clear();
        assert_eq!(h.take(&mut out), Some(25 * NS));
        assert_eq!(out, [HarnessEvent::Drive { pin: 1, value: Value::from_u64(1, 0), weak: false }]);
        out.clear();
        assert_eq!(h.take(&mut out), Some(30 * NS));
        assert_eq!(out, [HarnessEvent::Wake]);
        h.evaluate(30 * NS, true);
        out.clear();
        assert_eq!(h.take(&mut out), None, "driving the same value again is no event");
        assert!(out.is_empty());
    }
}
