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
    /// For each pass pin, the first of the two drivers that stand for
    /// everything else on its net, strong then weak; `NONE` for others.
    outside: Vec<u32>,
    captured: Vec<(u32, Value)>,
    /// Drives of the last evaluation, as (pin, value).
    drives: Vec<(u32, Value)>,
    /// The delay each of `drives` asked for, `None` for the part's own.
    delays: Vec<Option<Time>>,
    /// Whether each of `drives` is on the weak driver of a pass pin.
    weak: Vec<bool>,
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
        let mut outside = Vec::new();
        for (i, pin) in pins.iter().enumerate() {
            let first = net_drivers.len() as u32;
            let at = drivers.len() as u32;
            let mut add = |strength, pass, initial: Value| {
                net_drivers.push(drivers.len() as u32);
                driver_pins.push(i as u32);
                drivers.push(Driver {
                    net: i as u32,
                    lo: 0,
                    strength,
                    value: initial.clone(),
                    scheduled: initial,
                    generation: 0,
                    pass,
                    tally: NONE,
                });
            };
            if pin.dir == PinDir::Pass {
                pin_drivers.push(at);
                add(Strength::Strong, false, Value::z(pin.width));
                add(Strength::Weak, true, Value::z(pin.width));
                // The rest of the net: see `set_others`.
                outside.push(at + 2);
                add(Strength::Strong, false, Value::z(pin.width));
                add(Strength::Weak, false, Value::z(pin.width));
            } else if pin.is_output() {
                pin_drivers.push(at);
                add(pin.strength, false, Value::x(pin.width));
                outside.push(NONE);
            } else {
                pin_drivers.push(NONE);
                outside.push(NONE);
            }
            nets.push(NetState {
                tally: NONE,
                value: Value::z(pin.width),
                drivers: (first, net_drivers.len() as u32),
                readers: (0, 0),
                clock: false,
                words: false,
                passes: (0, 0),
                source: (0, 0),
                derived: (0, 0),
                lazy_derived: 0,
                wired_by: NONE,
                has_weak: pin.strength == Strength::Weak,
                dirty: false,
                lazy: false,
                stale: false,
                watched: false,
                in_contention: false,
                contention: NONE,
                epoch: 0,
                changes: 0,
            });
        }
        PartHost {
            sched: Scheduler {
                now: 0,
                queue: TimeQueue::default(),
                drivers,
                runs: Vec::new(),
                touched: Vec::new(),
                clocks: Vec::new(),
                tallies: Vec::new(),
                words: Default::default(),
                rings: Default::default(),
            },
            nets,
            net_drivers,
            pin_nets: (0..pins.len() as u32).collect(),
            pin_drivers,
            driver_pins,
            outside,
            captured: Vec::new(),
            drives: Vec::new(),
            delays: Vec::new(),
            weak: Vec::new(),
            wake: false,
        }
    }

    /// Sets what the part reads on pin `pin`.
    #[inline]
    pub fn set_input(&mut self, pin: usize, value: Value) {
        self.nets[pin].value = value;
    }

    /// Sets what everything but the part drives onto the net of pass pin
    /// `pin`, strong and weak, as [`EvalContext::others`] gives it to the
    /// part: `Z` until set.
    pub fn set_others(&mut self, pin: usize, strong: Value, weak: Value) {
        let at = self.outside[pin] as usize;
        assert_ne!(at, NONE as usize, "pin {pin} is not a pass pin");
        self.sched.drivers[at].value = strong;
        self.sched.drivers[at + 1].value = weak;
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
    /// what it drove, as (pin, value), with any requested delay ignored. A
    /// pass pin has two drivers, so it may be driven twice: see
    /// [`PartHost::weak`].
    pub fn evaluate(&mut self, part: &mut dyn Component, now: Time, init: bool) -> &[(u32, Value)] {
        self.sched.now = now;
        let mut out = std::mem::take(&mut self.captured);
        out.clear();
        self.delays.clear();
        {
            let mut ctx = EvalContext {
                sched: &mut self.sched,
                nets: &self.nets,
                net_drivers: &self.net_drivers,
                pin_nets: &self.pin_nets,
                pin_drivers: &self.pin_drivers,
                // A host keeps no history of its nets, so a part it
                // evaluates must take all of them as changed.
                stamp: 0,
                delay: Delay::ZERO,
                part: 0,
                held: [super::NONE; 2],
                settled: 0,
                wake: std::mem::take(&mut self.wake),
                capture: Some(&mut out),
                capture_delays: Some(&mut self.delays),
                hosted: true,
            };
            if init {
                part.init(&mut ctx);
            } else {
                part.evaluate(&mut ctx);
            }
        }
        self.drives.clear();
        self.weak.clear();
        for (driver, value) in out.drain(..) {
            self.weak.push(self.sched.drivers[driver as usize].pass);
            self.sched.drivers[driver as usize].value = value.clone();
            self.drives.push((self.driver_pins[driver as usize], value));
        }
        self.captured = out;
        &self.drives
    }

    /// The delay each drive of the last evaluation asked for, in the
    /// order [`PartHost::evaluate`] gave them: `None` for the part's own
    /// delay ([`crate::EvalContext::drive`]).
    pub fn delays(&self) -> &[Option<Time>] {
        &self.delays
    }

    /// For each drive of the last evaluation, in the order
    /// [`PartHost::evaluate`] gave them: whether it is on the weak driver
    /// of a pass pin ([`crate::EvalContext::drive_pass`] drives the
    /// strong one, then the weak one).
    pub fn weak(&self) -> &[bool] {
        &self.weak
    }

    /// Takes every wake-up the part has asked for, earliest first.
    pub fn wakes(&mut self) -> Vec<Time> {
        let mut all = Vec::new();
        while let Some((time, slot)) = self.sched.queue.pop_slot() {
            let events = self.sched.queue.slot(slot);
            all.extend(events.iter().filter(|e| matches!(e, EventKind::Wake { .. })).map(|_| time));
            self.sched.queue.free_slot(slot);
        }
        all
    }

    /// Takes the earliest wake-up the part has asked for, if any.
    pub fn next_wake(&mut self) -> Option<Time> {
        let mut first = None;
        while let Some((time, slot)) = self.sched.queue.pop_slot() {
            if self.sched.queue.slot(slot).iter().any(|e| matches!(e, EventKind::Wake { .. })) {
                first = Some(first.map_or(time, |t: Time| t.min(time)));
            }
            self.sched.queue.free_slot(slot);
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
        assert_eq!(host.delays(), [None]);
        assert_eq!(host.next_wake(), Some(15));
        assert_eq!(host.next_wake(), None);
    }

    /// Drives its input to its output after 7, and asks to be woken in
    /// 3 and in 9.
    struct Echo;

    impl Component for Echo {
        fn type_name(&self) -> &'static str {
            "echo"
        }
        fn pins(&self) -> Vec<PinSpec> {
            vec![PinSpec::input("a", 4), PinSpec::output("y", 4)]
        }
        fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
            ctx.drive_after(1, ctx.input(0).clone(), 7);
            ctx.wake_after(9);
            ctx.wake_after(3);
        }
    }

    /// A contact: passes what is on each side to the other.
    struct Link;

    impl Component for Link {
        fn type_name(&self) -> &'static str {
            "link"
        }
        fn pins(&self) -> Vec<PinSpec> {
            vec![PinSpec::pass("a", 2), PinSpec::pass("b", 2)]
        }
        fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
            let (a_strong, a_weak) = ctx.others(0);
            let (b_strong, b_weak) = ctx.others(1);
            ctx.drive_pass(1, a_strong, a_weak, 4);
            ctx.drive_pass(0, b_strong, b_weak, 4);
        }
    }

    #[test]
    fn a_hosted_part_with_pass_pins_is_told_what_the_rest_of_its_nets_drive() {
        let mut part = Link;
        let mut host = PartHost::new(&part.pins());
        let z = Value::z(2);
        // Nothing but the part on either net.
        assert_eq!(
            host.evaluate(&mut part, 0, false),
            [(1, z.clone()), (1, z.clone()), (0, z.clone()), (0, z.clone())]
        );
        assert_eq!(host.weak(), [false, true, false, true]);
        assert_eq!(host.delays(), [Some(4); 4]);
        // A strong 2 on a, and a pull-up on b: what the part itself
        // drives on a net is not among its others.
        host.set_others(0, Value::from_u64(2, 2), z.clone());
        host.set_others(1, z.clone(), Value::from_u64(2, 3));
        for _ in 0..2 {
            assert_eq!(
                host.evaluate(&mut part, 10, false),
                [(1, Value::from_u64(2, 2)), (1, z.clone()), (0, z.clone()), (0, Value::from_u64(2, 3))]
            );
        }
    }

    #[test]
    fn a_hosted_part_gives_the_delays_it_asked_for_and_every_wake_up() {
        let mut part = Echo;
        let mut host = PartHost::new(&part.pins());
        host.set_input(0, Value::from_u64(4, 5));
        assert_eq!(host.evaluate(&mut part, 100, false), [(1, Value::from_u64(4, 5))]);
        assert_eq!(host.delays(), [Some(7)]);
        assert_eq!(host.wakes(), [103, 109]);
        assert_eq!(host.wakes(), []);
    }
}
