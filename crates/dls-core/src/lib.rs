//! Digilogisim core: 4-state values, the netlist, and the event-driven
//! simulation engine.
//!
//! This crate has no GUI or platform dependencies so it also builds for
//! WebAssembly. Parts live in `dls-parts`; the file format in `dls-format`.

pub mod time;
pub mod value;

pub use time::{MS, NS, PS, SEC, Time, US, format_time, parse_frequency, parse_time};
pub use value::{Logic, ParseValueError, Value};
