//! `dls` with the lfsr-noise plugin:
//! `cargo run --release -p lfsr-noise --example dls -- test noise.ron`

fn main() -> std::process::ExitCode {
    if let Err(e) = dls_plugin_api::install(&lfsr_noise::PLUGIN) {
        eprintln!("error: {e}");
        return std::process::ExitCode::FAILURE;
    }
    dls_cli::main()
}
