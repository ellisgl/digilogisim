//! Behavioral parts by name: processors, the 7400 / 4000 series and
//! peripheral chips. A circuit file places one as `Chip(name: "6502")`,
//! with optional parameters. Plugins add chips of their own: see
//! [`install`].

use std::collections::BTreeMap;
use std::sync::Arc;

use std::sync::{Mutex, OnceLock};

use dls_core::{Component, PinSpec, Time, parse_frequency, parse_time};

use crate::dip::{self, DipChip};
pub use crate::dip::{DipDef, DipPin, DipPinKind};

/// One parameter a chip takes.
#[derive(Clone, Copy, Debug)]
pub struct ParamInfo {
    pub name: &'static str,
    /// The value used when the parameter is not given.
    pub default: &'static str,
    pub description: &'static str,
    /// The values it may take, for a parameter with a fixed set; empty for
    /// free text.
    pub choices: &'static [&'static str],
}

/// A chip in the library.
pub struct ChipInfo {
    /// The name circuit files use, such as `"6502"` or `"74LS00"`.
    pub name: &'static str,
    /// Palette group, such as `"Processors"`.
    pub category: &'static str,
    pub description: &'static str,
    pub params: &'static [ParamInfo],
    /// For a 7400 or 4000 series chip: its package and function.
    pub dip: Option<&'static DipDef>,
    build: fn(&ChipParams) -> Result<Box<dyn Component>, String>,
}

impl ChipInfo {
    /// A chip drawn as a box with its pins, for a plugin: `build` creates
    /// it from its parameters.
    pub const fn new(
        name: &'static str,
        category: &'static str,
        description: &'static str,
        params: &'static [ParamInfo],
        build: fn(&ChipParams) -> Result<Box<dyn Component>, String>,
    ) -> ChipInfo {
        ChipInfo { name, category, description, params, dip: None, build }
    }

    /// The chip, drawn as the package `dip` when the user picks the
    /// package view: each package pin is a pin of the part, or one bit of
    /// a bus pin, by name (`D0` is bit 0 of pin `d`).
    pub const fn with_package(self, dip: &'static DipDef) -> ChipInfo {
        ChipInfo { dip: Some(dip), ..self }
    }

    /// Creates the part. Unknown parameter names are errors; parameters
    /// left out take their defaults. A memory chip starts empty: see
    /// [`ChipInfo::build_with_image`].
    pub fn build(&self, params: &BTreeMap<String, String>) -> Result<Box<dyn Component>, String> {
        self.build_with_image(params, &|_, _| Ok(Vec::new()), &|| Ok(None))
    }

    /// [`ChipInfo::build`], for a chip that takes a memory image: `image`
    /// gives the words its `contents` or `image` parameter holds, at the
    /// word width it is asked for, and `bytes` those of the file its
    /// `image` parameter names, whatever they are.
    pub fn build_with_image(
        &self,
        params: &BTreeMap<String, String>,
        image: &ImageLoader<'_>,
        bytes: &BytesLoader<'_>,
    ) -> Result<Box<dyn Component>, String> {
        for name in params.keys() {
            if !self.params.iter().any(|p| p.name == name) {
                let known: Vec<&str> = self.params.iter().map(|p| p.name).collect();
                return Err(if known.is_empty() {
                    format!("the {} takes no parameters, but {name:?} was given", self.name)
                } else {
                    format!("the {} has no parameter {name:?} (it has {})", self.name, known.join(", "))
                });
            }
        }
        (self.build)(&ChipParams { info: self, values: params, image, bytes })
    }
}

/// Reads a memory chip's image: the words of the given width that its
/// `contents` or `image` parameter holds, for a memory of so many words, if
/// that is known.
pub type ImageLoader<'a> = dyn Fn(u32, Option<usize>) -> Result<Vec<u64>, String> + 'a;

/// Reads the file that a card's `image` parameter names, if it names one.
pub type BytesLoader<'a> = dyn Fn() -> Result<Option<Arc<[u8]>>, String> + 'a;

/// Parameter values given to a chip's constructor.
pub struct ChipParams<'a> {
    info: &'a ChipInfo,
    values: &'a BTreeMap<String, String>,
    image: &'a ImageLoader<'a>,
    bytes: &'a BytesLoader<'a>,
}

impl ChipParams<'_> {
    /// The chip being built.
    pub fn chip(&self) -> &ChipInfo {
        self.info
    }

    /// The value of `name`, or its default.
    pub fn get(&self, name: &str) -> &str {
        match self.values.get(name) {
            Some(v) => v.trim(),
            None => self.info.params.iter().find(|p| p.name == name).map_or("", |p| p.default),
        }
    }

    pub fn number(&self, name: &str) -> Result<u64, String> {
        let text = self.get(name);
        text.parse().map_err(|_| format!("{name}: expected a number, got {text:?}"))
    }

    /// `0` or `1`.
    pub fn flag(&self, name: &str) -> Result<bool, String> {
        match self.get(name) {
            "0" => Ok(false),
            "1" => Ok(true),
            other => Err(format!("{name}: expected 0 or 1, got {other:?}")),
        }
    }

    pub fn time(&self, name: &str) -> Result<Time, String> {
        parse_time(self.get(name)).map_err(|e| format!("{name}: {e}"))
    }

    /// A frequency, as the period it gives.
    pub fn frequency(&self, name: &str) -> Result<Time, String> {
        parse_frequency(self.get(name)).map_err(|e| format!("{name}: {e}"))
    }

    /// For a card: the bytes of the file its `image` parameter names, if
    /// it names one.
    pub fn bytes(&self) -> Result<Option<Arc<[u8]>>, String> {
        (self.bytes)()
    }

    /// For a memory chip: the words of `width` bits that its `contents`
    /// or `image` parameter gives, or none.
    pub fn image(&self, width: u32) -> Result<Vec<u64>, String> {
        (self.image)(width, None)
    }

    /// [`ChipParams::image`], for a memory of `size` words: an image with
    /// addresses may have those of a whole computer, of which the memory
    /// sees the lower bits.
    pub fn image_for(&self, width: u32, size: usize) -> Result<Vec<u64>, String> {
        (self.image)(width, Some(size))
    }
}

/// The settings of the AY-3-8910 and its relatives.
const AY_PARAMS: &[ParamInfo] = &[ParamInfo {
    name: "output",
    default: "mixed",
    description: "mixed (aout, 10 bits, the sum of the channels) or separate (a, b and c, 8 bits each)",
    choices: &["mixed", "separate"],
}];

fn build_ay(p: &ChipParams, kind: crate::sound::AyKind) -> Result<Box<dyn Component>, String> {
    let separate = match p.get("output") {
        "mixed" => false,
        "separate" => true,
        other => return Err(format!("output: {other:?} is not mixed or separate")),
    };
    Ok(Box::new(crate::sound::Ay::new(kind).separate(separate)))
}

/// An EEPROM of the 24C series with 2 to the power of `$bits` bytes.
macro_rules! eeprom_24c {
    ($name:literal, $bits:literal, $size:literal) => {
        ChipInfo {
            name: $name,
            category: "Memory",
            description: concat!($name, " EEPROM: ", $size, " on an I2C bus, with pull-ups on scl and sda"),
            params: SERIAL_EEPROM_PARAMS,
            dip: Some(&dip::bus::EEPROM24C),
            build: |p| {
                Ok(Box::new(crate::io::Eeprom24::new(
                    $bits,
                    &p.image_for(8, 1 << $bits)?,
                    p.time("write_time")?,
                )?))
            },
        }
    };
}

static CHIPS: &[ChipInfo] = &[
    ChipInfo {
        name: "6502",
        category: "Processors",
        description: "NMOS 6502 processor: one bus cycle per clock, as the real chip",
        params: &[],
        dip: Some(&dip::bus::MOS6502),
        build: |_| Ok(Box::new(crate::Mos6502::new())),
    },
    ChipInfo {
        name: "65C02",
        category: "Processors",
        description: "CMOS 65C02 processor (WDC W65C02S): the 6502 with new instructions, bit instructions, WAI and STP",
        params: &[],
        dip: Some(&dip::bus::W65C02),
        build: |_| Ok(Box::new(crate::Mos6502::cmos())),
    },
    ChipInfo {
        name: "1802",
        category: "Processors",
        description: "RCA CDP1802 COSMAC processor: eight clock pulses to a machine cycle, with the \
                      multiplexed address bus and timing pulses of the real chip",
        params: &[],
        dip: Some(&dip::bus::CDP1802),
        build: |_| Ok(Box::new(crate::Cdp1802::new())),
    },
    ChipInfo {
        name: "i8008",
        category: "Processors",
        description: "Intel 8008 processor: 8 bits, its address, data and I/O multiplexed on one bus in \
                      cycles of up to five states, told by its state lines",
        params: &[],
        dip: Some(&dip::bus::I8008),
        build: |_| Ok(Box::new(crate::I8008::new())),
    },
    ChipInfo {
        name: "i8080",
        category: "Processors",
        description: "Intel 8080 processor: 8 bits with a 16-bit address bus, two clock phases, and each \
                      machine cycle's kind sent on the data bus with SYNC",
        params: &[],
        dip: Some(&dip::bus::I8080),
        build: |_| Ok(Box::new(crate::I8080::new())),
    },
    ChipInfo {
        name: "z80",
        category: "Processors",
        description: "Zilog Z80 processor: 8 bits with a 16-bit address bus, the 8080's instructions and more, \
                      and refresh for dynamic memory",
        params: &[],
        dip: Some(&dip::bus::Z80),
        build: |_| Ok(Box::new(crate::Z80::new())),
    },
    ChipInfo {
        name: "i4004",
        category: "Processors",
        description: "Intel 4004 processor: 4 bits, an instruction cycle of eight clock periods on a \
                      4-bit multiplexed bus, for the 4001 ROM and 4002 RAM",
        params: &[],
        dip: Some(&dip::bus::I4004),
        build: |_| Ok(Box::new(crate::I4004::new())),
    },
    ChipInfo {
        name: "monitor",
        category: "Displays",
        description: "CRT / VGA monitor that draws the sync and color signals it is given",
        params: &[
            ParamInfo {
                name: "standard",
                default: "vga",
                description: "vga, ntsc, pal or secam",
                choices: &["vga", "ntsc", "pal", "secam"],
            },
            ParamInfo {
                name: "sync",
                default: "",
                description: "separate (hsync, vsync) or composite (sync)",
                choices: &["separate", "composite"],
            },
            ParamInfo {
                name: "polarity",
                default: "",
                description: "negative (sync pulses low) or positive",
                choices: &["negative", "positive"],
            },
            ParamInfo {
                name: "color",
                default: "",
                description: "rgb (r, g, b pins) or mono (video pin)",
                choices: &["rgb", "mono"],
            },
            ParamInfo { name: "bits", default: "", description: "bits per color", choices: &[] },
            ParamInfo { name: "width", default: "", description: "pixels across", choices: &[] },
            ParamInfo {
                name: "line",
                default: "",
                description: "time of a whole line, e.g. 64us",
                choices: &[],
            },
            ParamInfo {
                name: "h_start",
                default: "",
                description: "from horizontal sync to the picture",
                choices: &[],
            },
            ParamInfo {
                name: "h_active",
                default: "",
                description: "time of the visible part of a line",
                choices: &[],
            },
            ParamInfo { name: "lines", default: "", description: "lines per frame", choices: &[] },
            ParamInfo {
                name: "v_start",
                default: "",
                description: "lines from vertical sync to the picture",
                choices: &[],
            },
            ParamInfo { name: "v_active", default: "", description: "visible lines", choices: &[] },
        ],
        dip: None,
        build: monitor,
    },
    ChipInfo {
        name: "TMS9918A",
        category: "Displays",
        description: "TI TMS9918A video processor with its 16K of video memory: four modes and 32 sprites, 60 \
                      pictures a second in a window",
        params: &[],
        dip: Some(&dip::bus::TMS9918A),
        build: |_| Ok(Box::new(crate::io::Tms9918::new(false))),
    },
    ChipInfo {
        name: "TMS9929A",
        category: "Displays",
        description: "TI TMS9929A video processor with its 16K of video memory: four modes and 32 sprites, 50 \
                      pictures a second in a window",
        params: &[],
        dip: Some(&dip::bus::TMS9929A),
        build: |_| Ok(Box::new(crate::io::Tms9918::new(true))),
    },
    ChipInfo {
        name: "text_screen",
        category: "Displays",
        description: "Memory-mapped text display: write characters over a bus; draws 60 frames a second",
        params: &[
            ParamInfo { name: "cols", default: "40", description: "characters across", choices: &[] },
            ParamInfo { name: "rows", default: "25", description: "lines of characters", choices: &[] },
            ParamInfo {
                name: "color",
                default: "green",
                description: "green, amber or white on black",
                choices: &["green", "amber", "white"],
            },
        ],
        dip: None,
        build: |p| {
            let name = p.get("color");
            let fg = crate::io::serial::phosphor(name)
                .ok_or_else(|| format!("color: {name:?} is not green, amber or white"))?;
            let (cols, rows) = (p.number("cols")? as usize, p.number("rows")? as usize);
            Ok(Box::new(crate::io::TextScreen::new(cols, rows, fg, 0x000000)?))
        },
    },
    ChipInfo {
        name: "7seg",
        category: "Displays",
        description: "7-segment digit with decimal point; multiplexed digits stay lit as the eye sees them",
        params: &[
            ParamInfo {
                name: "common",
                default: "cathode",
                description: "cathode (segments light high) or anode (low)",
                choices: &["cathode", "anode"],
            },
            ParamInfo {
                name: "digits",
                default: "1",
                description: "1, 2 or 4 digits sharing segment pins (dig1 .. digN select them), or clock: \
                              4 with a colon between the middle two",
                choices: &["1", "2", "4", "clock"],
            },
            ParamInfo {
                name: "color",
                default: "red",
                description: "red, green, yellow, amber, blue or white",
                choices: &["red", "green", "yellow", "amber", "blue", "white"],
            },
            ParamInfo {
                name: "size",
                default: "medium",
                description: "how tall the digits are drawn: small, medium, large, or a number of \
                              grid squares. Only the editor reads it",
                choices: &["small", "medium", "large"],
            },
        ],
        dip: None,
        build: |p| {
            let anode = match p.get("common") {
                "cathode" => false,
                "anode" => true,
                other => return Err(format!("common: {other:?} is not cathode or anode")),
            };
            let (digits, colon) = match p.get("digits") {
                "clock" => (4, true),
                _ => (p.number("digits")? as usize, false),
            };
            Ok(Box::new(crate::io::SevenSegment::new(anode, color_param(p)?).with_digits(digits, colon)?))
        },
    },
    ChipInfo {
        name: "til311",
        category: "Displays",
        description: "TIL311 hexadecimal display: a digit of LED dots with a latch and a decoder; strobe low \
                      lets d in, blank low shows it",
        params: &[ParamInfo {
            name: "size",
            default: "medium",
            description: "how tall the digit is drawn: small, medium, large, or a number of grid squares. \
                          Only the editor reads it",
            choices: &["small", "medium", "large"],
        }],
        dip: None,
        build: |_| Ok(Box::new(crate::io::HexDisplay::new())),
    },
    ChipInfo {
        name: "MAX7219",
        category: "Displays",
        description: "MAX7219 LED driver: eight 7-segment digits (common cathode) or 8 x 8 LEDs from three \
                      wires; dout goes on to the next one's din",
        params: &[],
        dip: Some(&dip::bus::MAX7219),
        build: |_| Ok(Box::new(crate::io::Max7219::new())),
    },
    ChipInfo {
        name: "rgb_led",
        category: "Displays",
        description: "RGB LED: pins r, g and b light red, green and blue, which mix",
        params: &[ParamInfo {
            name: "common",
            default: "cathode",
            description: "cathode (a color lights high) or anode (low)",
            choices: &["cathode", "anode"],
        }],
        dip: None,
        build: |p| match p.get("common") {
            "cathode" => Ok(Box::new(crate::io::RgbLed::new(false))),
            "anode" => Ok(Box::new(crate::io::RgbLed::new(true))),
            other => Err(format!("common: {other:?} is not cathode or anode")),
        },
    },
    ChipInfo {
        name: "led_matrix",
        category: "Displays",
        description: "Grid of LEDs: a bar graph or dot matrix, wired one bit per LED or scanned by row and column",
        params: &[
            ParamInfo { name: "cols", default: "8", description: "LEDs across", choices: &[] },
            ParamInfo { name: "rows", default: "1", description: "LEDs down", choices: &[] },
            ParamInfo {
                name: "wiring",
                default: "direct",
                description: "direct (pin in: one bit per LED), scanned (row high and col low light an LED), \
                              crossed (both high), or rows or columns (a pin for each, one bit per LED)",
                choices: &["direct", "scanned", "crossed", "rows", "columns"],
            },
            ParamInfo {
                name: "order",
                default: "lsb",
                description: "lsb (bit 0 of each pin at the top or left) or msb (its top bit there)",
                choices: &["lsb", "msb"],
            },
            ParamInfo {
                name: "color",
                default: "red",
                description: "red, green, yellow, amber, blue or white",
                choices: &["red", "green", "yellow", "amber", "blue", "white"],
            },
            ParamInfo {
                name: "size",
                default: "medium",
                description: "how far apart the LEDs are drawn: small, medium, large, or a number of grid \
                              squares. Only the editor reads it",
                choices: &["small", "medium", "large"],
            },
        ],
        dip: None,
        build: |p| {
            let msb = match p.get("order") {
                "lsb" => false,
                "msb" => true,
                other => return Err(format!("order: {other:?} is not lsb or msb")),
            };
            use crate::io::MatrixWiring;
            let wiring = match p.get("wiring") {
                "direct" => MatrixWiring::Direct,
                "scanned" => MatrixWiring::Scanned,
                "crossed" => MatrixWiring::Crossed,
                "rows" => MatrixWiring::Rows,
                "columns" => MatrixWiring::Columns,
                other => {
                    let known = "direct, scanned, crossed, rows or columns";
                    return Err(format!("wiring: {other:?} is not {known}"));
                }
            };
            let (cols, rows) = (p.number("cols")? as usize, p.number("rows")? as usize);
            Ok(Box::new(crate::io::LedMatrix::new(cols, rows, wiring, color_param(p)?)?.msb_first(msb)))
        },
    },
    ChipInfo {
        name: "char_lcd",
        category: "Displays",
        description: "HD44780 character LCD: parallel bus (8 or 4 bits) or a PCF8574 I2C backpack",
        params: &[
            ParamInfo { name: "cols", default: "16", description: "characters across", choices: &[] },
            ParamInfo {
                name: "rows",
                default: "2",
                description: "lines of characters, 1 to 4",
                choices: &[],
            },
            ParamInfo {
                name: "bus",
                default: "parallel",
                description: "parallel (rs, rw, e, d) or i2c (scl, sda: needs a pull-up)",
                choices: &["parallel", "i2c"],
            },
            ParamInfo {
                name: "address",
                default: "0x27",
                description: "I2C address of the backpack",
                choices: &[],
            },
            ParamInfo {
                name: "color",
                default: "green",
                description: "green, blue, amber or white",
                choices: &["green", "blue", "amber", "white"],
            },
            ParamInfo {
                name: "inverted",
                default: "no",
                description: "yes for a negative panel: lit characters on a dark background",
                choices: &["no", "yes"],
            },
        ],
        dip: None,
        build: |p| {
            let address = match p.get("bus") {
                "parallel" => None,
                "i2c" => Some(i2c_address(p)?),
                other => return Err(format!("bus: {other:?} is not parallel or i2c")),
            };
            let name = p.get("color");
            let (ink, paper) = crate::io::char_lcd::lcd_colors(name)
                .ok_or_else(|| format!("color: {name:?} is not green, blue, amber or white"))?;
            let colors = match p.get("inverted") {
                "no" => (ink, paper),
                "yes" => (paper, ink),
                other => return Err(format!("inverted: {other:?} is not yes or no")),
            };
            let (cols, rows) = (p.number("cols")? as usize, p.number("rows")? as usize);
            Ok(Box::new(crate::io::CharLcd::new(cols, rows, address, colors)?))
        },
    },
    ChipInfo {
        name: "oled",
        category: "Displays",
        description: "SSD1306 graphic OLED, like the 128x64 modules: I2C or 4-wire SPI",
        params: &[
            ParamInfo {
                name: "width",
                default: "128",
                description: "pixels across, up to 128",
                choices: &[],
            },
            ParamInfo {
                name: "height",
                default: "64",
                description: "pixels down: 64, 32 or 16",
                choices: &[],
            },
            ParamInfo {
                name: "bus",
                default: "i2c",
                description: "i2c (scl, sda: needs a pull-up) or spi (cs, dc, sck, mosi)",
                choices: &["i2c", "spi"],
            },
            ParamInfo { name: "address", default: "0x3C", description: "I2C address", choices: &[] },
            ParamInfo {
                name: "color",
                default: "white",
                description: "white, blue, yellow, or yellow_blue (top 16 rows yellow)",
                choices: &["white", "blue", "yellow", "yellow_blue"],
            },
        ],
        dip: None,
        build: |p| {
            let address = match p.get("bus") {
                "i2c" => Some(i2c_address(p)?),
                "spi" => None,
                other => return Err(format!("bus: {other:?} is not i2c or spi")),
            };
            let name = p.get("color");
            let color = crate::io::oled::OledColor::parse(name)
                .ok_or_else(|| format!("color: {name:?} is not white, blue, yellow or yellow_blue"))?;
            let (w, h) = (p.number("width")? as usize, p.number("height")? as usize);
            Ok(Box::new(crate::io::Oled::new(w, h, address, color)?))
        },
    },
    ChipInfo {
        name: "nokia_lcd",
        category: "Displays",
        description: "84x48 graphic LCD with a PCD8544 (Nokia 5110 / 3310) on its serial bus",
        params: &[],
        dip: None,
        build: |_| Ok(Box::new(crate::io::NokiaLcd::new())),
    },
    ChipInfo {
        name: "serial",
        category: "Input devices",
        description: "Serial port to the host: rx from the circuit, tx to it; a terminal window, or telnet to a TCP port",
        params: &[
            ParamInfo {
                name: "baud",
                default: "9600",
                description: "bits per second, or auto: goes by what arrives",
                choices: &[
                    "auto", "300", "600", "1200", "2400", "4800", "9600", "19200", "38400", "57600", "115200",
                ],
            },
            ParamInfo {
                name: "format",
                default: "8N1",
                description: "data bits (5-8), parity (N, E, O), stop bits (1, 2)",
                choices: &[],
            },
            ParamInfo {
                name: "tcp",
                default: "",
                description: "a TCP port to listen on (on this computer only) for telnet; empty for none",
                choices: &[],
            },
            ParamInfo {
                name: "color",
                default: "plain",
                description: "the terminal's text: green, amber or white on black, or plain for the window's own colors",
                choices: &["plain", "green", "amber", "white"],
            },
        ],
        dip: None,
        build: |p| {
            let auto = p.get("baud").eq_ignore_ascii_case("auto");
            let baud = if auto { 9600 } else { p.number("baud")? };
            let config =
                crate::io::serial::UartConfig::parse(baud.min(u32::MAX as u64) as u32, p.get("format"))?;
            let tcp = p.get("tcp").trim();
            if !tcp.is_empty() && tcp.parse::<u16>().is_err() {
                return Err(format!("tcp: {tcp:?} is not a port number"));
            }
            let color = match p.get("color") {
                "plain" => None,
                name => Some(
                    crate::io::serial::phosphor(name)
                        .ok_or_else(|| format!("color: {name:?} is not plain, green, amber or white"))?,
                ),
            };
            let mut port = crate::io::SerialPort::new(config);
            port.set_color(color);
            if auto {
                port.set_baud(None);
            }
            Ok(Box::new(port))
        },
    },
    ChipInfo {
        name: "6520",
        category: "Interfaces",
        description: "6520 PIA: two 8-bit ports, each with two handshake / interrupt lines",
        params: &[],
        dip: Some(&dip::bus::PIA),
        build: |_| Ok(Box::new(crate::io::Pia6821::new())),
    },
    ChipInfo {
        name: "6821",
        category: "Interfaces",
        description: "6821 PIA: the 6800 bus's two-port interface, the same as the 6520",
        params: &[],
        dip: Some(&dip::bus::PIA),
        build: |_| Ok(Box::new(crate::io::Pia6821::new())),
    },
    ChipInfo {
        name: "6522",
        category: "Interfaces",
        description: "6522 VIA: two 8-bit ports with handshake lines, two timers and a shift register",
        params: &[],
        dip: Some(&dip::bus::VIA),
        build: |_| Ok(Box::new(crate::io::Via6522::new(false))),
    },
    ChipInfo {
        name: "W65C22",
        category: "Interfaces",
        description: "WDC W65C22S VIA: the 6522 with a push-pull irq_n output",
        params: &[],
        dip: Some(&dip::bus::VIA),
        build: |_| Ok(Box::new(crate::io::Via6522::new(true))),
    },
    ChipInfo {
        name: "6532",
        category: "Interfaces",
        description: "6532 RIOT: 128 bytes of RAM, two 8-bit ports, an interval timer and a PA7 edge interrupt",
        params: &[],
        dip: Some(&dip::bus::RIOT),
        build: |_| Ok(Box::new(crate::io::Riot6532::new())),
    },
    ChipInfo {
        name: "8255",
        category: "Interfaces",
        description: "8255 PPI: three 8-bit ports for an 8080 or Z80 bus, plain or with handshakes and interrupts",
        params: &[],
        dip: Some(&dip::bus::PPI8255),
        build: |_| Ok(Box::new(crate::io::Ppi8255::new())),
    },
    ChipInfo {
        name: "8253",
        category: "Interfaces",
        description: "8253 PIT: three 16-bit counters with six modes, for timing, dividing and tones",
        params: &[],
        dip: Some(&dip::bus::PIT8253),
        build: |_| Ok(Box::new(crate::io::Pit8254::new(false))),
    },
    ChipInfo {
        name: "8254",
        category: "Interfaces",
        description: "8254 PIT: the 8253 with a command to read back counts and states",
        params: &[],
        dip: Some(&dip::bus::PIT8253),
        build: |_| Ok(Box::new(crate::io::Pit8254::new(true))),
    },
    ChipInfo {
        name: "Z80CTC",
        category: "Interfaces",
        description: "Zilog Z80 CTC: four 8-bit counters and timers with vectored interrupts",
        params: &[],
        dip: Some(&dip::bus::Z80CTC),
        build: |_| Ok(Box::new(crate::io::Z80Ctc::new())),
    },
    ChipInfo {
        name: "Z80PIO",
        category: "Interfaces",
        description: "Zilog Z80 PIO: two 8-bit ports with handshakes and vectored interrupts",
        params: &[],
        dip: Some(&dip::bus::Z80PIO),
        build: |_| Ok(Box::new(crate::io::Z80Pio::new())),
    },
    ChipInfo {
        name: "DS1307",
        category: "Interfaces",
        description: "DS1307 clock and calendar with 56 bytes of RAM, on an I2C bus; pull-ups on scl, sda and sqw",
        params: &[ParamInfo {
            name: "time",
            default: "",
            description: "the time as the simulation starts, like 2026-12-31 23:59:00; left out, it stands still \
                          until it is set",
            choices: &[],
        }],
        dip: Some(&dip::bus::DS1307),
        build: |p| Ok(Box::new(crate::io::Ds1307::new(Some(p.get("time")).filter(|t| !t.is_empty()))?)),
    },
    ChipInfo {
        name: "1861",
        category: "Interfaces",
        description: "RCA CDP1861 Pixie video for the 1802: 64 x 128 pixels by DMA, with composite \
                      sync and video for an ntsc monitor",
        params: &[],
        dip: Some(&dip::bus::CDP1861),
        build: |_| Ok(Box::new(crate::Cdp1861::new())),
    },
    ChipInfo {
        name: "6845",
        category: "Interfaces",
        description: "MC6845 CRTC: character display timing; ma / ra address the screen RAM and character ROM",
        params: &[],
        dip: Some(&dip::bus::CRTC),
        build: |_| Ok(Box::new(crate::io::Crtc6845::new(false))),
    },
    ChipInfo {
        name: "6545",
        category: "Interfaces",
        description: "6545 CRTC: the 6845 with a programmable vsync width and a status register",
        params: &[],
        dip: Some(&dip::bus::CRTC),
        build: |_| Ok(Box::new(crate::io::Crtc6845::new(true))),
    },
    ChipInfo {
        name: "6850",
        category: "Interfaces",
        description: "6850 ACIA: serial interface for 6800 / 6502 buses; txd and rxd to a serial part",
        params: &[ParamInfo {
            name: "clock",
            default: "1.8432MHz",
            description: "the TxC / RxC clock, divided by 1, 16 or 64 for the baud rate",
            choices: &[],
        }],
        dip: Some(&dip::bus::ACIA6850),
        build: |p| Ok(Box::new(crate::io::Acia6850::new(p.frequency("clock")?))),
    },
    ChipInfo {
        name: "6551",
        category: "Interfaces",
        description: "6551 ACIA: serial interface with its own baud rate generator; txd and rxd to a serial part",
        params: &[ParamInfo {
            name: "xtal",
            default: "1.8432MHz",
            description: "crystal frequency",
            choices: &[],
        }],
        dip: Some(&dip::bus::ACIA6551),
        build: |p| Ok(Box::new(crate::io::Acia6551::new(p.frequency("xtal")?, false))),
    },
    ChipInfo {
        name: "W65C51",
        category: "Interfaces",
        description: "WDC W65C51N ACIA: a 6551 whose TDRE always reads 1, so software waits a character time between bytes",
        params: &[ParamInfo {
            name: "xtal",
            default: "1.8432MHz",
            description: "crystal frequency",
            choices: &[],
        }],
        dip: Some(&dip::bus::ACIA6551),
        build: |p| Ok(Box::new(crate::io::Acia6551::new(p.frequency("xtal")?, true))),
    },
    ChipInfo {
        name: "62256",
        category: "Memory",
        description: "62256 static RAM: 32K by 8, a RAM with the bus interface",
        params: MEMORY_PARAMS,
        dip: Some(&dip::bus::SRAM62256),
        build: |p| {
            Ok(Box::new(crate::BusRam::new(15, 8, &p.image_for(8, 1 << 15)?)?.with_access(70 * dls_core::NS)))
        },
    },
    ChipInfo {
        name: "28C256",
        category: "Memory",
        description: "28C256 EEPROM: 32K by 8, a ROM with the bus interface and a write time",
        params: EEPROM_PARAMS,
        dip: Some(&dip::bus::EEPROM28C256),
        build: |p| {
            let rom = crate::BusRom::new(15, 8, &p.image_for(8, 1 << 15)?, Some(p.time("write_time")?))?;
            Ok(Box::new(rom.with_access(150 * dls_core::NS)))
        },
    },
    eeprom_24c!("24C02", 8, "256 bytes"),
    eeprom_24c!("24C04", 9, "512 bytes"),
    eeprom_24c!("24C08", 10, "1K"),
    eeprom_24c!("24C16", 11, "2K"),
    eeprom_24c!("24C32", 12, "4K"),
    eeprom_24c!("24C64", 13, "8K"),
    eeprom_24c!("24C128", 14, "16K"),
    eeprom_24c!("24C256", 15, "32K"),
    eeprom_24c!("24C512", 16, "64K"),
    ChipInfo {
        name: "sd_card",
        category: "Memory",
        description: "SD card in its slot, on an SPI bus; what is written to it is kept beside its image",
        params: &[
            ParamInfo {
                name: "image",
                default: "",
                description: "file with what the card holds, relative to the circuit; left out, an empty card",
                choices: &[],
            },
            ParamInfo {
                name: "size",
                default: "8",
                description: "megabytes, if the image is not bigger",
                choices: &["1", "8", "32", "128", "512", "2048", "8192"],
            },
            ParamInfo {
                name: "type",
                default: "SDHC",
                description: "SDHC: addressed by block; SDSC, up to 1 GB: older, addressed by byte",
                choices: &["SDHC", "SDSC"],
            },
        ],
        dip: None,
        build: |p| {
            let high_capacity = match p.get("type") {
                "SDHC" => true,
                "SDSC" => false,
                other => return Err(format!("type: expected SDHC or SDSC, got {other:?}")),
            };
            let size = p.number("size")?.saturating_mul(1 << 20);
            let image = p.bytes()?.unwrap_or_default();
            Ok(Box::new(crate::io::SdCard::new(crate::io::sd_card::Card::new(image, size, high_capacity)?)))
        },
    },
    ChipInfo {
        name: "FD-400",
        category: "Memory",
        description: "Pertec 8-inch floppy disk drive, on the cable of an 88-DCDD; what is written to its disk is kept beside the image",
        params: &[
            ParamInfo {
                name: "image",
                default: "",
                description: "file with what the disk holds, relative to the circuit; left out, a blank disk",
                choices: &[],
            },
            ParamInfo {
                name: "address",
                default: "0",
                description: "which drive on the cable it is, 0 to 15",
                choices: &[],
            },
        ],
        dip: None,
        build: |p| {
            let disk = crate::io::floppy::Disk::new(p.bytes()?.unwrap_or_default())?;
            let address = u8::try_from(p.number("address")?).map_err(|_| "address: expected 0 to 15")?;
            Ok(Box::new(crate::io::FloppyDrive::new(address, Some(disk))?))
        },
    },
    ChipInfo {
        name: "88-DCDD",
        category: "Interfaces",
        description: "MITS floppy disk controller of the Altair 8800, for up to 16 FD-400 drives",
        params: &[],
        dip: None,
        build: |_| Ok(Box::new(crate::io::FloppyController::default())),
    },
    ChipInfo {
        name: "i4001",
        category: "Memory",
        description: "Intel 4001 ROM for the 4004: 256 bytes and a 4-line I/O port, picked by its chip number",
        params: &[
            ParamInfo { name: "chip", default: "0", description: "chip number, 0 to 15", choices: &[] },
            ParamInfo {
                name: "inputs",
                default: "0000",
                description: "which port lines are inputs, io3 to io0 (1: input, 0: output)",
                choices: &[],
            },
            CONTENTS,
            IMAGE,
        ],
        dip: Some(&dip::bus::I4001),
        build: |p| {
            let chip = p.number("chip")?;
            let chip = u8::try_from(chip).map_err(|_| format!("chip: {chip} is not 0 to 15"))?;
            let text = p.get("inputs");
            let inputs = u8::from_str_radix(text, 2)
                .ok()
                .filter(|&v| text.len() == 4 && v < 16)
                .ok_or_else(|| format!("inputs: expected four 0s and 1s, as 1100, got {text:?}"))?;
            Ok(Box::new(crate::I4001::new(chip, inputs, &p.image_for(8, 256)?)?))
        },
    },
    ChipInfo {
        name: "i4002",
        category: "Memory",
        description: "Intel 4002 RAM for the 4004: four registers of 20 characters and a 4-line output port",
        params: &[ParamInfo {
            name: "variant",
            default: "1",
            description: "4002-1 (chips 0 and 1) or 4002-2 (chips 2 and 3); p0 picks between the two",
            choices: &["1", "2"],
        }],
        dip: Some(&dip::bus::I4002),
        build: |p| {
            let variant = p.number("variant")?;
            Ok(Box::new(crate::I4002::new(u8::try_from(variant).unwrap_or(0))?))
        },
    },
    ChipInfo {
        name: "i4003",
        category: "Interfaces",
        description: "Intel 4003 shift register: 10 bits, serial in, parallel and serial out, to widen the \
                      4004's ports",
        params: &[],
        dip: Some(&dip::bus::I4003),
        build: |_| Ok(Box::new(crate::I4003::new())),
    },
    ChipInfo {
        name: "midi_out",
        category: "Sound",
        description: "MIDI instrument: plays what the circuit sends on its MIDI out (31250 baud) with a simple synthesizer",
        params: &[ParamInfo { name: "volume", default: "0.5", description: "0 to 1", choices: &[] }],
        dip: None,
        build: |p| {
            let text = p.get("volume");
            let volume: f32 = text.trim().parse().map_err(|_| format!("volume: {text:?} is not a number"))?;
            if !(0.0..=1.0).contains(&volume) {
                return Err(format!("volume: {volume} is not 0 to 1"));
            }
            Ok(Box::new(crate::io::MidiOut::new(volume)))
        },
    },
    ChipInfo {
        name: "midi_in",
        category: "Input devices",
        description: "MIDI keyboard into the circuit's MIDI in (31250 baud): play it in its window",
        params: &[ParamInfo {
            name: "channel",
            default: "1",
            description: "MIDI channel, 1 to 16",
            choices: &[],
        }],
        dip: None,
        build: |p| Ok(Box::new(crate::io::MidiIn::new(p.number("channel")?.min(255) as u8)?)),
    },
    ChipInfo {
        name: "mouse",
        category: "Input devices",
        description: "Mouse: quadrature (Amiga, Atari ST, Macintosh) or Microsoft serial; move it in its window",
        params: &[ParamInfo {
            name: "protocol",
            default: "quadrature",
            description: "quadrature (xa, xb, ya, yb and buttons) or serial (tx, 1200 baud 7N1)",
            choices: &["quadrature", "serial"],
        }],
        dip: None,
        build: |p| {
            use crate::io::mouse::Protocol;
            let protocol = match p.get("protocol") {
                "quadrature" => Protocol::Quadrature,
                "serial" => Protocol::Serial,
                other => return Err(format!("protocol: {other:?} is not quadrature or serial")),
            };
            Ok(Box::new(crate::io::Mouse::new(protocol)))
        },
    },
    ChipInfo {
        name: "keypad",
        category: "Input devices",
        description: "Keypad: a grid of push buttons, as on trainer boards, wired as a matrix to scan or \
                      through an encoder; press its keys with the pointer",
        params: &[
            ParamInfo { name: "cols", default: "3", description: "keys across", choices: &[] },
            ParamInfo { name: "rows", default: "4", description: "keys down", choices: &[] },
            ParamInfo {
                name: "labels",
                default: "",
                description: "the keys' labels, separated by spaces, row by row from the top left. Left \
                              out: a telephone's for 3 by 4 and 4 by 4 (with A to D), else hex digits; \
                              with codes=labels, hex digits, a 4 by 4 laid out as a trainer's (0 at the \
                              bottom left)",
                choices: &[],
            },
            ParamInfo {
                name: "wiring",
                default: "matrix",
                description: "matrix (a held key joins row to col; scan the rows, read the columns, \
                              which float otherwise) or encoded (code: the last key; pressed: 1 while one \
                              is held)",
                choices: &["matrix", "encoded"],
            },
            ParamInfo {
                name: "codes",
                default: "place",
                description: "encoded, the code each key gives: place (counting from 0 at the top left) \
                              or labels (each label read as a hex number)",
                choices: &["place", "labels"],
            },
            ParamInfo {
                name: "size",
                default: "medium",
                description: "how big the keys are drawn: small, medium, large, or a number of grid \
                              squares. Only the editor reads it",
                choices: &["small", "medium", "large"],
            },
            ParamInfo {
                name: "typing",
                default: "0",
                description: "1: a computer's keyboard, which typing into a monitor window works. A label's \
                              first character is the key, its second the key with SHIFT; ENTER, SPACE, \
                              DEL, BREAK (Escape) and SHIFT are those keys, and SPACE/BREAK is BREAK with \
                              SHIFT",
                choices: &["0", "1"],
            },
        ],
        dip: None,
        build: |p| {
            use crate::io::keypad::Wiring;
            let wiring = match p.get("wiring") {
                "matrix" => Wiring::Matrix,
                "encoded" => Wiring::Encoded,
                other => return Err(format!("wiring: {other:?} is not matrix or encoded")),
            };
            let label_codes = match p.get("codes") {
                "place" => false,
                "labels" => true,
                other => return Err(format!("codes: {other:?} is not place or labels")),
            };
            let labels = p.get("labels").split_whitespace().map(str::to_string).collect::<Vec<_>>();
            let labels = (!labels.is_empty()).then_some(labels);
            let (cols, rows) = (p.number("cols")? as usize, p.number("rows")? as usize);
            let pad = crate::io::Keypad::new(cols, rows, labels, wiring, label_codes)?;
            Ok(Box::new(if p.get("typing") == "1" { pad.with_typing() } else { pad }))
        },
    },
    ChipInfo {
        name: "joystick",
        category: "Input devices",
        description: "Joystick or controller: Atari-style digital, analog, NES or SNES; play it in its window",
        params: &[ParamInfo {
            name: "kind",
            default: "digital",
            description: "digital (switches pull low), digital_high, analog (8-bit x, y), nes or snes",
            choices: &["digital", "digital_high", "analog", "nes", "snes"],
        }],
        dip: None,
        build: |p| {
            use crate::io::joystick::Kind;
            let kind = match p.get("kind") {
                "digital" => Kind::Digital { active_high: false },
                "digital_high" => Kind::Digital { active_high: true },
                "analog" => Kind::Analog,
                "nes" => Kind::Nes,
                "snes" => Kind::Snes,
                other => {
                    return Err(format!("kind: {other:?} is not digital, digital_high, analog, nes or snes"));
                }
            };
            Ok(Box::new(crate::io::Joystick::new(kind)))
        },
    },
    ChipInfo {
        name: "keyboard",
        category: "Input devices",
        description: "ASCII keyboard: data and a strobe, taken with ack; type into a monitor window",
        params: &[
            ParamInfo {
                name: "upper",
                default: "0",
                description: "1: letters as capitals",
                choices: &["0", "1"],
            },
            ParamInfo {
                name: "bit7",
                default: "0",
                description: "1: bit 7 set on every code",
                choices: &["0", "1"],
            },
        ],
        dip: None,
        build: |p| Ok(Box::new(crate::io::Keyboard::new(p.flag("upper")?, p.flag("bit7")?))),
    },
    ChipInfo {
        name: "sn76489",
        category: "Sound",
        description: "SN76489 sound generator: three tones and noise, each with an attenuator; aout goes to a \
                      speaker with 10 bits, and ready needs a pull-up",
        params: &[
            ParamInfo {
                name: "noise",
                default: "ti",
                description: "ti (the SN76489) or sega (the one inside Sega's consoles, whose noise differs)",
                choices: &["ti", "sega"],
            },
            ParamInfo {
                name: "divider",
                default: "16",
                description: "clock pulses to a step of its counters: 16 (up to 4 MHz), or 2 for an SN76494, \
                              the same chip for an eighth of the clock, which is quicker to simulate",
                choices: &["16", "2"],
            },
        ],
        dip: None,
        build: |p| {
            let kind = match p.get("noise") {
                "ti" => crate::sound::Sn76489Kind::Ti,
                "sega" => crate::sound::Sn76489Kind::Sega,
                other => return Err(format!("noise: {other:?} is not ti or sega")),
            };
            Ok(Box::new(crate::sound::Sn76489::new(kind).with_divider(p.number("divider")?)?))
        },
    },
    ChipInfo {
        name: "ay-3-8910",
        category: "Sound",
        description: "AY-3-8910 sound generator: three tones, noise, an envelope and two 8-bit ports; \
                      its sound goes to a speaker with 10 bits",
        params: AY_PARAMS,
        dip: None,
        build: |p| build_ay(p, crate::sound::AyKind::Ay8910),
    },
    ChipInfo {
        name: "ay-3-8912",
        category: "Sound",
        description: "AY-3-8912 sound generator: an AY-3-8910 with one port; \
                      its sound goes to a speaker with 10 bits",
        params: AY_PARAMS,
        dip: None,
        build: |p| build_ay(p, crate::sound::AyKind::Ay8912),
    },
    ChipInfo {
        name: "ay-3-8913",
        category: "Sound",
        description: "AY-3-8913 sound generator: an AY-3-8910 without ports, and with a chip select; \
                      its sound goes to a speaker with 10 bits",
        params: AY_PARAMS,
        dip: None,
        build: |p| build_ay(p, crate::sound::AyKind::Ay8913),
    },
    ChipInfo {
        name: "ym2149",
        category: "Sound",
        description: "YM2149 sound generator: an AY-3-8910 with a finer envelope, whose sel_n low halves the clock; \
                      its sound goes to a speaker with 10 bits",
        params: AY_PARAMS,
        dip: None,
        build: |p| build_ay(p, crate::sound::AyKind::Ym2149),
    },
    ChipInfo {
        name: "speaker",
        category: "Sound",
        description: "Speaker: plays its input's changes as sound, timed by the simulation",
        params: &[
            ParamInfo {
                name: "bits",
                default: "1",
                description: "input width: 1 for on / off, more for a DAC",
                choices: &[],
            },
            ParamInfo { name: "volume", default: "0.5", description: "0 to 1", choices: &[] },
        ],
        dip: None,
        build: |p| {
            let volume: f32 = p.get("volume").parse().map_err(|_| "volume: expected a number from 0 to 1")?;
            Ok(Box::new(crate::io::Speaker::new(p.number("bits")? as u32, volume)?))
        },
    },
    ChipInfo {
        name: "cassette",
        category: "Sound",
        description: "Cassette deck: plays a WAV file as a digital signal and records one; what is recorded is kept beside the file",
        params: &[
            ParamInfo {
                name: "image",
                default: "",
                description: "WAV file on the tape, relative to the circuit; left out, a blank tape",
                choices: &[],
            },
            ParamInfo {
                name: "minutes",
                default: "30",
                description: "how long the tape is, if the sound is not longer",
                choices: &["5", "15", "30", "45", "60"],
            },
            ParamInfo {
                name: "motor",
                default: "manual",
                description: "manual: the tape turns while a button is down; remote: and the motor pin is high",
                choices: &["manual", "remote"],
            },
            ParamInfo {
                name: "button",
                default: "stop",
                description: "the button that is down at the start",
                choices: &["stop", "play", "record"],
            },
        ],
        dip: None,
        build: |p| {
            use crate::io::cassette::{Button, Deck, Tape};
            let minutes = p.number("minutes")?;
            if !(1..=180).contains(&minutes) {
                return Err("minutes: expected 1 to 180".into());
            }
            let tape = match p.bytes()? {
                Some(wav) => Tape::from_wav(&wav, minutes as u32)?,
                None => Tape::blank(minutes as u32),
            };
            let remote = match p.get("motor") {
                "manual" => false,
                "remote" => true,
                other => return Err(format!("motor: expected manual or remote, got {other:?}")),
            };
            let button = match p.get("button") {
                "stop" => Button::Stop,
                "play" => Button::Play,
                "record" => Button::Record,
                other => return Err(format!("button: expected stop, play or record, got {other:?}")),
            };
            Ok(Box::new(Deck::new(Some(tape), remote, button)))
        },
    },
];

const TIMER_PARAMS: &[ParamInfo] = &[
    ParamInfo {
        name: "mode",
        default: "astable",
        description: "astable (oscillator), monostable (one pulse) or bistable (latch)",
        choices: &["astable", "monostable", "bistable"],
    },
    ParamInfo {
        name: "r1",
        default: "1k",
        description: "R1 in ohms, e.g. 4k7 (astable: VCC to DIS; monostable: R)",
        choices: &[],
    },
    ParamInfo { name: "r2", default: "10k", description: "R2 in ohms (astable: DIS to THRES)", choices: &[] },
    ParamInfo { name: "c", default: "10n", description: "timing capacitor, e.g. 100n or 1u", choices: &[] },
    ParamInfo {
        name: "frequency",
        default: "",
        description: "astable: set the frequency directly instead of R and C",
        choices: &[],
    },
    ParamInfo {
        name: "duty",
        default: "50%",
        description: "with frequency: the time high, as a share of the period",
        choices: &[],
    },
    ParamInfo {
        name: "cv",
        default: "",
        description: "control voltage as a share of the supply (open: 2/3)",
        choices: &[],
    },
    ParamInfo {
        name: "tolerance",
        default: "0%",
        description: "random spread of each interval, e.g. 5%",
        choices: &[],
    },
    ParamInfo {
        name: "seed",
        default: "1",
        description: "seed for the tolerance, so runs repeat",
        choices: &[],
    },
];

const TIMER2_PARAMS: &[ParamInfo] = &[
    ParamInfo {
        name: "mode",
        default: "astable",
        description: "timer 1: astable, monostable or bistable",
        choices: &["astable", "monostable", "bistable"],
    },
    ParamInfo { name: "r1", default: "1k", description: "timer 1: R1 in ohms", choices: &[] },
    ParamInfo { name: "r2", default: "10k", description: "timer 1: R2 in ohms", choices: &[] },
    ParamInfo { name: "c", default: "10n", description: "timer 1: timing capacitor", choices: &[] },
    ParamInfo {
        name: "frequency",
        default: "",
        description: "timer 1: frequency instead of R and C",
        choices: &[],
    },
    ParamInfo {
        name: "duty",
        default: "50%",
        description: "timer 1: share of the period high",
        choices: &[],
    },
    ParamInfo { name: "cv", default: "", description: "timer 1: control voltage (open: 2/3)", choices: &[] },
    ParamInfo {
        name: "mode_2",
        default: "astable",
        description: "timer 2: astable, monostable or bistable",
        choices: &["astable", "monostable", "bistable"],
    },
    ParamInfo { name: "r1_2", default: "1k", description: "timer 2: R1 in ohms", choices: &[] },
    ParamInfo { name: "r2_2", default: "10k", description: "timer 2: R2 in ohms", choices: &[] },
    ParamInfo { name: "c_2", default: "10n", description: "timer 2: timing capacitor", choices: &[] },
    ParamInfo {
        name: "frequency_2",
        default: "",
        description: "timer 2: frequency instead of R and C",
        choices: &[],
    },
    ParamInfo {
        name: "duty_2",
        default: "50%",
        description: "timer 2: share of the period high",
        choices: &[],
    },
    ParamInfo {
        name: "cv_2",
        default: "",
        description: "timer 2: control voltage (open: 2/3)",
        choices: &[],
    },
    ParamInfo {
        name: "tolerance",
        default: "0%",
        description: "random spread of each interval, e.g. 5%",
        choices: &[],
    },
    ParamInfo {
        name: "seed",
        default: "1",
        description: "seed for the tolerance, so runs repeat",
        choices: &[],
    },
];

static TIMER_555: DipDef = DipDef {
    name: "555",
    description: "Timer: oscillator, one-shot or latch, timed by R and C",
    pinout: "GND TRIG >OUT ~RESET -CV THRES %DIS VCC",
    delay_ns: 100,
    eval: |_| {},
};

static TIMER_556: DipDef = DipDef {
    name: "556",
    description: "Dual timer: two 555s in one package",
    pinout: "%1DIS 1THRES -1CV ~1RESET >1OUT 1TRIG GND 2TRIG >2OUT ~2RESET -2CV 2THRES %2DIS VCC",
    delay_ns: 100,
    eval: |_| {},
};

static MONOSTABLE: DipDef = DipDef {
    name: "74123",
    description: "Dual retriggerable one-shot with clear: pulses of 0.45 r c",
    pinout: "1A 1B ~1CLR >~1Q >2Q -2Cext -2Rext GND 2A 2B ~2CLR >~2Q >1Q -1Cext -1Rext VCC",
    delay_ns: 25,
    eval: |_| {},
};

const MONOSTABLE_PARAMS: &[ParamInfo] = &[
    ParamInfo { name: "r", default: "10k", description: "resistor of the first, in ohms", choices: &[] },
    ParamInfo { name: "c", default: "100n", description: "capacitor of the first, in farads", choices: &[] },
    ParamInfo { name: "r_2", default: "10k", description: "resistor of the second", choices: &[] },
    ParamInfo { name: "c_2", default: "100n", description: "capacitor of the second", choices: &[] },
];

fn monostable(p: &ChipParams) -> Result<Box<dyn Component>, String> {
    let value = |n: &str| crate::timer555::parse_component(p.get(n)).map_err(|e| format!("{n}: {e}"));
    let timing = [(value("r")?, value("c")?), (value("r_2")?, value("c_2")?)];
    Ok(Box::new(crate::monostable::Monostable::new(timing)?))
}

/// A share such as `50%` or `0.5`.
fn share(p: &ChipParams, name: &str) -> Result<f64, String> {
    let text = p.get(name);
    let (number, scale) = match text.strip_suffix('%') {
        Some(n) => (n.trim(), 0.01),
        None => (text, 1.0),
    };
    number.parse::<f64>().map(|v| v * scale).map_err(|_| format!("{name}: expected a share like 50% or 0.5"))
}

/// One timer's settings from parameters named with `suffix`.
fn timer_config(p: &ChipParams, suffix: &str) -> Result<crate::timer555::TimerConfig, String> {
    use crate::timer555::{Mode, TimerConfig, parse_component};
    let key = |n: &str| format!("{n}{suffix}");
    let mode = match p.get(&key("mode")) {
        "astable" => Mode::Astable,
        "monostable" => Mode::Monostable,
        "bistable" => Mode::Bistable,
        other => return Err(format!("{}: {other:?} is not astable, monostable or bistable", key("mode"))),
    };
    if !p.get(&key("frequency")).is_empty() {
        if mode != Mode::Astable {
            return Err(format!("{}: only for astable mode", key("frequency")));
        }
        let hz = parse_frequency(p.get(&key("frequency"))).map(|period| dls_core::SEC as f64 / period as f64);
        let hz = hz.map_err(|e| format!("{}: {e}", key("frequency")))?;
        return TimerConfig::from_frequency(hz, share(p, &key("duty"))?);
    }
    let value = |n: &str| parse_component(p.get(&key(n))).map_err(|e| format!("{}: {e}", key(n)));
    let cv = if p.get(&key("cv")).is_empty() { 2.0 / 3.0 } else { share(p, &key("cv"))? };
    TimerConfig::from_rc(mode, value("r1")?, value("r2")?, value("c")?, cv)
}

fn timer(p: &ChipParams, units: usize) -> Result<Box<dyn Component>, String> {
    let mut configs = vec![timer_config(p, "")?];
    if units == 2 {
        configs.push(timer_config(p, "_2")?);
    }
    let seed = p.number("seed")?;
    Ok(Box::new(crate::timer555::Timer555::new(configs, share(p, "tolerance")?, seed)?))
}

/// The `address` parameter of an I2C part: decimal, or hex with `0x`.
fn i2c_address(p: &ChipParams) -> Result<u8, String> {
    let text = p.get("address");
    let parsed = match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        Some(hex) => u8::from_str_radix(hex, 16),
        None => text.parse(),
    };
    parsed.map_err(|_| format!("address: expected a number like 0x27, got {text:?}"))
}

/// The `color` parameter of a lamp display.
fn color_param(p: &ChipParams) -> Result<u32, String> {
    let name = p.get("color");
    crate::io::lamps::lamp_color(name)
        .ok_or_else(|| format!("color: {name:?} is not red, green, yellow, amber, blue or white"))
}

/// A monitor: a standard, with any setting overridden.
fn monitor(p: &ChipParams) -> Result<Box<dyn Component>, String> {
    use crate::io::monitor::{Color, Sync};
    let standard = p.get("standard");
    let mut c = crate::io::MonitorConfig::standard(standard)
        .ok_or_else(|| format!("standard: {standard:?} is not vga, ntsc, pal or secam"))?;
    let set = |name: &str| !p.get(name).is_empty();
    if set("sync") {
        c.sync = match p.get("sync") {
            "separate" => Sync::Separate,
            "composite" => Sync::Composite,
            other => return Err(format!("sync: {other:?} is not separate or composite")),
        };
    }
    if set("polarity") {
        c.sync_active_low = match p.get("polarity") {
            "negative" => true,
            "positive" => false,
            other => return Err(format!("polarity: {other:?} is not negative or positive")),
        };
    }
    if set("color") {
        c.color = match p.get("color") {
            "rgb" => Color::Rgb,
            "mono" => Color::Mono,
            other => return Err(format!("color: {other:?} is not rgb or mono")),
        };
    }
    if set("bits") {
        c.bits = p.number("bits")? as u32;
    }
    if set("width") {
        c.width = p.number("width")? as usize;
    }
    let t = &mut c.timing;
    if set("line") {
        t.line = p.time("line")?;
    }
    if set("h_start") {
        t.h_start = p.time("h_start")?;
    }
    if set("h_active") {
        t.h_active = p.time("h_active")?;
    }
    if set("lines") {
        t.lines = p.number("lines")? as u32;
    }
    if set("v_start") {
        t.v_start = p.number("v_start")? as u32;
    }
    if set("v_active") {
        t.v_active = p.number("v_active")? as u32;
    }
    Ok(Box::new(crate::io::Monitor::new(c)?))
}

const CONTENTS: ParamInfo =
    ParamInfo { name: "contents", default: "", description: "hex bytes: 1e 2f 3*0", choices: &[] };
const IMAGE: ParamInfo = ParamInfo {
    name: "image",
    default: "",
    description: "image file, relative to the circuit (.bin for raw bytes, else hex words or Intel HEX)",
    choices: &[],
};

const MEMORY_PARAMS: &[ParamInfo] = &[CONTENTS, IMAGE];

const EEPROM_PARAMS: &[ParamInfo] = &[
    CONTENTS,
    IMAGE,
    ParamInfo {
        name: "write_time",
        default: "10ms",
        description: "how long writing a page takes (0: at once)",
        choices: &[],
    },
];

const SERIAL_EEPROM_PARAMS: &[ParamInfo] = &[
    CONTENTS,
    IMAGE,
    ParamInfo {
        name: "write_time",
        default: "5ms",
        description: "how long writing a page takes, while it does not answer (0: at once)",
        choices: &[],
    },
];

const TTL_PARAMS: &[ParamInfo] = &[ParamInfo {
    name: "family",
    default: "LS",
    description: "LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high",
    choices: &["LS", "std", "S", "ALS", "F", "HC", "HCT", "AC", "ACT"],
}];

const CMOS_PARAMS: &[ParamInfo] = &[ParamInfo {
    name: "supply",
    default: "5V",
    description: "5V, 10V or 15V: higher is faster",
    choices: &["5V", "10V", "15V"],
}];

/// Where package pin `name` goes among a part's `pins`: the index of the
/// part's pin and the bit of it. A 1-bit pin of that name comes first, so
/// `ca1` is the pin `ca1`; otherwise trailing digits pick a bit, so `d3`
/// is bit 3 of `d`.
pub fn package_pin(pins: &[PinSpec], name: &str) -> Option<(usize, u32)> {
    if let Some(i) = pins.iter().position(|p| p.name == name && p.width == 1) {
        return Some((i, 0));
    }
    let stem = name.trim_end_matches(|c: char| c.is_ascii_digit());
    let bit: u32 = name[stem.len()..].parse().ok()?;
    let i = pins.iter().position(|p| p.name == stem && p.width > 1)?;
    (bit < pins[i].width).then_some((i, bit))
}

/// The logic family chosen for a 7400 or 4000 series chip, or that of the
/// Am2900 family, which has no choice of them.
fn dip_family(p: &ChipParams) -> Result<&'static dip::Family, String> {
    let families = p.info.dip.expect("DIP chips have a definition").families();
    let Some(param) = p.info.params.first().map(|param| param.name) else {
        return Ok(&families[0]);
    };
    let wanted = p.get(param);
    families.iter().find(|f| f.name.eq_ignore_ascii_case(wanted)).ok_or_else(|| {
        let names: Vec<&str> = families.iter().map(|f| f.name).collect();
        format!("{param}: {wanted:?} is not one of {}", names.join(", "))
    })
}

fn dip_chip(p: &ChipParams) -> Result<Box<dyn Component>, String> {
    let def = p.info.dip.expect("DIP chips have a definition");
    Ok(Box::new(DipChip::new(def, dip_family(p)?)))
}

fn analog_switch(p: &ChipParams) -> Result<Box<dyn Component>, String> {
    let chip = crate::analog::ANALOG.iter().find(|d| d.dip.name == p.info.name);
    let chip = chip.expect("one of the analog switches");
    Ok(Box::new(crate::analog::AnalogSwitch::new(chip, dip_family(p)?)))
}

/// The library's own chips.
fn built_in() -> &'static [ChipInfo] {
    static ALL: OnceLock<Vec<ChipInfo>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut all: Vec<ChipInfo> = CHIPS.iter().map(|c| ChipInfo { ..*c }).collect();
        all.push(ChipInfo {
            name: "555",
            category: "Timers",
            description: TIMER_555.description,
            params: TIMER_PARAMS,
            dip: Some(&TIMER_555),
            build: |p| timer(p, 1),
        });
        all.push(ChipInfo {
            name: "556",
            category: "Timers",
            description: TIMER_556.description,
            params: TIMER2_PARAMS,
            dip: Some(&TIMER_556),
            build: |p| timer(p, 2),
        });
        all.push(ChipInfo {
            name: "74123",
            category: "Timers",
            description: MONOSTABLE.description,
            params: MONOSTABLE_PARAMS,
            dip: Some(&MONOSTABLE),
            build: monostable,
        });
        all.push(ChipInfo {
            name: "am2901",
            category: "Am2900 family",
            description: "Am2901 microprocessor slice: 4 bits, sixteen registers and Q, an ALU of eight \
                          functions and shifters, to join side by side",
            params: &[],
            dip: Some(&dip::bus::AM2901),
            build: |_| Ok(Box::new(crate::Am2901::new())),
        });
        all.push(ChipInfo {
            name: "am2903",
            category: "Am2900 family",
            description: "Am2903 microprocessor slice: 4 bits, sixteen registers and Q, an ALU of sixteen \
                          functions, and special ones that multiply, divide and normalize",
            params: &[],
            dip: Some(&dip::bus::AM2903),
            build: |_| Ok(Box::new(crate::Am2903::new())),
        });
        all.push(ChipInfo {
            name: "am2904",
            category: "Am2900 family",
            description: "Am2904 status and shift control unit: two registers for the flags of microprocessor \
                          slices, the test of a condition, the carry in, and what their shifters take in",
            params: &[],
            dip: Some(&dip::bus::AM2904),
            build: |_| Ok(Box::new(crate::Am2904::new())),
        });
        all.push(ChipInfo {
            name: "am2909",
            category: "Am2900 family",
            description: "Am2909 microprogram sequencer slice: 4 bits of the next address, from a counter, a \
                          register, a stack of four words or outside",
            params: &[],
            dip: Some(&dip::bus::AM2909),
            build: |_| Ok(Box::new(crate::Am2909::new())),
        });
        all.push(ChipInfo {
            name: "am2910",
            category: "Am2900 family",
            description: "Am2910 microprogram controller: the next address, 12 bits, by sixteen instructions \
                          for jumps, subroutines and loops",
            params: &[ParamInfo {
                name: "stack",
                default: "9",
                description: "words on the stack: 9 on the Am2910A, 5 on the Am2910",
                choices: &["9", "5"],
            }],
            dip: Some(&dip::bus::AM2910),
            build: |p| {
                let depth = u8::try_from(p.number("stack")?).unwrap_or(0);
                Ok(Box::new(crate::Am2910::new(depth)?))
            },
        });
        all.push(ChipInfo {
            name: "am2914",
            category: "Am2900 family",
            description: "Am2914 interrupt controller: the highest of eight requests that is not masked, as a \
                          number, if it is no lower than a level that rises as interrupts are taken; chips \
                          side by side take more requests",
            params: &[],
            dip: Some(&dip::bus::AM2914),
            build: |_| Ok(Box::new(crate::Am2914::new())),
        });
        all.push(ChipInfo {
            name: "am2911",
            category: "Am2900 family",
            description: "Am2911 microprogram sequencer slice: the Am2909 without its OR inputs, and with one \
                          input for its register and the address from outside",
            params: &[],
            dip: Some(&dip::bus::AM2911),
            build: |_| Ok(Box::new(crate::Am2909::am2911())),
        });
        all.push(ChipInfo {
            name: "am29705",
            category: "Am2900 family",
            description: "Am29705 register file: sixteen words of 4 bits, read at two addresses at once and \
                          written at one of them, for an Am2903 with more registers",
            params: &[],
            dip: Some(&dip::bus::AM29705),
            build: |_| Ok(Box::new(crate::Am29705::new())),
        });
        for def in dip::all() {
            let (category, params) = match def.name {
                name if name.starts_with("74") => ("7400 series", TTL_PARAMS),
                "9368" => ("Displays", &[] as &[ParamInfo]),
                name if name.starts_with("am") => ("Am2900 family", &[] as &[ParamInfo]),
                _ => ("4000 series", CMOS_PARAMS),
            };
            all.push(ChipInfo {
                name: def.name,
                category,
                description: def.description,
                params,
                dip: Some(def),
                build: dip_chip,
            });
        }
        for def in crate::analog::ANALOG {
            all.push(ChipInfo {
                name: def.dip.name,
                category: "4000 series",
                description: def.dip.description,
                params: CMOS_PARAMS,
                dip: Some(&def.dip),
                build: analog_switch,
            });
        }
        all
    })
}

/// A crate of chips written outside Digilogisim, built into a program
/// with it: see [`install`]. A plugin declares itself with
/// `dls_plugin_api::plugin!`, which fills in the crate's own details.
/// A plugin can also be compiled to a WASM module and loaded at run time
/// (by `dls-plugin-host`), which installs it the same way.
pub struct Plugin {
    /// The crate's package name, as its `Cargo.toml` gives it.
    pub package: &'static str,
    /// The crate's name in Rust code: the package name, with `_` for `-`.
    pub krate: &'static str,
    pub version: &'static str,
    /// The directory of the crate's `Cargo.toml`, for a compiled circuit
    /// to build the crate from; for a plugin [`Plugin::loaded`], the
    /// module's file.
    pub path: &'static str,
    pub chips: &'static [ChipInfo],
    /// True for a plugin loaded at run time from a WASM module rather than
    /// built in: a compiled circuit cannot build it in.
    pub loaded: bool,
}

/// The plugins installed, in order.
static PLUGINS: Mutex<Vec<&'static Plugin>> = Mutex::new(Vec::new());

fn plugins() -> std::sync::MutexGuard<'static, Vec<&'static Plugin>> {
    PLUGINS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Adds `plugin`'s chips to the library, after its own and those of the
/// plugins installed before. A program installs its plugins when it
/// starts, before it loads a circuit. Installing a plugin again does
/// nothing; a chip with the name of one already there is refused, and
/// then none of the plugin's chips are added.
pub fn install(plugin: &'static Plugin) -> Result<(), String> {
    let mut installed = plugins();
    if installed.iter().any(|p| std::ptr::eq(*p, plugin)) {
        return Ok(());
    }
    for (i, c) in plugin.chips.iter().enumerate() {
        let taken = lookup(c.name, &installed).map(|t| t.name).or_else(|| {
            plugin.chips[..i].iter().find(|t| t.name.eq_ignore_ascii_case(c.name)).map(|t| t.name)
        });
        if let Some(taken) = taken {
            let from = match installed.iter().find(|p| p.chips.iter().any(|t| t.name == taken)) {
                Some(p) => format!("the plugin {}", p.package),
                None if plugin.chips[..i].iter().any(|t| t.name == taken) => "this plugin".to_string(),
                None => "Digilogisim".to_string(),
            };
            return Err(format!(
                "the plugin {} has a chip called {:?}, but {from} has {taken:?} already",
                plugin.package, c.name
            ));
        }
    }
    installed.push(plugin);
    Ok(())
}

/// The plugins installed, in the order they were.
pub fn installed() -> Vec<&'static Plugin> {
    plugins().clone()
}

/// The plugin `chip` comes from, if it is not one of the library's own.
pub fn plugin_of(chip: &ChipInfo) -> Option<&'static Plugin> {
    plugins().iter().copied().find(|p| p.chips.iter().any(|c| std::ptr::eq(c, chip)))
}

/// Every chip in the library: its own, then the plugins'.
pub fn chips() -> Vec<&'static ChipInfo> {
    let installed = plugins();
    built_in().iter().chain(installed.iter().flat_map(|p| p.chips)).collect()
}

/// The chip called `name`, if there is one. Case is ignored, and a 7400
/// series name may include a family: `74HC00` finds the `7400`.
pub fn chip(name: &str) -> Option<&'static ChipInfo> {
    lookup(name, &plugins())
}

/// [`chip`], or a message that says there is no such chip.
pub fn find(name: &str) -> Result<&'static ChipInfo, String> {
    chip(name).ok_or_else(|| {
        format!("there is no chip called {name:?} (a plugin's chip needs its plugin, built into the program or loaded as a module)")
    })
}

/// [`chip`], with the plugins `installed`.
fn lookup(name: &str, installed: &[&'static Plugin]) -> Option<&'static ChipInfo> {
    let name = name.trim();
    let find = |n: &str| {
        built_in()
            .iter()
            .chain(installed.iter().flat_map(|p| p.chips))
            .find(|c| c.name.eq_ignore_ascii_case(n))
    };
    find(name).or_else(|| {
        let rest = name.get(..2).filter(|p| *p == "74").map(|_| &name[2..])?;
        let number = rest.trim_start_matches(|c: char| c.is_ascii_alphabetic());
        (number.len() < rest.len()).then(|| find(&format!("74{number}"))).flatten()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A parameter with a fixed set of values defaults to one of them, and
    /// the chip builds with each.
    #[test]
    fn every_choice_builds() {
        for chip in chips() {
            for p in chip.params.iter().filter(|p| !p.choices.is_empty()) {
                assert!(p.default.is_empty() || p.choices.contains(&p.default), "{}: {}", chip.name, p.name);
                for choice in p.choices {
                    let params = BTreeMap::from([(p.name.to_string(), choice.to_string())]);
                    if let Err(e) = chip.build(&params) {
                        panic!("{} with {}={choice}: {e}", chip.name, p.name);
                    }
                }
            }
        }
    }

    /// A serial port's color reaches its terminal; left out, the terminal
    /// has its own.
    #[test]
    fn a_serial_port_has_its_terminals_color() {
        let color = |params: &[(&str, &str)]| {
            let params = params.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
            let part = chip("serial").unwrap().build(&params)?;
            Ok::<_, String>(part.as_any().unwrap().downcast_ref::<crate::io::SerialPort>().unwrap().color())
        };
        assert_eq!(color(&[]), Ok(None));
        assert_eq!(color(&[("color", "amber")]), Ok(Some(0xffb000)));
        assert!(color(&[("color", "pink")]).unwrap_err().contains("is not plain, green, amber or white"));
    }

    #[test]
    fn an_inverted_lcd_swaps_its_colors() {
        let lcd = |inverted: &str| {
            let params = BTreeMap::from([("inverted".to_string(), inverted.to_string())]);
            let part = chip("char_lcd").unwrap().build(&params).unwrap();
            part.as_any().unwrap().downcast_ref::<crate::io::CharLcd>().unwrap().colors()
        };
        let (ink, paper) = lcd("no");
        assert_eq!(lcd("yes"), (paper, ink));
    }

    #[test]
    fn every_chip_builds_with_its_defaults() {
        for c in chips() {
            let part = c.build(&BTreeMap::new()).unwrap_or_else(|e| panic!("{}: {e}", c.name));
            assert!(!part.pins().is_empty(), "{}", c.name);
        }
    }

    /// A plugin's chips join the library after its own. A plugin with a
    /// chip whose name is taken is refused whole.
    #[test]
    fn plugins_add_chips_of_their_own() {
        fn register(_: &ChipParams) -> Result<Box<dyn Component>, String> {
            Ok(Box::new(crate::Register::new(4, None)))
        }
        static PLUGIN: Plugin = Plugin {
            package: "test-plugin",
            krate: "test_plugin",
            version: "0.1.0",
            path: "",
            loaded: false,
            chips: &[ChipInfo::new("plugin_register", "Plugins", "A register from a plugin", &[], register)],
        };
        static CLASH: Plugin = Plugin {
            package: "clash",
            chips: &[
                ChipInfo::new("clash_first", "Plugins", "", &[], register),
                ChipInfo::new("74ls00", "Plugins", "", &[], register),
            ],
            ..PLUGIN
        };
        static TWICE: Plugin = Plugin {
            package: "twice",
            chips: &[
                ChipInfo::new("twice", "Plugins", "", &[], register),
                ChipInfo::new("Twice", "Plugins", "", &[], register),
            ],
            ..PLUGIN
        };
        install(&PLUGIN).unwrap();
        install(&PLUGIN).unwrap();
        assert_eq!(installed().iter().filter(|p| std::ptr::eq(**p, &PLUGIN)).count(), 1);
        let found = chip("Plugin_Register").unwrap();
        assert!(std::ptr::eq(plugin_of(found).unwrap(), &PLUGIN));
        assert!(plugin_of(chip("6502").unwrap()).is_none());
        let at = chips().iter().position(|c| std::ptr::eq(*c, found)).unwrap();
        assert!(at >= built_in().len());
        assert_eq!(found.build(&BTreeMap::new()).unwrap().type_name(), "register");

        let err = install(&CLASH).err().unwrap();
        assert!(err.contains(r#"a chip called "74ls00", but Digilogisim has "7400""#), "{err}");
        assert!(chip("clash_first").is_none());
        let err = install(&TWICE).err().unwrap();
        assert!(err.contains(r#"a chip called "Twice", but this plugin has "twice""#), "{err}");
        assert!(chip("twice").is_none());
    }

    #[test]
    fn unknown_chips_and_parameters_are_refused() {
        assert!(chip("6502").is_some());
        assert!(chip("not-a-chip").is_none());
        let params = BTreeMap::from([("speed".to_string(), "fast".to_string())]);
        let err = chip("6502").unwrap().build(&params).err().unwrap();
        assert!(err.contains("no parameters"), "{err}");
    }

    #[test]
    fn every_package_pin_is_one_bit_of_the_part_and_every_bit_has_a_pin() {
        use dls_core::PinDir;
        for c in chips() {
            let Some(def) = c.dip else { continue };
            let pins = c.build(&BTreeMap::new()).unwrap().pins();
            let mut seen: Vec<Vec<bool>> = pins.iter().map(|p| vec![false; p.width as usize]).collect();
            for p in def.pins() {
                if matches!(p.kind, DipPinKind::Power | DipPinKind::NoConnect) {
                    continue;
                }
                let (i, bit) = package_pin(&pins, p.name).unwrap_or_else(|| {
                    panic!("{}: pin {} ({}) is not on the part", c.name, p.number, p.name)
                });
                assert!(!seen[i][bit as usize], "{}: {} twice", c.name, p.name);
                seen[i][bit as usize] = true;
                let fits = match pins[i].dir {
                    PinDir::In => p.kind == DipPinKind::Input,
                    PinDir::InOut | PinDir::Pass => p.kind == DipPinKind::Bidir,
                    PinDir::Out => {
                        matches!(
                            p.kind,
                            DipPinKind::Output | DipPinKind::OpenCollector | DipPinKind::TriState
                        )
                    }
                };
                assert!(
                    fits,
                    "{}: pin {} is {:?} but the part's {} is {:?}",
                    c.name, p.name, p.kind, pins[i].name, pins[i].dir
                );
            }
            for (pin, bits) in pins.iter().zip(&seen) {
                assert!(bits.iter().all(|&b| b), "{}: {} has bits with no package pin", c.name, pin.name);
            }
        }
    }
}
