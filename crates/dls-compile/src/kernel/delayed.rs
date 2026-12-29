//! Changes on their way from the parts to the nets, with
//! [`Timing::Delays`]: each comes after its part's delay, by the
//! simulator's rules. [`Interpreted`] keeps all of them here; generated
//! code only those of the parts that the host computes and of parts whose
//! delays are out of the ordinary, and the others in its own way.

use std::collections::BTreeMap;

use dls_core::DelayMode;

use super::*;

/// What drivers drive now, and what is on its way to them.
pub(super) struct Delayed {
    /// Each driver's value and enabled bits as they are, and as they will
    /// be once every change on its way has come.
    now: Vec<[u64; 2]>,
    to: Vec<[u64; 2]>,
    /// The changes on their way to each driver, in the order they were
    /// made.
    changes: Vec<Vec<Change>>,
    /// The drivers with a change at a time, and the first such time, or
    /// [`Time::MAX`].
    queue: BTreeMap<Time, Vec<u32>>,
    next: Time,
}

/// A change of a driver: when, which of its bits, and to what.
#[derive(Clone, Copy)]
struct Change {
    at: Time,
    bits: u64,
    to: [u64; 2],
}

/// The bits `bits` of `old` replaced by those of `new`.
fn replaced(old: [u64; 2], new: [u64; 2], bits: u64) -> [u64; 2] {
    [old[0] & !bits | new[0] & bits, old[1] & !bits | new[1] & bits]
}

/// Whether two states of a driver differ in any of `bits`.
fn differ(a: [u64; 2], b: [u64; 2], bits: u64) -> bool {
    ((a[0] ^ b[0]) | (a[1] ^ b[1])) & bits != 0
}

impl Delayed {
    /// With each driver driving a value and enabled bits, and nothing on its
    /// way.
    pub(super) fn new(drivers: impl Iterator<Item = [u64; 2]>) -> Delayed {
        let now: Vec<[u64; 2]> = drivers.collect();
        let (to, changes) = (now.clone(), vec![Vec::new(); now.len()]);
        Delayed { now, to, changes, queue: BTreeMap::new(), next: Time::MAX }
    }

    /// At `now`, has the pin that is bits `pin` of driver `d` head for
    /// `to`, after `delay`. If that is where it is heading, nothing changes.
    /// If not, its change that has not come yet is taken back, but for a
    /// transport delay, and a new one made, unless it is so now already.
    pub(super) fn change(&mut self, now: Time, d: usize, pin: u64, to: [u64; 2], delay: Delay) {
        if !differ(to, self.to[d], pin) {
            return;
        }
        self.to[d] = replaced(self.to[d], to, pin);
        if delay.mode == DelayMode::Inertial {
            for change in &mut self.changes[d] {
                change.bits &= !pin;
            }
            if !differ(to, self.now[d], pin) {
                return;
            }
        }
        // As `Delay::for_value` has it: one bit rises or falls; several, or
        // one let go, take the longer of the two.
        let after = match () {
            _ if pin.count_ones() > 1 || to[1] & pin == 0 => delay.rise.max(delay.fall),
            _ if to[0] & pin != 0 => delay.rise,
            _ => delay.fall,
        };
        let at = now + after;
        self.changes[d].push(Change { at, bits: pin, to });
        self.queue.entry(at).or_default().push(d as u32);
        self.next = self.next.min(at);
    }

    /// Makes every change that comes at `now`, and adds the drivers changed
    /// to `drives`, once each, with what they then drive.
    pub(super) fn arrive(&mut self, now: Time, drives: &mut Vec<Drive>) {
        let Some(mut drivers) = self.queue.remove(&now) else { return };
        self.next = self.queue.first_key_value().map_or(Time::MAX, |(&t, _)| t);
        drivers.sort_unstable();
        drivers.dedup();
        for d in drivers {
            let state = &mut self.now[d as usize];
            let before = *state;
            for change in self.changes[d as usize].extract_if(.., |change| change.at == now) {
                *state = replaced(*state, change.to, change.bits);
            }
            if *state != before {
                drives.push((d, state[0], state[1]));
            }
        }
    }
}

impl Host {
    /// Puts `drives`, those of the part just computed, on their way: each
    /// pin's change comes after its delay.
    pub fn send(&mut self, drives: &mut Vec<Drive>) {
        for (i, (d, value, enable)) in drives.drain(..).enumerate() {
            let asked = self.asked.get(i).copied().flatten();
            for &(pin, own) in &self.driver_pins[d as usize] {
                let delay = asked.map_or(own, |t| Delay { rise: t, fall: t, ..own });
                self.delayed.change(self.now, d as usize, pin, [value & enable, enable], delay);
            }
        }
        self.asked.clear();
    }

    /// Makes the changes that [`Host::send`] had for now: adds the drivers
    /// changed to `drives`, with what they then drive.
    pub fn arrive(&mut self, drives: &mut Vec<Drive>) {
        self.delayed.arrive(self.now, drives);
    }

    /// The time of the first wake-up asked for or change on its way, or
    /// [`Time::MAX`].
    #[inline]
    pub fn next_event(&self) -> Time {
        self.next.min(self.delayed.next)
    }
}
