//! The 555 timer and the dual 556, modeled by behavior: the timing
//! resistors and capacitor are parameters, and the part only schedules
//! its output edges.

use dls_core::{Component, Delay, EvalContext, Logic, NS, PinSpec, SEC, Time, Value};

/// How a timer is wired.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    /// Free-running oscillator.
    Astable,
    /// One pulse per trigger.
    Monostable,
    /// TRIG sets, THRES resets.
    Bistable,
}

/// One timer's settings.
#[derive(Clone, Debug, PartialEq)]
pub struct TimerConfig {
    pub mode: Mode,
    /// Time the output is high, low, and high on the first astable cycle
    /// (the capacitor starts empty), in picoseconds. Monostable uses
    /// `high` as the pulse.
    pub high: f64,
    pub low: f64,
    pub first_high: f64,
}

impl TimerConfig {
    /// From the timing parts. `cv` is the control voltage as a fraction of
    /// the supply (2/3 when CV is left open).
    pub fn from_rc(mode: Mode, r1: f64, r2: f64, c: f64, cv: f64) -> Result<TimerConfig, String> {
        if !(cv > 0.0 && cv < 1.0) {
            return Err("cv must be between 0 and 1 of the supply".into());
        }
        if c <= 0.0 || r1 < 0.0 || r2 < 0.0 {
            return Err("resistors and the capacitor must be positive".into());
        }
        let sec = SEC as f64;
        // The capacitor charges toward the supply from cv/2 to cv, or from
        // empty to cv, and discharges from cv to cv/2.
        let charge = ((1.0 - cv / 2.0) / (1.0 - cv)).ln();
        let from_empty = (1.0 / (1.0 - cv)).ln();
        let discharge = 2f64.ln();
        let cfg = match mode {
            Mode::Astable => {
                if r2 <= 0.0 {
                    return Err("astable mode needs r2 above 0".into());
                }
                TimerConfig {
                    mode,
                    high: (r1 + r2) * c * charge * sec,
                    low: r2 * c * discharge * sec,
                    first_high: (r1 + r2) * c * from_empty * sec,
                }
            }
            Mode::Monostable => {
                let t = r1 * c * from_empty * sec;
                TimerConfig { mode, high: t, low: 0.0, first_high: t }
            }
            Mode::Bistable => TimerConfig { mode, high: 0.0, low: 0.0, first_high: 0.0 },
        };
        if mode != Mode::Bistable && cfg.high < 1.0 {
            return Err("the timing is shorter than a picosecond".into());
        }
        Ok(cfg)
    }

    /// An astable timer set by frequency and duty cycle (0 to 1).
    pub fn from_frequency(hz: f64, duty: f64) -> Result<TimerConfig, String> {
        if hz <= 0.0 || !(duty > 0.0 && duty < 1.0) {
            return Err("frequency must be positive and duty between 0 and 1".into());
        }
        let period = SEC as f64 / hz;
        let high = period * duty;
        Ok(TimerConfig { mode: Mode::Astable, high, low: period - high, first_high: high })
    }
}

/// Pin indices of one timer within the part.
#[derive(Clone, Copy)]
struct UnitPins {
    trig: usize,
    out: usize,
    reset: usize,
    thres: usize,
    dis: usize,
}

#[derive(Clone)]
struct Unit {
    cfg: TimerConfig,
    pins: UnitPins,
    out: bool,
    /// When the next timed edge is due; wake-ups at other times are stale.
    next: Option<Time>,
    /// A monostable pulse that ended while TRIG was still held low.
    held: bool,
    resetting: bool,
}

/// A 555 (one timer) or 556 (two).
#[derive(Clone)]
pub struct Timer555 {
    units: Vec<Unit>,
    tolerance: f64,
    rng: u64,
}

/// Output delay of the 555.
const OUT_DELAY: Time = 100 * NS;

impl Timer555 {
    /// One timer per config: one for a 555, two for a 556. `tolerance`
    /// (0 to 0.5) varies each timed interval at random by up to that
    /// fraction, repeatably for a given `seed`.
    pub fn new(configs: Vec<TimerConfig>, tolerance: f64, seed: u64) -> Result<Timer555, String> {
        if !(0.0..=0.5).contains(&tolerance) {
            return Err("tolerance must be from 0 to 50%".into());
        }
        let units = configs
            .into_iter()
            .enumerate()
            .map(|(i, cfg)| Unit {
                cfg,
                pins: UnitPins {
                    trig: 5 * i,
                    out: 5 * i + 1,
                    reset: 5 * i + 2,
                    thres: 5 * i + 3,
                    dis: 5 * i + 4,
                },
                out: false,
                next: None,
                held: false,
                resetting: false,
            })
            .collect();
        Ok(Timer555 { units, tolerance, rng: seed.max(1) })
    }

    /// An interval of `t` picoseconds, varied by the tolerance.
    fn interval(&mut self, t: f64) -> Time {
        let mut t = t;
        if self.tolerance > 0.0 {
            self.rng ^= self.rng << 13;
            self.rng ^= self.rng >> 7;
            self.rng ^= self.rng << 17;
            let u = (self.rng >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0;
            t *= 1.0 + self.tolerance * u;
        }
        (t.round() as Time).max(1)
    }

    fn schedule(&mut self, i: usize, t: f64, ctx: &mut EvalContext<'_>) {
        let delay = self.interval(t);
        self.units[i].next = Some(ctx.now() + delay);
        ctx.wake_after(delay);
    }
}

fn level(ctx: &EvalContext<'_>, pin: usize) -> Logic {
    ctx.input(pin).get(0)
}

impl Component for Timer555 {
    dls_core::snapshot_by_clone!();

    fn type_name(&self) -> &'static str {
        if self.units.len() == 1 { "555" } else { "556" }
    }

    fn pins(&self) -> Vec<PinSpec> {
        let n = |base: &'static str, i: usize| -> String {
            if self.units.len() == 1 { base.to_string() } else { format!("{}{base}", i + 1) }
        };
        let mut pins = Vec::new();
        for i in 0..self.units.len() {
            // RESET is active low; DIS is open-collector.
            pins.push(PinSpec::input(n("TRIG", i), 1));
            pins.push(PinSpec::output(n("OUT", i), 1));
            let reset = if self.units.len() == 1 { "~RESET".to_string() } else { format!("~{}RESET", i + 1) };
            pins.push(PinSpec::input(reset, 1));
            pins.push(PinSpec::input(n("THRES", i), 1));
            pins.push(PinSpec::output(n("DIS", i), 1));
        }
        pins
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(OUT_DELAY)
    }

    fn is_clock_source(&self) -> bool {
        self.units.iter().any(|u| u.cfg.mode == Mode::Astable)
    }

    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        for i in 0..self.units.len() {
            if self.units[i].cfg.mode == Mode::Astable {
                // At power-up the capacitor is empty: the output is high.
                self.units[i].out = true;
                let t = self.units[i].cfg.first_high;
                self.schedule(i, t, ctx);
            }
        }
        self.evaluate(ctx);
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let now = ctx.now();
        for i in 0..self.units.len() {
            let p = self.units[i].pins;
            // An open RESET reads as not reset.
            let reset = level(ctx, p.reset) == Logic::Zero;
            let trig_low = level(ctx, p.trig) == Logic::Zero;
            let due = ctx.is_wakeup() && self.units[i].next == Some(now);
            if reset {
                let u = &mut self.units[i];
                u.out = false;
                u.next = None;
                u.held = false;
                u.resetting = true;
            } else {
                let released = std::mem::take(&mut self.units[i].resetting);
                let cfg = self.units[i].cfg.clone();
                match cfg.mode {
                    Mode::Astable => {
                        if released {
                            // The reset emptied the capacitor.
                            self.units[i].out = true;
                            self.schedule(i, cfg.first_high, ctx);
                        } else if due {
                            let out = !self.units[i].out;
                            self.units[i].out = out;
                            self.schedule(i, if out { cfg.high } else { cfg.low }, ctx);
                        }
                    }
                    Mode::Monostable => {
                        let u = &mut self.units[i];
                        if due {
                            u.next = None;
                            if trig_low {
                                u.held = true;
                            } else {
                                u.out = false;
                            }
                        } else if u.held && !trig_low {
                            u.held = false;
                            u.out = false;
                        }
                        if trig_low && !self.units[i].out {
                            self.units[i].out = true;
                            self.schedule(i, cfg.high, ctx);
                        }
                    }
                    Mode::Bistable => {
                        if trig_low {
                            self.units[i].out = true;
                        } else if level(ctx, p.thres) == Logic::One {
                            self.units[i].out = false;
                        }
                    }
                }
            }
            let out = self.units[i].out;
            ctx.drive(p.out, Value::bit(Logic::from(out)));
            // The discharge transistor is on while the output is low.
            ctx.drive(p.dis, Value::bit(if out { Logic::Z } else { Logic::Zero }));
        }
    }
}

/// Parses a component value in engineering notation: `4k7`, `10u`,
/// `100nF`, `2.2M`, `470R`, `1e-6`. Unit letters (`F`, `Ω`, `ohm`) are
/// ignored; `R` marks the decimal point of a resistance.
pub fn parse_component(text: &str) -> Result<f64, String> {
    let t = text.trim();
    let t = t.trim_end_matches("ohm").trim_end_matches('Ω').trim_end_matches('F');
    if let Ok(v) = t.parse::<f64>() {
        return Ok(v);
    }
    let bad = || format!("{text:?} is not a value like 4k7, 10uF or 100n");
    let (pos, prefix) = t.char_indices().find(|(_, c)| c.is_alphabetic() || *c == 'µ').ok_or_else(bad)?;
    let scale = match prefix {
        'p' => 1e-12,
        'n' => 1e-9,
        'u' | 'µ' => 1e-6,
        'm' => 1e-3,
        'R' | 'r' => 1.0,
        'k' | 'K' => 1e3,
        'M' => 1e6,
        'G' => 1e9,
        _ => return Err(bad()),
    };
    let whole = &t[..pos];
    let frac = &t[pos + prefix.len_utf8()..];
    let number = if frac.is_empty() { whole.to_string() } else { format!("{whole}.{frac}") };
    let v: f64 = number.parse().map_err(|_| bad())?;
    Ok(v * scale)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::Bench;
    use dls_core::{MS, NullObserver, Observer, US};

    #[test]
    fn component_values() {
        for (text, want) in
            [("4k7", 4700.0), ("10u", 10e-6), ("100nF", 100e-9), ("2.2M", 2.2e6), ("470R", 470.0)]
        {
            let got = parse_component(text).unwrap();
            assert!((got - want).abs() < want * 1e-9, "{text}: {got}");
        }
        assert_eq!(parse_component("4R7").unwrap(), 4.7);
        assert_eq!(parse_component("1e-6").unwrap(), 1e-6);
        assert!(parse_component("lots").is_err());
    }

    #[test]
    fn astable_frequency_and_duty_follow_the_datasheet() {
        // f = 1.44 / ((R1 + 2 R2) C), duty = (R1 + R2) / (R1 + 2 R2).
        let cfg = TimerConfig::from_rc(Mode::Astable, 1e3, 10e3, 10e-9, 2.0 / 3.0).unwrap();
        let period = (cfg.high + cfg.low) / SEC as f64;
        let f = 1.0 / period;
        assert!((f - 1.44 / (21e3 * 10e-9)).abs() / f < 0.01, "{f}");
        let duty = cfg.high / (cfg.high + cfg.low);
        assert!((duty - 11.0 / 21.0).abs() < 0.001, "{duty}");
        // The first cycle starts from an empty capacitor: ln 3 against ln 2.
        assert!((cfg.first_high / cfg.high - 3f64.ln() / 2f64.ln()).abs() < 1e-9);
        // Monostable: t = 1.1 R C.
        let mono = TimerConfig::from_rc(Mode::Monostable, 10e3, 0.0, 1e-6, 2.0 / 3.0).unwrap();
        assert!((mono.high / SEC as f64 - 0.011).abs() < 0.0002);
    }

    /// Records edges of one net.
    #[derive(Default)]
    struct Edges(Vec<(Time, bool)>);
    impl Observer for Edges {
        fn net_changed(&mut self, t: Time, _: dls_core::NetId, v: &Value) {
            self.0.push((t, v.get(0) == Logic::One));
        }
    }

    #[test]
    fn astable_runs_and_reset_stops_it() {
        let cfg = TimerConfig::from_frequency(1000.0, 0.25).unwrap();
        let mut b = Bench::new(Timer555::new(vec![cfg], 0.0, 1).unwrap(), &[]);
        b.set(&[("~RESET", "1")]);
        let out = b.sim.net("OUT").unwrap();
        b.sim.watch(out);
        let mut e = Edges::default();
        b.sim.run_for(5 * MS, &mut e).unwrap();
        let rises: Vec<Time> = e.0.iter().filter(|x| x.1).map(|x| x.0).collect();
        assert!(rises.len() >= 4, "{e:?}", e = e.0);
        for w in rises.windows(2) {
            assert_eq!(w[1] - w[0], MS, "1 kHz");
        }
        let highs: Vec<Time> = e.0.windows(2).filter(|w| w[0].1).map(|w| w[1].0 - w[0].0).collect();
        assert!(highs.iter().all(|&h| h == 250 * US), "25% duty: {highs:?}");
        b.set(&[("~RESET", "0")]);
        b.run(5 * MS);
        assert_eq!(b.sim.value(out).get(0), Logic::Zero);
        let dis = b.sim.net("DIS").unwrap();
        assert_eq!(b.sim.value(dis).get(0), Logic::Zero, "discharging while low");
    }

    #[test]
    fn monostable_makes_one_pulse_per_trigger() {
        let cfg = TimerConfig::from_rc(Mode::Monostable, 10e3, 0.0, 100e-9, 2.0 / 3.0).unwrap();
        let pulse = cfg.high.round() as Time;
        let mut b = Bench::new(Timer555::new(vec![cfg], 0.0, 1).unwrap(), &[]);
        b.set(&[("~RESET", "1"), ("TRIG", "1")]);
        let out = b.sim.net("OUT").unwrap();
        assert_eq!(b.sim.value(out).get(0), Logic::Zero);
        let start = b.sim.now();
        b.sim.set_input(b.sim.part("drive_TRIG").unwrap(), Value::bit(Logic::Zero)).unwrap();
        b.sim.run_for(US, &mut NullObserver).unwrap();
        b.sim.set_input(b.sim.part("drive_TRIG").unwrap(), Value::bit(Logic::One)).unwrap();
        b.sim.run_for(US, &mut NullObserver).unwrap();
        assert_eq!(b.sim.value(out).get(0), Logic::One, "pulse started");
        // Retriggering during the pulse does not stretch it.
        b.set(&[("TRIG", "0")]).set(&[("TRIG", "1")]);
        b.sim.run_until(start + pulse - 10 * US, &mut NullObserver).unwrap();
        assert_eq!(b.sim.value(out).get(0), Logic::One);
        b.sim.run_until(start + pulse + 10 * US, &mut NullObserver).unwrap();
        assert_eq!(b.sim.value(out).get(0), Logic::Zero, "ends after 1.1 RC");
        // A trigger held past the end keeps the output high until released.
        b.set(&[("TRIG", "0")]);
        b.run(2 * pulse);
        assert_eq!(b.sim.value(out).get(0), Logic::One);
        b.set(&[("TRIG", "1")]);
        assert_eq!(b.sim.value(out).get(0), Logic::Zero);
    }

    #[test]
    fn bistable_is_a_latch() {
        let cfg = TimerConfig::from_rc(Mode::Bistable, 0.0, 0.0, 1e-9, 2.0 / 3.0).unwrap();
        let mut b = Bench::new(Timer555::new(vec![cfg], 0.0, 1).unwrap(), &[]);
        let out = b.sim.net("OUT").unwrap();
        b.set(&[("~RESET", "1"), ("TRIG", "1"), ("THRES", "0")]);
        assert_eq!(b.sim.value(out).get(0), Logic::Zero);
        b.set(&[("TRIG", "0")]).set(&[("TRIG", "1")]);
        assert_eq!(b.sim.value(out).get(0), Logic::One, "set");
        b.set(&[("THRES", "1")]).set(&[("THRES", "0")]);
        assert_eq!(b.sim.value(out).get(0), Logic::Zero, "reset");
    }

    #[test]
    fn tolerance_varies_the_timing_repeatably() {
        let run = |seed| {
            let cfg = TimerConfig::from_frequency(1000.0, 0.5).unwrap();
            let mut b = Bench::new(Timer555::new(vec![cfg], 0.1, seed).unwrap(), &[]);
            b.set(&[("~RESET", "1")]);
            let out = b.sim.net("OUT").unwrap();
            b.sim.watch(out);
            let mut e = Edges::default();
            b.sim.run_for(10 * MS, &mut e).unwrap();
            e.0.iter().map(|x| x.0).collect::<Vec<_>>()
        };
        let (a, b, c) = (run(1), run(1), run(2));
        assert_eq!(a, b, "same seed, same run");
        assert_ne!(a, c, "another seed varies");
        let gaps: Vec<Time> = a.windows(2).map(|w| w[1] - w[0]).collect();
        assert!(gaps.iter().all(|&g| (450 * US..=550 * US).contains(&g)), "{gaps:?}");
        assert!(gaps.iter().any(|&g| g != 500 * US));
    }

    #[test]
    fn a_556_has_two_independent_timers() {
        let a = TimerConfig::from_frequency(1000.0, 0.5).unwrap();
        let b2 = TimerConfig::from_frequency(250.0, 0.5).unwrap();
        let mut b = Bench::new(Timer555::new(vec![a, b2], 0.0, 1).unwrap(), &[]);
        b.set(&[("~1RESET", "1"), ("~2RESET", "1")]);
        let (o1, o2) = (b.sim.net("1OUT").unwrap(), b.sim.net("2OUT").unwrap());
        b.sim.watch(o1);
        b.sim.watch(o2);
        let mut e = Edges::default();
        b.sim.run_for(8 * MS, &mut e).unwrap();
        // 1 kHz gives 16 edges in 8 ms, 250 Hz gives 4.
        assert_eq!(e.0.len(), 20, "{:?}", e.0);
    }
}
