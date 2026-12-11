//! Behavioral parts by name: processors, and later the 7400 / 4000 series
//! and peripheral chips. A circuit file places one as
//! `Chip(name: "6502")`, with optional parameters.

use std::collections::BTreeMap;

use std::sync::OnceLock;

use dls_core::{Component, Time, parse_frequency, parse_time};

use crate::dip::{self, CMOS_SUPPLIES, DipChip, Family, TTL_FAMILIES};
pub use crate::dip::{DipDef, DipPin, DipPinKind};

/// One parameter a chip takes.
#[derive(Clone, Copy, Debug)]
pub struct ParamInfo {
    pub name: &'static str,
    /// The value used when the parameter is not given.
    pub default: &'static str,
    pub description: &'static str,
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
    /// Creates the part. Unknown parameter names are errors; parameters
    /// left out take their defaults.
    pub fn build(&self, params: &BTreeMap<String, String>) -> Result<Box<dyn Component>, String> {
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
        (self.build)(&ChipParams { info: self, values: params })
    }
}

/// Parameter values given to a chip's constructor.
pub struct ChipParams<'a> {
    info: &'a ChipInfo,
    values: &'a BTreeMap<String, String>,
}

impl ChipParams<'_> {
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
}

static CHIPS: &[ChipInfo] = &[
    ChipInfo {
        name: "6502",
        category: "Processors",
        description: "NMOS 6502 processor: one bus cycle per clock, as the real chip",
        params: &[],
        dip: None,
        build: |_| Ok(Box::new(crate::Mos6502::new())),
    },
    ChipInfo {
        name: "monitor",
        category: "Displays",
        description: "CRT / VGA monitor that draws the sync and color signals it is given",
        params: &[
            ParamInfo { name: "standard", default: "vga", description: "vga, ntsc, pal or secam" },
            ParamInfo {
                name: "sync",
                default: "",
                description: "separate (hsync, vsync) or composite (sync)",
            },
            ParamInfo {
                name: "polarity",
                default: "",
                description: "negative (sync pulses low) or positive",
            },
            ParamInfo { name: "color", default: "", description: "rgb (r, g, b pins) or mono (video pin)" },
            ParamInfo { name: "bits", default: "", description: "bits per color" },
            ParamInfo { name: "width", default: "", description: "pixels across" },
            ParamInfo { name: "line", default: "", description: "time of a whole line, e.g. 64us" },
            ParamInfo { name: "h_start", default: "", description: "from horizontal sync to the picture" },
            ParamInfo { name: "h_active", default: "", description: "time of the visible part of a line" },
            ParamInfo { name: "lines", default: "", description: "lines per frame" },
            ParamInfo {
                name: "v_start",
                default: "",
                description: "lines from vertical sync to the picture",
            },
            ParamInfo { name: "v_active", default: "", description: "visible lines" },
        ],
        dip: None,
        build: monitor,
    },
    ChipInfo {
        name: "text_screen",
        category: "Displays",
        description: "Memory-mapped text display: write characters over a bus; draws 60 frames a second",
        params: &[
            ParamInfo { name: "cols", default: "40", description: "characters across" },
            ParamInfo { name: "rows", default: "25", description: "lines of characters" },
            ParamInfo { name: "color", default: "green", description: "green, amber or white on black" },
        ],
        dip: None,
        build: |p| {
            let fg = match p.get("color") {
                "green" => 0x33ff66,
                "amber" => 0xffb000,
                "white" => 0xe8e8e8,
                other => return Err(format!("color: {other:?} is not green, amber or white")),
            };
            let (cols, rows) = (p.number("cols")? as usize, p.number("rows")? as usize);
            Ok(Box::new(crate::io::TextScreen::new(cols, rows, fg, 0x000000)?))
        },
    },
    ChipInfo {
        name: "keyboard",
        category: "Input devices",
        description: "ASCII keyboard: data and a strobe, taken with ack; type into a monitor window",
        params: &[
            ParamInfo { name: "upper", default: "0", description: "1: letters as capitals" },
            ParamInfo { name: "bit7", default: "0", description: "1: bit 7 set on every code" },
        ],
        dip: None,
        build: |p| Ok(Box::new(crate::io::Keyboard::new(p.flag("upper")?, p.flag("bit7")?))),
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
            },
            ParamInfo { name: "volume", default: "0.5", description: "0 to 1" },
        ],
        dip: None,
        build: |p| {
            let volume: f32 = p.get("volume").parse().map_err(|_| "volume: expected a number from 0 to 1")?;
            Ok(Box::new(crate::io::Speaker::new(p.number("bits")? as u32, volume)?))
        },
    },
];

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

const TTL_PARAMS: &[ParamInfo] = &[ParamInfo {
    name: "family",
    default: "LS",
    description: "LS, std, S, ALS, F, HC, HCT, AC or ACT: speed, and whether open inputs float high",
}];

const CMOS_PARAMS: &[ParamInfo] =
    &[ParamInfo { name: "supply", default: "5V", description: "5V, 10V or 15V: higher is faster" }];

/// Builds a 7400 or 4000 series chip in its chosen family.
fn dip_chip(p: &ChipParams) -> Result<Box<dyn Component>, String> {
    let def = p.info.dip.expect("DIP chips have a definition");
    let (param, families): (&str, &[Family]) =
        if def.name.starts_with("74") { ("family", TTL_FAMILIES) } else { ("supply", CMOS_SUPPLIES) };
    let wanted = p.get(param);
    let family = families.iter().find(|f| f.name.eq_ignore_ascii_case(wanted)).ok_or_else(|| {
        let names: Vec<&str> = families.iter().map(|f| f.name).collect();
        format!("{param}: {wanted:?} is not one of {}", names.join(", "))
    })?;
    Ok(Box::new(DipChip::new(def, family)))
}

/// Every chip in the library.
pub fn chips() -> &'static [ChipInfo] {
    static ALL: OnceLock<Vec<ChipInfo>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut all: Vec<ChipInfo> = CHIPS.iter().map(|c| ChipInfo { ..*c }).collect();
        for def in dip::all() {
            let ttl = def.name.starts_with("74");
            all.push(ChipInfo {
                name: def.name,
                category: if ttl { "7400 series" } else { "4000 series" },
                description: def.description,
                params: if ttl { TTL_PARAMS } else { CMOS_PARAMS },
                dip: Some(def),
                build: dip_chip,
            });
        }
        all
    })
}

/// The chip called `name`, if there is one. Case is ignored, and a 7400
/// series name may include a family: `74HC00` finds the `7400`.
pub fn chip(name: &str) -> Option<&'static ChipInfo> {
    let name = name.trim();
    let find = |n: &str| chips().iter().find(|c| c.name.eq_ignore_ascii_case(n));
    find(name).or_else(|| {
        let rest = name.get(..2).filter(|p| *p == "74").map(|_| &name[2..])?;
        let number = rest.trim_start_matches(|c: char| c.is_ascii_alphabetic());
        (number.len() < rest.len()).then(|| find(&format!("74{number}"))).flatten()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_chip_builds_with_its_defaults() {
        for c in chips() {
            let part = c.build(&BTreeMap::new()).unwrap_or_else(|e| panic!("{}: {e}", c.name));
            assert!(!part.pins().is_empty(), "{}", c.name);
        }
    }

    #[test]
    fn unknown_chips_and_parameters_are_refused() {
        assert!(chip("6502").is_some());
        assert!(chip("not-a-chip").is_none());
        let params = BTreeMap::from([("speed".to_string(), "fast".to_string())]);
        let err = chip("6502").unwrap().build(&params).err().unwrap();
        assert!(err.contains("no parameters"), "{err}");
    }
}
