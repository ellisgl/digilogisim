//! A kernel's computations for one circuit, written out as Rust: each
//! gate and DIP chip as its own code, and each drive as the code for its
//! net, with every net, driver and reader a constant.
//!
//! The code does exactly what the kernel would, step for step, so a
//! kernel running it computes the same parts at the same steps and reaches
//! the same values.

use std::fmt::Write;
use std::path::Path;

use super::*;

/// A part's output pins that share a driver: (driver, each pin's (pin,
/// width, place in the net's word, as in `Part::shifts`)).
type BitsDrive = (u32, Vec<(usize, u32, u32)>);

/// FNV-1a: stable across Rust versions.
fn hash(text: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        h = (h ^ b as u64).wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// A name as one line of a comment.
fn comment(name: &str) -> String {
    name.replace(['\n', '\r'], " ")
}

/// Code for circuit `netlist`: a module with a `Code` for
/// [`Kernel::with_code`].
pub fn emit_code(netlist: Netlist) -> Result<String, KernelError> {
    let k = Kernel::build(netlist, |sizes| Ok(Interpreted::new(sizes)))?;
    let body = k.code_text();
    Ok(format!("{body}\npub const FINGERPRINT: u64 = {:#018x};\n", hash(&body)))
}

/// A crate name from a circuit name: lower case letters, digits and `-`.
fn crate_name(name: &str) -> String {
    let mut s: String =
        name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    s = s.trim_matches('-').to_string();
    if s.is_empty() || s.starts_with(|c: char| c.is_ascii_digit()) {
        s.insert_str(0, "circuit-");
    }
    s
}

/// What a program for one circuit is made of, whether it runs natively or
/// in a browser.
struct Program {
    /// The crate's name.
    name: String,
    title: String,
    /// The `[dependencies]` lines for the Digilogisim crates and plugins.
    dependencies: String,
    /// The code that installs the plugins, for the start of `main`.
    installs: String,
    /// The generated code, for `src/code.rs`.
    code: String,
    /// The entries of the `FILES` and `CANONICAL` tables.
    files: String,
    canonical: String,
}

impl Program {
    /// The program for circuit `netlist` (see [`emit_program`]). In a
    /// program for a `browser`, which has no disk, the paths of the files
    /// built in are written with `/` between their parts whatever the
    /// system, for `Path` there to take them apart.
    fn new(
        netlist: Netlist,
        read: &dls_format::files::Recorded,
        workspace: &Path,
        browser: bool,
    ) -> Result<Program, KernelError> {
        let name = crate_name(&netlist.name);
        let title = netlist.name.clone();
        let plugins = crate::plugins_used(&netlist);
        let code = emit_code(netlist)?;
        let files: String = read
            .files
            .iter()
            .map(|p| format!("    ({}, include_bytes!({})),\n", path_text(p, browser), path_text(p, false)))
            .collect();
        let canonical: String = read
            .canonical
            .iter()
            .map(|(from, to)| format!("    ({}, {}),\n", path_text(from, browser), path_text(to, browser)))
            .collect();
        let dep = |name: &str| {
            let path = workspace.join("crates").join(name);
            format!("{name} = {{ path = {:?} }}\n", path.display().to_string())
        };
        let dependencies = format!(
            "{}{}{}{}{}{}",
            dep("dls-core"),
            dep("dls-parts"),
            dep("dls-format"),
            dep("dls-compile"),
            dep("dls-runtime"),
            crate::plugin_dependencies(&plugins),
        );
        let installs = crate::plugin_installs(&plugins);
        Ok(Program { name, title, dependencies, installs, code, files, canonical })
    }
}

/// A path as a Rust string literal; for a browser, with `/` between its
/// parts.
fn path_text(path: &Path, browser: bool) -> String {
    let text = path.display().to_string();
    format!("{:?}", if browser { text.replace('\\', "/") } else { text })
}

/// The files of a crate whose program runs circuit `netlist` with its
/// generated code: `(path, contents)`. The program loads the circuit from
/// `circuit` when it starts, with the files it reads (`read`, as
/// [`dls_format::files::record`] listed them while the circuit was loaded
/// and flattened) built in, so that it runs where they are not. It uses
/// the Digilogisim crates in `workspace` (the directory with `crates/`).
pub fn emit_program(
    netlist: Netlist,
    circuit: &Path,
    read: &dls_format::files::Recorded,
    workspace: &Path,
) -> Result<Vec<(String, String)>, KernelError> {
    let Program { name, title, dependencies, installs, code, files, canonical } =
        Program::new(netlist, read, workspace, false)?;
    let cargo = format!(
        "[package]\nname = {name:?}\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n\
         [dependencies]\n{dependencies}\n# Not part of any workspace around it.\n[workspace]\n\n\
         [profile.release]\ncodegen-units = 1\n",
    );
    let main = format!(
        r#"//! {title:?}, compiled by dls-compile. Usage: [TIME] [--dump | --verify]
//! With no TIME, runs the circuit in a window, in real time. With one, runs
//! it that long as fast as it can and reports the speed; with --dump (and
//! a TIME, or 1s), prints every net at the end, and how many parts were
//! computed. With --verify (and a TIME, or 100ms), runs it beside the
//! interactive simulator, compares every net just before each rising clock
//! edge and exits with status 1 if any differs.

mod code;

use std::path::Path;
use std::time::Instant;

use dls_compile::kernel::Kernel;

const CIRCUIT: &str = {circuit:?};

/// The files the circuit reads, built in, so that it runs where they are
/// not: (path, contents), and (path, canonical path).
static FILES: &[(&str, &[u8])] = &[
{files}];
static CANONICAL: &[(&str, &str)] = &[
{canonical}];

fn main() {{
    dls_format::files::build_in(FILES, CANONICAL);
{installs}    let mut until = None;
    let (mut dump, mut verify, mut at_once) = (false, false, false);
    for arg in std::env::args().skip(1) {{
        match arg.as_str() {{
            "--dump" => dump = true,
            "--verify" => verify = true,
            "--at-once" => at_once = true,
            _ => until = Some(dls_core::parse_time(&arg).expect("a time, such as 1s or 20ms")),
        }}
    }}
    let file = dls_format::CircuitFile::load(Path::new(CIRCUIT)).expect("the circuit loads");
    let netlist = file.netlist().expect("the circuit builds");
    let mut k = match Kernel::with_code(netlist, code::Code::default()) {{
        Ok(k) => k,
        Err(e) => {{
            eprintln!("{{CIRCUIT}}: {{e}}");
            std::process::exit(2);
        }}
    }};
    k.settle_at_once(at_once);
    if verify {{
        let until = until.unwrap_or(100 * dls_core::MS);
        let start = Instant::now();
        match dls_compile::verify(&file, &mut k, until) {{
            Ok(verified) => {{
                println!("{{verified}}");
                let took = start.elapsed().as_secs_f64();
                eprintln!("verified {{}} in {{took:.3}} s", dls_core::format_time(until));
                std::process::exit(if verified.mismatches.is_empty() {{ 0 }} else {{ 1 }});
            }}
            Err(e) => {{
                eprintln!("{{e}}");
                std::process::exit(1);
            }}
        }}
    }}
    let Some(until) = until.or(dump.then_some(dls_core::SEC)) else {{
        if let Err(e) = dls_runtime::run(k, file) {{
            eprintln!("{{e}}");
            std::process::exit(1);
        }}
        return;
    }};
    let start = Instant::now();
    if let Err(e) = k.run_until(until) {{
        eprintln!("{{e}}");
        std::process::exit(1);
    }}
    let took = start.elapsed().as_secs_f64();
    if dump {{
        for (n, name) in k.net_names().iter().enumerate() {{
            println!("{{name}} {{:#x}}", k.value(n as u32));
        }}
        println!("evaluations {{}}", k.evaluations);
    }}
    let simulated = until as f64 / dls_core::SEC as f64;
    eprintln!("ran {{}} in {{took:.3}} s: {{:.2}}x real time", dls_core::format_time(until), simulated / took);
}}
"#,
        circuit = circuit.display().to_string(),
    );
    Ok(vec![("Cargo.toml".into(), cargo), ("src/main.rs".into(), main), ("src/code.rs".into(), code)])
}

/// The name of the JavaScript module (and, with `_bg.wasm`, of the
/// WebAssembly) that [`WEB_BUILD`] writes to `pkg/`, for `index.html` to load.
pub const WEB_MODULE: &str = "circuit";

/// The command that builds a crate [`emit_web_program`] wrote, run in its
/// directory: the program goes to `pkg/`, beside `index.html`.
pub const WEB_BUILD: &str =
    "wasm-pack build --release --target web --no-typescript --no-pack --out-dir pkg --out-name circuit";

/// The files of a crate that runs circuit `netlist` in a browser, built
/// for WebAssembly, as [`emit_program`]'s does natively: `(path,
/// contents)`. With them is `index.html`, the page it runs on; built with
/// [`WEB_BUILD`], the directory is a site to serve. Every file the circuit
/// reads is built in: a browser has no disk.
pub fn emit_web_program(
    netlist: Netlist,
    circuit: &Path,
    read: &dls_format::files::Recorded,
    workspace: &Path,
) -> Result<Vec<(String, String)>, KernelError> {
    let Program { name, title, dependencies, installs, code, files, canonical } =
        Program::new(netlist, read, workspace, true)?;
    let cargo = format!(
        "[package]\nname = {name:?}\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n\
         [lib]\ncrate-type = [\"cdylib\"]\n\n\
         [target.'cfg(target_arch = \"wasm32\")'.dependencies]\n{dependencies}\
         wasm-bindgen = \"0.2\"\nwasm-bindgen-futures = \"0.4\"\n\n\
         # Not part of any workspace around it.\n[workspace]\n\n\
         [profile.release]\ncodegen-units = 1\n",
    );
    let lib = format!(
        r#"//! {title:?}, compiled by dls-compile to run in a browser.
//!
//! Build it with
//!
//!     {WEB_BUILD}
//!
//! (`cargo install wasm-pack` and `rustup target add wasm32-unknown-unknown`
//! first, if they are not there), then serve this directory, `pkg/` and
//! `index.html` with it, from any web server, and open the page: for one
//! on this computer, `python3 -m http.server` here, then
//! http://localhost:8000. A browser will not load it from a file.

#![cfg(target_arch = "wasm32")]

mod code;

use dls_compile::kernel::Kernel;
use wasm_bindgen::prelude::*;

const CIRCUIT: &str = {circuit};

/// The files the circuit reads, built in, as there is no disk to read
/// them from: (path, contents), and (path, canonical path).
static FILES: &[(&str, &[u8])] = &[
{files}];
static CANONICAL: &[(&str, &str)] = &[
{canonical}];

/// Runs the circuit on the page's canvas, once the module loads.
#[wasm_bindgen(start)]
pub async fn start() -> Result<(), JsValue> {{
    dls_format::files::build_in(FILES, CANONICAL);
{installs}    let circuit = (|| -> Result<_, String> {{
        let file = dls_format::CircuitFile::load(CIRCUIT).map_err(|e| e.to_string())?;
        let netlist = file.netlist().map_err(|e| e.to_string())?;
        let kernel = Kernel::with_code(netlist, code::Code::default()).map_err(|e| e.to_string())?;
        Ok((kernel, file))
    }})();
    dls_runtime::start_web(circuit).await
}}
"#,
        circuit = path_text(circuit, true),
    );
    let html = format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
    <meta charset="utf-8">
    <meta name="viewport" content="width=device-width, initial-scale=1">
    <title>{page_title}</title>
    <style>
        html, body {{ margin: 0; padding: 0; height: 100%; overflow: hidden; background: #000; }}
        canvas {{ display: block; width: 100%; height: 100%; }}
        #loading {{
            position: absolute; top: 50%; left: 50%; transform: translate(-50%, -50%);
            max-width: 80%; color: #ccc; font: 16px sans-serif; text-align: center;
        }}
    </style>
</head>
<body>
    <!-- Compiled by Digilogisim. Built with wasm-pack, as src/lib.rs
         says, this directory is a site: serve it, and open this page. -->
    <canvas id="digilogisim"></canvas>
    <p id="loading">Loading {page_title}…</p>
    <noscript><p>This page needs JavaScript.</p></noscript>
    <script type="module">
        // Imported here rather than above, for a failure to load it (as
        // from a file, which a browser will not do) to be said on the page.
        import("./pkg/{WEB_MODULE}.js").then((module) => module.default()).catch((e) => {{
            const loading = document.getElementById("loading");
            if (loading) {{
                loading.textContent = location.protocol === "file:"
                    ? "Serve this folder from a web server to run it: a browser will not load it from a file. "
                        + "For one on this computer, run `python3 -m http.server` in the folder, then open http://localhost:8000."
                    : "The circuit could not load: " + e;
            }}
        }});
    </script>
</body>
</html>
"#,
        page_title = html_text(&title),
    );
    Ok(vec![
        ("Cargo.toml".into(), cargo),
        ("src/lib.rs".into(), lib),
        ("src/code.rs".into(), code),
        ("index.html".into(), html),
    ])
}

/// Text for an HTML page, with its markup characters escaped.
fn html_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
    out
}

impl<C: Code> Kernel<C> {
    /// The hash of the code generated for this kernel's circuit.
    pub(super) fn fingerprint(&self) -> u64 {
        hash(&self.code_text())
    }

    /// The generated code, but for its fingerprint.
    fn code_text(&self) -> String {
        let mut o = String::new();
        self.write_code(&mut o).expect("writing to a string");
        o
    }

    /// True for a part the generated code computes.
    fn generated(body: &Body) -> bool {
        matches!(
            body,
            Body::Gate { .. }
                | Body::Not
                | Body::Buffer
                | Body::TriState
                | Body::Split(_)
                | Body::Merge(_)
                | Body::Dip { .. }
                | Body::Rom { .. }
                | Body::Ram { .. }
        )
    }

    fn write_code(&self, o: &mut String) -> std::fmt::Result {
        // DIP chips' own state, and how their inputs start.
        let (mut fields, mut inits, mut start) = (String::new(), String::new(), String::new());
        for (i, p) in self.parts.iter().enumerate() {
            if let Body::Dip { chip, inputs, ttl, .. } = &p.body {
                writeln!(fields, "    /// {chip} {}", comment(&p.name))?;
                writeln!(fields, "    p{i}: DipState,")?;
                writeln!(inits, "            p{i}: DipState::default(),")?;
                let pins: Vec<String> = inputs
                    .iter()
                    .map(|&(net, pin, bit)| {
                        let level = if *ttl {
                            format!("(self.values[{net}] | self.floating[{net}])")
                        } else {
                            format!("self.values[{net}]")
                        };
                        let level = if bit == 0 { level } else { format!("({level} >> {bit})") };
                        format!("(({level} & 1) << {pin})")
                    })
                    .collect();
                let now = if pins.is_empty() { "0".to_string() } else { pins.join(" | ") };
                writeln!(start, "        self.p{i}.now = {now};")?;
            }
        }
        let mut computes = String::new();
        for (i, p) in self.parts.iter().enumerate() {
            if Self::generated(&p.body) {
                writeln!(computes, "            {i} => self.p{i}(init, hold),")?;
            }
        }
        let mut bits = String::new();
        for (i, p) in self.parts.iter().enumerate() {
            if let Body::Bits { codegen: Some(_), .. } = p.body {
                writeln!(bits, "            {i} => self.b{i}(part, out, call),")?;
            }
        }
        let mut drives = String::new();
        for d in 0..self.driver_net.len() {
            writeln!(drives, "            {d} => self.d{d}(v, en),")?;
        }
        write!(
            o,
            r#"// Generated by dls-compile: the kernel's state and computations for one
// circuit. Do not edit; generate it again when the circuit changes.
#![allow(clippy::all, dead_code, non_snake_case, unreachable_code, unused_imports, unused_mut, unused_parens, unused_variables)]

use dls_compile::kernel::{{Call, Core, DipState, run_bits, zeroed}};
use dls_core::{{Component, Time}};
use dls_parts::dip::bits;

const NETS: usize = {nets};
const DRIVERS: usize = {drivers};
const WORDS: usize = {words};
const PARTS: usize = {parts};

/// The circuit's state, in arrays of its own sizes: indexing them with
/// constants needs no checks.
pub struct Code {{
    values: Box<[u64; NETS]>,
    floating: Box<[u64; NETS]>,
    driver_value: Box<[u64; DRIVERS]>,
    driver_enable: Box<[u64; DRIVERS]>,
    dirty: [u64; WORDS],
    queued: Vec<u32>,
    in_queue: Box<[bool; PARTS]>,
    seen: Box<[u64; PARTS]>,
    pending: Vec<(u32, u64, u64)>,
    memories: Vec<Vec<u64>>,
{fields}}}

impl Default for Code {{
    fn default() -> Code {{
        Code {{
            values: zeroed(),
            floating: zeroed(),
            driver_value: zeroed(),
            driver_enable: zeroed(),
            dirty: [0; WORDS],
            queued: Vec::new(),
            in_queue: zeroed(),
            seen: zeroed(),
            pending: Vec::new(),
            memories: Vec::new(),
{inits}        }}
    }}
}}

impl dls_compile::kernel::Code for Code {{
    const FINGERPRINT: u64 = FINGERPRINT;

    #[inline(always)]
    fn core(&mut self) -> Core<'_> {{
        Core {{
            values: &mut self.values[..],
            floating: &mut self.floating[..],
            driver_value: &mut self.driver_value[..],
            driver_enable: &mut self.driver_enable[..],
            dirty: &mut self.dirty[..],
            queued: &mut self.queued,
            in_queue: &mut self.in_queue[..],
            seen: &mut self.seen[..],
            pending: &mut self.pending,
            memories: &mut self.memories,
        }}
    }}

    fn values(&self) -> &[u64] {{
        &self.values[..]
    }}

    fn start(&mut self) {{
{start}    }}

    #[inline]
    fn compute(&mut self, p: u32, init: bool, hold: bool) -> bool {{
        match p {{
{computes}            _ => return false,
        }}
        true
    }}

    #[inline]
    fn drive(&mut self, d: u32, v: u64, en: u64) {{
        self.drive_any(d, v, en);
    }}

    #[inline]
    fn compute_bits(&mut self, p: u32, part: &mut dyn Component, out: &mut [(u64, u64)], call: Call) -> Option<Time> {{
        match p {{
{bits}            _ => unreachable!("part {{p}} has no code of its own here"),
        }}
    }}
}}

impl Code {{
    #[inline(always)]
    fn drive_any(&mut self, d: u32, v: u64, en: u64) {{
        match d {{
{drives}            _ => {{}}
        }}
    }}

    /// As the kernel: makes the drives in `pending` from `from` on, in
    /// order, dropping the ones their drivers have already.
    #[inline(never)]
    fn drain(&mut self, from: usize) {{
        let mut i = from;
        while i < self.pending.len() {{
            let (d, v, en) = self.pending[i];
            let d = d as usize;
            if self.driver_value[d] != v || self.driver_enable[d] != en {{
                self.drive_any(d as u32, v, en);
            }}
            i += 1;
        }}
        self.pending.truncate(from);
    }}

    /// A combinational part's drive, made at the end of the step if
    /// `hold`, or now; nothing if the driver already drives it.
    #[inline(always)]
    fn put(&mut self, d: usize, v: u64, en: u64, hold: bool) {{
        if self.driver_value[d] != v || self.driver_enable[d] != en {{
            self.pending.push((d as u32, v, en));
            if !hold {{
                self.drain(self.pending.len() - 1);
            }}
        }}
    }}

    #[inline(always)]
    fn wake_sequential(&mut self, p: usize) {{
        if !self.in_queue[p] {{
            self.in_queue[p] = true;
            self.queued.push(p as u32);
        }}
    }}

"#,
            nets = self.masks.len(),
            drivers = self.driver_net.len(),
            words = self.order.len().div_ceil(64),
            parts = self.parts.len(),
        )?;
        for (i, p) in self.parts.iter().enumerate() {
            if Self::generated(&p.body) {
                self.write_part(o, i)?;
            }
            if let Body::Bits { codegen: Some(path), .. } = &p.body {
                self.write_bits(o, i, path)?;
            }
        }
        for d in 0..self.driver_net.len() {
            self.write_driver(o, d)?;
        }
        for n in 0..self.masks.len() {
            self.write_net(o, n)?;
        }
        writeln!(o, "}}")
    }

    /// Pin `pin` of part `p` as read from `plane` (`values` or
    /// `floating`): its net's word, or its bits of a word it shares.
    fn read(&self, p: &Part, pin: usize, plane: &str) -> String {
        let (n, shift, bits) = (p.nets[pin] as usize, p.shifts[pin], mask(p.widths[pin]));
        if shift & IN_RUNS != 0 {
            self.gather(&format!("self.{plane}[{n}]"), shift)
        } else if shift == 0 && bits == self.masks[n] {
            format!("self.{plane}[{n}]")
        } else if shift == 0 {
            format!("(self.{plane}[{n}] & {bits:#x})")
        } else {
            format!("(self.{plane}[{n}] >> {shift} & {bits:#x})")
        }
    }

    /// Code for the bits of a net in runs (`place`, as in `Part::shifts`)
    /// of `word`, the code for its word, in a row.
    fn gather(&self, word: &str, place: u32) -> String {
        let terms: Vec<String> = self.slots[(place & !IN_RUNS) as usize]
            .runs
            .iter()
            .map(|r| {
                let bits = match r.to {
                    0 => format!("({word} & {:#x})", mask(r.width)),
                    to => format!("({word} >> {to} & {:#x})", mask(r.width)),
                };
                if r.from == 0 { bits } else { format!("{bits} << {}", r.from) }
            })
            .collect();
        format!("({})", terms.join(" | "))
    }

    /// Code for the bits `v` of a net put at its runs (`place`, as in
    /// `Part::shifts`) of a word.
    fn spread(&self, v: &str, place: u32) -> String {
        let terms: Vec<String> = self.slots[(place & !IN_RUNS) as usize]
            .runs
            .iter()
            .map(|r| {
                let bits = match r.from {
                    0 => format!("(({v}) & {:#x})", mask(r.width)),
                    from => format!("(({v}) >> {from} & {:#x})", mask(r.width)),
                };
                if r.to == 0 { bits } else { format!("{bits} << {}", r.to) }
            })
            .collect();
        format!("({})", terms.join(" | "))
    }

    /// Part `i`'s computation.
    fn write_part(&self, o: &mut String, i: usize) -> std::fmt::Result {
        let p = &self.parts[i];
        let (val, float) =
            (|pin: usize| self.read(p, pin, "values"), |pin: usize| self.read(p, pin, "floating"));
        let kind = match &p.body {
            Body::Gate { op, .. } => format!("{op:?}"),
            Body::Dip { chip, .. } => chip.to_string(),
            Body::Not => "Not".into(),
            Body::Buffer => "Buffer".into(),
            Body::TriState => "TriState".into(),
            Body::Split(_) => "Split".into(),
            Body::Merge(_) => "Merge".into(),
            Body::Rom { .. } => "ROM".into(),
            Body::Ram { .. } => "RAM".into(),
            _ => unreachable!("only generated parts"),
        };
        // A combinational part not in a loop drives at once; the kernel
        // never holds its drives.
        let direct = !p.sequential && !p.held;
        // A pin's bits sit where its net's word puts them.
        let shifted = |pin: usize, x: &str| -> String {
            let s = p.shifts[pin];
            if s & IN_RUNS != 0 {
                self.spread(x, s)
            } else if s == 0 {
                x.to_string()
            } else {
                format!("({x}) << {s}")
            }
        };
        let put = |pin: usize, v: &str, en: &str| {
            let d = p.drivers[pin];
            let (v, en) = (shifted(pin, v), shifted(pin, en));
            if direct { format!("self.d{d}({v}, {en});") } else { format!("self.put({d}, {v}, {en}, hold);") }
        };
        writeln!(o, "    /// {kind} {}", comment(&p.name))?;
        writeln!(o, "    #[inline(always)]")?;
        writeln!(o, "    fn p{i}(&mut self, init: bool, hold: bool) {{")?;
        match &p.body {
            Body::Gate { op, inputs } => {
                let sep = match op {
                    GateOp::And | GateOp::Nand => " & ",
                    GateOp::Or | GateOp::Nor => " | ",
                    GateOp::Xor | GateOp::Xnor => " ^ ",
                };
                let terms: Vec<String> = (0..*inputs).map(val).collect();
                let v = terms.join(sep);
                let v = if matches!(op, GateOp::Nand | GateOp::Nor | GateOp::Xnor) {
                    format!("!({v})")
                } else {
                    v
                };
                writeln!(o, "        let v = {v};")?;
                writeln!(o, "        {}", put(*inputs, "v", "!0"))?;
            }
            Body::Not => {
                writeln!(o, "        let v = !{};", val(0))?;
                writeln!(o, "        {}", put(1, "v", "!0"))?;
            }
            Body::Buffer => {
                writeln!(o, "        let v = {};", val(0))?;
                writeln!(o, "        {}", put(1, "v", "!0"))?;
            }
            Body::TriState => {
                writeln!(o, "        let v = {};", val(0))?;
                writeln!(o, "        let en = if {} & 1 == 1 {{ !0 }} else {{ 0 }};", val(1))?;
                writeln!(o, "        {}", put(2, "v", "en"))?;
            }
            Body::Split(fields) => {
                writeln!(o, "        let v = {};", val(0))?;
                if !direct {
                    writeln!(o, "        let from = self.pending.len();")?;
                }
                // Fields that share a driver are driven together.
                let mut lo = 0;
                let mut groups: Vec<(u32, Vec<String>)> = Vec::new();
                for (k, &w) in fields.iter().enumerate() {
                    let d = p.drivers[k + 1];
                    let field =
                        if lo >= 64 { "0".to_string() } else { format!("(v >> {lo}) & {:#x}", mask(w)) };
                    lo += w;
                    if !groups.last().is_some_and(|g| g.0 == d) {
                        groups.push((d, Vec::new()));
                    }
                    groups.last_mut().unwrap().1.push(shifted(k + 1, &field));
                }
                for (d, terms) in groups {
                    let en = self.driver_mask[d as usize];
                    writeln!(o, "        let x = {};", terms.join(" | "))?;
                    if direct {
                        writeln!(o, "        self.d{d}(x, {en:#x});")?;
                    } else {
                        writeln!(
                            o,
                            "        if self.driver_value[{d}] != x || self.driver_enable[{d}] != {en:#x} {{ self.pending.push(({d}, x, {en:#x})); }}"
                        )?;
                    }
                }
                if !direct {
                    writeln!(o, "        if !hold {{ self.drain(from); }}")?;
                }
            }
            Body::Merge(fields) => {
                let mut lo = 0;
                let mut terms = Vec::new();
                for (k, &w) in fields.iter().enumerate() {
                    if lo < 64 {
                        terms.push(format!("(({} & {:#x}) << {lo})", val(k), mask(w)));
                    }
                    lo += w;
                }
                let v = if terms.is_empty() { "0".to_string() } else { terms.join(" | ") };
                writeln!(o, "        let v = {v};")?;
                writeln!(o, "        {}", put(fields.len(), "v", "!0"))?;
            }
            Body::Dip { chip, outputs, open_collector, .. } => {
                let f = dls_parts::dip::bits::code_fn(chip).expect("a DIP chip with code names its function");
                writeln!(o, "        let s = &mut self.p{i};")?;
                writeln!(o, "        let now = s.now;")?;
                writeln!(o, "        s.pins.before = if init {{ now }} else {{ s.seen }};")?;
                writeln!(o, "        s.seen = now;")?;
                writeln!(o, "        s.pins.now = now;")?;
                writeln!(o, "        bits::{f}(&mut s.pins);")?;
                if *open_collector == 0 {
                    writeln!(o, "        let en = s.pins.enabled;")?;
                } else {
                    writeln!(o, "        let en = s.pins.enabled & !(s.pins.out & {open_collector:#x});")?;
                }
                writeln!(o, "        let changed = (s.pins.out ^ s.out) | (en ^ s.enabled);")?;
                writeln!(o, "        if changed == 0 && !init {{ return; }}")?;
                writeln!(o, "        s.out = s.pins.out;")?;
                writeln!(o, "        s.enabled = en;")?;
                writeln!(o, "        let (o, e) = (s.out, en);")?;
                if !direct {
                    writeln!(o, "        let from = self.pending.len();")?;
                }
                for (d, watch, pins) in outputs {
                    // The pins of one driver are driven together.
                    let bit = |x: char, (n, shift): (u8, u32)| {
                        if shift == 0 {
                            format!("(({x} >> {n}) & 1)")
                        } else {
                            format!("(({x} >> {n}) & 1) << {shift}")
                        }
                    };
                    let join = |x: char| pins.iter().map(|&p| bit(x, p)).collect::<Vec<_>>().join(" | ");
                    let (v, en) = (join('o'), join('e'));
                    let drive = if direct {
                        format!("self.d{d}({v}, {en});")
                    } else {
                        format!("self.pending.push(({d}, {v}, {en}));")
                    };
                    writeln!(o, "        if init || changed & {watch:#x} != 0 {{ {drive} }}")?;
                }
                if !direct {
                    writeln!(o, "        if !hold {{ self.drain(from); }}")?;
                }
            }
            Body::Rom { mem } => {
                let len = self.memory_lens[*mem as usize];
                writeln!(o, "        let (v, en) = if ({} | {}) & 1 == 1 {{", val(1), float(1))?;
                writeln!(
                    o,
                    "            (self.memories[{mem}][{} as usize & {:#x}], {:#x})",
                    val(0),
                    len - 1,
                    mask(p.widths[2])
                )?;
                writeln!(o, "        }} else {{ (0, 0) }};")?;
                writeln!(o, "        {}", put(2, "v", "en"))?;
            }
            Body::Ram { mem, .. } => {
                let len = self.memory_lens[*mem as usize];
                writeln!(o, "        let now = {} & 1 == 1;", val(3))?;
                writeln!(o, "        let addr = {} as usize & {:#x};", val(0), len - 1)?;
                // Its clock's level is kept in `seen` as the pin and
                // one, as the kernel keeps it.
                writeln!(o, "        let before = self.seen[{i}] & 0x10 != 0;")?;
                writeln!(o, "        self.seen[{i}] = (now as u64) << 4;")?;
                writeln!(o, "        if !init && !before && now && {} & 1 == 1 {{", val(2))?;
                writeln!(o, "            self.memories[{mem}][addr] = {};", val(1))?;
                writeln!(o, "        }}")?;
                writeln!(o, "        let (v, en) = if ({} | {}) & 1 == 1 {{", val(4), float(4))?;
                writeln!(o, "            (self.memories[{mem}][addr], {:#x})", mask(p.widths[5]))?;
                writeln!(o, "        }} else {{ (0, 0) }};")?;
                // A sequential part's drives always wait, as in the kernel.
                let d = p.drivers[5];
                let (v, en) = (shifted(5, "v"), shifted(5, "en"));
                writeln!(
                    o,
                    "        if hold {{ self.pending.push(({d}, {v}, {en})); }} else {{ self.d{d}({v}, {en}); }}"
                )?;
            }
            _ => unreachable!("only generated parts"),
        }
        writeln!(o, "    }}\n")
    }

    /// Part `i`'s computation by its own two-state code, as the type
    /// `path`: the kernel's, with the part's nets and drivers written out.
    fn write_bits(&self, o: &mut String, i: usize, path: &str) -> std::fmt::Result {
        let p = &self.parts[i];
        let pins = p.nets.len();
        let values: Vec<String> = (0..pins).map(|pin| self.read(p, pin, "values")).collect();
        let floating: Vec<String> = (0..pins).map(|pin| self.read(p, pin, "floating")).collect();
        writeln!(o, "    /// {path} {}", comment(&p.name))?;
        writeln!(o, "    #[inline(always)]")?;
        writeln!(
            o,
            "    fn b{i}(&mut self, part: &mut dyn Component, out: &mut [(u64, u64)], call: Call) -> Option<Time> {{"
        )?;
        writeln!(o, "        let values: [u64; {pins}] = [{}];", values.join(", "))?;
        writeln!(o, "        let floating: [u64; {pins}] = [{}];", floating.join(", "))?;
        // Its clocks that have risen since it was last computed: their
        // levels are kept in `seen` as the pin and one, so that a fall
        // can be noted there without computing the part.
        let clocks = match &p.body {
            Body::Bits { clocks, .. } => *clocks,
            _ => 0,
        };
        let call = if clocks == 0 {
            "call".to_string()
        } else {
            let now = (0..64)
                .filter(|pin| clocks >> pin & 1 == 1)
                .map(|pin| format!("((values[{pin}] & 1) << {})", pin + 1))
                .collect::<Vec<_>>()
                .join(" | ");
            writeln!(o, "        let now = {now};")?;
            writeln!(o, "        let rose = (now & !self.seen[{i}]) >> 1;")?;
            writeln!(o, "        self.seen[{i}] = now;")?;
            "Call { rose, ..call }".to_string()
        };
        writeln!(
            o,
            "        let wake = run_bits::<{path}>(part, &values, &floating, out, {call}, {:?});",
            p.name
        )?;
        // As the kernel: a changed drive is made at once, or at the end of
        // the step if held; a held drive waits even if unchanged.
        let direct = !p.sequential && !p.held;
        if !direct {
            writeln!(o, "        let from = self.pending.len();")?;
        }
        // Pins that share a driver are driven together.
        let mut groups: Vec<BitsDrive> = Vec::new();
        for (k, ((&d, &w), &shift)) in p.drivers.iter().zip(&p.widths).zip(&p.shifts).enumerate() {
            if d == NONE {
                continue;
            }
            if !groups.last().is_some_and(|g| g.0 == d) {
                groups.push((d, Vec::new()));
            }
            groups.last_mut().unwrap().1.push((k, w, shift));
        }
        for (d, pins) in groups {
            let join = |which: usize| {
                pins.iter()
                    .map(|&(k, w, shift)| {
                        let x = format!("out[{k}].{which}");
                        if shift & IN_RUNS != 0 {
                            self.spread(&x, shift)
                        } else if shift == 0 {
                            format!("({x} & {:#x})", mask(w))
                        } else {
                            format!("(({x} << {shift}) & {:#x})", mask(w) << shift)
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(" | ")
            };
            writeln!(o, "        let (v, en) = ({}, {});", join(0), join(1))?;
            if direct {
                writeln!(
                    o,
                    "        if self.driver_value[{d}] != v || self.driver_enable[{d}] != en {{ self.d{d}(v, en); }}"
                )?;
            } else {
                writeln!(
                    o,
                    "        if call.hold || self.driver_value[{d}] != v || self.driver_enable[{d}] != en {{ self.pending.push(({d}, v, en)); }}"
                )?;
            }
        }
        if !direct {
            writeln!(o, "        if !call.hold {{ self.drain(from); }}")?;
        }
        writeln!(o, "        wake")?;
        writeln!(o, "    }}\n")
    }

    /// Driver `d`: its value, then its net.
    fn write_driver(&self, o: &mut String, d: usize) -> std::fmt::Result {
        let n = self.driver_net[d] as usize;
        writeln!(o, "    #[inline(always)]")?;
        writeln!(o, "    fn d{d}(&mut self, v: u64, en: u64) {{")?;
        writeln!(o, "        if self.driver_value[{d}] == v && self.driver_enable[{d}] == en {{ return; }}")?;
        writeln!(o, "        self.driver_value[{d}] = v;")?;
        writeln!(o, "        self.driver_enable[{d}] = en;")?;
        // The bus taps on the net, but for the tap's own driver.
        let (s, e) = self.watcher_ranges[n];
        for &(code, own) in &self.watchers[s as usize..e as usize] {
            if d as u32 != own && d as u32 != own + 1 {
                let rank = (code & INDEX) as usize;
                writeln!(o, "        self.dirty[{}] |= {:#x};", rank / 64, 1u64 << (rank % 64))?;
            }
        }
        match self.resolve[n] {
            Resolve::Direct => writeln!(o, "        self.n{n}(v & {:#x}, 0);", self.masks[n])?,
            // A driver of some bits of a net works those bits out again,
            // and no others.
            _ => {
                let bits = self.driver_mask[d];
                if bits == self.masks[n] {
                    writeln!(o, "        self.r{n}();")?
                } else {
                    writeln!(o, "        self.r{n}_{bits:x}();")?
                }
            }
        }
        writeln!(o, "    }}\n")
    }

    /// Net `n`: resolved from its drivers, if it has several or ones that
    /// let go, and what a change of it updates and wakes.
    fn write_net(&self, o: &mut String, n: usize) -> std::fmt::Result {
        let (s, e) = self.driver_ranges[n];
        if s == e {
            return Ok(());
        }
        let m = self.masks[n];
        if !matches!(self.resolve[n], Resolve::Direct) {
            let drivers = &self.net_drivers[s as usize..e as usize];
            let place = |d: u32| self.driver_mask[d as usize];
            // The whole net, and each run of its bits that a driver of
            // only those bits drives: the net is shared through bus taps
            // or wiring, and such a driver's change is a change of them.
            let mut runs = vec![m];
            for &d in drivers {
                if !runs.contains(&place(d)) {
                    runs.push(place(d));
                }
            }
            for bits in runs {
                let (mut strong, mut weak) = (Vec::new(), Vec::new());
                for &d in drivers.iter().filter(|&&d| place(d) & bits != 0) {
                    if self.driver_weak[d as usize] { &mut weak } else { &mut strong }.push(d);
                }
                let or = |ds: &[u32], f: &dyn Fn(u32) -> String| -> String {
                    if ds.is_empty() {
                        "0".to_string()
                    } else {
                        ds.iter().map(|&d| f(d)).collect::<Vec<_>>().join(" | ")
                    }
                };
                // A driver of the whole net as it is; one of some bits,
                // its bits where they are.
                let whole = |d: u32| self.driver_mask[d as usize] == m;
                let value = |d: u32| {
                    let of = self.driver_mask[d as usize];
                    if whole(d) {
                        format!("(dv[{d}] & de[{d}])")
                    } else {
                        format!("(dv[{d}] & de[{d}] & {of:#x})")
                    }
                };
                let enable = |d: u32| {
                    let of = self.driver_mask[d as usize];
                    if whole(d) { format!("de[{d}]") } else { format!("(de[{d}] & {of:#x})") }
                };
                writeln!(o, "    #[inline(always)]")?;
                if bits == m {
                    writeln!(o, "    fn r{n}(&mut self) {{")?;
                } else {
                    writeln!(o, "    fn r{n}_{bits:x}(&mut self) {{")?;
                }
                writeln!(o, "        let (dv, de) = (&*self.driver_value, &*self.driver_enable);")?;
                writeln!(o, "        let strong: u64 = {};", or(&strong, &value))?;
                writeln!(o, "        let strong_en: u64 = {};", or(&strong, &enable))?;
                writeln!(o, "        let weak: u64 = {};", or(&weak, &value))?;
                writeln!(o, "        let weak_en: u64 = {};", or(&weak, &enable))?;
                writeln!(
                    o,
                    "        let v = ((strong & strong_en) | (weak & weak_en & !strong_en)) & {bits:#x};"
                )?;
                writeln!(o, "        let f = !strong_en & !weak_en & {bits:#x};")?;
                if bits == m {
                    writeln!(o, "        self.n{n}(v, f);")?;
                } else {
                    writeln!(
                        o,
                        "        self.n{n}((self.values[{n}] & {keep:#x}) | v, (self.floating[{n}] & {keep:#x}) | f);",
                        keep = m & !bits
                    )?;
                }
                writeln!(o, "    }}\n")?;
            }
        }
        // Readers, with the bits each reads: of a net shared through bus
        // taps, only those reading bits that changed are woken.
        let (rs, re) = self.reader_ranges[n];
        let readers: Vec<(u32, u64)> =
            (rs as usize..re as usize).map(|i| (self.net_readers[i], self.reader_masks[i])).collect();
        let shared = readers.iter().any(|&(_, read)| read != m);
        writeln!(o, "    /// {}", comment(&self.word_names[n]))?;
        writeln!(o, "    #[inline(always)]")?;
        writeln!(o, "    fn n{n}(&mut self, v: u64, f: u64) {{")?;
        if shared {
            writeln!(o, "        let c = (v ^ self.values[{n}]) | (f ^ self.floating[{n}]);")?;
            writeln!(o, "        if c == 0 {{ return; }}")?;
        } else {
            writeln!(o, "        if v == self.values[{n}] && f == self.floating[{n}] {{ return; }}")?;
        }
        writeln!(o, "        self.values[{n}] = v;")?;
        writeln!(o, "        self.floating[{n}] = f;")?;
        // DIP chips' input pins on the net: in a shared net, those on
        // the bits that changed.
        let (ds, de) = self.dip_ranges[n];
        let pins = &self.dip_pins[ds as usize..de as usize];
        let mut bits: Vec<u64> = pins.iter().map(|entry| entry >> 8 & 0x3f).collect();
        bits.sort_unstable();
        bits.dedup();
        for at in bits {
            let by_bit = shared && m != 1;
            if by_bit {
                writeln!(o, "        if c & {:#x} != 0 {{", 1u64 << at)?;
            }
            for &entry in pins.iter().filter(|&&entry| entry >> 8 & 0x3f == at) {
                let (part, pin, ttl) = (entry >> 16, entry >> 1 & 0x7f, entry & 1 == 1);
                let level = if ttl { "(v | f)" } else { "v" };
                let level = if at == 0 { level.to_string() } else { format!("({level} >> {at})") };
                let indent = if by_bit { "    " } else { "" };
                writeln!(
                    o,
                    "        {indent}self.p{part}.now = (self.p{part}.now & !(1 << {pin})) | (({level} & 1) << {pin});"
                )?;
            }
            if by_bit {
                writeln!(o, "        }}")?;
            }
        }
        // Combinational readers by word of `dirty` (and by the bits they
        // read), then sequential ones in the kernel's order.
        let when = |read: u64, wake: String| {
            if read == m { wake } else { format!("if c & {read:#x} != 0 {{ {wake} }}") }
        };
        let mut words: Vec<(usize, u64, u64)> = Vec::new();
        for &(code, read) in readers.iter().filter(|&&(c, _)| c & SEQUENTIAL == 0) {
            let r = (code & INDEX) as usize;
            match words.iter_mut().find(|(w, of, _)| *w == r / 64 && *of == read) {
                Some((_, _, bits)) => *bits |= 1 << (r % 64),
                None => words.push((r / 64, read, 1 << (r % 64))),
            }
        }
        for (w, read, bits) in words {
            writeln!(o, "        {}", when(read, format!("self.dirty[{w}] |= {bits:#x};")))?;
        }
        for &(code, read) in readers.iter().filter(|&&(c, _)| c & SEQUENTIAL != 0) {
            let p = code & INDEX;
            let clock = (code >> CLOCK_SHIFT) & 0x7f;
            let wake = if clock != 0 {
                // A clock that falls is noted without computing the part:
                // a DIP chip's level is kept with its pins, another
                // part's in `seen`.
                let note = match self.parts[p as usize].body {
                    Body::Dip { .. } => format!("self.p{p}.seen &= !(1 << {clock});"),
                    _ => format!("self.seen[{p}] &= !(1 << {clock});"),
                };
                format!("if v & {read:#x} == 0 {{ {note} }} else {{ self.wake_sequential({p}); }}")
            } else {
                format!("self.wake_sequential({p});")
            };
            writeln!(o, "        {}", when(read, wake))?;
        }
        writeln!(o, "    }}\n")
    }
}
