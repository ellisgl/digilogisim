//! `dls`, the Digilogisim headless runner, as a library: [`main`] is the
//! whole of it. A program with plugins installs them and calls it, and is
//! `dls` with those plugins; `dls --plugin FILE` loads a plugin compiled
//! to a WASM module instead.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use clap::{Parser, Subcommand, ValueEnum};
use dls_compile::kernel::Timing;
use dls_core::analysis::combinational_loops;
use dls_core::time::FormatTime;
use dls_core::{NetId, Observer, Simulator, Time, Value, VcdWriter, parse_time};
use dls_format::CircuitFile;

#[derive(Parser)]
#[command(name = "dls", version, about = "Digilogisim digital logic simulator (headless)")]
struct Cli {
    /// Load a plugin compiled to a WASM module first. May be repeated.
    #[arg(long = "plugin", value_name = "FILE", global = true)]
    plugins: Vec<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Load a circuit and report problems such as combinational loops.
    Check {
        /// Circuit file (.ron).
        file: PathBuf,
    },
    /// Simulate a circuit.
    Run(RunArgs),
    /// Run the tests stored in circuit files. Exits with status 1 if any
    /// test fails.
    Test {
        /// Circuit files (.ron).
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },
    /// Compile a circuit to a Rust program that runs it as fast as it can:
    /// two-state, its gates, chips and memories as code of their own.
    Compile(CompileArgs),
    /// Import a circuit made with Digital (.dig), and those it uses, or the
    /// circuits of a project of Logisim or Logisim-evolution (.circ).
    Import(ImportArgs),
}

#[derive(clap::Args)]
struct ImportArgs {
    /// Circuit file (.dig or .circ).
    file: PathBuf,

    /// Directory to write the circuits to. Default: the one FILE is in, or
    /// for a .circ, which has several circuits, one beside it of its name.
    #[arg(long, value_name = "DIR")]
    out: Option<PathBuf>,

    /// Another directory to look for the circuits it uses in, such as
    /// Digital's own `lib`. May be repeated.
    #[arg(long, value_name = "DIR")]
    lib: Vec<PathBuf>,

    /// Write over files that are there already.
    #[arg(long)]
    force: bool,
}

#[derive(clap::Args)]
struct CompileArgs {
    /// Circuit file (.ron).
    file: PathBuf,

    /// Directory to write the program's crate to.
    #[arg(long, value_name = "DIR")]
    out: PathBuf,

    /// Then build it with `cargo build --release` (with `--web`, with
    /// wasm-pack).
    #[arg(long)]
    build: bool,

    /// Compile only the gates, into the four-state simulator: slower, but
    /// with `X` and `Z` and every other part's delays, as in `run`.
    #[arg(long, conflicts_with = "web")]
    four_state: bool,

    /// When what a part drives is there for others to read.
    #[arg(long, value_enum, value_name = "WHEN", default_value = "auto", conflicts_with = "four_state")]
    timing: WhichTiming,

    /// Compile it to run in a browser: a crate that builds to WebAssembly,
    /// and `index.html`, the page it runs on. Built, the directory is a
    /// site to serve.
    #[arg(long)]
    web: bool,

    /// The Digilogisim source directory (with `crates/`) the program
    /// builds against. Default: the one `dls` was built from.
    #[arg(long, value_name = "DIR")]
    crates: Option<PathBuf>,
}

/// The timing of a compiled program.
#[derive(Clone, Copy, ValueEnum)]
enum WhichTiming {
    /// As `delays`, if the circuit is seen to go wrong with `steps` in its
    /// first moments; else as `steps`.
    Auto,
    /// A step later, whatever the part: the fastest.
    Steps,
    /// After the part's own delay, as in `run`, for a circuit that depends
    /// on it: about half as fast.
    Delays,
}

#[derive(clap::Args)]
struct RunArgs {
    /// Circuit file (.ron).
    file: PathBuf,

    /// Simulate until this time, for example 10us.
    #[arg(long, value_name = "TIME")]
    until: String,

    /// Set an input part: PART=VALUE at time 0, or PART=VALUE@TIME. VALUE
    /// is 0, 1, X, Z, 0b..., 0x... or decimal. May be repeated.
    #[arg(long = "set", value_name = "PART=VALUE[@TIME]")]
    sets: Vec<String>,

    /// Write a VCD waveform file (open with GTKWave).
    #[arg(long, value_name = "FILE")]
    vcd: Option<PathBuf>,

    /// Print every change on the watched nets as it happens.
    #[arg(long)]
    trace: bool,

    /// Nets to trace and dump (comma-separated). Default: all named nets.
    #[arg(long, value_delimiter = ',', value_name = "NET,...")]
    watch: Vec<String>,

    /// Maximum delta cycles in one timestep before reporting a zero-delay
    /// loop.
    #[arg(long, value_name = "N", default_value_t = 10_000)]
    max_deltas: u32,

    /// Maximum changes of one net with no clock edge or input change in
    /// between, or `off` for circuits with intended oscillators.
    #[arg(long, value_name = "N|off", default_value = "10000")]
    osc_limit: String,
}

/// Runs `dls` with the program's arguments.
pub fn main() -> ExitCode {
    let cli = Cli::parse();
    for plugin in &cli.plugins {
        if let Err(e) = dls_plugin_host::load_file(plugin) {
            eprintln!("error: {e}");
            return ExitCode::FAILURE;
        }
    }
    let result = match cli.command {
        Command::Check { file } => check(file),
        Command::Run(args) => run(args),
        Command::Test { files } => test(files),
        Command::Compile(args) => compile(args),
        Command::Import(args) => import(args),
    };
    match result {
        Ok(code) => code,
        Err(msg) => {
            eprintln!("error: {msg}");
            ExitCode::FAILURE
        }
    }
}

fn load(file: &PathBuf) -> Result<Simulator, String> {
    let circuit =
        CircuitFile::load(file).and_then(|f| f.build()).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(Simulator::new(circuit))
}

/// Prints combinational loop warnings; returns how many there were.
fn report_loops(sim: &Simulator) -> usize {
    let loops = combinational_loops(sim);
    for parts in &loops {
        let names: Vec<&str> = parts.iter().take(12).map(|&p| sim.part_name(p)).collect();
        let more = if parts.len() > 12 { format!(" and {} more", parts.len() - 12) } else { String::new() };
        eprintln!("warning: combinational loop through {} part(s): {}{more}", parts.len(), names.join(", "));
    }
    loops.len()
}

fn check(file: PathBuf) -> Result<ExitCode, String> {
    let sim = load(&file)?;
    let loops = report_loops(&sim);
    println!(
        "{}: {} part(s), {} net(s), {} combinational loop(s)",
        file.display(),
        sim.part_count(),
        sim.nets().count(),
        loops
    );
    Ok(ExitCode::SUCCESS)
}

fn test(files: Vec<PathBuf>) -> Result<ExitCode, String> {
    let (mut passed, mut failed) = (0, 0);
    for path in &files {
        let file = CircuitFile::load(path).map_err(|e| format!("{}: {e}", path.display()))?;
        if file.tests.is_empty() {
            println!("{}: no tests", path.display());
            continue;
        }
        println!("{}:", path.display());
        for report in file.run_tests() {
            println!("  {report}");
            if report.passed() {
                passed += 1;
            } else {
                failed += 1;
            }
        }
    }
    println!("{passed} passed, {failed} failed");
    Ok(if failed == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}

/// Prints net changes, one line per net per timestep: changes within the
/// delta cycles of a timestep are merged into the net's final value.
struct Tracer {
    names: Vec<String>,
    time: Time,
    /// Changes in the current timestep, in first-change order.
    pending: Vec<(NetId, Value)>,
}

impl Tracer {
    fn flush(&mut self) {
        for (net, value) in self.pending.drain(..) {
            println!("{:>12}  {} = {value}", FormatTime(self.time).to_string(), self.names[net.index()]);
        }
    }

    fn change(&mut self, time: Time, net: NetId, value: &Value) {
        if time != self.time {
            self.flush();
            self.time = time;
        }
        match self.pending.iter_mut().find(|(n, _)| *n == net) {
            Some((_, v)) => *v = value.clone(),
            None => self.pending.push((net, value.clone())),
        }
    }
}

/// Sends changes to the tracer and / or the VCD writer.
struct Outputs<W: Write> {
    trace: Option<Tracer>,
    vcd: Option<VcdWriter<W>>,
}

impl<W: Write> Observer for Outputs<W> {
    fn net_changed(&mut self, time: Time, net: NetId, value: &Value) {
        if let Some(t) = &mut self.trace {
            t.change(time, net, value);
        }
        if let Some(vcd) = &mut self.vcd {
            vcd.net_changed(time, net, value);
        }
    }
}

fn parse_set(sim: &Simulator, text: &str) -> Result<(dls_core::PartId, Value, Time), String> {
    let bad = || format!("--set {text:?}: expected PART=VALUE or PART=VALUE@TIME");
    let (part_name, rest) = text.split_once('=').ok_or_else(bad)?;
    let (value_text, at) = match rest.split_once('@') {
        Some((v, t)) => (v, parse_time(t).map_err(|e| format!("--set {text:?}: {e}"))?),
        None => (rest, 0),
    };
    let part = sim.part(part_name).ok_or_else(|| format!("--set: no part named {part_name:?}"))?;
    let width = sim
        .input_width(part)
        .ok_or_else(|| format!("--set: part {part_name:?} is a {}, not an input", sim.part_type(part)))?;
    let value = Value::parse(value_text, width).map_err(|e| format!("--set {text:?}: {e}"))?;
    Ok((part, value, at))
}

fn run(args: RunArgs) -> Result<ExitCode, String> {
    let end = parse_time(&args.until).map_err(|e| format!("--until: {e}"))?;
    let mut sim = load(&args.file)?;
    sim.config_mut().max_deltas = args.max_deltas;
    sim.config_mut().oscillation_limit = match args.osc_limit.as_str() {
        "off" => None,
        n => Some(n.parse().map_err(|_| format!("--osc-limit: expected a number or `off`, got {n:?}"))?),
    };
    report_loops(&sim);

    for s in &args.sets {
        let (part, value, at) = parse_set(&sim, s)?;
        sim.schedule_input(part, value, at).map_err(|e| e.to_string())?;
    }

    let watched: Vec<NetId> = if args.watch.is_empty() {
        sim.nets().collect()
    } else {
        args.watch
            .iter()
            .map(|n| sim.net(n).ok_or_else(|| format!("--watch: no net named {n:?}")))
            .collect::<Result<_, _>>()?
    };

    let vcd = match &args.vcd {
        Some(path) => {
            let file = File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
            let writer = VcdWriter::new(BufWriter::new(file), &mut sim, &watched)
                .map_err(|e| format!("{}: {e}", path.display()))?;
            Some(writer)
        }
        None => None,
    };
    let trace = args.trace.then(|| {
        for &n in &watched {
            sim.watch(n);
        }
        let mut names = vec![String::new(); watched.iter().map(|n| n.index() + 1).max().unwrap_or(0)];
        for &n in &watched {
            names[n.index()] = sim.net_name(n).to_string();
        }
        Tracer { names, time: 0, pending: Vec::new() }
    });
    let mut outputs = Outputs { trace, vcd };

    let started = Instant::now();
    let result = sim.run_until(end, &mut outputs);
    let wall = started.elapsed();
    if let Some(t) = &mut outputs.trace {
        t.flush();
    }

    if let Some(vcd) = outputs.vcd.take() {
        let path = args.vcd.as_ref().unwrap();
        vcd.finish(sim.now()).map_err(|e| format!("{}: {e}", path.display()))?;
    }

    for d in sim.diagnostics() {
        eprintln!("warning: {d}");
    }
    if let Err(e) = result {
        eprintln!("error: {e}");
        return Ok(ExitCode::from(2));
    }

    println!("Final values at {}:", FormatTime(sim.now()));
    let width = watched.iter().map(|&n| sim.net_name(n).len()).max().unwrap_or(0);
    for &n in &watched {
        println!("  {:width$}  {}", sim.net_name(n), sim.value(n));
    }
    let stats = sim.stats();
    let secs = wall.as_secs_f64();
    let ratio = if secs > 0.0 { sim.now() as f64 / 1e12 / secs } else { f64::INFINITY };
    eprintln!(
        "{} events, {} net changes, {} evaluations in {:.3}s wall time ({:.3}x real time)",
        stats.events, stats.net_changes, stats.evaluations, secs, ratio
    );
    Ok(ExitCode::SUCCESS)
}

fn compile(args: CompileArgs) -> Result<ExitCode, String> {
    let source = match args.crates {
        Some(dir) => dls_compile::program::check_source(&dir)
            .map_err(|e| format!("{e}; give the source directory with --crates"))?,
        None => dls_compile::program::source_dir(),
    };
    let mode = match (args.four_state, args.web) {
        (true, _) => dls_compile::Mode::FourState,
        (_, true) => dls_compile::Mode::Web,
        _ => dls_compile::Mode::Kernel,
    };
    let timing = match args.timing {
        WhichTiming::Auto => None,
        WhichTiming::Steps => Some(Timing::Steps),
        WhichTiming::Delays => Some(Timing::Delays),
    };
    let written = dls_compile::program::write(&args.file, &args.out, &source, mode, timing)?;
    for warning in &written.warnings {
        eprintln!("warning: {warning}");
    }
    println!("{}: written to {}", args.file.display(), args.out.display());
    if let Some(how) = &written.delays {
        println!("with each part's own delay, which it needs: in steps it goes wrong ({how})");
    }
    if args.web {
        if args.build {
            let page = dls_compile::program::build_web(&args.out)?;
            println!(
                "built: {} runs it; serve {} from a web server and open it (a browser will not load it \
                 from a file), such as with `python3 -m http.server` there and http://localhost:8000",
                page.display(),
                args.out.display()
            );
        } else {
            println!("build it with `{}` in {}", dls_compile::kernel::WEB_BUILD, args.out.display());
        }
        return Ok(ExitCode::SUCCESS);
    }
    if args.build {
        dls_compile::program::build(&args.out)?;
        if args.four_state {
            println!("built: run it with `cargo run --release -- 1s` in {}", args.out.display());
        } else {
            println!(
                "built: in {},\n  `cargo run --release` runs it in a window,\n  \
                 `cargo run --release -- 1s` times a second of it,\n  \
                 `cargo run --release -- --verify` compares it with the simulator at its clock edges",
                args.out.display()
            );
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn import(args: ImportArgs) -> Result<ExitCode, String> {
    let imported = dls_import::import(&args.file, &args.lib).map_err(|e| e.to_string())?;
    let out = args.out.clone().unwrap_or_else(|| dls_import::default_dir(&args.file));
    if !args.force
        && let Some(path) = imported.already_in(&out).first()
    {
        return Err(format!(
            "{} is there already: give another directory with --out, or --force to write over it",
            path.display()
        ));
    }
    imported.write(&out).map_err(|e| e.to_string())?;
    for note in &imported.notes {
        println!("{}: {}: {}", if note.broken { "problem" } else { "note" }, note.file, note.text);
    }
    println!("wrote {}", imported.summary(&out));
    Ok(ExitCode::SUCCESS)
}
