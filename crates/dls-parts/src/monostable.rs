//! The 74123: two retriggerable monostables, each timed by a resistor and a
//! capacitor, which are parameters.

use dls_core::{Component, Delay, EvalContext, Logic, NS, PinSpec, SEC, Time, Value};

/// How long the pulse of a 74LS123 is, as a share of R times C.
const PULSE: f64 = 0.45;
/// How long after a trigger another one does nothing, in seconds for each
/// farad: 0.22 ns for each picofarad.
const DEAF: f64 = 220.0;

/// The pins of one of the two, from its first.
const A: usize = 0;
const B: usize = 1;
const CLR_N: usize = 2;
const Q: usize = 3;
const Q_N: usize = 4;
const UNIT: usize = 5;

#[derive(Clone)]
struct Unit {
    pulse: Time,
    deaf: Time,
    /// Whether its inputs last were as they are for a pulse, as far as that
    /// was known.
    ready: Option<bool>,
    /// When it was triggered, while the pulse lasts.
    since: Option<Time>,
}

/// A 74123.
///
/// A pulse starts as `B` rises, `A` falls or `~CLR` rises while the other
/// two are high, low and high. Another trigger makes it start over, and
/// `~CLR` low ends it. Inputs left open read high.
#[derive(Clone)]
pub struct Monostable {
    units: [Unit; 2],
}

impl Monostable {
    /// `timing`: ohms and farads of each of the two.
    pub fn new(timing: [(f64, f64); 2]) -> Result<Monostable, String> {
        let unit = |(r, c): (f64, f64)| {
            let picoseconds = |seconds: f64| (seconds * SEC as f64).round() as Time;
            let pulse = picoseconds(PULSE * r * c);
            if !(r > 0.0 && c > 0.0) || pulse < NS {
                return Err("r and c are for a pulse of 0.45 r c, of at least a nanosecond".to_string());
            }
            Ok(Unit { pulse, deaf: picoseconds(DEAF * c), ready: None, since: None })
        };
        Ok(Monostable { units: [unit(timing[0])?, unit(timing[1])?] })
    }
}

impl Component for Monostable {
    dls_core::snapshot_by_clone!();

    fn type_name(&self) -> &'static str {
        "74123"
    }

    fn pins(&self) -> Vec<PinSpec> {
        let mut pins = Vec::new();
        for n in 1..=2 {
            pins.extend([format!("{n}A"), format!("{n}B"), format!("~{n}CLR")].map(|p| PinSpec::input(p, 1)));
            pins.extend([format!("{n}Q"), format!("~{n}Q")].map(|p| PinSpec::output(p, 1)));
        }
        pins
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(25 * NS)
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let now = ctx.now();
        // To be woken as the next pulse ends: only for that one, as a
        // compiled program keeps only one wake-up.
        let mut sooner = ctx.is_wakeup();
        for (n, unit) in self.units.iter_mut().enumerate() {
            let level = |pin: usize| match ctx.input(n * UNIT + pin).get(0) {
                Logic::Zero => Some(false),
                Logic::One | Logic::Z => Some(true),
                Logic::X => None,
            };
            let (a, b, clear) = (level(A), level(B), level(CLR_N).map(|high| !high));
            let ready = match (a, b, clear) {
                (Some(true), ..) | (_, Some(false), _) | (.., Some(true)) => Some(false),
                (Some(false), Some(true), Some(false)) => Some(true),
                _ => None,
            };
            if clear == Some(true) || unit.since.is_some_and(|since| now >= since + unit.pulse) {
                unit.since = None;
            }
            // What is not known is no edge, but may be the way of one.
            let triggered = ready == Some(true) && unit.ready == Some(false);
            unit.ready = ready.or(unit.ready);
            if triggered && unit.since.is_none_or(|since| now >= since + unit.deaf) {
                unit.since = Some(now);
                sooner = true;
            }
            let on = unit.since.is_some();
            ctx.drive(n * UNIT + Q, Value::bit(Logic::from(on)));
            ctx.drive(n * UNIT + Q_N, Value::bit(Logic::from(!on)));
        }
        let ends = self.units.iter().filter_map(|unit| Some(unit.since? + unit.pulse)).min();
        if let Some(end) = ends.filter(|_| sooner) {
            ctx.wake_after(end - now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::Bench;
    use dls_core::{NetId, NullObserver, US};

    /// 10k and 1 nF, as on the datasheet: 4.5 us.
    fn bench() -> (Bench, NetId) {
        let mut b = Bench::new(Monostable::new([(10e3, 1e-9), (10e3, 1e-6)]).unwrap(), &[]);
        b.set(&[("1A", "0"), ("1B", "0"), ("~1CLR", "1"), ("2A", "1"), ("2B", "1"), ("~2CLR", "1")]);
        let q = b.sim.net("1Q").unwrap();
        (b, q)
    }

    /// Sets an input now.
    fn set(b: &mut Bench, pin: &str, high: bool) {
        let part = b.sim.part(&format!("drive_{pin}")).unwrap();
        b.sim.set_input(part, Value::bit(Logic::from(high))).unwrap();
    }

    /// How long `q` stays high from now, to a tenth of a microsecond.
    fn lasts(b: &mut Bench, q: NetId) -> f64 {
        let start = b.sim.now();
        b.sim.run_for(100 * NS, &mut NullObserver).unwrap();
        while b.sim.value(q).get(0) == Logic::One {
            b.sim.run_for(100 * NS, &mut NullObserver).unwrap();
        }
        ((b.sim.now() - start) / (100 * NS)) as f64 / 10.0
    }

    #[test]
    fn each_of_three_edges_triggers_it() {
        let (mut b, q) = bench();
        assert_eq!(b.sim.value(q).get(0), Logic::Zero, "no pulse at the start");
        let expected = 4.6; // 4.5 us, and then it is low
        set(&mut b, "1B", true);
        assert_eq!(lasts(&mut b, q), expected);
        set(&mut b, "1A", true);
        assert_eq!(lasts(&mut b, q), 0.1, "A does not trigger as it rises");
        set(&mut b, "1A", false);
        assert_eq!(lasts(&mut b, q), expected);
        set(&mut b, "~1CLR", false);
        assert_eq!(lasts(&mut b, q), 0.1);
        set(&mut b, "~1CLR", true);
        assert_eq!(lasts(&mut b, q), expected);
        set(&mut b, "1B", false);
        assert_eq!(lasts(&mut b, q), 0.1);
    }

    #[test]
    fn a_trigger_starts_the_pulse_over_and_clear_ends_it() {
        let (mut b, q) = bench();
        let pulse = |b: &mut Bench, after: Time| {
            set(b, "1B", true);
            b.sim.run_for(after / 2, &mut NullObserver).unwrap();
            set(b, "1B", false);
            b.sim.run_for(after / 2, &mut NullObserver).unwrap();
        };
        for _ in 0..5 {
            pulse(&mut b, 3 * US);
            assert_eq!(b.sim.value(q).get(0), Logic::One);
        }
        assert_eq!(lasts(&mut b, q), 1.6, "4.5 us from the last");
        // Too soon after the first: 0.22 us for 1 nF.
        pulse(&mut b, 200 * NS);
        set(&mut b, "1B", true);
        assert_eq!(lasts(&mut b, q), 4.4);
        set(&mut b, "1B", false);
        lasts(&mut b, q);
        pulse(&mut b, US);
        set(&mut b, "~1CLR", false);
        assert_eq!(lasts(&mut b, q), 0.1);
    }

    #[test]
    fn the_other_one_has_its_own_time() {
        let (mut b, _) = bench();
        let q = b.sim.net("2Q").unwrap();
        set(&mut b, "2A", false);
        assert_eq!(lasts(&mut b, q), 4500.1);
        assert!(Monostable::new([(10e3, 0.0), (1.0, 1.0)]).is_err());
    }
}
