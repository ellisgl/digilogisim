//! The Digilogisim circuit file format (RON).
//!
//! ```ron
//! Circuit(
//!     format_version: 1,
//!     name: "half_adder",
//!     nets: { "a": 1, "b": 1, "sum": 1, "carry": 1 },
//!     parts: {
//!         "in_a": (kind: Input(), pins: { "out": "a" }),
//!         "in_b": (kind: Input(), pins: { "out": "b" }),
//!         "xor": (kind: Xor(), pins: { "in0": "a", "in1": "b", "out": "sum" }),
//!         "and": (kind: And(), pins: { "in0": "a", "in1": "b", "out": "carry" }, delay: "8ns/12ns"),
//!     },
//! )
//! ```
//!
//! * Nets and parts are maps sorted by name, so saving is deterministic and
//!   diffs stay small.
//! * Every file carries `format_version`. Files from older versions are
//!   upgraded on load; files from newer versions are refused.
//! * `Option` fields can be written without `Some(...)`.
//! * Parts may carry a schematic position (`pos`, in grid units) and a
//!   `rotation` in degrees (0, 90, 180 or 270, clockwise). Both are layout
//!   only: connectivity always comes from `pins`.
//!
//! # Versions
//!
//! * 1: netlist only.
//! * 2: adds `pos` and `rotation`. Version 1 files load unchanged.
//! * 3: `Button` takes fields (`Button(active_low: true)`). A bare `Button`,
//!   as earlier versions wrote it, still reads as `Button()`. `Throw` takes
//!   `momentary`, and parts take `mirror`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub mod files;
mod flatten;
pub mod image;
pub mod symbol;
pub mod taps;
pub mod testbench;

use dls_core::{BuildError, Circuit, Delay, DelayMode, Value, parse_frequency, parse_time};
use dls_parts as parts;

/// Largest memory address width, in bits.
pub use dls_parts::MAX_ADDR_WIDTH;
/// The color of a lamp display's `color` parameter.
pub use dls_parts::io::char_lcd::lcd_colors as parts_lcd_colors;
pub use dls_parts::io::lamps::lamp_color as parts_lamp_color;
/// The library of behavioral chips, for [`PartKind::Chip`].
pub use dls_parts::library;
/// Reading and replacing what memories hold.
pub use dls_parts::storage;
pub use flatten::{Netlist, NetlistNet, NetlistPart};
pub use image::ImageFile;
use ron::extensions::Extensions;
use serde::{Deserialize, Serialize};
pub use taps::TapFlow;
pub use testbench::{Step, TestCase, TestReport, TruthTable};

/// The format version this build writes and the newest it reads.
pub const FORMAT_VERSION: u32 = 5;

/// A circuit file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename = "Circuit", deny_unknown_fields)]
pub struct CircuitFile {
    pub format_version: u32,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Net name to width in bits.
    pub nets: BTreeMap<String, u32>,
    /// Part name to part.
    pub parts: BTreeMap<String, PartEntry>,
    /// Parameters, for use as a subcircuit: each name lists the settings it
    /// changes, as `part.field` (`width`, `addr_width`, `select`, `inputs`
    /// or `delay`, or any parameter of a chip) or `nets.name` (a net's
    /// width). The values in this file
    /// are the defaults.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, Vec<String>>,
    /// The order of its pins when it is used as a subcircuit, from the top,
    /// by port name. Ports not listed come after these, by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub port_order: Vec<String>,
    /// The same circuit as one behavioral part, for subcircuit instances
    /// that choose [`Form::Behavioral`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub behavioral: Option<Behavioral>,
    /// Tests of the circuit, run by `dls test` and the editor.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tests: Vec<TestCase>,
    /// The front panel: the parts a user plays, laid out on their own
    /// with the logic hidden.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panel: Option<Panel>,
    /// Wires drawn by hand, or with other corners, by the pin they end at
    /// (`"part.pin"`). Each runs from its net's driver to that pin. Wires
    /// not listed are routed automatically. Layout only: connections come
    /// from `pins`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub wires: BTreeMap<String, Wire>,
    /// Colors of wires, by net: names or `#rrggbb`. Only the editor reads
    /// them.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub wire_colors: BTreeMap<String, String>,
    /// Text and shapes on the schematic, under its parts and wires.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drawings: Vec<Drawing>,
    /// The directory the file was loaded from or saved to. Memory image
    /// paths are relative to it. Not stored in the file.
    #[serde(skip)]
    pub base_dir: Option<PathBuf>,
    /// Images to start memories with in place of the file's own, by the
    /// memory's full name (`cpu/rom` in subcircuit `cpu`): see
    /// [`CircuitFile::set_image`]. Not stored in the file.
    #[serde(skip)]
    pub images: BTreeMap<String, ImageFile>,
}

/// A front panel: some of the circuit's parts, each at its own place on
/// the panel, and text and shapes. The parts keep their rotation and
/// look.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Panel {
    /// The panel's color: a name or `#rrggbb`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Part name to its place on the panel.
    #[serde(default)]
    pub parts: BTreeMap<String, PanelPart>,
    /// Text printed on the panel, as files before drawings had it: a file
    /// that loads has its labels among its drawings instead.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<PanelLabel>,
    /// Text and shapes on the panel, under its parts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drawings: Vec<Drawing>,
    /// Show beside each part's label the key that works it.
    #[serde(default, skip_serializing_if = "is_default")]
    pub show_keys: bool,
}

/// Text or a shape on the schematic or a front panel, for whoever reads
/// it: it takes no part in the circuit. Only the editor reads it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Drawing {
    pub shape: Shape,
    /// Its top-left corner, in grid units; a line's start.
    pub pos: (i32, i32),
    /// A color name or `#rrggbb`. Left out, the color of text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

/// What a [`Drawing`] is. Sizes are in grid units.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Shape {
    /// Text, a line of it for each line of `text`.
    Text {
        text: String,
        /// The height of a line; 1 by default.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<f32>,
        /// In a font whose characters are all equally wide, for tables and
        /// drawings made of characters.
        #[serde(default, skip_serializing_if = "is_false")]
        fixed_width: bool,
    },
    /// A rectangle, `size` wide and high: its outline, or `filled`.
    Rect {
        size: (i32, i32),
        #[serde(default, skip_serializing_if = "is_false")]
        filled: bool,
    },
    /// The ellipse in a rectangle `size` wide and high: its outline, or
    /// `filled`.
    Ellipse {
        size: (i32, i32),
        #[serde(default, skip_serializing_if = "is_false")]
        filled: bool,
    },
    /// A straight line, to `to` from its start.
    Line { to: (i32, i32) },
}

impl Shape {
    /// What it is, for people: "Text", "Rectangle", ...
    pub fn name(&self) -> &'static str {
        match self {
            Shape::Text { .. } => "Text",
            Shape::Rect { .. } => "Rectangle",
            Shape::Ellipse { .. } => "Ellipse",
            Shape::Line { .. } => "Line",
        }
    }
}

impl Drawing {
    /// The rectangle it takes, as its top-left and bottom-right corners,
    /// in grid units. Text is taken as 0.6 of its height wide a character.
    pub fn bounds(&self) -> ((f32, f32), (f32, f32)) {
        let (x, y) = (self.pos.0 as f32, self.pos.1 as f32);
        match &self.shape {
            Shape::Text { text, size, .. } => {
                let size = size.unwrap_or(1.0);
                let lines = text.lines().count().max(1) as f32;
                let widest = text.lines().map(|l| l.chars().count()).max().unwrap_or(0).max(1) as f32;
                ((x, y), (x + widest * size * 0.6, y + lines * size))
            }
            Shape::Rect { size, .. } | Shape::Ellipse { size, .. } => {
                ((x, y), (x + size.0 as f32, y + size.1 as f32))
            }
            Shape::Line { to } => {
                let (ex, ey) = (x + to.0 as f32, y + to.1 as f32);
                ((x.min(ex), y.min(ey)), (x.max(ex), y.max(ey)))
            }
        }
    }
}

/// How one wire is drawn.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wire {
    /// The points it passes through, in grid units, in order from the
    /// driver; straight lines join them, at any angle. `None`: routed
    /// automatically.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<Vec<(i32, i32)>>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub corners: Corners,
}

/// How a wire turns its corners.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Corners {
    /// Sharp.
    #[default]
    Square,
    /// Cut off at 45 degrees.
    Bevel,
    /// Rounded.
    Round,
}

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

/// A part's place on a front panel.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelPart {
    /// Top-left corner, in grid units.
    pub pos: (i32, i32),
    /// Text beside the part, in place of its name. An empty label shows
    /// nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Which side of the part the label is on.
    #[serde(default, skip_serializing_if = "is_default")]
    pub label_at: LabelAt,
    /// The key that works a button or switch while the circuit runs, by
    /// its name: `"R"`, `"5"`, `"Space"`, `"Left"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// The game pad button that works it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pad: Option<PadButton>,
    /// The keys that work a row of switches, by the bit each switch sets,
    /// or a keypad, by each of its keys' places, counted from 0 row by row
    /// from the top left.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub keys: BTreeMap<u32, String>,
}

/// A button of a game pad, by its place on an Xbox one; the left stick is
/// also `Up`, `Down`, `Left` and `Right`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PadButton {
    Up,
    Down,
    Left,
    Right,
    A,
    B,
    X,
    Y,
    L,
    R,
    Start,
    Select,
}

impl PadButton {
    pub const ALL: [PadButton; 12] = {
        use PadButton::*;
        [Up, Down, Left, Right, A, B, X, Y, L, R, Start, Select]
    };

    pub fn name(self) -> &'static str {
        match self {
            PadButton::Up => "Up",
            PadButton::Down => "Down",
            PadButton::Left => "Left",
            PadButton::Right => "Right",
            PadButton::A => "A",
            PadButton::B => "B",
            PadButton::X => "X",
            PadButton::Y => "Y",
            PadButton::L => "L",
            PadButton::R => "R",
            PadButton::Start => "Start",
            PadButton::Select => "Select",
        }
    }
}

/// Where a part's label sits on a front panel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LabelAt {
    /// Centered under the part.
    #[default]
    Below,
    /// Centered over it.
    Above,
    /// To its left, lined up with its middle.
    Left,
    /// To its right, lined up with its middle.
    Right,
}

/// Text printed on a front panel.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelLabel {
    pub text: String,
    /// The text's top-left corner, in grid units.
    pub pos: (i32, i32),
    /// Text height in grid units; 1 by default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f32>,
}

/// A circuit's behavioral form: one part that does what the circuit does.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Behavioral {
    pub kind: PartKind,
    /// Port name to the part's pin name, for ports named differently from
    /// the pin they connect to. Every port connects to a pin; pins no port
    /// connects to are left unconnected.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pins: BTreeMap<String, String>,
}

/// Port name and pin name pairs.
pub type PinMap = Vec<(String, String)>;

/// Which form a subcircuit instance is simulated in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Form {
    /// The circuit's own parts.
    #[default]
    Gates,
    /// The circuit's behavioral part (see [`CircuitFile::behavioral`]).
    Behavioral,
}

fn is_gates(form: &Form) -> bool {
    *form == Form::Gates
}

/// Which way a shifter moves bits, and what comes in at the other end.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Shift {
    /// Towards the highest bit; zeros come in.
    #[default]
    Left,
    /// Towards bit 0; zeros come in.
    Right,
    /// Towards bit 0; copies of the highest bit, the sign, come in.
    Arithmetic,
    /// Towards the highest bit; the bits that go out come in.
    RotateLeft,
    /// Towards bit 0; the bits that go out come in.
    RotateRight,
}

/// The pins a ROM or RAM has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemoryInterface {
    /// A ROM has `addr`, `oe` and `data`; a RAM has `addr`, data in `d`,
    /// `we`, `clk`, `oe` and data out `q`, and is written on rising clock
    /// edges while `we` is 1.
    #[default]
    Basic,
    /// As memory chips have: address `a`, one data bus `d` both ways, and
    /// active-low chip enable `ce_n`, output enable `oe_n` and (for a RAM
    /// or an EEPROM) write enable `we_n`. Read while `ce_n` and `oe_n` are
    /// low; written while `ce_n` and `we_n` are low.
    Bus,
}

/// Which byte of a word comes first in an image file of bytes, for a
/// memory whose words have more than 8 bits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ByteOrder {
    /// The least significant, as the 8086 and the 6502 store words.
    #[default]
    LowFirst,
    /// The most significant, as the 68000 and the 6800 store them.
    HighFirst,
}

/// How a value of several bits is written. One with unknown or undriven
/// bits is always written bit by bit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum NumberFormat {
    /// Binary up to 4 bits, hexadecimal above.
    #[default]
    Auto,
    Binary,
    Hex,
    Decimal,
    /// As two's complement.
    Signed,
}

impl NumberFormat {
    pub const ALL: [NumberFormat; 5] = [
        NumberFormat::Auto,
        NumberFormat::Binary,
        NumberFormat::Hex,
        NumberFormat::Decimal,
        NumberFormat::Signed,
    ];

    /// For people: "Hexadecimal".
    pub fn name(self) -> &'static str {
        match self {
            NumberFormat::Auto => "Automatic",
            NumberFormat::Binary => "Binary",
            NumberFormat::Hex => "Hexadecimal",
            NumberFormat::Decimal => "Decimal",
            NumberFormat::Signed => "Signed decimal",
        }
    }

    /// `value` in this format: `0b1010`, `0xA`, `10` or `-6`. Decimals go
    /// up to 128 bits, and wider values are written in hexadecimal.
    pub fn text(self, value: &dls_core::Value) -> String {
        let width = value.width();
        if !value.is_known() || width == 1 {
            return value.to_string();
        }
        let bits = value.to_binary_string();
        let hex = || {
            let pad = bits.len().next_multiple_of(4);
            let padded = format!("{bits:0>pad$}");
            let digits = padded.as_bytes().chunks(4).map(|d| {
                let nibble = d.iter().fold(0, |n, b| n << 1 | u32::from(b - b'0'));
                char::from_digit(nibble, 16).expect("four bits are a digit").to_ascii_uppercase()
            });
            format!("0x{}", digits.collect::<String>())
        };
        let number = u128::from_str_radix(&bits, 2).ok();
        match (self, number) {
            (NumberFormat::Binary, _) => format!("0b{bits}"),
            (NumberFormat::Auto, _) if width <= 4 => format!("0b{bits}"),
            (NumberFormat::Decimal, Some(n)) => n.to_string(),
            (NumberFormat::Signed, Some(n)) => {
                // (The sign bit moved to the top, and the copies shifted in.)
                let unused = 128 - width;
                (((n << unused) as i128) >> unused).to_string()
            }
            _ => hex(),
        }
    }

    /// The most characters a value of `width` bits takes.
    pub fn longest(self, width: u32) -> usize {
        let decimal = |bits: u32| (f64::from(bits) * std::f64::consts::LOG10_2).floor() as usize + 1;
        match self {
            NumberFormat::Binary => width as usize + 2,
            NumberFormat::Auto if width <= 4 => width as usize + 2,
            NumberFormat::Decimal if width <= 128 => decimal(width),
            NumberFormat::Signed if width <= 128 => decimal(width.saturating_sub(1)) + 1,
            _ => width.div_ceil(4) as usize + 2,
        }
    }
}

/// Which way a port carries signals, seen from inside the circuit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PortDir {
    In,
    Out,
}

/// A subcircuit's port, as seen from the circuit using it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortInfo {
    pub name: String,
    pub width: u32,
    pub dir: PortDir,
}

/// The ports a circuit offers when used as a subcircuit, by name.
pub fn ports_of(file: &CircuitFile) -> Vec<PortInfo> {
    let port = |(name, e): (&String, &PartEntry)| match e.kind {
        PartKind::Port { dir, width } => Some(PortInfo { name: name.clone(), width, dir }),
        _ => None,
    };
    let mut ports: Vec<PortInfo> = file.parts.iter().filter_map(port).collect();
    if !file.port_order.is_empty() {
        let place = |p: &PortInfo| file.port_order.iter().position(|n| *n == p.name);
        ports.sort_by_cached_key(|p| place(p).unwrap_or(usize::MAX));
    }
    ports
}

/// One part in a circuit file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartEntry {
    pub kind: PartKind,
    /// Pin name to net name. Pins left out are unconnected.
    #[serde(default)]
    pub pins: BTreeMap<String, String>,
    /// Propagation delay: `"10ns"`, or rise/fall as `"8ns/12ns"`. Defaults
    /// to the part's own delay.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delay: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delay_mode: Option<DelayModeDef>,
    /// Schematic position of the part's origin, in grid units.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pos: Option<(i32, i32)>,
    /// Clockwise rotation in degrees: 0, 90, 180 or 270.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rotation: u16,
    /// Mirrored left to right, about its own vertical axis, before it is
    /// rotated. Only the editor reads it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub mirror: bool,
    /// Draw a chip as its package, pins in datasheet order, instead of
    /// as a block with inputs on the left. A chip with buses is then wired
    /// a pin per bit (`d3`, bit 3 of `d`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub package: bool,
    /// How a switch or button looks: a toggle, a front-panel paddle, and
    /// so on. Left out, a plain box. Only the editor reads it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<SwitchStyle>,
    /// The color of a styled switch or an LED: a name or `#rrggbb`. Several,
    /// separated by commas, color a row of switches in groups of three
    /// from the right, as on octal front panels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Extra room between the switches of a styled row, in grid units.
    /// Left out, they sit side by side, as on a DIP switch. Only the
    /// editor reads it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spacing: Option<f32>,
    /// Leave that room only after every this many switches, counted from
    /// the right as the colors are, instead of between every pair: the
    /// groups of three of an octal front panel. Only the editor reads it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<u32>,
    /// How big an LED is drawn: `small`, `medium` or `large`, or how many
    /// grid squares across. Left out, medium. Only the editor reads it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<String>,
    /// Where the editor writes the part's name. Left out, above it, or
    /// for a tunnel nowhere: its label already names its net (see
    /// [`LabelPlace::default_for`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<LabelPlace>,
    /// How a bus splitter or merger looks: a fan of wires from a spine,
    /// as in Logisim-Evolution. Left out, a box. Only the editor reads it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fan: Option<FanStyle>,
    /// Puts a splitter's or merger's highest field first (at the top)
    /// instead of its lowest. Only the editor reads it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub msb_first: bool,
    /// Keep what a RAM or an EEPROM holds from one run to the next, as one
    /// with a battery does. Changes to a card, tape or disk always are. Where that is kept is up to the program that
    /// runs the circuit: see [`NetlistPart::saved`].
    #[serde(default, skip_serializing_if = "is_false")]
    pub saved: bool,
    /// Start an EEPROM, a card, a tape or a disk write-protected: it is read, but not written.
    #[serde(default, skip_serializing_if = "is_false")]
    pub write_protected: bool,
}

/// Where a splitter's bus joins its spine, facing east: at the top, the
/// fields fanning out below (left-handed); at the bottom (right-handed);
/// or in the middle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FanStyle {
    Left,
    Right,
    Centered,
}

impl FanStyle {
    pub const ALL: [FanStyle; 3] = [FanStyle::Left, FanStyle::Right, FanStyle::Centered];

    pub fn name(self) -> &'static str {
        match self {
            FanStyle::Left => "Left-handed",
            FanStyle::Right => "Right-handed",
            FanStyle::Centered => "Centered",
        }
    }
}

/// Where the editor writes a part's name on the schematic.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LabelPlace {
    Above,
    Below,
    Left,
    Right,
    /// Not shown.
    Hidden,
}

impl LabelPlace {
    pub const ALL: [LabelPlace; 5] =
        [LabelPlace::Above, LabelPlace::Below, LabelPlace::Left, LabelPlace::Right, LabelPlace::Hidden];

    /// Where a part of kind `kind` has its name when its file does not
    /// say: above it, or for a tunnel nowhere, as the tunnel shows its
    /// label, which is what joins it to the others of its net, and a
    /// supply or ground symbol says all there is to say.
    pub fn default_for(kind: &PartKind) -> LabelPlace {
        match kind {
            PartKind::Tunnel { .. } | PartKind::Vcc | PartKind::Gnd => LabelPlace::Hidden,
            _ => LabelPlace::Above,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            LabelPlace::Above => "Above",
            LabelPlace::Below => "Below",
            LabelPlace::Left => "Left",
            LabelPlace::Right => "Right",
            LabelPlace::Hidden => "Hidden",
        }
    }
}

/// The look of a switch or button.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SwitchStyle {
    /// A metal bat toggle: up for 1.
    Toggle,
    /// A minicomputer front-panel paddle: up for 1.
    Paddle,
    /// A lit rocker: lit for 1.
    Rocker,
    /// A slide switch: up for 1.
    Slide,
    /// One position of a DIP switch block: up for 1.
    Dip,
    /// A round push button with a lit ring: lit for 1.
    Lit,
}

impl SwitchStyle {
    pub const ALL: [SwitchStyle; 6] = [
        SwitchStyle::Toggle,
        SwitchStyle::Paddle,
        SwitchStyle::Rocker,
        SwitchStyle::Slide,
        SwitchStyle::Dip,
        SwitchStyle::Lit,
    ];

    pub fn name(self) -> &'static str {
        match self {
            SwitchStyle::Toggle => "Toggle",
            SwitchStyle::Paddle => "Paddle",
            SwitchStyle::Rocker => "Rocker",
            SwitchStyle::Slide => "Slide",
            SwitchStyle::Dip => "DIP",
            SwitchStyle::Lit => "Lit button",
        }
    }
}

impl PartEntry {
    /// A part with no connections, default delay and no position.
    pub fn new(kind: PartKind) -> PartEntry {
        PartEntry {
            kind,
            pins: BTreeMap::new(),
            delay: None,
            delay_mode: None,
            pos: None,
            rotation: 0,
            mirror: false,
            package: false,
            style: None,
            color: None,
            spacing: None,
            group: None,
            size: None,
            label: None,
            fan: None,
            msb_first: false,
            saved: false,
            write_protected: false,
        }
    }
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_zero(n: &u16) -> bool {
    *n == 0
}

/// Serde mirror of [`DelayMode`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DelayModeDef {
    Inertial,
    Transport,
}

fn one() -> u32 {
    1
}
fn two() -> usize {
    2
}
fn is_one(w: &u32) -> bool {
    *w == 1
}
fn is_two(n: &usize) -> bool {
    *n == 2
}

/// The part types. Widths default to 1 and gate input
/// counts to 2.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum PartKind {
    And {
        #[serde(default = "two", skip_serializing_if = "is_two")]
        inputs: usize,
        #[serde(default = "one", skip_serializing_if = "is_one")]
        width: u32,
    },
    Or {
        #[serde(default = "two", skip_serializing_if = "is_two")]
        inputs: usize,
        #[serde(default = "one", skip_serializing_if = "is_one")]
        width: u32,
    },
    Xor {
        #[serde(default = "two", skip_serializing_if = "is_two")]
        inputs: usize,
        #[serde(default = "one", skip_serializing_if = "is_one")]
        width: u32,
    },
    Nand {
        #[serde(default = "two", skip_serializing_if = "is_two")]
        inputs: usize,
        #[serde(default = "one", skip_serializing_if = "is_one")]
        width: u32,
    },
    Nor {
        #[serde(default = "two", skip_serializing_if = "is_two")]
        inputs: usize,
        #[serde(default = "one", skip_serializing_if = "is_one")]
        width: u32,
    },
    Xnor {
        #[serde(default = "two", skip_serializing_if = "is_two")]
        inputs: usize,
        #[serde(default = "one", skip_serializing_if = "is_one")]
        width: u32,
    },
    Not {
        #[serde(default = "one", skip_serializing_if = "is_one")]
        width: u32,
    },
    Buffer {
        #[serde(default = "one", skip_serializing_if = "is_one")]
        width: u32,
    },
    TriState {
        #[serde(default = "one", skip_serializing_if = "is_one")]
        width: u32,
    },
    Constant {
        #[serde(default = "one", skip_serializing_if = "is_one")]
        width: u32,
        value: String,
    },
    /// The supply: a 1-bit constant 1, drawn as a power symbol, with no
    /// settings.
    Vcc,
    /// Ground: a 1-bit constant 0, drawn as a ground symbol, with no
    /// settings.
    Gnd,
    /// Set from outside: the CLI's `--set`, or a test bench.
    Input {
        #[serde(default = "one", skip_serializing_if = "is_one")]
        width: u32,
        /// Starting value; defaults to 0.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        initial: Option<String>,
    },
    /// A momentary push button (1 bit): `1` while pressed, else `0`, or
    /// with `active_low`, `0` while pressed, else `1`. Simulates like an
    /// `Input`; the editor makes it momentary.
    Button {
        #[serde(default, skip_serializing_if = "is_false")]
        active_low: bool,
    },
    /// A double-throw switch with real contacts (SPDT; DPDT and more with
    /// `poles`): each pole's common pin `c` is thrown to `a` or `b`, and a
    /// closed contact passes signals both ways, pull-ups included. Pins
    /// `c`, `a`, `b`, or `c1`, `a1`, `b1`, `c2`, ... with several poles.
    /// Set like a 1-bit `Input`: 0 throws to `a`, 1 to `b`.
    Throw {
        #[serde(default = "one", skip_serializing_if = "is_one")]
        poles: u32,
        #[serde(default = "one", skip_serializing_if = "is_one")]
        width: u32,
        /// Starts thrown to `b`.
        #[serde(default, skip_serializing_if = "is_false")]
        to_b: bool,
        /// A push button: the editor throws it the other way only while it
        /// is held down.
        #[serde(default, skip_serializing_if = "is_false")]
        momentary: bool,
    },
    /// A relay: contacts as those of [`PartKind::Throw`], moved by a coil
    /// between pins `coil1` and `coil2`. It is on while one is high and the
    /// other low; `c` then meets `b`, and else `a`. The part's `delay` is
    /// how long the contacts take, to pull in and to let go (`"5ms/3ms"`).
    Relay {
        #[serde(default = "one", skip_serializing_if = "is_one")]
        poles: u32,
        #[serde(default = "one", skip_serializing_if = "is_one")]
        width: u32,
    },
    /// Give exactly one of `frequency` (`"1MHz"`) or `period` (`"1us"`).
    Clock {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        frequency: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        period: Option<String>,
        /// Fraction of the period spent high; default 0.5.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        duty: Option<f64>,
        /// Time of the first rising edge; default: after the low half.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        phase: Option<String>,
    },
    PullUp {
        #[serde(default = "one", skip_serializing_if = "is_one")]
        width: u32,
    },
    PullDown {
        #[serde(default = "one", skip_serializing_if = "is_one")]
        width: u32,
    },
    Adder {
        #[serde(default = "one", skip_serializing_if = "is_one")]
        width: u32,
    },
    Register {
        #[serde(default = "one", skip_serializing_if = "is_one")]
        width: u32,
        /// Power-on value; default `X`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        initial: Option<String>,
    },
    /// Synchronous binary counter with load, enable and clear.
    Counter {
        #[serde(default = "one", skip_serializing_if = "is_one")]
        width: u32,
        /// Power-on value; default `X`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        initial: Option<String>,
    },
    /// Shift register of `length` stages with parallel load, shift enable
    /// and clear.
    ShiftRegister {
        /// Bits of each stage.
        #[serde(default = "one", skip_serializing_if = "is_one")]
        width: u32,
        length: u32,
        /// Power-on value of all the stages, the first lowest; default `X`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        initial: Option<String>,
    },
    /// A new random number on each rising clock edge: the same ones in
    /// every run, and others for another `seed`.
    Random {
        #[serde(default = "one", skip_serializing_if = "is_one")]
        width: u32,
        #[serde(default, skip_serializing_if = "is_default")]
        seed: u64,
    },
    /// Selects one of `2^select` inputs.
    Mux {
        #[serde(default = "one", skip_serializing_if = "is_one")]
        width: u32,
        #[serde(default = "one", skip_serializing_if = "is_one")]
        select: u32,
    },
    /// One output per input value.
    Decoder {
        #[serde(default = "one", skip_serializing_if = "is_one")]
        select: u32,
    },
    /// Priority encoder: number of the highest input that is `1`.
    Encoder {
        #[serde(default = "one", skip_serializing_if = "is_one")]
        select: u32,
    },
    /// Compares `a` with `b`: `lt`, `eq`, `gt`.
    Comparator {
        #[serde(default = "one", skip_serializing_if = "is_one")]
        width: u32,
        /// They are two's complement numbers.
        #[serde(default, skip_serializing_if = "is_default")]
        signed: bool,
    },
    /// `a * b + add`, in halves `low` and `high`.
    Multiplier {
        #[serde(default = "one", skip_serializing_if = "is_one")]
        width: u32,
        /// They are two's complement numbers.
        #[serde(default, skip_serializing_if = "is_default")]
        signed: bool,
    },
    /// Divides `a`, below `high` if that is connected, by `b`: `q`, and
    /// what is left, `r`.
    Divider {
        #[serde(default = "one", skip_serializing_if = "is_one")]
        width: u32,
        /// They are two's complement numbers.
        #[serde(default, skip_serializing_if = "is_default")]
        signed: bool,
    },
    /// Shifts `in` by `by` bits.
    Shifter {
        #[serde(default = "one", skip_serializing_if = "is_one")]
        width: u32,
        #[serde(default, skip_serializing_if = "is_default")]
        shift: Shift,
    },
    /// Arithmetic / logic unit with carry and zero flags.
    Alu {
        #[serde(default = "one", skip_serializing_if = "is_one")]
        width: u32,
    },
    /// Splits a bus into fields, least significant first.
    Split { fields: Vec<u32> },
    /// Joins fields into a bus, least significant first.
    Merge { fields: Vec<u32> },
    /// Joins a bus to its fields, least significant first, whichever way
    /// signals go: loading works that out from what drives each side (see
    /// [`taps`]). Pins `bus`, then `f0`, `f1`, ...
    Tap { fields: Vec<u32> },
    /// Read-only memory. Contents come from `contents` (hex words, see
    /// [`image`]) or an `image` file, relative to the circuit file. With
    /// the bus interface and a `write_time`, an EEPROM: it can be written,
    /// each write taking that long.
    Rom {
        addr_width: u32,
        data_width: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        contents: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        image: Option<String>,
        /// Of an image file of bytes.
        #[serde(default, skip_serializing_if = "is_default")]
        byte_order: ByteOrder,
        #[serde(default, skip_serializing_if = "is_default")]
        interface: MemoryInterface,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        write_time: Option<String>,
    },
    /// Read-write memory: written on rising clock edges, or with the bus
    /// interface while it is selected and `we_n` is low. Optional initial
    /// contents as for [`PartKind::Rom`]; other words start unknown.
    Ram {
        addr_width: u32,
        data_width: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        contents: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        image: Option<String>,
        /// Of an image file of bytes.
        #[serde(default, skip_serializing_if = "is_default")]
        byte_order: ByteOrder,
        #[serde(default, skip_serializing_if = "is_default")]
        interface: MemoryInterface,
    },
    /// One pin of this circuit's interface when it is used as a
    /// subcircuit; the part's name is the pin's name. On its own (at the
    /// top level) an input port works like an `Input` and an output port
    /// like a `Probe`. Pins: `out` for an input port, `in` for an output.
    Port {
        dir: PortDir,
        #[serde(default = "one", skip_serializing_if = "is_one")]
        width: u32,
    },
    /// A labelled connector: every tunnel with the same label in a circuit
    /// is connected, without a drawn wire. Pin: `p`.
    Tunnel {
        label: String,
        #[serde(default = "one", skip_serializing_if = "is_one")]
        width: u32,
    },
    /// Another circuit file used as a part, relative to this file. Its pins
    /// are that circuit's ports.
    Subcircuit {
        path: String,
        /// Values for the subcircuit's parameters, by name.
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        params: BTreeMap<String, String>,
        /// Gate level (the default) or the circuit's behavioral part.
        #[serde(default, skip_serializing_if = "is_gates")]
        form: Form,
        /// The ports, read from the file when the circuit is loaded (see
        /// [`CircuitFile::resolve_subcircuits`]).
        #[serde(skip)]
        ports: Vec<PortInfo>,
        /// The names of the subcircuit's parameters, read with its ports.
        #[serde(skip)]
        param_names: Vec<String>,
        /// True if the circuit has a behavioral form, read with its ports.
        #[serde(skip)]
        has_behavioral: bool,
    },
    /// A behavioral part from the library (see [`dls_parts::library`]),
    /// such as a processor, by name.
    Chip {
        name: String,
        /// Values for the chip's parameters, by name; the rest take their
        /// defaults.
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        params: BTreeMap<String, String>,
    },
    /// Rising-edge D flip-flop with asynchronous `set` / `reset`.
    DFlipFlop {
        /// Power-on state, `"0"` or `"1"`; default `X`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        initial: Option<String>,
    },
    /// Rising-edge T (toggle) flip-flop with asynchronous `set` / `reset`.
    TFlipFlop {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        initial: Option<String>,
    },
    /// Rising-edge JK flip-flop with asynchronous `set` / `reset`.
    JkFlipFlop {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        initial: Option<String>,
    },
    /// Transparent D latch.
    DLatch,
    /// Set-reset latch.
    SrLatch,
    /// A 1-bit LED.
    Led,
    /// Shows a net's value.
    Probe {
        #[serde(default = "one", skip_serializing_if = "is_one")]
        width: u32,
        /// How the value is written.
        #[serde(default, skip_serializing_if = "is_default")]
        format: NumberFormat,
    },
}

/// Error loading a circuit file.
#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    #[error("cannot read {path}: {source}")]
    Io { path: String, source: std::io::Error },
    #[error("{0}")]
    Parse(String),
    #[error(
        "file format version {found} is newer than this build supports ({supported}); upgrade digilogisim"
    )]
    TooNew { found: u32, supported: u32 },
    #[error("unsupported file format version {0}")]
    BadVersion(u32),
    #[error("part {part:?}: rotation must be 0, 90, 180 or 270, got {rotation}")]
    BadRotation { part: String, rotation: u16 },
    #[error("parameter {param:?}: {message}")]
    BadParam { param: String, message: String },
    #[error("part {part:?}: {message}")]
    Part { part: String, message: String },
    #[error("part {part:?} pin {pin:?} refers to unknown net {net:?}")]
    UnknownNet { part: String, pin: String, net: String },
    #[error(transparent)]
    Build(#[from] BuildError),
}

pub(crate) fn ron_options() -> ron::Options {
    ron::Options::default().with_default_extension(Extensions::IMPLICIT_SOME)
}

/// Parses a circuit file, reading a bare `Button` (as files before format
/// version 3 wrote it) as `Button()`: where the parser wants the fields of
/// a `Button`, give it none.
fn parse_file(text: &str) -> Result<CircuitFile, ron::error::SpannedError> {
    let mut text = std::borrow::Cow::Borrowed(text);
    loop {
        match ron_options().from_str(&text) {
            Err(e) if e.code == ron::Error::ExpectedStructLike => {
                let at = byte_offset(&text, e.span.start);
                if !at.is_some_and(|at| text[..at].trim_end().ends_with("Button")) {
                    return Err(e);
                }
                text.to_mut().insert_str(at.unwrap(), "()");
            }
            parsed => return parsed,
        }
    }
}

/// The byte offset in `text` of a parser's position (line and column, from
/// 1, in characters).
fn byte_offset(text: &str, at: ron::error::Position) -> Option<usize> {
    let line_start = if at.line <= 1 { 0 } else { text.match_indices('\n').nth(at.line - 2)?.0 + 1 };
    let line = &text[line_start..];
    let column = line.char_indices().nth(at.col.checked_sub(1)?).map_or(line.len(), |(i, _)| i);
    Some(line_start + column)
}

/// Reads just `format_version`, ignoring the rest.
#[derive(Deserialize)]
#[serde(rename = "Circuit")]
struct VersionProbe {
    format_version: u32,
}

impl CircuitFile {
    /// An empty circuit at the current format version.
    pub fn new(name: impl Into<String>) -> CircuitFile {
        CircuitFile {
            format_version: FORMAT_VERSION,
            name: name.into(),
            description: String::new(),
            nets: BTreeMap::new(),
            parts: BTreeMap::new(),
            params: BTreeMap::new(),
            port_order: Vec::new(),
            behavioral: None,
            tests: Vec::new(),
            panel: None,
            wires: BTreeMap::new(),
            wire_colors: BTreeMap::new(),
            drawings: Vec::new(),
            base_dir: None,
            images: BTreeMap::new(),
        }
    }

    /// Parses RON text, upgrading older format versions.
    pub fn from_ron(text: &str) -> Result<CircuitFile, LoadError> {
        let opts = ron_options();
        let probe: VersionProbe = opts.from_str(text).map_err(|e| LoadError::Parse(e.to_string()))?;
        match probe.format_version {
            v if v > FORMAT_VERSION => {
                return Err(LoadError::TooNew { found: v, supported: FORMAT_VERSION });
            }
            0 => return Err(LoadError::BadVersion(0)),
            _ => {}
        }
        let mut file = parse_file(text).map_err(|e| LoadError::Parse(e.to_string()))?;
        // Version 1 -> 2 only added optional layout fields and 2 -> 3 a
        // button's fields; 3 -> 4 made splitters and mergers bus taps.
        file.format_version = FORMAT_VERSION;
        taps::upgrade_splitters(&mut file);
        // A panel's labels, from before drawings, are text drawings.
        if let Some(panel) = &mut file.panel {
            for label in std::mem::take(&mut panel.labels) {
                panel.drawings.push(Drawing {
                    shape: Shape::Text { text: label.text, size: label.size, fixed_width: false },
                    pos: label.pos,
                    color: None,
                });
            }
        }
        for (name, part) in &file.parts {
            if !matches!(part.rotation, 0 | 90 | 180 | 270) {
                return Err(LoadError::BadRotation { part: name.clone(), rotation: part.rotation });
            }
        }
        // Every parameter must name settings that exist: try each with a
        // harmless value on a copy.
        for (param, targets) in &file.params {
            let mut copy = file.clone();
            for target in targets {
                let value = if target.ends_with(".delay") { "1ns" } else { "1" };
                copy.set_param_target(target, value)
                    .map_err(|message| LoadError::BadParam { param: param.clone(), message })?;
            }
        }
        file.behavioral_pins().map_err(|message| LoadError::Part { part: "behavioral".into(), message })?;
        if let Some(panel) = &file.panel
            && let Some(name) = panel.parts.keys().find(|name| !file.parts.contains_key(*name))
        {
            return Err(LoadError::Part {
                part: name.clone(),
                message: "is on the panel but not in the circuit".into(),
            });
        }
        Ok(file)
    }

    /// This circuit with parameters set: each value replaces every setting
    /// its parameter lists.
    pub fn with_params(&self, values: &BTreeMap<String, String>) -> Result<CircuitFile, String> {
        let mut file = self.clone();
        for (name, value) in values {
            let targets = self
                .params
                .get(name)
                .ok_or_else(|| format!("{:?} has no parameter named {name:?}", self.name))?;
            for target in targets {
                file.set_param_target(target, value).map_err(|e| format!("parameter {name:?}: {e}"))?;
            }
        }
        Ok(file)
    }

    /// For a circuit with a behavioral form: each port with the pin of the
    /// behavioral part it connects to. Checks that every port has a pin of
    /// its width and direction. `Ok(None)` without a behavioral form.
    pub fn behavioral_pins(&self) -> Result<Option<(PartKind, PinMap)>, String> {
        let Some(b) = &self.behavioral else { return Ok(None) };
        let specs = b.kind.pin_specs()?;
        let mut map = Vec::new();
        for port in ports_of(self) {
            let pin = b.pins.get(&port.name).unwrap_or(&port.name).clone();
            let spec = specs
                .iter()
                .find(|s| s.name == pin)
                .ok_or_else(|| format!("port {:?} has no pin {pin:?} on the behavioral part", port.name))?;
            let direction_ok = match port.dir {
                PortDir::In => spec.is_input(),
                PortDir::Out => spec.is_output(),
            };
            if !direction_ok || spec.width != port.width {
                return Err(format!(
                    "port {:?} ({} bit(s), {:?}) does not match the behavioral part's pin {pin:?} ({} bit(s), {:?})",
                    port.name, port.width, port.dir, spec.width, spec.dir
                ));
            }
            map.push((port.name, pin));
        }
        for port in b.pins.keys() {
            if !self.parts.get(port).is_some_and(|e| matches!(e.kind, PartKind::Port { .. })) {
                return Err(format!("the behavioral part's pins list {port:?}, which is not a port"));
            }
        }
        Ok(Some((b.kind.clone(), map)))
    }

    /// Sets one parameter target: `nets.NAME` or `PART.FIELD`.
    fn set_param_target(&mut self, target: &str, value: &str) -> Result<(), String> {
        let number =
            || value.trim().parse::<u32>().map_err(|_| format!("{target}: expected a number, got {value:?}"));
        if let Some(net) = target.strip_prefix("nets.") {
            let width = self.nets.get_mut(net).ok_or_else(|| format!("{target}: no net named {net:?}"))?;
            *width = number()?;
            return Ok(());
        }
        let (part, field) =
            target.rsplit_once('.').ok_or_else(|| format!("{target:?}: expected part.field or nets.name"))?;
        let kind = if part == "behavioral" && !self.parts.contains_key(part) {
            let b = self
                .behavioral
                .as_mut()
                .ok_or_else(|| format!("{target}: this circuit has no behavioral form"))?;
            if field == "delay" {
                return Err(format!("{target}: set the behavioral part's delay on the instance"));
            }
            &mut b.kind
        } else {
            let entry =
                self.parts.get_mut(part).ok_or_else(|| format!("{target}: no part named {part:?}"))?;
            if field == "delay" {
                parse_delay(value).map_err(|e| format!("{target}: {e}"))?;
                entry.delay = Some(value.trim().to_string());
                return Ok(());
            }
            &mut entry.kind
        };
        if let PartKind::Chip { params, .. } = kind {
            // Checked against the chip's own parameters when it is built.
            params.insert(field.to_string(), value.trim().to_string());
            return Ok(());
        }
        let kind_name = entry_kind_name(kind);
        let missing = || format!("{target}: a {kind_name} part has no {field}");
        match field {
            "width" => *kind.width_mut().ok_or_else(missing)? = number()?,
            "addr_width" => *kind.addr_width_mut().ok_or_else(missing)? = number()?,
            "select" => *kind.select_mut().ok_or_else(missing)? = number()?,
            "inputs" => *kind.inputs_mut().ok_or_else(missing)? = number()? as usize,
            _ => {
                return Err(format!(
                    "{target}: parameters can set width, addr_width, select, inputs or delay, not {field:?}"
                ));
            }
        }
        Ok(())
    }

    /// Reads and parses a file.
    pub fn load(path: impl AsRef<Path>) -> Result<CircuitFile, LoadError> {
        let mut file = CircuitFile::load_unresolved(path.as_ref())?;
        // Problems surface again, with context, when the circuit is built.
        file.resolve_subcircuits();
        Ok(file)
    }

    /// The circuit inside the subcircuit part `name`, as it is simulated:
    /// its file with the parameters the part sets.
    pub fn inside(&self, name: &str) -> Result<CircuitFile, String> {
        let Some(PartKind::Subcircuit { path, params, form, .. }) = self.parts.get(name).map(|e| &e.kind)
        else {
            return Err("not a subcircuit".into());
        };
        if *form == Form::Behavioral {
            return Err("simulated as one part, so there is nothing inside; its Form in Properties can be \
                        set to gates"
                .into());
        }
        let dir = self.base_dir.clone().unwrap_or_else(|| PathBuf::from("."));
        let mut file = flatten::load_child(&dir, path)?.1.with_params(params)?;
        file.resolve_subcircuits();
        Ok(file)
    }

    /// Loads a file without reading its subcircuits' ports.
    pub(crate) fn load_unresolved(path: &Path) -> Result<CircuitFile, LoadError> {
        let text = files::read_to_string(path)
            .map_err(|source| LoadError::Io { path: path.display().to_string(), source })?;
        let mut file = CircuitFile::from_ron(&text)?;
        file.base_dir = Some(path.parent().map_or_else(|| PathBuf::from("."), Path::to_path_buf));
        Ok(file)
    }

    /// Formats as RON. The output is deterministic.
    pub fn to_ron(&self) -> String {
        // Struct names only at the top level: `Circuit(...)`, but plain
        // `(...)` for each part, matching hand-written files.
        // Unix line endings on every platform, so a file saved on Windows
        // diffs cleanly against one saved elsewhere.
        let config = ron::ser::PrettyConfig::new().indentor("    ").new_line("\n");
        let body = ron_options().to_string_pretty(self, config).expect("circuit files always serialize");
        format!("Circuit{body}\n")
    }

    /// Builds a simulatable circuit.
    pub fn build(&self) -> Result<Circuit, LoadError> {
        self.netlist()?.build()
    }

    /// Flattens the circuit to its nets and parts, as [`CircuitFile::build`]
    /// would simulate them.
    pub fn netlist(&self) -> Result<Netlist, LoadError> {
        flatten::netlist(self)
    }

    /// The circuit's memories that can start with an image, those of its
    /// subcircuits with them, by name.
    pub fn memories(&self) -> Result<Vec<Memory>, LoadError> {
        let mut memories: Vec<Memory> = self
            .netlist()?
            .parts
            .into_iter()
            .filter_map(|p| {
                let kind = p.kind?;
                let part = match &kind {
                    PartKind::Chip { name, .. } => name.clone(),
                    PartKind::Ram { .. } => "RAM".into(),
                    _ => "ROM".into(),
                };
                let write_protected = p.component.as_any().and_then(storage::write_protected);
                let starts_with = kind.starts_with()?;
                let slot = p.component.as_any().is_some_and(storage::is_slot);
                Some(Memory { name: p.name, part, starts_with, saved: p.saved, slot, write_protected })
            })
            .collect();
        memories.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(memories)
    }

    /// Starts memory `name` with `image`, or, with `None`, with what the
    /// file says again. If the circuit has no such memory, or `image` does
    /// not fit it, says why and changes nothing.
    pub fn set_image(&mut self, name: &str, image: Option<ImageFile>) -> Result<(), String> {
        let memories = self.memories().map_err(|e| e.to_string())?;
        if !memories.iter().any(|m| m.name == name) {
            let known: Vec<&str> = memories.iter().map(|m| m.name.as_str()).collect();
            return Err(match known.is_empty() {
                true => "the circuit has no memory to load an image into".into(),
                false => format!("the circuit has no memory {name:?} (it has {})", known.join(", ")),
            });
        }
        let before = match image {
            Some(image) => self.images.insert(name.to_string(), image),
            None => self.images.remove(name),
        };
        if let Err(e) = self.netlist() {
            match before {
                Some(image) => self.images.insert(name.to_string(), image),
                None => self.images.remove(name),
            };
            return Err(match e {
                LoadError::Part { message, .. } => message,
                e => e.to_string(),
            });
        }
        Ok(())
    }

    /// [`CircuitFile::set_image`] as an option of a program says it:
    /// `NAME=FILE`, or `FILE` alone if just one memory, slots aside, starts
    /// with anything.
    pub fn set_image_option(&mut self, option: &str) -> Result<(), String> {
        let memories = self.memories().map_err(|e| e.to_string())?;
        let named = option.split_once('=').filter(|(name, _)| memories.iter().any(|m| m.name == *name));
        let (name, path) = match named {
            Some((name, path)) => (name.to_string(), path),
            None => {
                let mut full = memories.iter().filter(|m| m.starts_with != StartsWith::Nothing && !m.slot);
                match (full.next(), full.next()) {
                    (Some(only), None) => (only.name.clone(), option),
                    _ => {
                        let known: Vec<&str> = memories.iter().map(|m| m.name.as_str()).collect();
                        return Err(match known.is_empty() {
                            true => "the circuit has no memory to load an image into".into(),
                            false => {
                                format!("{option}: say which memory, as NAME=FILE: {}", known.join(", "))
                            }
                        });
                    }
                }
            }
        };
        let image = ImageFile::read(Path::new(path))?;
        self.set_image(&name, Some(image)).map_err(|e| format!("{path} does not go in {name}: {e}"))
    }

    /// Reads the ports of every subcircuit this file uses, so their pins
    /// are known before building. Returns the problems found, by part
    /// (those parts are left without ports).
    pub fn resolve_subcircuits(&mut self) -> Vec<(String, String)> {
        let dir = self.base_dir.clone().unwrap_or_else(|| PathBuf::from("."));
        let mut problems = Vec::new();
        for (name, entry) in &mut self.parts {
            if let Err(e) = entry.kind.resolve_ports(&dir) {
                problems.push((name.clone(), e));
            }
        }
        problems
    }
}

/// `"10ns"` or `"8ns/12ns"` (rise/fall).
/// A kind's variant name, such as `Register`, for messages.
fn entry_kind_name(kind: &PartKind) -> String {
    let text = format!("{kind:?}");
    text.split(|c: char| !c.is_alphanumeric()).next().unwrap_or_default().to_string()
}

fn parse_delay(text: &str) -> Result<Delay, String> {
    let (rise, fall) = match text.split_once('/') {
        Some((r, f)) => (parse_time(r), parse_time(f)),
        None => (parse_time(text), parse_time(text)),
    };
    Ok(Delay {
        rise: rise.map_err(|e| e.to_string())?,
        fall: fall.map_err(|e| e.to_string())?,
        mode: DelayMode::Inertial,
    })
}

fn check_width(width: u32) -> Result<u32, String> {
    if width == 0 { Err("width must be at least 1".into()) } else { Ok(width) }
}

fn parse_value(text: &str, width: u32) -> Result<Value, String> {
    Value::parse(text, width).map_err(|e| e.to_string())
}

fn flip_flop(
    kind: parts::FlipFlopKind,
    initial: &Option<String>,
) -> Result<Box<dyn dls_core::Component>, String> {
    let initial = match initial.as_deref().map(str::trim) {
        None => None,
        Some("0") => Some(false),
        Some("1") => Some(true),
        Some(other) => return Err(format!("initial state must be \"0\" or \"1\", not {other:?}")),
    };
    Ok(Box::new(parts::FlipFlop::new(kind, initial)))
}

impl PartKind {
    /// The kind as a circuit file writes it, on one line, such as
    /// `Input(width: 1)`.
    pub fn to_ron(&self) -> String {
        let config =
            ron::ser::PrettyConfig::new().compact_structs(true).compact_arrays(true).compact_maps(true);
        ron_options().to_string_pretty(self, config).expect("part kinds always serialize")
    }

    /// The width parameter, for kinds that have one.
    pub fn width_mut(&mut self) -> Option<&mut u32> {
        use PartKind::*;
        match self {
            And { width, .. }
            | Or { width, .. }
            | Xor { width, .. }
            | Nand { width, .. }
            | Nor { width, .. }
            | Xnor { width, .. }
            | Not { width }
            | Buffer { width }
            | TriState { width }
            | Constant { width, .. }
            | Input { width, .. }
            | Throw { width, .. }
            | Relay { width, .. }
            | PullUp { width }
            | PullDown { width }
            | Adder { width }
            | Register { width, .. }
            | Counter { width, .. }
            | ShiftRegister { width, .. }
            | Random { width, .. }
            | Mux { width, .. }
            | Comparator { width, .. }
            | Multiplier { width, .. }
            | Divider { width, .. }
            | Shifter { width, .. }
            | Alu { width }
            | Rom { data_width: width, .. }
            | Port { width, .. }
            | Tunnel { width, .. }
            | Ram { data_width: width, .. }
            | Probe { width, .. } => Some(width),
            Button { .. }
            | Vcc
            | Gnd
            | Clock { .. }
            | Led
            | DFlipFlop { .. }
            | TFlipFlop { .. }
            | JkFlipFlop { .. }
            | DLatch
            | SrLatch
            | Decoder { .. }
            | Encoder { .. }
            | Split { .. }
            | Merge { .. }
            | Tap { .. }
            | Subcircuit { .. }
            | Chip { .. } => None,
        }
    }

    /// Whether its numbers are two's complement, for kinds that can work on
    /// either.
    pub fn signed_mut(&mut self) -> Option<&mut bool> {
        match self {
            PartKind::Comparator { signed, .. }
            | PartKind::Multiplier { signed, .. }
            | PartKind::Divider { signed, .. } => Some(signed),
            _ => None,
        }
    }

    /// The number of address bits, for memories.
    pub fn addr_width_mut(&mut self) -> Option<&mut u32> {
        match self {
            PartKind::Rom { addr_width, .. } | PartKind::Ram { addr_width, .. } => Some(addr_width),
            _ => None,
        }
    }

    /// The number of select bits, for multiplexers and decoders.
    pub fn select_mut(&mut self) -> Option<&mut u32> {
        match self {
            PartKind::Mux { select, .. } | PartKind::Decoder { select } | PartKind::Encoder { select } => {
                Some(select)
            }
            _ => None,
        }
    }

    /// The number of stages, for a shift register.
    pub fn length_mut(&mut self) -> Option<&mut u32> {
        match self {
            PartKind::ShiftRegister { length, .. } => Some(length),
            _ => None,
        }
    }

    /// The number of gate inputs, for gates.
    pub fn inputs_mut(&mut self) -> Option<&mut usize> {
        use PartKind::*;
        match self {
            And { inputs, .. }
            | Or { inputs, .. }
            | Xor { inputs, .. }
            | Nand { inputs, .. }
            | Nor { inputs, .. }
            | Xnor { inputs, .. } => Some(inputs),
            _ => None,
        }
    }

    /// For a subcircuit: reads its ports from the file, relative to `dir`
    /// (on failure it is left with none). Other kinds are unchanged.
    pub fn resolve_ports(&mut self, dir: &Path) -> Result<(), String> {
        if let PartKind::Subcircuit { path, params, ports, param_names, has_behavioral, .. } = self {
            ports.clear();
            let (_, child) = flatten::load_child(dir, path)?;
            *param_names = child.params.keys().cloned().collect();
            *has_behavioral = child.behavioral.is_some();
            *ports = ports_of(&child.with_params(params)?);
        }
        Ok(())
    }

    /// The part's pins. For a subcircuit these are its resolved ports;
    /// other parts are instantiated without reading memory images.
    pub fn pin_specs(&self) -> Result<Vec<dls_core::PinSpec>, String> {
        match self {
            PartKind::Subcircuit { ports, .. } => Ok(ports
                .iter()
                .map(|p| match p.dir {
                    PortDir::In => dls_core::PinSpec::input(p.name.clone(), p.width),
                    PortDir::Out => dls_core::PinSpec::output(p.name.clone(), p.width),
                })
                .collect()),
            PartKind::Tunnel { width, .. } => Ok(vec![dls_core::PinSpec::input("p", check_width(*width)?)]),
            _ => Ok(self.instantiate_in(None)?.pins()),
        }
    }

    /// Creates the simulation component for this part kind, or explains
    /// why the parameters are invalid. Memory image files are read relative
    /// to the current directory.
    pub fn instantiate(&self) -> Result<Box<dyn dls_core::Component>, String> {
        instantiate(self, Some(Path::new(".")), None)
    }

    /// Like [`PartKind::instantiate`], reading memory image files relative
    /// to `dir`, or not at all if `dir` is `None` (enough to learn the
    /// part's pins).
    pub fn instantiate_in(&self, dir: Option<&Path>) -> Result<Box<dyn dls_core::Component>, String> {
        self.instantiate_with(dir, None)
    }

    /// [`PartKind::instantiate_in`], with a memory starting with `image`
    /// if there is one.
    pub(crate) fn instantiate_with(
        &self,
        dir: Option<&Path>,
        image: Option<&ImageFile>,
    ) -> Result<Box<dyn dls_core::Component>, String> {
        instantiate(self, dir, image)
    }

    /// The file a part names, if it names one: a subcircuit's circuit, or
    /// a memory's or card's image. Relative to the circuit file.
    pub fn file_path_mut(&mut self) -> Option<&mut String> {
        let path = match self {
            PartKind::Subcircuit { path, .. } => path,
            PartKind::Rom { image: Some(path), .. } | PartKind::Ram { image: Some(path), .. } => path,
            PartKind::Chip { name, params } => {
                let info = dls_parts::library::find(name).ok()?;
                info.params.iter().find(|p| p.name == "image")?;
                params.get_mut("image")?
            }
            _ => return None,
        };
        (!path.trim().is_empty()).then_some(path)
    }

    /// What a part that can start with a memory image does start with;
    /// `None` for any other part.
    pub fn starts_with(&self) -> Option<StartsWith> {
        let (contents, image) = match self {
            PartKind::Rom { contents, image, .. } | PartKind::Ram { contents, image, .. } => {
                (contents.as_deref(), image.as_deref())
            }
            PartKind::Chip { name, params } => {
                let info = dls_parts::library::find(name).ok()?;
                info.params.iter().find(|p| p.name == "image")?;
                (params.get("contents").map(String::as_str), params.get("image").map(String::as_str))
            }
            _ => return None,
        };
        let given = |text: Option<&str>| text.map(str::trim).filter(|t| !t.is_empty()).map(str::to_string);
        Some(match (given(image), given(contents)) {
            (Some(path), _) => StartsWith::Image(path),
            (None, Some(_)) => StartsWith::Contents,
            (None, None) => StartsWith::Nothing,
        })
    }
}

/// A memory of a circuit: see [`CircuitFile::memories`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Memory {
    /// Its full name, with its subcircuit path (`cpu/rom`).
    pub name: String,
    /// What it is: the name of a chip, or `ROM` or `RAM`.
    pub part: String,
    pub starts_with: StartsWith,
    /// What it holds is to be kept between runs: see
    /// [`NetlistPart::saved`].
    pub saved: bool,
    /// It is a slot for a card, a tape or a disk, which can be changed while the
    /// circuit runs.
    pub slot: bool,
    /// Whether it starts write-protected; `None` if it is not an
    /// EEPROM, a card, a tape or a disk.
    pub write_protected: Option<bool>,
}

/// What a circuit's file starts a memory with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartsWith {
    /// An image file, by the path in the circuit's file.
    Image(String),
    /// Words written in the circuit's file.
    Contents,
    Nothing,
}

/// The initial contents of a memory: inline words or an image file.
fn memory_image(
    layout: image::Layout,
    contents: &Option<String>,
    image: &Option<String>,
    dir: Option<&Path>,
) -> Result<Vec<u64>, String> {
    match (contents, image) {
        (Some(_), Some(_)) => Err("give `contents` or `image`, not both".into()),
        (Some(text), None) => {
            image::parse_text(text, layout.data_width).map_err(|e| format!("contents: {e}"))
        }
        (None, Some(path)) => match dir {
            Some(dir) => image::load(&dir.join(path), layout),
            None => Ok(Vec::new()),
        },
        (None, None) => Ok(Vec::new()),
    }
}

fn instantiate(
    kind: &PartKind,
    dir: Option<&Path>,
    given_image: Option<&ImageFile>,
) -> Result<Box<dyn dls_core::Component>, String> {
    use parts::GateOp::*;
    let memory_image = |layout, contents: &Option<String>, image: &Option<String>| match given_image {
        Some(given) => given.words(layout),
        None => memory_image(layout, contents, image, dir),
    };
    let gate = |op, inputs: usize, width: u32| -> Result<Box<dyn dls_core::Component>, String> {
        if inputs == 0 {
            return Err("a gate needs at least one input".into());
        }
        Ok(Box::new(parts::Gate::new(op, inputs, check_width(width)?)))
    };
    Ok(match *kind {
        PartKind::And { inputs, width } => gate(And, inputs, width)?,
        PartKind::Or { inputs, width } => gate(Or, inputs, width)?,
        PartKind::Xor { inputs, width } => gate(Xor, inputs, width)?,
        PartKind::Nand { inputs, width } => gate(Nand, inputs, width)?,
        PartKind::Nor { inputs, width } => gate(Nor, inputs, width)?,
        PartKind::Xnor { inputs, width } => gate(Xnor, inputs, width)?,
        PartKind::Not { width } => Box::new(parts::Not::new(check_width(width)?)),
        PartKind::Buffer { width } => Box::new(parts::Buffer::new(check_width(width)?)),
        PartKind::TriState { width } => Box::new(parts::TriState::new(check_width(width)?)),
        PartKind::Constant { width, ref value } => {
            Box::new(parts::Constant::new(parse_value(value, check_width(width)?)?))
        }
        PartKind::Vcc => Box::new(parts::Constant::new(Value::from_u64(1, 1))),
        PartKind::Gnd => Box::new(parts::Constant::new(Value::from_u64(1, 0))),
        PartKind::Input { width, ref initial } => {
            let width = check_width(width)?;
            let v = match initial {
                Some(t) => parse_value(t, width)?,
                None => Value::zero(width),
            };
            Box::new(parts::Input::new(v))
        }
        PartKind::Clock { ref frequency, ref period, duty, ref phase } => {
            let period = match (frequency, period) {
                (Some(f), None) => parse_frequency(f).map_err(|e| e.to_string())?,
                (None, Some(p)) => parse_time(p).map_err(|e| e.to_string())?,
                _ => return Err("give exactly one of `frequency` or `period`".into()),
            };
            let duty = duty.unwrap_or(0.5);
            Box::new(match phase {
                Some(p) => parts::Clock::new(period, duty, parse_time(p).map_err(|e| e.to_string())?)?,
                None => parts::Clock::with_duty(period, duty)?,
            })
        }
        PartKind::Button { active_low } => Box::new(parts::Input::new(Value::from_u64(1, active_low as u64))),
        PartKind::Throw { poles, width, to_b, .. } => {
            if !(1..=8).contains(&poles) {
                return Err(format!("poles: {poles} is not 1 to 8"));
            }
            Box::new(parts::Throw::new(poles, check_width(width)?, to_b))
        }
        PartKind::Relay { poles, width } => {
            if !(1..=8).contains(&poles) {
                return Err(format!("poles: {poles} is not 1 to 8"));
            }
            Box::new(parts::Relay::new(poles, check_width(width)?))
        }
        PartKind::Led => Box::new(parts::Indicator::led()),
        PartKind::Probe { width, .. } => Box::new(parts::Indicator::probe(check_width(width)?)),
        PartKind::PullUp { width } => Box::new(parts::Pull::up(check_width(width)?)),
        PartKind::PullDown { width } => Box::new(parts::Pull::down(check_width(width)?)),
        PartKind::Adder { width } => Box::new(parts::Adder::new(check_width(width)?)),
        PartKind::Counter { width, ref initial } => {
            let width = check_width(width)?;
            let init = initial.as_deref().map(|t| parse_value(t, width)).transpose()?;
            Box::new(parts::Counter::new(width, init))
        }
        PartKind::ShiftRegister { width, length, ref initial } => {
            let new = |initial| parts::ShiftRegister::new(width, length, initial);
            new(None)?; // Before its bits are counted.
            let init = initial.as_deref().map(|t| parse_value(t, width * length)).transpose()?;
            Box::new(new(init)?)
        }
        PartKind::Random { width, seed } => Box::new(parts::Random::new(width, seed)?),
        PartKind::Mux { width, select } => Box::new(parts::Mux::new(check_width(width)?, select)?),
        PartKind::Decoder { select } => Box::new(parts::Decoder::new(select)?),
        PartKind::Encoder { select } => Box::new(parts::Encoder::new(select)?),
        PartKind::Comparator { width, signed } => {
            Box::new(parts::Comparator::new(check_width(width)?, signed))
        }
        PartKind::Multiplier { width, signed } => Box::new(parts::Multiplier::new(width, signed)?),
        PartKind::Divider { width, signed } => Box::new(parts::Divider::new(width, signed)?),
        PartKind::Shifter { width, shift } => {
            let kind = match shift {
                Shift::Left => parts::ShiftKind::Left,
                Shift::Right => parts::ShiftKind::Right,
                Shift::Arithmetic => parts::ShiftKind::Arithmetic,
                Shift::RotateLeft => parts::ShiftKind::RotateLeft,
                Shift::RotateRight => parts::ShiftKind::RotateRight,
            };
            Box::new(parts::Shifter::new(check_width(width)?, kind))
        }
        PartKind::Alu { width } => Box::new(parts::Alu::new(check_width(width)?)),
        PartKind::Split { ref fields } => Box::new(parts::Split::new(fields.clone())?),
        PartKind::Merge { ref fields } => Box::new(parts::Merge::new(fields.clone())?),
        PartKind::Tap { ref fields } => Box::new(parts::BusTap::with_fields(fields.clone())?),
        PartKind::Rom {
            addr_width,
            data_width,
            ref contents,
            ref image,
            byte_order,
            interface,
            ref write_time,
        } => {
            let size = 1usize.checked_shl(addr_width);
            let words = memory_image(image::Layout { data_width, size, byte_order }, contents, image)?;
            let write_time = write_time.as_deref().map(str::trim).filter(|t| !t.is_empty());
            let write_time =
                write_time.map(|t| parse_time(t).map_err(|e| format!("write_time: {e}"))).transpose()?;
            match interface {
                MemoryInterface::Basic if write_time.is_some() => {
                    return Err("write_time: only a ROM with the bus interface can be written".into());
                }
                MemoryInterface::Basic => Box::new(parts::Rom::new(addr_width, data_width, &words)?),
                MemoryInterface::Bus => {
                    Box::new(parts::BusRom::new(addr_width, data_width, &words, write_time)?)
                }
            }
        }
        PartKind::Ram { addr_width, data_width, ref contents, ref image, byte_order, interface } => {
            let size = 1usize.checked_shl(addr_width);
            let words = memory_image(image::Layout { data_width, size, byte_order }, contents, image)?;
            match interface {
                MemoryInterface::Basic => Box::new(parts::Ram::new(addr_width, data_width, &words)?),
                MemoryInterface::Bus => Box::new(parts::BusRam::new(addr_width, data_width, &words)?),
            }
        }
        PartKind::Port { dir: PortDir::In, width } => {
            Box::new(parts::Input::new(Value::zero(check_width(width)?)))
        }
        PartKind::Port { dir: PortDir::Out, width } => Box::new(parts::Indicator::probe(check_width(width)?)),
        PartKind::Subcircuit { .. } => {
            return Err("a subcircuit is not a single part; build the circuit that uses it".into());
        }
        PartKind::Tunnel { .. } => return Err("a tunnel is a connection, not a part".into()),
        PartKind::Chip { ref name, ref params } => {
            let given =
                |key: &str| params.get(key).map(|v| v.trim()).filter(|v| !v.is_empty()).map(str::to_string);
            let (contents, image) = (given("contents"), given("image"));
            let load = |data_width, size| {
                let layout = image::Layout { data_width, size, byte_order: ByteOrder::LowFirst };
                memory_image(layout, &contents, &image)
            };
            let bytes = || match (given_image, &image, dir) {
                (Some(given), ..) => Ok(Some(given.bytes().clone())),
                (None, Some(path), Some(dir)) => image::read(&dir.join(path)).map(|b| Some(b.into())),
                _ => Ok(None),
            };
            parts::library::find(name)?.build_with_image(params, &load, &bytes)?
        }
        PartKind::DFlipFlop { ref initial } => flip_flop(parts::FlipFlopKind::D, initial)?,
        PartKind::TFlipFlop { ref initial } => flip_flop(parts::FlipFlopKind::T, initial)?,
        PartKind::JkFlipFlop { ref initial } => flip_flop(parts::FlipFlopKind::Jk, initial)?,
        PartKind::DLatch => Box::new(parts::Latch::new(parts::LatchKind::D)),
        PartKind::SrLatch => Box::new(parts::Latch::new(parts::LatchKind::Sr)),
        PartKind::Register { width, ref initial } => {
            let width = check_width(width)?;
            let init = initial.as_deref().map(|t| parse_value(t, width)).transpose()?;
            Box::new(parts::Register::new(width, init))
        }
    })
}

#[cfg(test)]
mod tests;
