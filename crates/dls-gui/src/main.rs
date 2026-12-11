//! The Digilogisim editor. Usage: `digilogisim [circuit.ron]`

#[cfg(not(target_arch = "wasm32"))]
fn main() -> eframe::Result {
    let open = std::env::args_os().nth(1).map(std::path::PathBuf::from);
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Digilogisim")
            .with_inner_size([1200.0, 800.0])
            .with_min_inner_size([480.0, 320.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Digilogisim",
        options,
        Box::new(|cc| Ok(Box::new(dls_gui::app::EditorApp::new(cc, open)))),
    )
}

// The web entry point arrives with the web build (M6); this keeps the
// crate compiling for wasm32 in the meantime.
#[cfg(target_arch = "wasm32")]
fn main() {}
