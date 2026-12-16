//! The RCA CDP1802 (COSMAC) processor.
//!
//! [`core`] is the instruction set on its own, a machine cycle at a time.

pub mod core;

#[cfg(test)]
mod tests;

pub use core::{Access, Bus, Core, State};
