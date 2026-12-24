//! The interface for plugins: chips written in Rust outside Digilogisim.
//!
//! A plugin is an ordinary library crate. It implements [`Component`] for
//! each of its parts, lists them as [`ChipInfo`]s with the [`plugin!`]
//! macro, and a program installs it with [`install`] when it starts. A
//! circuit then places a plugin's chip by name, as any other:
//! `Chip(name: "parity", params: {"width": "16"})`.
//!
//! A part simulates in [`Component::evaluate`], with `X` and `Z` and its
//! delays. For compiled circuits it can also have two-state code,
//! [`Component::eval_bits`], which a compiled program runs instead; with
//! [`Component::codegen`], the program calls it directly rather than
//! through `dyn Component`. For a part with many pins, that code is faster
//! as a [`BitCode`], which the program has compiled for each part's own
//! pins. A compiled program builds in the plugins its circuit uses, from
//! their source.
//!
//! A part that is `Clone` should say so with [`snapshot_by_clone!`]: the
//! editor copies the parts to rewind a simulation, and cannot rewind a
//! circuit with a part it cannot copy.
//!
//! # Programs with plugins
//!
//! A plugin is built into a program, or loaded by it as a WASM module.
//! Built in, a program installs each plugin, then runs as usual; the
//! editor and `dls` with plugins are each a few lines
//! (`examples/plugins/lfsr-noise` in the Digilogisim source has both).
//!
//! Loaded, the same crate is built for `wasm32-unknown-unknown` as a
//! `cdylib`, with a `wasm` feature of its own that turns on the module's
//! exports (see [`module`]):
//!
//! ```toml
//! [lib]
//! crate-type = ["lib", "cdylib"]
//!
//! [features]
//! wasm = []
//! ```
//!
//! `cargo build --release --target wasm32-unknown-unknown --features wasm`
//! then writes the module, which the editor (File > Plugins > Load
//! plugin...) and `dls --plugin` load without being built again.
//!
//! # Screens and keyboards
//!
//! A part can show a picture in a window of its own, as the monitor does,
//! and take what its user types, as the keyboard does: it offers a
//! [`Device`] ([`Component::device`]), built in or in a module.
//!
//! # Example
//!
//! ```
//! use dls_plugin_api::{BitIo, ChipInfo, ChipParams, Component, EvalContext, ParamInfo, PinSpec, Value};
//!
//! /// The even parity of `d`, on `p`.
//! #[derive(Clone)]
//! pub struct Parity {
//!     width: u32,
//! }
//!
//! impl Component for Parity {
//!     dls_plugin_api::snapshot_by_clone!();
//!
//!     fn type_name(&self) -> &'static str {
//!         "parity"
//!     }
//!
//!     fn pins(&self) -> Vec<PinSpec> {
//!         vec![PinSpec::input("d", self.width), PinSpec::output("p", 1)]
//!     }
//!
//!     fn evaluate(&mut self, ctx: &mut EvalContext<'_>) {
//!         let p = match ctx.input(0).to_u64() {
//!             Some(d) => Value::from_u64(1, d.count_ones() as u64 & 1),
//!             None => Value::x(1),
//!         };
//!         ctx.drive(1, p);
//!     }
//!
//!     fn has_bits(&self) -> bool {
//!         true
//!     }
//!
//!     fn eval_bits(&mut self, io: &mut BitIo<'_>) {
//!         io.drive(1, io.input(0).count_ones() as u64 & 1);
//!     }
//! }
//!
//! fn parity(p: &ChipParams) -> Result<Box<dyn Component>, String> {
//!     match p.number("width")? {
//!         width @ 1..=64 => Ok(Box::new(Parity { width: width as u32 })),
//!         width => Err(format!("width: {width} is not 1 to 64")),
//!     }
//! }
//!
//! const WIDTH: ParamInfo =
//!     ParamInfo { name: "width", default: "8", description: "Bits in", choices: &[] };
//!
//! dls_plugin_api::plugin![ChipInfo::new("parity", "Plugins", "Even parity of a bus", &[WIDTH], parity)];
//!
//! fn main() {
//!     dls_plugin_api::install(&PLUGIN).unwrap();
//!     let chip = dls_plugin_api::chip("parity").unwrap();
//!     assert_eq!(chip.build(&Default::default()).unwrap().pins()[0].width, 8);
//! }
//! ```

pub mod module;

pub use dls_core::{
    BitCode, BitIo, Codegen, Component, Delay, DelayMode, Device, EvalContext, IdleEdges, Logic, MS, NS, PS,
    Picture, PinBits, PinDir, PinSpec, SEC, Strength, Time, US, Value, Wire, WordIo, WordPins, format_time,
    parse_frequency, parse_time, snapshot_by_clone,
};
pub use dls_parts::dip::DipDef;
pub use dls_parts::library::{ChipInfo, ChipParams, ParamInfo, Plugin, chip, chips, install, installed};

/// Declares the crate's chips as a plugin, `pub static PLUGIN`, for
/// [`install`]: `dls_plugin_api::plugin![ChipInfo::new(...), ...];` at the
/// crate's root. The crate's name, version and directory come from Cargo,
/// so a compiled circuit that uses the chips can build the crate in.
/// Built for WASM with the crate's `wasm` feature, it also writes the
/// exports of the plugin's module (see [`module`]).
#[macro_export]
macro_rules! plugin {
    ($($chip:expr),* $(,)?) => {
        /// This crate's chips, as a Digilogisim plugin: see
        /// `dls_plugin_api::install`.
        pub static PLUGIN: $crate::Plugin = $crate::Plugin {
            package: ::core::env!("CARGO_PKG_NAME"),
            krate: ::core::env!("CARGO_CRATE_NAME"),
            version: ::core::env!("CARGO_PKG_VERSION"),
            path: ::core::env!("CARGO_MANIFEST_DIR"),
            chips: &[$($chip),*],
            loaded: false,
        };
        $crate::__module_exports!(PLUGIN);
    };
}
