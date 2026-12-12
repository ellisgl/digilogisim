//! The Digilogisim editor with the lfsr-noise plugin:
//! `cargo run --release -p lfsr-noise --example digilogisim -- [circuit.ron]`

fn main() -> Result<(), String> {
    dls_plugin_api::install(&lfsr_noise::PLUGIN)?;
    dls_gui::run(std::env::args_os().nth(1).map(Into::into))
}
