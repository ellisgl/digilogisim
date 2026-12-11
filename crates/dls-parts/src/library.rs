//! Behavioral parts by name: processors, and later the 7400 / 4000 series
//! and peripheral chips. A circuit file places one as
//! `Chip(name: "6502")`, with optional parameters.

use std::collections::BTreeMap;

use dls_core::{Component, Time, parse_frequency, parse_time};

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

    pub fn time(&self, name: &str) -> Result<Time, String> {
        parse_time(self.get(name)).map_err(|e| format!("{name}: {e}"))
    }

    /// A frequency, as the period it gives.
    pub fn frequency(&self, name: &str) -> Result<Time, String> {
        parse_frequency(self.get(name)).map_err(|e| format!("{name}: {e}"))
    }
}

static CHIPS: &[ChipInfo] = &[ChipInfo {
    name: "6502",
    category: "Processors",
    description: "NMOS 6502 processor: one bus cycle per clock, as the real chip",
    params: &[],
    build: |_| Ok(Box::new(crate::Mos6502::new())),
}];

/// Every chip in the library.
pub fn chips() -> &'static [ChipInfo] {
    CHIPS
}

/// The chip called `name`, if there is one. Case is ignored.
pub fn chip(name: &str) -> Option<&'static ChipInfo> {
    CHIPS.iter().find(|c| c.name.eq_ignore_ascii_case(name.trim()))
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
