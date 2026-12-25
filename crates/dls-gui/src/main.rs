//! The Digilogisim editor. Usage: `digilogisim [circuit.ron]`
//!
//! `digilogisim --measure 2s [--panel] circuit.ron` opens no window, and
//! prints how fast the editor runs and draws the circuit.

#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), String> {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    if args.first().is_some_and(|a| a == "--measure") {
        return measure(&args[1..]);
    }
    dls_gui::run(args.first().map(std::path::PathBuf::from))
}

#[cfg(not(target_arch = "wasm32"))]
fn measure(args: &[std::ffi::OsString]) -> Result<(), String> {
    let (time, panel, file) = match args {
        [time, file] => (time, false, file),
        [time, panel, file] if panel == "--panel" => (time, true, file),
        _ => return Err("usage: digilogisim --measure TIME [--panel] FILE".into()),
    };
    let time = dls_core::parse_time(&time.to_string_lossy()).map_err(|e| e.to_string())?;
    let time = std::time::Duration::from_nanos(time / dls_core::NS);
    let found = dls_gui::app::measure::measure(file.as_ref(), time, panel)?;
    println!("{:.3}x real time, {:.2} ms to draw a frame", found.speed, found.frame.as_secs_f64() * 1e3);
    Ok(())
}

// The web entry point is in dls-web; this keeps the crate compiling for
// wasm32.
#[cfg(target_arch = "wasm32")]
fn main() {}
