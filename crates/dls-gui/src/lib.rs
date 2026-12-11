//! Digilogisim schematic editor.
//!
//! The editing model (this crate's `model`, `symbol` and `route` modules)
//! is independent of the UI toolkit so it can be unit-tested.

pub mod model;
pub mod route;
pub mod symbol;
