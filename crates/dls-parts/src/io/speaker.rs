//! A speaker: turns a signal into sound.
//!
//! The speaker keeps each change of its input with the simulation time it
//! happened at. [`Speaker::render`] turns them into samples at any rate,
//! averaging the level over each sample period (so a square wave does not
//! alias) and removing the steady level (a speaker only moves when its
//! signal changes). Because samples come from simulation time, the pitch
//! is right however fast the simulation runs.

use std::collections::VecDeque;

use dls_core::{Component, EvalContext, PinSpec, SEC, Time};

/// The most sound kept waiting for [`Speaker::render`]; older changes are
/// dropped.
const MAX_BACKLOG: Time = SEC / 4;

/// A speaker or buzzer. Pin: `in` (`bits` wide: 1 for a speaker driven on
/// and off, more for a DAC). `Z` and `X` keep the last level.
#[derive(Clone)]
pub struct Speaker {
    bits: u32,
    /// Level changes not yet rendered: (time, level 0..1).
    changes: VecDeque<(Time, f32)>,
    /// The level before the first change in `changes`.
    level: f32,
    /// Samples are rendered up to here.
    rendered: Time,
    /// Fraction of a sample period carried over, in picoseconds.
    carry: f64,
    /// High-pass filter state: last input and output.
    hp_in: f32,
    hp_out: f32,
    volume: f32,
}

impl Speaker {
    pub fn new(bits: u32, volume: f32) -> Result<Speaker, String> {
        if !(1..=16).contains(&bits) {
            return Err("a speaker takes 1 to 16 bits".into());
        }
        Ok(Speaker {
            bits,
            changes: VecDeque::new(),
            level: 0.0,
            rendered: 0,
            carry: 0.0,
            hp_in: 0.0,
            hp_out: 0.0,
            volume: volume.clamp(0.0, 1.0),
        })
    }

    /// Appends samples at `rate` per second for the time from the last call
    /// up to `until`. If more than a quarter second is waiting, the oldest
    /// part is skipped.
    pub fn render(&mut self, until: Time, rate: u32, out: &mut Vec<f32>) {
        if until.saturating_sub(self.rendered) > MAX_BACKLOG {
            let skip_to = until - MAX_BACKLOG;
            while let Some(&(t, l)) = self.changes.front()
                && t <= skip_to
            {
                self.level = l;
                self.changes.pop_front();
            }
            self.rendered = skip_to;
        }
        let period = SEC as f64 / rate as f64;
        // High-pass at about 20 Hz.
        let alpha = 1.0 / (1.0 + std::f64::consts::TAU * 20.0 / rate as f64) as f32;
        let mut start = self.rendered as f64 - self.carry;
        while start + period <= until as f64 {
            let end = start + period;
            // Average level over [start, end).
            let mut sum = 0.0f64;
            let mut at = start;
            while let Some(&(t, l)) = self.changes.front() {
                if t as f64 >= end {
                    break;
                }
                sum += self.level as f64 * (t as f64 - at).max(0.0);
                at = at.max(t as f64);
                self.level = l;
                self.changes.pop_front();
            }
            sum += self.level as f64 * (end - at);
            let x = (sum / period) as f32;
            self.hp_out = alpha * (self.hp_out + x - self.hp_in);
            self.hp_in = x;
            out.push(self.hp_out * self.volume);
            start = end;
        }
        self.rendered = until;
        self.carry = until as f64 - start;
    }

    fn read(&self, ctx: &EvalContext<'_>) -> Option<f32> {
        let max = ((1u64 << self.bits) - 1) as f32;
        ctx.input(0).to_u64().map(|v| v as f32 / max)
    }
}

impl Component for Speaker {
    dls_core::snapshot_by_clone!();

    fn type_name(&self) -> &'static str {
        "speaker"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![PinSpec::input("in", self.bits)]
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        if let Some(l) = self.read(ctx) {
            self.level = l;
            self.hp_in = l;
        }
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        if let Some(l) = self.read(ctx) {
            self.changes.push_back((ctx.now(), l));
            // Nobody listening: keep only the newest sound.
            let now = ctx.now();
            while self.changes.front().is_some_and(|&(t, _)| now - t > MAX_BACKLOG) {
                let (_, l) = self.changes.pop_front().unwrap();
                self.level = l;
            }
        }
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Clock;
    use dls_core::{Circuit, MS, NullObserver, Simulator, US};

    #[test]
    fn a_square_wave_sounds_at_its_frequency() {
        let mut c = Circuit::new("beep");
        let n = c.add_net("n", 1).unwrap();
        c.add_part("osc", Box::new(Clock::with_period(1000 * US)), &[("out", n)]).unwrap();
        c.add_part("spk", Box::new(Speaker::new(1, 1.0).unwrap()), &[("in", n)]).unwrap();
        let mut sim = Simulator::new(c);
        let spk = sim.part("spk").unwrap();
        let mut samples = Vec::new();
        for _ in 0..10 {
            sim.run_for(10 * MS, &mut NullObserver).unwrap();
            let now = sim.now();
            sim.component_mut(spk).unwrap().downcast_mut::<Speaker>().unwrap().render(
                now,
                48_000,
                &mut samples,
            );
        }
        assert_eq!(samples.len(), 4800, "100 ms at 48 kHz");
        // 1 kHz: two zero crossings per millisecond, after the filter
        // settles.
        let tail = &samples[2400..];
        let crossings = tail.windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0)).count();
        assert!((95..=105).contains(&crossings), "{crossings} crossings in 50 ms");
        assert!(tail.iter().all(|s| s.abs() <= 1.0));
        assert!(tail.iter().any(|s| s.abs() > 0.3), "audible");
    }
}
