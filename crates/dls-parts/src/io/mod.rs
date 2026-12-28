//! Parts that connect a circuit to the outside world: screens, speakers,
//! keyboards. The editor reaches them through
//! [`dls_core::Simulator::component`].

pub mod acia;
pub(crate) mod bus;
pub mod cassette;
pub mod char_lcd;
pub mod crtc;
pub mod ctc;
pub(crate) mod daisy;
pub mod ds1307;
pub mod eeprom;
pub mod floppy;
mod font5x8;
mod font8x8;
pub mod i2c;
pub mod joystick;
pub mod keyboard;
pub mod keypad;
pub mod lamps;
pub mod max7219;
pub mod midi;
pub mod monitor;
pub mod mouse;
pub mod nokia_lcd;
pub mod oled;
pub mod pia;
pub mod pio;
pub mod pit;
pub mod ppi;
#[cfg(test)]
mod rig;
pub mod riot;
pub mod sd_card;
pub mod serial;
pub mod speaker;
pub mod text_screen;
pub mod via;

pub use acia::{Acia6551, Acia6850};
pub use cassette::Deck;
pub use char_lcd::CharLcd;
pub use crtc::Crtc6845;
pub use ctc::Z80Ctc;
pub use ds1307::Ds1307;
pub use eeprom::Eeprom24;
pub use floppy::{FloppyController, FloppyDrive};
pub use joystick::Joystick;
pub use keyboard::Keyboard;
pub use keypad::Keypad;
pub use lamps::{HEX_COLS, HEX_ROWS, HexDisplay, LedMatrix, MatrixWiring, RgbLed, SevenSegment};
pub use max7219::Max7219;
pub use midi::{MidiIn, MidiOut};
pub use monitor::{Frame, Monitor, MonitorConfig};
pub use mouse::Mouse;
pub use nokia_lcd::NokiaLcd;
pub use oled::Oled;
pub use pia::Pia6821;
pub use pio::Z80Pio;
pub use pit::Pit8254;
pub use ppi::Ppi8255;
pub use riot::Riot6532;
pub use sd_card::SdCard;
pub use serial::SerialPort;
pub use speaker::Speaker;
pub use text_screen::TextScreen;
pub use via::Via6522;
