//! An example Digilogisim plugin: `lfsr`, a linear-feedback shift
//! register, the noise generator of many sound chips.
//!
//! The editor and `dls` with this plugin are this crate's examples:
//!
//! ```text
//! cargo run --release -p lfsr-noise --example digilogisim -- examples/plugins/lfsr-noise/noise.ron
//! cargo run --release -p lfsr-noise --example dls -- test examples/plugins/lfsr-noise/noise.ron
//! ```

use std::any::Any;

use dls_plugin_api::{
    BitIo, ChipInfo, ChipParams, Codegen, Component, Delay, EvalContext, Logic, NS, ParamInfo, PinSpec, Value,
};

/// A Fibonacci LFSR: at each rising edge of `clk` the register shifts
/// right, and the parity of its tap bits enters at the top. `q` is the
/// register and `out` its bit 0, the noise.
#[derive(Clone)]
pub struct Lfsr {
    width: u32,
    /// The tap bits.
    taps: u64,
    seed: u64,
    state: u64,
    /// `clk` when last evaluated: it steps only on a rise from a known 0.
    clk: Logic,
}

impl Lfsr {
    /// A register of `width` bits (2 to 64) that starts at `seed`, with
    /// the bits `taps` fed back. Neither may be 0 or wider than `width`.
    pub fn new(width: u32, taps: u64, seed: u64) -> Result<Lfsr, String> {
        if !(2..=64).contains(&width) {
            return Err(format!("width: {width} is not 2 to 64"));
        }
        let all = u64::MAX >> (64 - width);
        if taps == 0 || taps & !all != 0 {
            return Err(format!("taps: the bits must be 0 to {}, at least one", width - 1));
        }
        if seed == 0 || seed & !all != 0 {
            return Err(format!("seed: {seed} is not 1 to {all}: a register of zeros stays zeros"));
        }
        Ok(Lfsr { width, taps, seed, state: seed, clk: Logic::X })
    }

    /// The register.
    pub fn state(&self) -> u64 {
        self.state
    }

    fn step(&mut self) {
        let feedback = (self.state & self.taps).count_ones() as u64 & 1;
        self.state = (self.state >> 1) | (feedback << (self.width - 1));
    }

    /// Takes `clk`'s new level and steps if it rose.
    fn clock(&mut self, clk: Logic) {
        if self.clk == Logic::Zero && clk == Logic::One {
            self.step();
        }
        self.clk = clk;
    }
}

impl Component for Lfsr {
    dls_plugin_api::snapshot_by_clone!();

    fn type_name(&self) -> &'static str {
        "lfsr"
    }

    fn pins(&self) -> Vec<PinSpec> {
        vec![PinSpec::input("clk", 1), PinSpec::output("q", self.width), PinSpec::output("out", 1)]
    }

    fn default_delay(&self) -> Delay {
        Delay::uniform(10 * NS)
    }

    fn init(&mut self, ctx: &mut EvalContext<'_>) {
        self.state = self.seed;
        self.clk = ctx.input(0).get(0);
        ctx.drive(1, Value::from_u64(self.width, self.state));
        ctx.drive(2, Value::from_u64(1, self.state & 1));
    }

    fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
        let before = self.state;
        self.clock(ctx.input(0).get(0));
        if self.state != before {
            ctx.drive(1, Value::from_u64(self.width, self.state));
            ctx.drive(2, Value::from_u64(1, self.state & 1));
        }
    }

    fn is_sequential(&self) -> bool {
        true
    }

    fn has_bits(&self) -> bool {
        true
    }

    fn init_bits(&mut self, io: &mut BitIo<'_>) {
        self.state = self.seed;
        self.clk = if io.input(0) & 1 == 1 { Logic::One } else { Logic::Zero };
        io.drive(1, self.state);
        io.drive(2, self.state & 1);
    }

    #[inline]
    fn eval_bits(&mut self, io: &mut BitIo<'_>) {
        self.clock(if io.input(0) & 1 == 1 { Logic::One } else { Logic::Zero });
        io.drive(1, self.state);
        io.drive(2, self.state & 1);
    }

    /// A compiled circuit calls `eval_bits` as `Lfsr`'s, inlined.
    fn codegen(&self) -> Option<Codegen> {
        Some(Codegen::new(concat!(env!("CARGO_CRATE_NAME"), "::Lfsr")))
    }

    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn Any> {
        Some(self)
    }
}

fn lfsr(p: &ChipParams) -> Result<Box<dyn Component>, String> {
    let width = p.number("width")?;
    let mut taps = 0;
    for bit in p.get("taps").split_whitespace() {
        match bit.parse::<u32>() {
            Ok(b) if b < 64 => taps |= 1 << b,
            _ => return Err(format!("taps: {bit:?} is not a bit number")),
        }
    }
    Ok(Box::new(Lfsr::new(width.min(65) as u32, taps, p.number("seed")?)?))
}

const PARAMS: &[ParamInfo] = &[
    ParamInfo { name: "width", default: "15", description: "Bits in the register, 2 to 64", choices: &[] },
    ParamInfo {
        name: "taps",
        default: "0 1",
        description: "The bits fed back, by number, separated by spaces: 0 1 is the NES's noise",
        choices: &[],
    },
    ParamInfo { name: "seed", default: "1", description: "The register at the start", choices: &[] },
];

dls_plugin_api::plugin![ChipInfo::new(
    "lfsr",
    "Sound",
    "Linear-feedback shift register: noise, stepped by its clock",
    PARAMS,
    lfsr,
)];

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::Path;

    use super::*;

    /// The register as it is after each of the first `n` steps.
    fn steps(lfsr: &mut Lfsr, n: usize) -> Vec<u64> {
        (0..n)
            .map(|_| {
                lfsr.clock(Logic::Zero);
                lfsr.clock(Logic::One);
                lfsr.state()
            })
            .collect()
    }

    #[test]
    fn the_nes_noise_runs_through_every_state_but_zero() {
        let mut lfsr = Lfsr::new(15, 0b11, 1).unwrap();
        let seen = steps(&mut lfsr, 32767);
        assert_eq!(&seen[..3], &[0x4000, 0x2000, 0x1000]);
        assert_eq!(seen[32766], 1);
        assert!(!seen[..32766].contains(&1));
    }

    #[test]
    fn only_a_rise_from_zero_steps() {
        let mut lfsr = Lfsr::new(4, 0b11, 1).unwrap();
        for clk in [Logic::One, Logic::X, Logic::One, Logic::Z, Logic::One, Logic::Zero] {
            lfsr.clock(clk);
        }
        assert_eq!(lfsr.state(), 1);
        lfsr.clock(Logic::One);
        assert_eq!(lfsr.state(), 0b1000);
    }

    #[test]
    fn parameters_are_checked() {
        let build = |pairs: &[(&str, &str)]| {
            let params: BTreeMap<String, String> =
                pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
            PLUGIN.chips[0].build(&params).map(|part| part.pins()[1].width)
        };
        assert_eq!(build(&[]), Ok(15));
        assert_eq!(build(&[("width", "17"), ("taps", "0 5")]), Ok(17));
        assert!(build(&[("width", "1")]).unwrap_err().contains("width"));
        assert!(build(&[("taps", "")]).unwrap_err().contains("taps"));
        assert!(build(&[("taps", "15")]).unwrap_err().contains("taps"));
        assert!(build(&[("taps", "one")]).unwrap_err().contains("taps"));
        assert!(build(&[("seed", "0")]).unwrap_err().contains("seed"));
    }

    /// The example circuit's own tests pass with the plugin installed.
    #[test]
    fn the_example_circuit_passes_its_tests() {
        dls_plugin_api::install(&PLUGIN).unwrap();
        let file =
            dls_format::CircuitFile::load(Path::new(env!("CARGO_MANIFEST_DIR")).join("noise.ron")).unwrap();
        let reports = file.run_tests();
        assert_eq!(reports.len(), 2);
        for report in reports {
            assert!(report.passed(), "{report}");
        }
    }
}
