//! Parts that connect a circuit to the outside world: screens, speakers,
//! keyboards. The editor reaches them through
//! [`dls_core::Simulator::component`].

pub mod monitor;

pub use monitor::{Frame, Monitor, MonitorConfig};
