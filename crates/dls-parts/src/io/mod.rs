//! Parts that connect a circuit to the outside world: screens, speakers,
//! keyboards. The editor reaches them through
//! [`dls_core::Simulator::component`].

pub mod keyboard;
pub mod monitor;
pub mod speaker;

pub use keyboard::Keyboard;
pub use monitor::{Frame, Monitor, MonitorConfig};
pub use speaker::Speaker;
