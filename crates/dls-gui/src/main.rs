//! The Digilogisim editor. Usage: `digilogisim [circuit.ron]`
//!
//! `digilogisim --measure 2s [--panel] [--hz 60] circuit.ron` opens no
//! window, and prints how fast the editor runs and draws the circuit; with
//! `--hz`, as on a screen that refreshes so often.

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
    let usage = "usage: digilogisim --measure TIME [--panel] [--hz RATE] FILE";
    let [time, options @ .., file] = args else { return Err(usage.into()) };
    let (mut panel, mut refresh, mut options) = (false, None, options.iter());
    while let Some(option) = options.next() {
        if option == "--panel" {
            panel = true;
        } else if option == "--hz" {
            let rate = options.next().and_then(|r| r.to_str()?.parse::<f64>().ok());
            let rate = rate.filter(|r| (1.0..=1000.0).contains(r)).ok_or(usage)?;
            refresh = Some(std::time::Duration::from_secs_f64(1.0 / rate));
        } else {
            return Err(usage.into());
        }
    }
    let time = dls_core::parse_time(&time.to_string_lossy()).map_err(|e| e.to_string())?;
    let time = std::time::Duration::from_nanos(time / dls_core::NS);
    let found = dls_gui::app::measure::measure(file.as_ref(), time, panel, refresh)?;
    println!(
        "{:.3}x real time, {:.2} ms to draw a frame, {:.0} frames per second",
        found.speed,
        found.frame.as_secs_f64() * 1e3,
        found.rate
    );
    Ok(())
}

// The web entry point is in dls-web; this keeps the crate compiling for
// wasm32.
#[cfg(target_arch = "wasm32")]
fn main() {}
