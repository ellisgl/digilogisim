//! A bench for chips on a processor's bus: every input pin set at will, and
//! the simulation's code and the two-state code run side by side.

use std::collections::BTreeSet;

use dls_core::sim::host::PartHost;
use dls_core::{BitIo, Component, Logic, NS, PinSpec, Time, Value};

/// How far apart the steps are.
pub(crate) const STEP: Time = 100 * NS;

pub(crate) struct Rig {
    four: Box<dyn Component>,
    two: Box<dyn Component>,
    host: PartHost,
    pins: Vec<PinSpec>,
    values: Vec<u64>,
    floating: Vec<u64>,
    /// What each pin drives: its bits, and which are driven.
    out: Vec<(u64, u64)>,
    seen: u64,
    now: Time,
    /// When the part wants to be woken.
    wakes: BTreeSet<Time>,
    steps: u64,
}

fn all(width: u32) -> u64 {
    !0 >> (64 - width)
}

impl Rig {
    /// The part with every pin open.
    pub(crate) fn new(make: impl Fn() -> Box<dyn Component>) -> Rig {
        let four = make();
        let pins = four.pins();
        let n = pins.len();
        let mut rig = Rig {
            host: PartHost::new(&pins),
            floating: pins.iter().map(|p| all(p.width)).collect(),
            values: vec![0; n],
            out: vec![(0, 0); n],
            two: make(),
            four,
            pins,
            seen: 0,
            now: 0,
            wakes: BTreeSet::new(),
            steps: 0,
        };
        rig.step(false);
        rig
    }

    fn pin(&self, name: &str) -> usize {
        self.pins.iter().position(|p| p.name == name).unwrap_or_else(|| panic!("no pin {name}"))
    }

    /// Runs both codes on the pins as they are, and compares them.
    fn step(&mut self, woken: bool) {
        for (i, p) in self.pins.iter().enumerate().filter(|(_, p)| p.is_input()) {
            // What the part itself drives, it reads, where nothing else does.
            let (own, on) = if p.is_output() { self.out[i] } else { (0, 0) };
            let (own, on) = (own & on & self.floating[i], on & self.floating[i]);
            let (value, floating) = (self.values[i] & !self.floating[i] | own, self.floating[i] & !on);
            self.host.set_input(i, Value::from_planes_u64(p.width, value, floating));
        }
        let now = self.now;
        if woken {
            self.host.set_wakeup();
        }
        let mut driven: Vec<(usize, Value)> = Vec::new();
        for (pin, v) in self.host.evaluate(self.four.as_mut(), now, self.steps == 0) {
            driven.push((*pin as usize, v.clone()));
        }
        let wake = self.host.wakes().first().copied();
        let (mut values, mut floating) = (self.values.clone(), self.floating.clone());
        for i in (0..self.pins.len()).filter(|&i| self.pins[i].is_input() && self.pins[i].is_output()) {
            let on = self.out[i].1 & floating[i];
            values[i] = values[i] & !floating[i] | self.out[i].0 & on;
            floating[i] &= !on;
        }
        let clocks = self.two.rising_clocks();
        let level = (0..self.pins.len()).fold(0, |m, i| m | (values[i] & !floating[i] & 1) << i) & clocks;
        let rose = level & !std::mem::replace(&mut self.seen, level);
        let mut out = self.out.clone();
        let mut io = BitIo::new(now, woken, &values, &floating, &mut out).with_rose(rose);
        if self.steps == 0 {
            self.two.init_bits(&mut io);
        } else {
            self.two.eval_bits(&mut io);
        }
        assert_eq!(io.wake_at(), wake, "wake-ups at step {}", self.steps);
        self.wakes.extend(wake);
        for (pin, v) in driven {
            let mut now = (0, 0);
            for bit in 0..v.width() {
                match v.get(bit) {
                    Logic::Z => {}
                    Logic::X => panic!("{}: an unknown output", self.pins[pin].name),
                    level => now = (now.0 | ((level == Logic::One) as u64) << bit, now.1 | 1 << bit),
                }
            }
            self.out[pin] = now;
        }
        for (i, p) in self.pins.iter().enumerate().filter(|(_, p)| p.is_output()) {
            let shown = |(value, on): (u64, u64)| (value & on, on);
            assert_eq!(shown(out[i]), shown(self.out[i]), "{} at step {}", p.name, self.steps);
        }
        self.steps += 1;
    }

    /// Lets time go by, and wakes the part when it wants that.
    pub(crate) fn wait(&mut self, time: Time) {
        let end = self.now + time;
        while let Some(&at) = self.wakes.first().filter(|&&at| at <= end) {
            self.wakes.remove(&at);
            self.now = at;
            self.step(true);
        }
        self.now = end;
    }

    /// How often an output changes in that time.
    pub(crate) fn changes(&mut self, name: &str, time: Time) -> usize {
        let end = self.now + time;
        let mut changes = 0;
        let mut was = self.get(name);
        while let Some(&at) = self.wakes.first().filter(|&&at| at <= end) {
            self.wait(at - self.now);
            changes += (std::mem::replace(&mut was, self.get(name)) != self.get(name)) as usize;
        }
        self.wait(end - self.now);
        changes
    }

    /// Sets a pin, and runs until its own outputs change nothing more.
    pub(crate) fn set(&mut self, name: &str, value: u64) -> &mut Rig {
        let i = self.pin(name);
        (self.values[i], self.floating[i]) = (value, 0);
        self.settle()
    }

    /// Lets go of a pin.
    pub(crate) fn float(&mut self, name: &str) -> &mut Rig {
        let i = self.pin(name);
        self.floating[i] = all(self.pins[i].width);
        self.settle()
    }

    fn settle(&mut self) -> &mut Rig {
        for _ in 0..4 {
            let before = self.out.clone();
            self.wait(STEP);
            self.step(false);
            if before == self.out {
                break;
            }
        }
        self
    }

    /// The part, as the simulation's code left it.
    pub(crate) fn part<T: 'static>(&self) -> &T {
        self.four.as_any().and_then(|p| p.downcast_ref()).expect("a part of that type")
    }

    /// What a pin drives, if it drives all its bits.
    pub(crate) fn get(&self, name: &str) -> Option<u64> {
        let i = self.pin(name);
        (self.out[i].1 == all(self.pins[i].width)).then_some(self.out[i].0)
    }

    /// The same for one bit of a pin.
    pub(crate) fn bit(&self, name: &str, bit: u32) -> Option<u64> {
        let (value, on) = self.out[self.pin(name)];
        (on >> bit & 1 == 1).then_some(value >> bit & 1)
    }

    /// `steps` steps of inputs at random, one or two pins at a time. The
    /// pins in `seldom` are 1 only once in 2 to this, and with 0 stay open.
    pub(crate) fn random(&mut self, seed: u64, steps: usize, seldom: &[(&str, u32)]) {
        let mut state = seed | 1;
        let mut random = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let inputs: Vec<usize> = (0..self.pins.len())
            .filter(|&i| self.pins[i].is_input() && !seldom.contains(&(&self.pins[i].name, 0)))
            .collect();
        for _ in 0..steps {
            for _ in 0..1 + random() % 2 {
                let i = inputs[(random() >> 8) as usize % inputs.len()];
                let often = seldom.iter().find(|(name, _)| self.pins[i].name == *name).map(|s| s.1);
                self.values[i] = match often {
                    Some(often) => (random() >> 16 & all(often) == 0) as u64,
                    None => random() >> 16 & all(self.pins[i].width),
                };
                self.floating[i] = if random() % 4 == 0 { random() & all(self.pins[i].width) } else { 0 };
            }
            self.wait(STEP);
            self.step(false);
        }
    }
}
