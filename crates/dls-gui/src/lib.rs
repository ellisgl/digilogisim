//! Digilogisim schematic editor.
//!
//! The editing model (`model`, `symbol`, `route`) is independent of the UI
//! toolkit so it can be unit-tested. `canvas` draws it with egui and `app`
//! is the editor window.

pub mod app;
pub mod audio;
mod bend;
pub mod bindings;
pub mod canvas;
pub mod controls;
pub mod deck;
pub mod devices;
pub mod drawn;
pub mod export;
pub mod extract;
pub mod gamepads;
pub mod model;
pub mod panel;
pub mod route;
pub mod saves;
pub mod slots;
pub mod sockets;
pub use dls_format::symbol;
pub mod terminal;
pub mod theme;
pub mod waves;
pub mod zip;

/// The program's name, which its data folder is called after.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const APP: &str = "Digilogisim";

/// Runs the editor in a window of its own, opening the circuit `open` if
/// it is given. A program with plugins installs them first: this is the
/// whole editor otherwise.
#[cfg(not(target_arch = "wasm32"))]
pub fn run(open: Option<std::path::PathBuf>) -> Result<(), String> {
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title(APP)
            .with_inner_size([1200.0, 800.0])
            .with_min_inner_size([480.0, 320.0]),
        ..Default::default()
    };
    eframe::run_native(APP, options, Box::new(|cc| Ok(Box::new(app::EditorApp::new(cc, open)))))
        .map_err(|e| e.to_string())?;
    #[cfg(feature = "updates")]
    app::updates::restart_if_asked()?;
    Ok(())
}
