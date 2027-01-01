//! Tests stored in a circuit file: truth tables and step-by-step scripts.
//!
//! Each test starts from a freshly built circuit that has settled after
//! power-on. Names in a test are input parts for values to set, and parts
//! (a probe, an output port, any one-pin part) or nets for values to check.
//! A clock that a test sets does not run in that test: it is worked by hand.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;

use dls_core::time::FormatTime;
use dls_core::{NetId, NullObserver, PartId, Simulator, Time, Value, parse_time};
use serde::{Deserialize, Serialize};

use crate::{CircuitFile, PartKind, PortDir, ron_options};

/// Most input bits [`CircuitFile::record_truth_table`] will enumerate.
pub const MAX_RECORD_BITS: u32 = 10;

/// How long the circuit may take to settle after inputs change.
pub const SETTLE_LIMIT: Time = 1_000_000;

/// Failure messages kept per test; the rest are only counted.
const MAX_MESSAGES: usize = 20;

/// One test in a circuit file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum TestCase {
    /// Rows of input values and the outputs they should give. Each row sets
    /// its inputs, lets the circuit settle and checks its outputs. State
    /// carries over from row to row.
    Table {
        name: String,
        inputs: Vec<String>,
        outputs: Vec<String>,
        /// One value per column, separated by spaces; `|` is ignored. An
        /// output of `-` is not checked. An input of `C` is a clock pulse:
        /// it goes to 1 and back to 0 once the other inputs are set.
        rows: Vec<String>,
    },
    /// Steps run in order.
    Script { name: String, steps: Vec<Step> },
}

impl TestCase {
    pub fn name(&self) -> &str {
        match self {
            TestCase::Table { name, .. } | TestCase::Script { name, .. } => name,
        }
    }

    /// True if it sets the input called `name`.
    fn sets(&self, name: &str) -> bool {
        match self {
            TestCase::Table { inputs, .. } => inputs.iter().any(|i| i == name),
            TestCase::Script { steps, .. } => steps.iter().any(|step| match step {
                Step::Set(values) => values.contains_key(name),
                Step::Pulse(input) => input == name,
                _ => false,
            }),
        }
    }

    /// Why a run of it that checked no value fails.
    fn checks_nothing(&self) -> &'static str {
        match self {
            TestCase::Table { .. } => "nothing is checked: the table has no output value but `-`",
            TestCase::Script { .. } => {
                "nothing is checked: the script has no `Expect` or `Until` with a value"
            }
        }
    }

    /// The test in RON, with each step or row on one line.
    pub fn to_ron(&self) -> String {
        let config = ron::ser::PrettyConfig::new().indentor("    ").new_line("\n").depth_limit(2);
        ron_options().to_string_pretty(self, config).expect("tests always serialize")
    }

    pub fn from_ron(text: &str) -> Result<TestCase, String> {
        ron_options().from_str(text).map_err(|e| e.to_string())
    }
}

/// One step of a [`TestCase::Script`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Step {
    /// Sets input parts, then lets the circuit settle.
    Set(BTreeMap<String, String>),
    /// Checks values.
    Expect(BTreeMap<String, String>),
    /// Runs for a time, such as `"10us"`.
    Run(String),
    /// Sets a one-bit input to 1 then 0, settling after each.
    Pulse(String),
    /// Runs until a value is seen, failing if it takes longer than `within`.
    Until { name: String, value: String, within: String },
}

/// What happened in one test.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestReport {
    pub name: String,
    /// Values checked.
    pub checks: usize,
    /// Checks that failed, or the reason the test stopped.
    pub failures: usize,
    /// The first failure messages.
    pub messages: Vec<String>,
}

impl TestReport {
    pub fn passed(&self) -> bool {
        self.failures == 0
    }

    fn fail(&mut self, msg: String) {
        self.failures += 1;
        if self.messages.len() < MAX_MESSAGES {
            self.messages.push(msg);
        }
    }
}

impl fmt::Display for TestReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.passed() {
            write!(f, "ok      {} ({} checks)", self.name, self.checks)?;
        } else {
            write!(f, "FAILED  {} ({} failed, {} checks)", self.name, self.failures, self.checks)?;
            for m in &self.messages {
                write!(f, "\n          {m}")?;
            }
            if self.failures > self.messages.len() {
                write!(f, "\n          ... and {} more", self.failures - self.messages.len())?;
            }
        }
        Ok(())
    }
}

impl CircuitFile {
    /// Runs every test in the file.
    pub fn run_tests(&self) -> Vec<TestReport> {
        self.tests.iter().map(|t| self.run_test(t)).collect()
    }

    /// Runs one test on a freshly built circuit.
    pub fn run_test(&self, test: &TestCase) -> TestReport {
        let mut report =
            TestReport { name: test.name().to_string(), checks: 0, failures: 0, messages: Vec::new() };
        let file = self.with_clocks_by_hand(test);
        match Bench::new(&file).and_then(|mut bench| bench.run(test, &mut report)) {
            Err(msg) => report.fail(msg),
            // Passing would say that something was found to work.
            Ok(()) if report.checks == 0 => report.fail(test.checks_nothing().into()),
            Ok(()) => {}
        }
        report
    }

    /// The circuit with a switch in place of each clock that `test` sets.
    fn with_clocks_by_hand(&self, test: &TestCase) -> Cow<'_, CircuitFile> {
        let mut file = Cow::Borrowed(self);
        for (name, entry) in &self.parts {
            if matches!(entry.kind, PartKind::Clock { .. }) && test.sets(name) {
                let switch = PartKind::Input { width: 1, initial: None };
                file.to_mut().parts.get_mut(name).expect("it is a copy").kind = switch;
            }
        }
        file
    }
}

impl CircuitFile {
    /// Builds a truth table from what the circuit does now: every
    /// combination of its input parts (switches and input ports), with the
    /// values seen on its outputs (probes, LEDs and output ports).
    pub fn record_truth_table(&self, name: &str) -> Result<TestCase, String> {
        let mut inputs = Vec::new();
        let mut outputs = Vec::new();
        for (part, entry) in &self.parts {
            match &entry.kind {
                PartKind::Input { width, .. } | PartKind::Port { dir: PortDir::In, width } => {
                    inputs.push((part.clone(), *width))
                }
                PartKind::Throw { momentary: false, .. } => inputs.push((part.clone(), 1)),
                PartKind::Probe { .. } | PartKind::Led | PartKind::Port { dir: PortDir::Out, .. } => {
                    outputs.push(part.clone())
                }
                _ => {}
            }
        }
        if inputs.is_empty() || outputs.is_empty() {
            return Err(
                "a truth table needs switches or input ports, and probes, LEDs or output ports".into()
            );
        }
        let bits: u32 = inputs.iter().map(|(_, w)| w).sum();
        if bits > MAX_RECORD_BITS {
            return Err(format!("the inputs have {bits} bits; at most {MAX_RECORD_BITS} can be recorded"));
        }
        let mut bench = Bench::new(self)?;
        let probes: Vec<Probe> = outputs.iter().map(|o| bench.probe(o)).collect::<Result<_, _>>()?;
        let mut rows = Vec::new();
        for n in 0..1u64 << bits {
            let mut cells = Vec::new();
            let mut shift = bits;
            for (part, width) in &inputs {
                shift -= width;
                let v = (n >> shift) & ((1 << width) - 1);
                let text = if *width == 1 { v.to_string() } else { format!("0x{v:X}") };
                bench.set(part, &text)?;
                cells.push(text);
            }
            bench.settle()?;
            cells.push("|".into());
            for probe in &probes {
                let value = bench.sim.value(probe.net);
                cells.push(match value.to_u64() {
                    Some(v) if probe.width > 1 => format!("0x{v:X}"),
                    _ => value.to_string(),
                });
            }
            rows.push(cells.join(" "));
        }
        Ok(TestCase::Table {
            name: name.to_string(),
            inputs: inputs.into_iter().map(|(p, _)| p).collect(),
            outputs,
            rows,
        })
    }
}

/// A circuit under test.
struct Bench<'a> {
    file: &'a CircuitFile,
    sim: Simulator,
}

/// Where a test looks for a value.
struct Probe {
    net: NetId,
    width: u32,
}

impl<'a> Bench<'a> {
    fn new(file: &'a CircuitFile) -> Result<Bench<'a>, String> {
        let circuit = file.build().map_err(|e| format!("cannot build the circuit: {e}"))?;
        let mut bench = Bench { file, sim: Simulator::new(circuit) };
        bench.settle()?;
        Ok(bench)
    }

    fn at(&self) -> String {
        format!("at {}", FormatTime(self.sim.now()))
    }

    fn settle(&mut self) -> Result<(), String> {
        self.sim
            .settle(SETTLE_LIMIT, &mut NullObserver)
            .map(|_| ())
            .map_err(|e| format!("{}: {e}", self.at()))
    }

    fn input(&self, name: &str) -> Result<(PartId, u32), String> {
        let part = self.sim.part(name).ok_or_else(|| format!("no input part named {name:?}"))?;
        let width = self
            .sim
            .input_width(part)
            .ok_or_else(|| format!("{name:?} is a {}, not an input part", self.sim.part_type(part)))?;
        Ok((part, width))
    }

    /// A part with one connected pin gives that pin's net; otherwise the
    /// name is a net's.
    fn probe(&self, name: &str) -> Result<Probe, String> {
        let net_name = match self.file.parts.get(name) {
            Some(entry) if entry.pins.len() == 1 => entry.pins.values().next().unwrap().as_str(),
            _ => name,
        };
        let net = self.sim.net(net_name).ok_or_else(|| format!("no part or net named {name:?}"))?;
        Ok(Probe { net, width: self.sim.net_width(net) })
    }

    fn set(&mut self, name: &str, text: &str) -> Result<(), String> {
        let (part, width) = self.input(name)?;
        let value = Value::parse(text, width).map_err(|e| format!("{name} = {text:?}: {e}"))?;
        self.sim.set_input(part, value).map_err(|e| e.to_string())
    }

    /// Checks a value; `-` is not checked. Problems with the test itself
    /// are errors, a wrong value is a failure.
    fn check(&self, name: &str, text: &str, report: &mut TestReport, context: &str) -> Result<(), String> {
        let probe = self.probe(name)?;
        if text.trim() == "-" {
            return Ok(());
        }
        let expected = Value::parse(text, probe.width).map_err(|e| format!("{name} = {text:?}: {e}"))?;
        report.checks += 1;
        let got = self.sim.value(probe.net);
        if *got != expected {
            report.fail(format!("{} {context}: {name} = {got}, expected {expected}", self.at()));
        }
        Ok(())
    }

    fn run(&mut self, test: &TestCase, report: &mut TestReport) -> Result<(), String> {
        match test {
            TestCase::Table { inputs, outputs, rows, .. } => {
                for (i, row) in rows.iter().enumerate() {
                    let cells: Vec<&str> = row.split_whitespace().filter(|c| *c != "|").collect();
                    if cells.len() != inputs.len() + outputs.len() {
                        return Err(format!(
                            "row {}: {} values for {} columns",
                            i + 1,
                            cells.len(),
                            inputs.len() + outputs.len()
                        ));
                    }
                    let (clocks, levels): (Vec<_>, Vec<_>) =
                        inputs.iter().zip(&cells).partition(|(_, text)| **text == "C");
                    for (name, text) in levels {
                        self.set(name, text)?;
                    }
                    self.settle()?;
                    for level in ["1", "0"].iter().filter(|_| !clocks.is_empty()) {
                        for (name, _) in &clocks {
                            self.set(name, level)?;
                        }
                        self.settle()?;
                    }
                    let context = format!("row {} ({})", i + 1, cells[..inputs.len()].join(" "));
                    for (name, text) in outputs.iter().zip(&cells[inputs.len()..]) {
                        self.check(name, text, report, &context)?;
                    }
                }
            }
            TestCase::Script { steps, .. } => {
                for (i, step) in steps.iter().enumerate() {
                    self.step(step, report, &format!("step {}", i + 1))
                        .map_err(|e| format!("step {}: {e}", i + 1))?;
                }
            }
        }
        Ok(())
    }

    fn step(&mut self, step: &Step, report: &mut TestReport, context: &str) -> Result<(), String> {
        match step {
            Step::Set(values) => {
                for (name, text) in values {
                    self.set(name, text)?;
                }
                self.settle()
            }
            Step::Expect(values) => {
                for (name, text) in values {
                    self.check(name, text, report, context)?;
                }
                Ok(())
            }
            Step::Run(duration) => {
                let d = parse_time(duration).map_err(|e| format!("Run({duration:?}): {e}"))?;
                self.sim.run_for(d, &mut NullObserver).map_err(|e| e.to_string())
            }
            Step::Pulse(name) => {
                let (_, width) = self.input(name)?;
                if width != 1 {
                    return Err(format!("Pulse({name:?}): the input is {width} bits wide, not 1"));
                }
                self.set(name, "1")?;
                self.settle()?;
                self.set(name, "0")?;
                self.settle()
            }
            Step::Until { name, value, within } => {
                let probe = self.probe(name)?;
                let expected =
                    Value::parse(value, probe.width).map_err(|e| format!("{name} = {value:?}: {e}"))?;
                let limit = parse_time(within).map_err(|e| format!("within {within:?}: {e}"))?;
                let deadline = self.sim.now().saturating_add(limit);
                report.checks += 1;
                loop {
                    if *self.sim.value(probe.net) == expected {
                        return Ok(());
                    }
                    match self.sim.next_event_time() {
                        Some(t) if t <= deadline => {
                            self.sim.step(&mut NullObserver).map_err(|e| e.to_string())?;
                        }
                        _ => {
                            let got = self.sim.value(probe.net).clone();
                            return Err(format!(
                                "{} {name} = {got}, still not {expected} after {within}",
                                self.at()
                            ));
                        }
                    }
                }
            }
        }
    }
}
