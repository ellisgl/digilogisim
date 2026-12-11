//! Building a flat netlist: nets, parts, and the connections between them.

use std::collections::HashMap;

use crate::component::{Component, Delay, PinSpec};

/// Index of a net in a [`Circuit`] (and in the [`crate::Simulator`] built
/// from it).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NetId(pub(crate) u32);

/// Index of a part in a [`Circuit`] (and in the [`crate::Simulator`] built
/// from it).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PartId(pub(crate) u32);

impl NetId {
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

impl PartId {
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

/// Error while building a circuit.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BuildError {
    #[error("net {0:?} is defined twice")]
    DuplicateNet(String),
    #[error("net {0:?} has width 0")]
    ZeroWidthNet(String),
    #[error("part {0:?} is defined twice")]
    DuplicatePart(String),
    #[error("part {part:?} ({kind}) has no pin {pin:?}; its pins are: {available}")]
    UnknownPin { part: String, kind: &'static str, pin: String, available: String },
    #[error("part {part:?} pin {pin:?} is connected twice")]
    PinConnectedTwice { part: String, pin: String },
    #[error(
        "part {part:?} pin {pin:?} is {pin_width} bit(s) wide but net {net:?} is {net_width} bit(s) wide"
    )]
    WidthMismatch { part: String, pin: String, pin_width: u32, net: String, net_width: u32 },
}

pub(crate) struct NetDef {
    pub name: String,
    pub width: u32,
}

pub(crate) struct PartDef {
    pub name: String,
    pub component: Box<dyn Component>,
    pub pins: Vec<PinSpec>,
    pub connections: Vec<Option<NetId>>,
    pub delay: Delay,
}

/// A flat netlist, ready to be turned into a [`crate::Simulator`].
///
/// ```
/// # use dls_core::*;
/// # struct Not;
/// # impl Component for Not {
/// #     fn type_name(&self) -> &'static str { "not" }
/// #     fn pins(&self) -> Vec<PinSpec> { vec![PinSpec::input("in", 1), PinSpec::output("out", 1)] }
/// #     fn evaluate(&mut self, ctx: &mut EvalContext<'_>) { let v = ctx.input(0).not(); ctx.drive(1, v); }
/// # }
/// let mut c = Circuit::new("demo");
/// let a = c.add_net("a", 1)?;
/// let y = c.add_net("y", 1)?;
/// c.add_part("inv", Box::new(Not), &[("in", a), ("out", y)])?;
/// # Ok::<(), BuildError>(())
/// ```
pub struct Circuit {
    pub(crate) name: String,
    pub(crate) nets: Vec<NetDef>,
    pub(crate) parts: Vec<PartDef>,
    pub(crate) net_index: HashMap<String, NetId>,
    pub(crate) part_index: HashMap<String, PartId>,
}

impl Circuit {
    pub fn new(name: impl Into<String>) -> Circuit {
        Circuit {
            name: name.into(),
            nets: Vec::new(),
            parts: Vec::new(),
            net_index: HashMap::new(),
            part_index: HashMap::new(),
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Adds a named net of the given width.
    pub fn add_net(&mut self, name: impl Into<String>, width: u32) -> Result<NetId, BuildError> {
        let name = name.into();
        if width == 0 {
            return Err(BuildError::ZeroWidthNet(name));
        }
        if self.net_index.contains_key(&name) {
            return Err(BuildError::DuplicateNet(name));
        }
        let id = NetId(self.nets.len() as u32);
        self.net_index.insert(name.clone(), id);
        self.nets.push(NetDef { name, width });
        Ok(id)
    }

    /// Makes `name` another name for `net` (for example the inside name of
    /// a net joined to the outside through a subcircuit port). Lookups by
    /// either name find the net; the net keeps its own name in messages
    /// and waveforms.
    pub fn add_alias(&mut self, name: impl Into<String>, net: NetId) -> Result<(), BuildError> {
        let name = name.into();
        if self.net_index.contains_key(&name) {
            return Err(BuildError::DuplicateNet(name));
        }
        self.net_index.insert(name, net);
        Ok(())
    }

    /// Adds a part and connects the named pins to nets. Pins left out are
    /// unconnected: unconnected inputs read as `Z`.
    pub fn add_part(
        &mut self,
        name: impl Into<String>,
        component: Box<dyn Component>,
        connections: &[(&str, NetId)],
    ) -> Result<PartId, BuildError> {
        let name = name.into();
        if self.part_index.contains_key(&name) {
            return Err(BuildError::DuplicatePart(name));
        }
        let pins = component.pins();
        let mut conns = vec![None; pins.len()];
        for &(pin_name, net) in connections {
            let Some(i) = pins.iter().position(|p| p.name == pin_name) else {
                return Err(BuildError::UnknownPin {
                    part: name,
                    kind: component.type_name(),
                    pin: pin_name.to_string(),
                    available: pins.iter().map(|p| p.name.as_ref()).collect::<Vec<_>>().join(", "),
                });
            };
            if conns[i].is_some() {
                return Err(BuildError::PinConnectedTwice { part: name, pin: pin_name.to_string() });
            }
            let net_def = &self.nets[net.index()];
            if net_def.width != pins[i].width {
                return Err(BuildError::WidthMismatch {
                    part: name,
                    pin: pin_name.to_string(),
                    pin_width: pins[i].width,
                    net: net_def.name.clone(),
                    net_width: net_def.width,
                });
            }
            conns[i] = Some(net);
        }
        let id = PartId(self.parts.len() as u32);
        self.part_index.insert(name.clone(), id);
        let delay = component.default_delay();
        self.parts.push(PartDef { name, component, pins, connections: conns, delay });
        Ok(id)
    }

    /// Overrides a part's propagation delay.
    pub fn set_delay(&mut self, part: PartId, delay: Delay) {
        self.parts[part.index()].delay = delay;
    }

    /// A part's propagation delay (its default unless overridden).
    pub fn part_delay(&self, part: PartId) -> Delay {
        self.parts[part.index()].delay
    }

    pub fn net(&self, name: &str) -> Option<NetId> {
        self.net_index.get(name).copied()
    }

    pub fn part(&self, name: &str) -> Option<PartId> {
        self.part_index.get(name).copied()
    }

    pub fn net_count(&self) -> usize {
        self.nets.len()
    }

    pub fn part_count(&self) -> usize {
        self.parts.len()
    }
}
