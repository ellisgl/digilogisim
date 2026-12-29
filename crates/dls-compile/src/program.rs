//! Writing out the crate of a program that runs one circuit: what `dls
//! compile` and the editor's File > Compile both do.
//!
//! [`write`] reads a circuit file and writes the program's crate to a
//! directory: a program to run natively, or ([`Mode::Web`]) one for a
//! browser, with the page it runs on. The program is built from
//! Digilogisim's own source, so the source directory must be at hand:
//! [`source`] finds it.

use std::path::{Path, PathBuf};

use dls_format::CircuitFile;

use crate::kernel::Timing;
use crate::verify::{Needs, needs};

/// How a circuit is compiled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// The two-state kernel: as fast as it goes.
    #[default]
    Kernel,
    /// Only the gates, into the four-state simulator: slower, but with
    /// `X` and `Z` and every other part's delays, as in `dls run`.
    FourState,
    /// The two-state kernel, as [`Mode::Kernel`], built for WebAssembly
    /// to run in a browser, with `index.html` to run it on: see
    /// [`build_web`].
    Web,
}

/// The version of this crate, and of the source it can build with.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Where to download the source of [`VERSION`], as a ZIP file.
pub const SOURCE_URL: &str =
    concat!("https://github.com/ellisgl/digilogisim/archive/refs/tags/v", env!("CARGO_PKG_VERSION"), ".zip");

/// The Digilogisim source directory (the one with `crates/`) to build a
/// program against: the one `given`, or else this copy's own. That is the
/// folder `source` beside the running program, where a download has it, or
/// the directory this crate was built from. Without the source of this
/// version, the error says where to get it, and then `give`: what to do
/// with it.
pub fn source(given: Option<&Path>, give: &str) -> Result<PathBuf, String> {
    // The program itself, if a link to it was started.
    let program = std::env::current_exe().and_then(|program| program.canonicalize()).ok();
    let beside = program.as_deref().and_then(Path::parent).map(|dir| dir.join("source"));
    let built_from = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    source_or(given, beside.into_iter().chain([built_from]), give)
}

/// [`source`], with the first source among `own` as this copy's.
fn source_or(
    given: Option<&Path>,
    own: impl IntoIterator<Item = PathBuf>,
    give: &str,
) -> Result<PathBuf, String> {
    let found = match given {
        Some(dir) => Some(check_source(dir).map_err(|e| format!("{e}; {give}"))?),
        None => own.into_iter().find_map(|dir| check_source(&dir).ok()),
    };
    let wrong = match found {
        // What is written for one version need not build with another's
        // source, nor do the same.
        Some(dir) => match source_version(&dir) {
            Some(other) if other != VERSION => {
                format!("the source in {} is version {other}'s, and this is {VERSION}", dir.display())
            }
            _ => return Ok(dir),
        },
        None => "a compiled program is built from Digilogisim's source, and the folder \"source\", which a \
                 download has it in, is not beside this program"
            .to_string(),
    };
    Err(format!("{wrong}. Download version {VERSION}'s from {SOURCE_URL} and unpack it, then {give}"))
}

/// The version of the source in `dir`, as its workspace has it.
fn source_version(dir: &Path) -> Option<String> {
    let manifest = std::fs::read_to_string(dir.join("Cargo.toml")).ok()?;
    let version = manifest.lines().find_map(|line| line.strip_prefix("version = \"")?.strip_suffix('"'));
    version.map(str::to_string)
}

/// `dir` as the Digilogisim source directory, if it is one.
fn check_source(dir: &Path) -> Result<PathBuf, String> {
    let dir = dir.canonicalize().map_err(|e| format!("{}: {e}", dir.display()))?;
    if !dir.join("crates/dls-compile").is_dir() {
        return Err(format!("{} has no crates/dls-compile", dir.display()));
    }
    Ok(dir)
}

/// What came of compiling a circuit.
pub struct Written {
    /// The directory the crate was written to.
    pub out: PathBuf,
    /// The files written, by the path they were written at.
    pub files: Vec<String>,
    /// What the compiler had to say about the circuit.
    pub warnings: Vec<String>,
    /// Why the program has its parts' own delays, if it was left to the
    /// compiler and the circuit needs them.
    pub delays: Option<String>,
}

/// Compiles the circuit in `file` and writes its program's crate to `out`,
/// to be built against the Digilogisim source in `source` (see
/// [`source()`]). Files already there are overwritten; others are left.
/// The two-state kernel runs it with `timing`, or if that is `None`, with
/// the timing that it [`needs`].
pub fn write(
    file: &Path,
    out: &Path,
    source: &Path,
    mode: Mode,
    timing: Option<Timing>,
) -> Result<Written, String> {
    let circuit = file.canonicalize().map_err(|e| format!("{}: {e}", file.display()))?;
    let source = check_source(source)?;
    // The files the circuit reads, for the program to build in.
    let (loaded, read) = dls_format::files::record(|| {
        let file = CircuitFile::load(&circuit).map_err(|e| format!("{}: {e}", circuit.display()))?;
        let netlist = file.netlist().map_err(|e| format!("{}: {e}", circuit.display()))?;
        Ok::<_, String>((file, netlist))
    });
    let (loaded, netlist) = loaded?;
    if let Some(p) = crate::plugins_used(&netlist).into_iter().find(|p| p.loaded) {
        return Err(format!(
            "{}: the plugin {} was loaded from a WASM module ({}), and a compiled circuit builds its \
             plugins in from their crates: use a {} built with {}",
            circuit.display(),
            p.package,
            p.path,
            if cfg!(target_arch = "wasm32") { "Digilogisim" } else { "dls" },
            p.package
        ));
    }
    let (mut warnings, mut delays) = (Vec::new(), None);
    let files = match mode {
        Mode::Kernel | Mode::Web => {
            let emit =
                if mode == Mode::Web { crate::kernel::emit_web_program } else { crate::kernel::emit_program };
            let because = |e| format!("{}: {e}", circuit.display());
            let timing = match timing {
                Some(timing) => timing,
                None => {
                    let Needs { timing, differs } = needs(&loaded).map_err(because)?;
                    match timing {
                        Timing::Delays => delays = differs,
                        Timing::Steps => warnings.extend(differs.map(|how| {
                            format!("the program does not do all that the interactive simulator does: {how}")
                        })),
                    }
                    timing
                }
            };
            emit(netlist, timing, &circuit, &read, &source).map_err(because)?
        }
        Mode::FourState => {
            let plan = crate::plan(netlist).map_err(|e| format!("{}: {e}", circuit.display()))?;
            warnings = plan.warnings.clone();
            crate::emit_crate(&plan, &circuit, &source)
        }
    };
    let mut written = Vec::new();
    for (path, text) in &files {
        let at = out.join(path);
        if let Some(dir) = at.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        std::fs::write(&at, text).map_err(|e| format!("{}: {e}", at.display()))?;
        written.push(path.clone());
    }
    let lock = source.join("Cargo.lock");
    if lock.is_file() && !out.join("Cargo.lock").exists() {
        // The same dependency versions as Digilogisim itself.
        std::fs::copy(&lock, out.join("Cargo.lock")).map_err(|e| format!("{}: {e}", lock.display()))?;
        written.push("Cargo.lock".to_string());
    }
    Ok(Written { out: out.to_path_buf(), files: written, warnings, delays })
}

/// Builds the crate in `out` with `cargo build --release`, and gives the
/// program it built.
pub fn build(out: &Path) -> Result<PathBuf, String> {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let status = std::process::Command::new(cargo)
        .args(["build", "--release"])
        .current_dir(out)
        .status()
        .map_err(|e| format!("cannot run cargo: {e}"))?;
    if !status.success() {
        return Err("cargo build failed".into());
    }
    let name = std::fs::read_to_string(out.join("Cargo.toml"))
        .ok()
        .and_then(|text| {
            let line = text.lines().find(|l| l.starts_with("name = "))?;
            Some(line.trim_start_matches("name = ").trim_matches('"').to_string())
        })
        .ok_or_else(|| format!("{}: no crate name in Cargo.toml", out.display()))?;
    let program = out.join("target/release").join(if cfg!(windows) { name + ".exe" } else { name });
    Ok(program)
}

/// Builds the crate in `out` that [`Mode::Web`] wrote, with wasm-pack
/// ([`crate::kernel::WEB_BUILD`]), and gives the page that runs it: `out`
/// is then a site to serve.
pub fn build_web(out: &Path) -> Result<PathBuf, String> {
    let mut words = crate::kernel::WEB_BUILD.split(' ');
    let program = words.next().unwrap_or("wasm-pack");
    let status = std::process::Command::new(program).args(words).current_dir(out).status().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            "building for a browser needs wasm-pack: install it with `cargo install wasm-pack`, \
             and Rust's WebAssembly target with `rustup target add wasm32-unknown-unknown`"
                .to_string()
        } else {
            format!("cannot run wasm-pack: {e}")
        }
    })?;
    if !status.success() {
        return Err(
            "wasm-pack build failed (is the target there? `rustup target add wasm32-unknown-unknown`)".into(),
        );
    }
    Ok(out.join("index.html"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The source of another version, or none, is no use: what is said
    /// then helps.
    #[test]
    fn the_source_has_to_be_there_and_of_this_version() {
        let built_from = || PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
        let (nowhere, give) = (|| PathBuf::from("no/such/source"), "give it");
        let found = source_or(None, [nowhere(), built_from()], give).unwrap();
        assert_eq!(found, built_from().canonicalize().unwrap());
        let e = source_or(None, [nowhere(), nowhere()], give).unwrap_err();
        assert!(
            e.contains("is not beside this program") && e.contains(SOURCE_URL) && e.ends_with(give),
            "{e}"
        );

        let dir = std::env::temp_dir().join(format!("dls-compile-source-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("crates/dls-compile")).unwrap();
        let has = |version: &str| {
            let manifest = format!("[workspace]\n\n[workspace.package]\nversion = \"{version}\"\n");
            std::fs::write(dir.join("Cargo.toml"), manifest).unwrap();
        };
        has("0.1.0");
        for e in [
            source_or(Some(&dir), [built_from()], give).unwrap_err(),
            source_or(None, [dir.clone(), built_from()], give).unwrap_err(),
        ] {
            assert!(e.contains("is version 0.1.0's") && e.contains(SOURCE_URL) && e.ends_with(give), "{e}");
        }
        has(VERSION);
        let own = dir.canonicalize().unwrap();
        assert_eq!(source_or(Some(&dir), [nowhere()], give).unwrap(), own);
        assert_eq!(source_or(None, [dir.clone(), built_from()], give).unwrap(), own);
        let e = source_or(Some(&dir.join("crates")), [built_from()], give).unwrap_err();
        assert!(e.ends_with("has no crates/dls-compile; give it"), "{e}");
        std::fs::remove_dir_all(&dir).ok();
    }
}
