//! Digilogisim core: 4-state values, the netlist, and the event-driven
//! simulation engine.
//!
//! This crate has no GUI or platform dependencies so it also builds for
//! WebAssembly. Parts live in `dls-parts`; the file format in `dls-format`.

pub mod analysis;
pub mod circuit;
pub mod component;
pub mod groups;
mod queue;
pub mod rings;
pub mod sim;
pub mod time;
pub mod value;
pub mod vcd;

pub use circuit::{BuildError, Circuit, NetId, PartId};
pub use component::{
    BitCode, BitIo, Codegen, Component, Delay, DelayMode, Device, IdleEdges, Join, Picture, PinBits, PinDir,
    PinSpec, Strength, Wire, WordIo, WordPins,
};
pub use groups::NetGroups;
pub use sim::gates;
pub use sim::{
    Diagnostic, EvalContext, NullObserver, Observer, SimConfig, SimError, SimStats, Simulator, Snapshot,
    Standing,
};
pub use time::{MS, NS, PS, SEC, Time, US, format_time, parse_frequency, parse_time};
pub use value::{Logic, ParseValueError, Resolver, Value};
pub use vcd::VcdWriter;
