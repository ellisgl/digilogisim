//! The Digilogisim editor. Usage: `digilogisim [circuit.ron]`

#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), String> {
    dls_gui::run(std::env::args_os().nth(1).map(std::path::PathBuf::from))
}

// The web entry point arrives with the web build (M6); this keeps the
// crate compiling for wasm32 in the meantime.
#[cfg(target_arch = "wasm32")]
fn main() {}
