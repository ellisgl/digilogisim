//! The Digilogisim editor: `digilogisim [FILE]`. See [`USAGE`] for its
//! options, none of which opens a window.

#[cfg(not(target_arch = "wasm32"))]
use std::{
    ffi::{OsStr, OsString},
    path::PathBuf,
    process::ExitCode,
    time::Duration,
};

#[cfg(not(target_arch = "wasm32"))]
const USAGE: &str = "\
Usage: digilogisim [FILE]
       digilogisim --measure TIME [--panel] [--hz RATE] FILE

Opens the Digilogisim editor, with the circuit in FILE (.ron) if given.

Options:
  -h, --help        Print this help
  -V, --version     Print the version
  --measure TIME    Open no window: print how fast the editor simulates and
                    draws the circuit, over TIME (such as 2s)
  --panel           With --measure: show the front panel
  --hz RATE         With --measure: draw as on a screen that refreshes RATE
                    times a second

To check, test, run or compile circuits without the editor, use dls.";

/// What the command line asks for.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, PartialEq)]
enum Command {
    Edit(Option<PathBuf>),
    Measure { file: PathBuf, time: Duration, panel: bool, refresh: Option<Duration> },
    Help,
    Version,
}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let done = match parse(&args) {
        Ok(Command::Edit(file)) => dls_gui::run(file),
        Ok(Command::Measure { file, time, panel, refresh }) => measure(file, time, panel, refresh),
        Ok(Command::Help) => {
            println!("{USAGE}");
            Ok(())
        }
        Ok(Command::Version) => {
            println!("digilogisim {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Err(e) => Err(format!("{e}\nSee digilogisim --help.")),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn parse(args: &[OsString]) -> Result<Command, String> {
    let (mut file, mut time, mut panel, mut refresh) = (None, None, false, None);
    let mut args = args.iter();
    let mut options = true;
    while let Some(arg) = args.next() {
        let mut value = |what: &str| {
            let text = args.next().ok_or_else(|| format!("{} needs {what}", arg.display()))?;
            Ok::<_, String>(text.to_string_lossy())
        };
        match arg.to_str() {
            // What follows is a file, whatever it is called.
            Some("--") if options => options = false,
            Some("-h" | "--help") if options => return Ok(Command::Help),
            Some("-V" | "--version") if options => return Ok(Command::Version),
            Some("--measure") if options => {
                let text = value("a time, such as 2s")?;
                let found = dls_core::parse_time(&text).map_err(|e| e.to_string())?;
                time = Some(Duration::from_nanos(found / dls_core::NS));
            }
            Some("--panel") if options => panel = true,
            Some("--hz") if options => {
                let text = value("a rate, such as 60")?;
                let rate = text.parse().ok().filter(|r| (1.0..=1000.0).contains(r));
                let rate: f64 =
                    rate.ok_or_else(|| format!("--hz takes a rate from 1 to 1000, not {text}"))?;
                refresh = Some(Duration::from_secs_f64(1.0 / rate));
            }
            _ if options && is_option(arg) => return Err(format!("there is no option {}", arg.display())),
            _ if file.is_some() => return Err("only one file can be opened at a time".into()),
            _ => file = Some(PathBuf::from(arg)),
        }
    }
    match (time, file) {
        (Some(time), Some(file)) => Ok(Command::Measure { file, time, panel, refresh }),
        (Some(_), None) => Err("--measure needs a circuit file".into()),
        (None, _) if panel || refresh.is_some() => Err("--panel and --hz go with --measure".into()),
        (None, file) => Ok(Command::Edit(file)),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn is_option(arg: &OsStr) -> bool {
    arg.as_encoded_bytes().starts_with(b"-")
}

#[cfg(not(target_arch = "wasm32"))]
fn measure(file: PathBuf, time: Duration, panel: bool, refresh: Option<Duration>) -> Result<(), String> {
    let found = dls_gui::app::measure::measure(&file, time, panel, refresh)?;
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

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    fn asked(line: &str) -> Result<Command, String> {
        parse(&line.split_whitespace().map(OsString::from).collect::<Vec<_>>())
    }

    #[test]
    fn a_file_is_opened_and_an_option_is_not() {
        assert_eq!(asked(""), Ok(Command::Edit(None)));
        assert_eq!(asked("a.ron"), Ok(Command::Edit(Some("a.ron".into()))));
        assert_eq!(asked("-- --help"), Ok(Command::Edit(Some("--help".into()))));
        for line in ["--help", "-h", "a.ron --help", "--measure 1s -h"] {
            assert_eq!(asked(line), Ok(Command::Help), "{line}");
        }
        assert_eq!(asked("--version"), Ok(Command::Version));
        assert_eq!(asked("-V"), Ok(Command::Version));
        assert_eq!(asked("--halp").unwrap_err(), "there is no option --halp");
        assert!(asked("a.ron b.ron").is_err());
    }

    #[test]
    fn measuring_takes_its_options_in_any_order() {
        let (file, time) = (PathBuf::from("a.ron"), Duration::from_secs(2));
        let plain = Command::Measure { file: file.clone(), time, panel: false, refresh: None };
        assert_eq!(asked("--measure 2s a.ron"), Ok(plain));
        let refresh = Some(Duration::from_millis(20));
        let all = Command::Measure { file, time, panel: true, refresh };
        assert_eq!(asked("--measure 2s --panel --hz 50 a.ron").as_ref(), Ok(&all));
        assert_eq!(asked("a.ron --hz 50 --panel --measure 2s"), Ok(all));
        for line in [
            "--measure",
            "--measure 2s",
            "--measure soon a.ron",
            "--measure 2s --hz 0 a.ron",
            "--panel a.ron",
        ] {
            assert!(asked(line).is_err(), "{line}");
        }
    }
}
