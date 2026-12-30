//! Programs for one circuit, native and for a browser: crates made of its
//! generated code (see [`code`](super::code)) and what runs it.

use std::path::Path;

use super::profile::Profile;
use super::*;

/// FNV-1a: stable across Rust versions.
pub(super) fn hash(text: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        h = (h ^ b as u64).wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// Code for circuit `netlist`, run with `timing`: a module with a `Code` for
/// [`Kernel::with_code`].
pub fn emit_code(netlist: Netlist, timing: Timing) -> Result<String, KernelError> {
    let host = Host::build(netlist, timing)?;
    let fingerprint = host.fingerprint(timing);
    let body = match timing {
        Timing::Steps => {
            let (host, profile) = Profile::of(host);
            host.code_text(Some(&profile))
        }
        Timing::Delays => host.delays_text(),
    };
    Ok(format!("{body}\npub const FINGERPRINT: u64 = {fingerprint:#018x};\n"))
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
    /// The `[features]` section, if it has one.
    features: &'static str,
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
    /// The program for circuit `netlist`, run with `timing` (see
    /// [`emit_program`]). In a
    /// program for a `browser`, which has no disk, the paths of the files
    /// built in are written with `/` between their parts whatever the
    /// system, for `Path` there to take them apart.
    fn new(
        netlist: Netlist,
        timing: Timing,
        circuit: &Path,
        read: &dls_format::files::Recorded,
        workspace: &Path,
        browser: bool,
    ) -> Result<Program, KernelError> {
        let name = crate_name(&netlist.name);
        let title = netlist.name.clone();
        let plugins = crate::plugins_used(&netlist);
        let is_joystick = |kind: &PartKind| matches!(kind, PartKind::Chip { name, .. } if name == "joystick");
        let takes_pads = netlist.parts.iter().filter_map(|p| p.kind.as_ref()).any(is_joystick)
            || dls_format::CircuitFile::load(circuit)
                .is_ok_and(|file| file.panel.is_some_and(|p| p.parts.values().any(|p| p.pad.is_some())));
        let code = emit_code(netlist, timing)?;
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
        let path = |name: &str| workspace.join("crates").join(name).display().to_string();
        let dep = |name: &str| format!("{name} = {{ path = {:?} }}\n", path(name));
        // Game pads need libudev on Linux: only for a circuit they can play.
        let runtime =
            format!("dls-runtime = {{ path = {:?}, default-features = false }}\n", path("dls-runtime"));
        let features = match takes_pads {
            true => {
                "[features]\ndefault = [\"gamepad\"]\n\
                 # Game pads work the circuit. On Linux this needs libudev's headers\n\
                 # (libudev-dev) to build; --no-default-features leaves it out.\n\
                 gamepad = [\"dls-runtime/gamepad\"]\n\n"
            }
            false => "",
        };
        let dependencies = format!(
            "{}{}{}{}{}{}",
            dep("dls-core"),
            dep("dls-parts"),
            dep("dls-format"),
            dep("dls-compile"),
            runtime,
            crate::plugin_dependencies(&plugins),
        );
        let installs = crate::plugin_installs(&plugins);
        Ok(Program { name, title, features, dependencies, installs, code, files, canonical })
    }
}

/// A path as a Rust string literal; for a browser, with `/` between its
/// parts.
fn path_text(path: &Path, browser: bool) -> String {
    let text = path.display().to_string();
    format!("{:?}", if browser { text.replace('\\', "/") } else { text })
}

/// The files of a crate whose program runs circuit `netlist` with its
/// generated code, for `timing`: `(path, contents)`. The program loads the
/// circuit from
/// `circuit` when it starts, with the files it reads (`read`, as
/// [`dls_format::files::record`] listed them while the circuit was loaded
/// and flattened) built in, so that it runs where they are not. It uses
/// the Digilogisim crates in `workspace` (the directory with `crates/`).
pub fn emit_program(
    netlist: Netlist,
    timing: Timing,
    circuit: &Path,
    read: &dls_format::files::Recorded,
    workspace: &Path,
) -> Result<Vec<(String, String)>, KernelError> {
    let Program { name, title, features, dependencies, installs, code, files, canonical } =
        Program::new(netlist, timing, circuit, read, workspace, false)?;
    let cargo = format!(
        "[package]\nname = {name:?}\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n\
         {features}[dependencies]\n{dependencies}\n# Not part of any workspace around it.\n[workspace]\n\n\
         [profile.release]\ncodegen-units = 1\n",
    );
    let main = format!(
        r#"//! {title:?}, compiled by dls-compile. Usage: [TIME] [--dump | --verify] [--rom [NAME=]FILE]... [--saves FOLDER]
//! With no TIME, runs the circuit in a window, in real time. With one, runs
//! it that long as fast as it can and reports the speed; with --dump (and
//! a TIME, or 1s), prints every net at the end, and how many parts were
//! computed. With --verify (and a TIME, or 100ms), runs it beside the
//! interactive simulator, compares every net just before each rising clock
//! edge and exits with status 1 if any differs. With --rom, memory NAME starts
//! with the image in FILE in place of its own; NAME can be left out if there
//! is only one. The window keeps what the circuit's saved memories hold
//! beside the program, or in FOLDER with --saves; the other ways to run it
//! start with the circuit's own contents and keep nothing.

mod code;

use std::path::Path;
use std::time::Instant;

use dls_compile::kernel::{{Kernel, Timing}};

const CIRCUIT: &str = {circuit:?};

/// The files the circuit reads, built in, so that it runs where they are
/// not: (path, contents), and (path, canonical path).
static FILES: &[(&str, &[u8])] = &[
{files}];
static CANONICAL: &[(&str, &str)] = &[
{canonical}];

const USAGE: &str = "usage: [TIME] [--dump | --verify] [--rom [NAME=]FILE]... [--saves FOLDER]";

/// Says why the program cannot run, and ends it.
fn fail(why: impl std::fmt::Display) -> ! {{
    eprintln!("{{why}}");
    std::process::exit(2);
}}

fn main() {{
    dls_format::files::build_in(FILES, CANONICAL);
{installs}    let mut until = None;
    let (mut dump, mut verify, mut roms, mut saves) = (false, false, Vec::new(), None);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {{
        match arg.as_str() {{
            "--dump" => dump = true,
            "--verify" => verify = true,
            "--rom" => roms.push(args.next().unwrap_or_else(|| fail("--rom needs a file"))),
            "--saves" => saves = Some(args.next().unwrap_or_else(|| fail("--saves needs a folder")).into()),
            _ => match dls_core::parse_time(&arg) {{
                Ok(time) => until = Some(time),
                Err(_) => fail(format!("{{arg}}: not an option, or a time such as 1s or 20ms\n{{USAGE}}")),
            }},
        }}
    }}
    let mut file = dls_format::CircuitFile::load(Path::new(CIRCUIT)).unwrap_or_else(|e| fail(e));
    for rom in roms {{
        file.set_image_option(&rom).unwrap_or_else(|e| fail(e));
    }}
    let netlist = file.netlist().unwrap_or_else(|e| fail(e));
    let mut k = match Kernel::with_code(netlist, code::Code::default()) {{
        Ok(k) => k,
        Err(e) => fail(format!("{{CIRCUIT}}: {{e}}")),
    }};
    if verify {{
        let until = until.unwrap_or(100 * dls_core::MS);
        let start = Instant::now();
        match dls_compile::verify(&file, &mut k, until) {{
            Ok(verified) => {{
                println!("{{verified}}");
                let took = start.elapsed().as_secs_f64();
                eprintln!("verified {{}} in {{took:.3}} s", dls_core::format_time(until));
                if verified.mismatches.is_empty() {{
                    return;
                }}
                if k.timing() == Timing::Steps {{
                    eprintln!("this program has no part's own delay: compiled with `--timing delays`, it does");
                }}
                std::process::exit(1);
            }}
            Err(e) => {{
                eprintln!("{{e}}");
                std::process::exit(1);
            }}
        }}
    }}
    let Some(until) = until.or(dump.then_some(dls_core::SEC)) else {{
        if let Err(e) = dls_runtime::run(k, file, saves) {{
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
        println!("evaluations {{}}", k.evaluations());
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
    timing: Timing,
    circuit: &Path,
    read: &dls_format::files::Recorded,
    workspace: &Path,
) -> Result<Vec<(String, String)>, KernelError> {
    let Program { name, title, features, dependencies, installs, code, files, canonical } =
        Program::new(netlist, timing, circuit, read, workspace, true)?;
    let cargo = format!(
        "[package]\nname = {name:?}\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n\
         {features}[lib]\ncrate-type = [\"cdylib\"]\n\n\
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
