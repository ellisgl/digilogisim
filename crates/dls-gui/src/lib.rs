//! Digilogisim schematic editor.
//!
//! The editing model (`model`, `symbol`, `route`) is independent of the UI
//! toolkit so it can be unit-tested. `canvas` draws it with egui and `app`
//! is the editor window.

pub mod app;
pub mod audio;
pub mod canvas;
pub mod devices;
pub mod model;
pub mod panel;
pub mod route;
pub mod symbol;
pub mod theme;
pub mod waves;
