//! Starting where the simulator does. A circuit's start is decided by which
//! part is quicker, and by what is not known yet: which way a latch falls,
//! and whether a memory is written before its inputs have settled. So a copy
//! of the circuit settles in the simulator first, and the kernel takes over
//! what the parts then hold and drive.

use dls_core::sim::PartStanding;
use dls_core::{NullObserver, SimConfig, Simulator, Standing, US};

use super::*;

/// The most times at which something may change before the circuit settles:
/// one that is not settled then oscillates, or as good as.
const TIMES: usize = 20_000;

/// How long after it first settles a circuit is run on for what is still not
/// known, as a part that woke by itself may yet have it known.
const WAIT: Time = 10 * US;

/// Runs a copy of `netlist` in the simulator until it has settled, and all of
/// it is known, if it comes to that soon. `None` if it does not settle before
/// its first clock edge, or cannot be copied.
pub(super) fn standing(netlist: &Netlist) -> Option<Standing> {
    let mut end = Time::MAX;
    for part in &netlist.parts {
        if let Some(clock) = part.component.as_any().and_then(|a| a.downcast_ref::<dls_parts::Clock>()) {
            end = end.min(clock.timing().2);
        }
    }
    let simulator = || {
        // Each pin has a driver of its own then.
        let config = SimConfig { word_pins: false, ..SimConfig::default() };
        Some(Simulator::with_config(netlist.copy()?.build().ok()?, config))
    };
    let mut sim = simulator()?;
    // When it had last settled.
    let mut settled = None;
    for _ in 0..TIMES {
        let next = sim.next_event_time();
        if sim.is_settled() && next != Some(sim.now()) {
            if settled.is_none() {
                end = end.min(sim.now().saturating_add(WAIT));
            }
            settled = Some(sim.now());
            if sim.nets().all(|net| is_known(sim.value(net))) {
                break;
            }
        }
        if next.is_none_or(|next| next >= end) {
            break;
        }
        sim.step(&mut NullObserver).ok()?;
    }
    if settled? != sim.now() {
        // It has gone on to change again.
        sim = simulator()?;
        sim.run_until(settled?, &mut NullObserver).ok()?;
    }
    Some(sim.into_standing())
}

/// True if no bit of `value` is `X`.
fn is_known(value: &Value) -> bool {
    value.to_planes_u64().is_some_and(|(ones, unknown)| ones & unknown == 0)
}

impl Host {
    /// Has the parts stand as they did in the simulator, with `drives` for
    /// what they drove; but for those that drove something not known, which
    /// stay as they are here. What a memory holds is taken over either way.
    /// Gives which parts need not be computed: a part does not look at an
    /// input it only samples until another one wakes it.
    pub(super) fn take_over(&mut self, standing: Standing, drives: &mut Vec<Drive>) -> Vec<bool> {
        self.now = standing.now;
        let mut taken = vec![false; standing.parts.len()];
        let mut done = vec![false; self.parts.len()];
        let mut parts: Vec<Option<PartStanding>> = standing.parts.into_iter().map(Some).collect();
        for p in 0..self.parts.len() {
            // Of the parts that are the sections of a chip, the last one has
            // the chip itself.
            let origin = self.parts[p].origin;
            let last = self.parts.get(p + 1).is_none_or(|next| next.origin != origin);
            let Some(part) = &parts[origin] else { continue };
            // A memory is taken over whatever it drives.
            let memory = part.component.as_any().is_some_and(dls_parts::storage::is_memory);
            let known = self.take_drives(p, part, memory, drives);
            let take = known || memory;
            taken[origin] |= take;
            done[p] = known && !part.unsure;
            if let Some(chip) = part.component.as_any().and_then(|a| a.downcast_ref::<DipChip>())
                && let Body::Dip { registers, .. } = &mut self.parts[p].body
            {
                *registers = chip.held_registers();
            }
            if last && let Some(part) = parts[origin].take() {
                self.take_state(p, part.component, take);
            }
        }
        // The wake-ups of the parts taken over are those that they asked for
        // in the simulator.
        let timers = std::mem::take(&mut self.timers);
        self.next = Time::MAX;
        for Reverse((at, p)) in timers {
            let part = &self.parts[p as usize];
            if matches!(part.body, Body::Clock { .. }) || !taken[part.origin] {
                self.wake_at(at, p);
            }
        }
        for (at, origin) in standing.wakes {
            let origin = origin.index();
            let own = |part: &Part| part.origin == origin && !matches!(part.body, Body::Clock { .. });
            if let Some(p) = self.parts.iter().position(own).filter(|_| taken[origin]) {
                self.wake_at(at, p as u32);
            }
        }
        done
    }

    /// What `part`, which part `p` is or is a section of, drove in the
    /// simulator, if all of that is known, or `always`: adds it to `drives`,
    /// and has the part remember it. True if all of it is known.
    fn take_drives(&mut self, p: usize, part: &PartStanding, always: bool, drives: &mut Vec<Drive>) -> bool {
        let Part { body, shifts, drivers, pins, .. } = &mut self.parts[p];
        if matches!(body, Body::Constant(_) | Body::Input(_) | Body::Clock { .. }) {
            return false;
        }
        let mut all_known = true;
        // (Pin, driver, value, enabled bits).
        let mut all: Vec<(usize, u32, u64, u64)> = Vec::new();
        for (pin, &at) in pins.iter().enumerate().filter(|&(pin, _)| drivers[pin] != NONE) {
            let Some((strong, weak)) = &part.drives[at] else {
                // It only joins wires there: it drives them once it is
                // computed.
                all.extend([(pin, drivers[pin], 0, 0), (pin, drivers[pin] + 1, 0, 0)]);
                continue;
            };
            for (value, d) in std::iter::once(strong).chain(weak).zip(drivers[pin]..) {
                all_known &= is_known(value);
                let (v, en) = two_state(value);
                all.push((pin, d, v, en));
            }
        }
        if !all_known && !always {
            return false;
        }
        for &(pin, d, v, en) in &all {
            if let Body::Bits { out, .. } = body {
                out[pin] = (v, en);
            }
            let word = |v: u64| to_word::<true>(v, shifts[pin], &self.slots);
            let (v, en) = (word(v), word(en));
            // Pins that share a driver are driven together.
            match drives.last_mut() {
                Some(last) if last.0 == d => {
                    last.1 |= v;
                    last.2 |= en;
                }
                _ => drives.push((d, v, en)),
            }
        }
        all_known
    }

    /// Has part `p` hold what `from` does: a memory of the kernel's own, or if
    /// it is to `take` what it holds, any other part.
    fn take_state(&mut self, p: usize, from: Box<dyn Component>, take: bool) {
        match &mut self.parts[p].body {
            Body::Ram { mem } => {
                if let Some(ram) = from.as_any().and_then(|a| a.downcast_ref::<Ram>()) {
                    self.memories[*mem as usize] = ram.words();
                }
            }
            Body::Bits { component, .. } | Body::Hosted { component, .. } if take => {
                *component = from;
            }
            Body::Contacts(Contacts { by: Closer::Coil(relay, _), levels, .. }) if take => {
                if let Some(from) = from.as_any().and_then(|a| a.downcast_ref::<dls_parts::Relay>()) {
                    **relay = from.clone();
                    *levels = relay.pulled_in() as u64;
                }
            }
            _ => {}
        }
    }
}
