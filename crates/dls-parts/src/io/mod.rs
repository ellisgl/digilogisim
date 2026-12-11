//! Parts that connect a circuit to the outside world: screens, speakers,
//! keyboards. The editor reaches them through
//! [`dls_core::Simulator::component`].

mod font8x8;
pub mod keyboard;
pub mod lamps;
pub mod monitor;
pub mod speaker;
pub mod text_screen;

pub use keyboard::Keyboard;
pub use lamps::{LedMatrix, SevenSegment};
pub use monitor::{Frame, Monitor, MonitorConfig};
pub use speaker::Speaker;
pub use text_screen::TextScreen;
