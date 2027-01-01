//! Part geometry on the schematic grid: body size and pin positions.
//!
//! Everything here is in integer grid units, independent of the UI. A
//! part's `pos` is the top-left corner of its (rotated) body.

use std::ops::{Add, Sub};

use crate::{PartEntry, PartKind, PortDir};
use dls_core::{PinDir, PinSpec};

/// A point on the schematic grid.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct GridPos {
    pub x: i32,
    pub y: i32,
}

impl GridPos {
    pub const fn new(x: i32, y: i32) -> GridPos {
        GridPos { x, y }
    }
}

impl Add for GridPos {
    type Output = GridPos;
    fn add(self, o: GridPos) -> GridPos {
        GridPos::new(self.x + o.x, self.y + o.y)
    }
}

impl Sub for GridPos {
    type Output = GridPos;
    fn sub(self, o: GridPos) -> GridPos {
        GridPos::new(self.x - o.x, self.y - o.y)
    }
}

impl From<(i32, i32)> for GridPos {
    fn from((x, y): (i32, i32)) -> GridPos {
        GridPos::new(x, y)
    }
}

/// Which side of a part a pin sticks out of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

impl Side {
    /// Unit vector pointing away from the body.
    pub fn normal(self) -> GridPos {
        match self {
            Side::Left => GridPos::new(-1, 0),
            Side::Right => GridPos::new(1, 0),
            Side::Top => GridPos::new(0, -1),
            Side::Bottom => GridPos::new(0, 1),
        }
    }

    /// The side after rotating the part clockwise by `quarters` quarter
    /// turns.
    pub fn rotated(self, quarters: u8) -> Side {
        let mut s = self;
        for _ in 0..quarters % 4 {
            s = match s {
                Side::Left => Side::Top,
                Side::Top => Side::Right,
                Side::Right => Side::Bottom,
                Side::Bottom => Side::Left,
            };
        }
        s
    }

    pub fn is_horizontal(self) -> bool {
        matches!(self, Side::Left | Side::Right)
    }
}

/// A pin's place on a part.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinGeom {
    pub name: String,
    /// Position relative to the part's `pos` (already rotated).
    pub offset: GridPos,
    pub side: Side,
    pub dir: PinDir,
    pub width: u32,
}

/// A part's geometry, already rotated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    /// Body size in grid units (already rotated).
    pub size: GridPos,
    pub pins: Vec<PinGeom>,
    /// Clockwise quarter turns.
    pub quarters: u8,
    /// Mirrored left to right before it is turned.
    pub mirrored: bool,
    /// For a chip drawn as its package: every package pin, including the
    /// supply pins that are not simulated. Empty otherwise.
    pub package: Vec<PackagePin>,
}

/// A pin of a chip drawn as its package.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackagePin {
    pub number: u8,
    pub name: String,
    /// Position relative to the part's `pos` (already rotated).
    pub offset: GridPos,
    pub side: Side,
    /// A supply or unconnected pin: drawn, but not wired.
    pub passive: bool,
}

impl Symbol {
    pub fn pin(&self, name: &str) -> Option<&PinGeom> {
        self.pins.iter().find(|p| p.name == name)
    }
}

/// Body width (before rotation) for a part kind.
fn body_width(kind: &PartKind) -> i32 {
    match kind {
        PartKind::Tunnel { label, .. } => ((label.chars().count() as f32 * 0.5 + 1.5).ceil() as i32).max(3),
        PartKind::Not { .. } | PartKind::Buffer { .. } | PartKind::TriState { .. } => 3,
        PartKind::Input { .. }
        | PartKind::Port { dir: PortDir::In, .. }
        | PartKind::Button { .. }
        | PartKind::Clock { .. }
        | PartKind::Constant { .. }
        | PartKind::PullUp { .. }
        | PartKind::PullDown { .. }
        | PartKind::Led => 3,
        PartKind::Probe { width, format } if *format != crate::NumberFormat::Auto => {
            ((format.longest(*width) as f32 * 0.6 + 1.0).ceil() as i32).max(4)
        }
        PartKind::Probe { width, .. } | PartKind::Port { dir: PortDir::Out, width } if *width > 16 => 8,
        PartKind::Probe { width, .. } | PartKind::Port { dir: PortDir::Out, width } if *width > 4 => 5,
        PartKind::Port { dir: PortDir::Out, .. } => 3,
        _ => 4,
    }
}

/// Room a display chip needs for what it shows, if it is one.
fn display_size(kind: &PartKind) -> Option<(i32, i32)> {
    let PartKind::Chip { name, params } = kind else { return None };
    match name.as_str() {
        "7seg" => {
            let (n, colon) = digit_layout(params);
            let dh = digit_height(params);
            let w = DIGITS_LEFT + digit_span(n, colon, dh) + 0.5;
            Some((w.ceil() as i32, (dh + 2.0).ceil() as i32))
        }
        "til311" => {
            let pitch = hex_pitch(params);
            Some((
                (HEX_LEFT + HEX_SPAN * pitch + 0.5).ceil() as i32,
                ((7.0 * pitch) / 2.0 + 0.5).ceil() as i32 * 2,
            ))
        }
        "rgb_led" => Some((6, 8)),
        "keypad" => {
            let (_, _, x1, y1) = keypad_keys(params, 0.0, 0.0);
            let right = if params.get("wiring").map(|w| w.trim()) == Some("encoded") { 4.5 } else { 2.5 };
            Some(((x1 + right).ceil() as i32, ((y1 + 1.0) / 2.0).ceil() as i32 * 2))
        }
        "led_matrix" => {
            let (cols, rows) = matrix_size(params);
            let pitch = matrix_pitch(params);
            let (across, down) = (cols as f32 * pitch, rows as f32 * pitch);
            Some((across.ceil() as i32 + 3, ((down + 0.9) / 2.0).ceil() as i32 * 2))
        }
        "char_lcd" => {
            let (cols, rows) = lcd_size(params);
            let (w, h) = (cols as f32 * LCD_CELL.0, rows as f32 * LCD_CELL.1);
            Some((w.ceil() as i32 + LCD_LEFT as i32 + 1, ((h + 2.0) / 2.0).ceil() as i32 * 2))
        }
        "oled" | "nokia_lcd" => {
            let (w, h, pitch) = panel_size(name, params)?;
            let (w, h) = (w as f32 * pitch, h as f32 * pitch);
            Some((w.ceil() as i32 + LCD_LEFT as i32 + 1, ((h + 2.0) / 2.0).ceil() as i32 * 2))
        }
        _ => None,
    }
}

/// Pixels across and down of a graphic display chip, from its
/// parameters, and their pitch in grid units.
pub fn panel_size(
    chip: &str,
    params: &std::collections::BTreeMap<String, String>,
) -> Option<(usize, usize, f32)> {
    let get = |k: &str, d: usize, lo: usize, hi: usize| {
        params.get(k).and_then(|v| v.trim().parse().ok()).unwrap_or(d).clamp(lo, hi)
    };
    match chip {
        "oled" => Some((get("width", 128, 1, 128), get("height", 64, 16, 64), 0.125)),
        "nokia_lcd" => Some((84, 48, 0.1875)),
        _ => None,
    }
}

/// Where a display's first digit starts, right of its pin names, in
/// grid units.
pub const DIGITS_LEFT: f32 = 2.5;

/// How wide a 7-segment digit is for its height. A real display's digit
/// is a little over half as wide as it is tall; drawn to fill the body,
/// which is as tall as its eight pins need, it comes out far narrower
/// than that, which is what makes it look stretched.
pub const DIGIT_ASPECT: f32 = 0.55;

/// How tall a 7-segment display's digits are, in grid units, from its
/// `size` parameter: a name, or a number of grid units.
pub fn digit_height(params: &std::collections::BTreeMap<String, String>) -> f32 {
    sized(params.get("size").map(String::as_str), [6.0, 10.0, 14.0], (3.0, 40.0))
}

/// Where a TIL311's face starts, right of its pin names, in grid units,
/// and how many dots' room it takes across: the left decimal point, four
/// columns, their slant and the right decimal point.
pub const HEX_LEFT: f32 = 3.5;
pub const HEX_SPAN: f32 = 6.7;

/// The distance between a TIL311's dots, in grid units: its seven rows are
/// as tall as a 7-segment digit of the same `size`.
pub fn hex_pitch(params: &std::collections::BTreeMap<String, String>) -> f32 {
    digit_height(params) / 7.0
}

/// A `size` setting read as grid units: small, medium or large give the
/// three of `named`, a number is taken as it is within `range`, and
/// anything else, or nothing, is medium.
pub fn sized(size: Option<&str>, named: [f32; 3], (min, max): (f32, f32)) -> f32 {
    match size.map(str::trim) {
        Some("small") => named[0],
        Some("large") => named[2],
        Some(other) => other.parse::<f32>().map_or(named[1], |v| v.clamp(min, max)),
        None => named[1],
    }
}

/// How wide a digit `h` tall is.
pub fn digit_width(h: f32) -> f32 {
    h * DIGIT_ASPECT
}

/// How thick a digit's segments are: a stroke, so a digit reaches half
/// of this beyond its corners.
pub fn digit_stroke(h: f32) -> f32 {
    h * 0.11
}

/// The room one digit takes before the next starts, its gap included.
pub fn digit_cell(h: f32) -> f32 {
    digit_width(h) * 1.35
}

/// The room a colon takes between two digits.
pub fn colon_cell(h: f32) -> f32 {
    digit_width(h) * 0.5
}

/// How far `digits` digits reach across, the last one's decimal point
/// included, at a digit height of `h`.
pub fn digit_span(digits: usize, colon: bool, h: f32) -> f32 {
    let last = digit_width(h) + digit_stroke(h) * 1.2;
    (digits - 1) as f32 * digit_cell(h) + last + if colon { colon_cell(h) } else { 0.0 }
}

/// Digits of a 7-segment display chip, and whether it has a colon, from
/// its parameters.
pub fn digit_layout(params: &std::collections::BTreeMap<String, String>) -> (usize, bool) {
    match params.get("digits").map(|d| d.trim()) {
        Some("clock") => (4, true),
        Some(d) => (d.parse().unwrap_or(1).clamp(1, 8), false),
        None => (1, false),
    }
}

/// Columns and rows of an LED matrix chip, from its parameters.
pub fn matrix_size(params: &std::collections::BTreeMap<String, String>) -> (usize, usize) {
    let get = |k: &str, d: usize| params.get(k).and_then(|v| v.trim().parse().ok()).unwrap_or(d).clamp(1, 64);
    (get("cols", 8), get("rows", 1))
}

/// How big an LED is across, in grid units, from its `size`.
pub fn led_diameter(entry: &PartEntry) -> f32 {
    sized(entry.size.as_deref(), [1.0, 1.6, 2.4], (0.6, 8.0))
}

/// Keys across and down of a keypad chip, from its parameters.
pub fn keypad_size(params: &std::collections::BTreeMap<String, String>) -> (usize, usize) {
    let get = |k: &str, d: usize| params.get(k).and_then(|v| v.trim().parse().ok()).unwrap_or(d).clamp(1, 16);
    (get("cols", 3), get("rows", 4))
}

/// How big a keypad's keys are, gap included, in grid units, from its
/// `size` parameter.
pub fn keypad_pitch(params: &std::collections::BTreeMap<String, String>) -> f32 {
    sized(params.get("size").map(String::as_str), [2.0, 2.5, 3.5], (1.5, 8.0))
}

/// A keypad's labels, row by row from the top left: its `labels`
/// parameter, or the part's own.
pub fn keypad_labels(params: &std::collections::BTreeMap<String, String>) -> Vec<String> {
    let given: Vec<String> =
        params.get("labels").map(|l| l.split_whitespace().map(str::to_string).collect()).unwrap_or_default();
    if given.is_empty() {
        let (cols, rows) = keypad_size(params);
        let hex = params.get("codes").map(|c| c.trim()) == Some("labels");
        dls_parts::io::keypad::default_labels(cols, rows, hex)
    } else {
        given
    }
}

/// Where a keypad's keys are in a body `w` by `h` (0 by 0 for the body
/// they need), as `(x0, y0, x1, y1)`: right of the pin names, halfway
/// down.
pub fn keypad_keys(
    params: &std::collections::BTreeMap<String, String>,
    _w: f32,
    h: f32,
) -> (f32, f32, f32, f32) {
    let (cols, rows) = keypad_size(params);
    let pitch = keypad_pitch(params);
    let (across, down) = (cols as f32 * pitch, rows as f32 * pitch);
    let top = if h > 0.0 { (h - down) / 2.0 } else { 1.0 };
    (KEYS_LEFT, top, KEYS_LEFT + across, top + down)
}

/// Where a keypad's keys start, right of its pin names.
pub const KEYS_LEFT: f32 = 2.5;

/// The key of a keypad under `(x, y)` in its body `w` by `h` (as drawn,
/// before any shift a panel gives its face), if any.
pub fn keypad_key_at(
    params: &std::collections::BTreeMap<String, String>,
    w: f32,
    h: f32,
    x: f32,
    y: f32,
) -> Option<usize> {
    let (x0, y0, x1, y1) = keypad_keys(params, w, h);
    if x < x0 || y < y0 || x >= x1 || y >= y1 {
        return None;
    }
    let (cols, _) = keypad_size(params);
    let pitch = keypad_pitch(params);
    Some(((y - y0) / pitch) as usize * cols + ((x - x0) / pitch) as usize)
}

/// How far apart an LED matrix's LEDs are, in grid units, from its
/// `size` parameter.
pub fn matrix_pitch(params: &std::collections::BTreeMap<String, String>) -> f32 {
    sized(params.get("size").map(String::as_str), [0.6, 1.0, 1.5], (0.3, 4.0))
}

/// How big an LED matrix's LEDs are, across, for its pitch.
pub fn matrix_led(pitch: f32) -> f32 {
    pitch * 0.7
}

/// Where the middle of an LED matrix's top left LED is, in a body `w`
/// by `h`: the matrix sits against the right edge, clear of the pin
/// names, and halfway down.
pub fn matrix_origin(w: f32, h: f32, cols: usize, rows: usize, pitch: f32) -> (f32, f32) {
    (w - 1.0 - (cols as f32 - 0.5) * pitch, (h - (rows as f32 - 1.0) * pitch) / 2.0)
}

/// A character LCD's cell, in grid units: five dots and a gap across,
/// eight dots and a gap down.
pub const LCD_CELL: (f32, f32) = (6.0 * LCD_DOT, 9.0 * LCD_DOT);
/// The pitch of an LCD's dots, in grid units.
pub const LCD_DOT: f32 = 0.25;
/// Where an LCD's glass starts, right of its pin names.
pub const LCD_LEFT: f32 = 2.5;

/// Columns and rows of a character LCD chip, from its parameters.
pub fn lcd_size(params: &std::collections::BTreeMap<String, String>) -> (usize, usize) {
    let get = |k: &str, d: usize, max: usize| {
        params.get(k).and_then(|v| v.trim().parse().ok()).unwrap_or(d).clamp(1, max)
    };
    (get("cols", 16, 40), get("rows", 2, 4))
}

/// The dot and glass colors a character LCD chip is set to.
pub fn lcd_colors(params: &std::collections::BTreeMap<String, String>) -> (u32, u32) {
    let name = params.get("color").map_or("green", |c| c.trim());
    let (ink, paper) = crate::parts_lcd_colors(name).unwrap_or((0x1c2810, 0x9ec23a));
    if params.get("inverted").is_some_and(|v| v.trim() == "yes") { (paper, ink) } else { (ink, paper) }
}

/// The lamp color a display chip is set to.
pub fn chip_color(params: &std::collections::BTreeMap<String, String>) -> u32 {
    let name = params.get("color").map_or("red", |c| c.trim());
    crate::parts_lamp_color(name).unwrap_or(0xff3030)
}

/// True for box-shaped parts whose pins need names: everything except
/// gates, buffers and single-pin sources and indicators.
pub fn has_pin_labels(kind: &PartKind) -> bool {
    !matches!(
        kind,
        PartKind::And { .. }
            | PartKind::Or { .. }
            | PartKind::Xor { .. }
            | PartKind::Nand { .. }
            | PartKind::Nor { .. }
            | PartKind::Xnor { .. }
            | PartKind::Not { .. }
            | PartKind::Buffer { .. }
            | PartKind::TriState { .. }
            | PartKind::Constant { .. }
            | PartKind::Vcc
            | PartKind::Gnd
            | PartKind::Input { .. }
            | PartKind::Port { .. }
            | PartKind::Tunnel { .. }
            | PartKind::Button { .. }
            | PartKind::Throw { .. }
            | PartKind::Relay { .. }
            | PartKind::Clock { .. }
            | PartKind::PullUp { .. }
            | PartKind::PullDown { .. }
            | PartKind::Led
            | PartKind::Probe { .. }
    )
}

/// Pins that go on the bottom edge rather than the sides.
fn is_bottom_pin(name: &str) -> bool {
    matches!(name, "en" | "cin" | "set" | "reset" | "sel" | "op" | "load" | "clr" | "we" | "oe" | "colon")
        || name.strip_prefix("dig").is_some_and(|d| d.parse::<u8>().is_ok())
}

/// Rotates `p` within a `w` x `h` box by `quarters` clockwise turns,
/// keeping the result inside the rotated box (top-left at the origin).
fn rotate(p: GridPos, w: i32, h: i32, quarters: u8) -> GridPos {
    match quarters % 4 {
        0 => p,
        1 => GridPos::new(h - p.y, p.x),
        2 => GridPos::new(w - p.x, h - p.y),
        _ => GridPos::new(p.y, w - p.x),
    }
}

/// The geometry of a part of `kind` rotated by `rotation` degrees.
pub fn symbol(kind: &PartKind, rotation: u16) -> Symbol {
    symbol_sized(kind, rotation, display_size(kind))
}

/// A part's symbol, at least `min` wide and high (before rotation).
fn symbol_sized(kind: &PartKind, rotation: u16, min: Option<(i32, i32)>) -> Symbol {
    let specs = kind.pin_specs().unwrap_or_default();
    let mut left = Vec::new();
    let mut right = Vec::new();
    let mut bottom = Vec::new();
    for spec in &specs {
        if is_bottom_pin(&spec.name) {
            bottom.push(spec);
        } else if spec.is_output() {
            // Outputs, and bidirectional pins such as a data bus.
            right.push(spec);
        } else {
            left.push(spec);
        }
    }
    // Labelled parts are wide enough for the longest names on each side,
    // with room between them.
    let longest = |pins: &[&PinSpec]| pins.iter().map(|p| p.name.len()).max().unwrap_or(0) as f32;
    // A chip's name goes between its pin names.
    let name = match kind {
        PartKind::Chip { name, .. } => name.len() as f32 * 0.55,
        _ => 0.0,
    };
    let labels = if has_pin_labels(kind) {
        ((longest(&left) + longest(&right)) * 0.45 + name + 2.0).ceil() as i32
    } else {
        0
    };
    let mut w = body_width(kind).max(2 * bottom.len() as i32 + 1).max(labels);
    let mut h = 2 * left.len().max(right.len()).max(1) as i32;
    // Names on the bottom edge are written inside the body, so it needs
    // a row for them below the one the part's own name is on.
    if !bottom.is_empty() && has_pin_labels(kind) {
        h = h.max(4);
    }
    if let Some((min_w, min_h)) = min {
        w = w.max(min_w);
        h = h.max(min_h);
    }

    let mut pins = Vec::with_capacity(specs.len());
    if let PartKind::Throw { poles, .. } | PartKind::Relay { poles, .. } = kind {
        // Each pole: common pin on the left, between its two throws. Above
        // them, a relay's coil, an end on either side: it pulls the contact
        // up, so `b`, which it closes, is the upper throw there.
        let coil = specs.len() - 3 * *poles as usize;
        let top = coil as i32;
        let (a, b) = if coil > 0 { (3, 1) } else { (1, 3) };
        w = w.max(4);
        h = (top + 4 * *poles as i32).max(min.map_or(0, |m| m.1));
        for (i, s) in specs.iter().enumerate() {
            let (x, y, side) = match i.checked_sub(coil).map(|i| (top + 4 * (i / 3) as i32, i % 3)) {
                None if i == 0 => (0, 1, Side::Left),
                None => (w, 1, Side::Right),
                Some((y, 0)) => (0, y + 2, Side::Left),
                Some((y, 1)) => (w, y + a, Side::Right),
                Some((y, _)) => (w, y + b, Side::Right),
            };
            pins.push((s, GridPos::new(x, y), side));
        }
        left.clear();
        right.clear();
        bottom.clear();
    }
    if matches!(kind, PartKind::Vcc | PartKind::Gnd) {
        // A supply hangs above what it feeds, a ground below.
        (w, h) = (2, 2);
        let (y, side) = if matches!(kind, PartKind::Vcc) { (h, Side::Bottom) } else { (0, Side::Top) };
        pins.extend(right.drain(..).map(|s| (s, GridPos::new(1, y), side)));
    }
    for (group, side, x) in [(&left, Side::Left, 0), (&right, Side::Right, w)] {
        let top = (h - 2 * group.len() as i32) / 2 + 1;
        for (i, s) in group.iter().enumerate() {
            pins.push((*s, GridPos::new(x, top + 2 * i as i32), side));
        }
    }
    for (i, s) in bottom.iter().enumerate() {
        let x = w * (i as i32 + 1) / (bottom.len() as i32 + 1);
        pins.push((*s, GridPos::new(x, h), Side::Bottom));
    }

    let quarters = ((rotation / 90) % 4) as u8;
    let pins = pins
        .into_iter()
        .map(|(s, p, side)| PinGeom {
            name: s.name.to_string(),
            offset: rotate(p, w, h, quarters),
            side: side.rotated(quarters),
            dir: s.dir,
            width: s.width,
        })
        .collect();
    let size = if quarters % 2 == 1 { GridPos::new(h, w) } else { GridPos::new(w, h) };
    Symbol { size, pins, quarters, mirrored: false, package: Vec::new() }
}

/// The geometry of a placed part: [`symbol`], or the package of a chip
/// set to be drawn as one; mirrored if the part is.
pub fn symbol_of(entry: &PartEntry) -> Symbol {
    let mut s = unmirrored_symbol(entry);
    if entry.mirror {
        mirror(&mut s);
    }
    s
}

/// True for a part whose face is read or worked from left to right: a
/// display, a keypad, a row of switches, or what a front panel shows of a
/// deck or a socket. Mirroring the part moves such a face to the other
/// side of its body but does not reverse it.
fn face_reads_across(entry: &PartEntry, panel: bool) -> bool {
    match &entry.kind {
        PartKind::Chip { .. } => panel || face_box(&entry.kind, 0.0, 0.0).is_some(),
        PartKind::Throw { .. } => false,
        _ => styled_switch(entry).is_some(),
    }
}

/// Mirrors a symbol about the part's own vertical axis, wherever its
/// turns have put it: across for a part turned by a half or none, up and
/// down for one turned a quarter either way.
fn mirror(s: &mut Symbol) {
    let (across, size) = (s.quarters.is_multiple_of(2), s.size);
    let flip = |offset: &mut GridPos, side: &mut Side| {
        if across {
            offset.x = size.x - offset.x;
            *side = match *side {
                Side::Left => Side::Right,
                Side::Right => Side::Left,
                other => other,
            };
        } else {
            offset.y = size.y - offset.y;
            *side = match *side {
                Side::Top => Side::Bottom,
                Side::Bottom => Side::Top,
                other => other,
            };
        }
    };
    for pin in &mut s.pins {
        flip(&mut pin.offset, &mut pin.side);
    }
    for pin in &mut s.package {
        flip(&mut pin.offset, &mut pin.side);
    }
    s.mirrored = true;
}

fn unmirrored_symbol(entry: &PartEntry) -> Symbol {
    if entry.package
        && let PartKind::Chip { name, .. } = &entry.kind
        && let Some(def) = crate::library::chip(name).and_then(|c| c.dip)
    {
        return package_symbol(def, entry.rotation);
    }
    if let Some((fields, merge)) = splitter(entry) {
        if let Some(fan) = entry.fan {
            return fan_symbol(entry, fields, merge, fan);
        }
        let mut s = match &entry.kind {
            // A tap's pins go both ways: drawn as a split, the bus on the
            // left (on the right mirrored).
            PartKind::Tap { fields } => {
                let mut s = symbol(&PartKind::Split { fields: fields.clone() }, entry.rotation);
                for pin in &mut s.pins {
                    pin.name = tap_pin_name(&pin.name);
                    pin.dir = PinDir::InOut;
                }
                s
            }
            kind => symbol(kind, entry.rotation),
        };
        if entry.msb_first {
            // The same places, the fields in the other order.
            let bus = bus_pin(&entry.kind);
            let at: Vec<usize> = (0..s.pins.len()).filter(|&i| s.pins[i].name != bus).collect();
            let offsets: Vec<GridPos> = at.iter().map(|&i| s.pins[i].offset).collect();
            for (&i, &o) in at.iter().zip(offsets.iter().rev()) {
                s.pins[i].offset = o;
            }
        }
        return s;
    }
    if matches!(entry.kind, PartKind::Led) {
        let d = led_diameter(entry);
        let (w, h) = ((d + 1.4).ceil() as i32, ((d + 0.4) / 2.0).ceil() as i32 * 2);
        return symbol_sized(&entry.kind, entry.rotation, Some((w, h)));
    }
    if let Some(row) = SwitchRow::of(entry) {
        let w = (row.width().ceil() as i32 + 1).max(3);
        return symbol_sized(&entry.kind, entry.rotation, Some((w, 4)));
    }
    symbol(&entry.kind, entry.rotation)
}

/// A new part of `kind` as the editor places it: splitters and mergers
/// as left-handed fans.
pub fn new_entry(kind: PartKind) -> PartEntry {
    let mut entry = PartEntry::new(kind);
    if splitter(&entry).is_some() {
        entry.fan = Some(crate::FanStyle::Left);
    }
    entry
}

/// A bus tap's (or splitter's or merger's) fields, low first, and true
/// for a merger: its bus on the right.
pub fn splitter(entry: &PartEntry) -> Option<(&[u32], bool)> {
    match &entry.kind {
        PartKind::Split { fields } | PartKind::Tap { fields } => Some((fields, false)),
        PartKind::Merge { fields } => Some((fields, true)),
        _ => None,
    }
}

/// The name of the bus pin of a bus tap, splitter or merger.
pub fn bus_pin(kind: &PartKind) -> &'static str {
    match kind {
        PartKind::Merge { .. } => "out",
        PartKind::Tap { .. } => "bus",
        _ => "in",
    }
}

/// A splitter's pin name as a tap's: `in` is `bus`, `outk` is `fk`.
fn tap_pin_name(pin: &str) -> String {
    match pin.strip_prefix("out") {
        Some(k) => format!("f{k}"),
        None => "bus".into(),
    }
}

/// The bits each field of a splitter carries, low field first: "0",
/// "1-3".
pub fn field_ranges(fields: &[u32]) -> Vec<String> {
    let mut low = 0;
    fields
        .iter()
        .map(|&w| {
            let r = if w <= 1 { low.to_string() } else { format!("{low}-{}", low + w - 1) };
            low += w;
            r
        })
        .collect()
}

/// Where a fan's bus pin and its fields go, facing east before rotation:
/// the bus's y, and the y of each field, low field first. The fan is two
/// units wide, its spine at x = 1, with a unit above and below for the
/// labels.
pub fn fan_layout(fan: crate::FanStyle, n: usize, msb_first: bool) -> (i32, Vec<i32>) {
    use crate::FanStyle;
    let n = n.max(1) as i32;
    let (bus, first) = match fan {
        FanStyle::Left => (1, 3),
        FanStyle::Right => (2 * n + 1, 1),
        FanStyle::Centered => (n, 1),
    };
    let ys = (0..n).map(|i| first + 2 * if msb_first { n - 1 - i } else { i }).collect();
    (bus, ys)
}

/// A splitter or merger drawn as a fan.
fn fan_symbol(entry: &PartEntry, fields: &[u32], merge: bool, fan: crate::FanStyle) -> Symbol {
    let specs = entry.kind.pin_specs().unwrap_or_default();
    let (bus_y, ys) = fan_layout(fan, fields.len(), entry.msb_first);
    let w = 2;
    let h = ys.iter().copied().chain([bus_y]).max().unwrap_or(0) + 1;
    let (bus_x, bus_side, field_x, field_side) =
        if merge { (w, Side::Right, 0, Side::Left) } else { (0, Side::Left, w, Side::Right) };
    let bus = bus_pin(&entry.kind);
    let tap = matches!(entry.kind, PartKind::Tap { .. });
    let quarters = ((entry.rotation / 90) % 4) as u8;
    let mut next = ys.iter();
    let pins = specs
        .iter()
        .map(|s| {
            let (p, side) = if s.name == bus {
                (GridPos::new(bus_x, bus_y), bus_side)
            } else {
                (GridPos::new(field_x, *next.next().unwrap_or(&0)), field_side)
            };
            PinGeom {
                name: s.name.to_string(),
                offset: rotate(p, w, h, quarters),
                side: side.rotated(quarters),
                dir: if tap { PinDir::InOut } else { s.dir },
                width: s.width,
            }
        })
        .collect();
    let size = if quarters % 2 == 1 { GridPos::new(h, w) } else { GridPos::new(w, h) };
    Symbol { size, pins, quarters, mirrored: false, package: Vec::new() }
}

/// The width of one styled switch, in grid units.
pub const SWITCH_CELL: f32 = 2.0;

/// A switch or button drawn in a style, and how many switches it has: one
/// per bit, most significant on the left.
pub fn styled_switch(entry: &PartEntry) -> Option<(crate::SwitchStyle, u32)> {
    let bits = match entry.kind {
        PartKind::Input { width, .. } | PartKind::Port { dir: PortDir::In, width } => width,
        PartKind::Button { .. } | PartKind::Throw { .. } => 1,
        _ => return None,
    };
    Some((entry.style?, bits.min(64)))
}

/// How a part is drawn on a front panel. The schematic's body box is
/// there to hold the pin names and give them something to sit in. A
/// panel draws no pins, so for a part that shows a real thing (a lamp, a
/// switch, a display) the box is a frame around nothing, and what it
/// held looks pushed to one side, the face having been drawn clear of
/// the names. Such a part keeps its face alone; a part that shows a name
/// or a reading keeps the box, having to print it on something.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PanelLook {
    /// The body box, as on the schematic.
    Body,
    /// The face alone, with nothing drawn around it.
    Bare,
    /// The face on a display module's dark front, which a real one has
    /// and the schematic leaves to the body box.
    Bezel,
}

/// How `entry` is drawn on a front panel.
pub fn panel_look(entry: &PartEntry) -> PanelLook {
    if styled_switch(entry).is_some() {
        return PanelLook::Bare;
    }
    match &entry.kind {
        PartKind::Led | PartKind::Button { .. } => PanelLook::Bare,
        // A one-bit switch is its knob; a wider one reads out its value,
        // which needs a face to print on.
        PartKind::Input { width, .. } | PartKind::Port { dir: PortDir::In, width } if *width == 1 => {
            PanelLook::Bare
        }
        PartKind::Chip { name, .. } => match name.as_str() {
            "rgb_led" => PanelLook::Bare,
            "7seg" | "til311" | "led_matrix" | "keypad" | "char_lcd" | "oled" | "nokia_lcd" => {
                PanelLook::Bezel
            }
            _ => PanelLook::Body,
        },
        _ => PanelLook::Body,
    }
}

/// The room a part's face takes inside its body, before rotation, as
/// `(x0, y0, x1, y1)`, for a part that draws its face clear of the pin
/// names: a panel, drawing no names, puts it back in the middle and sets
/// a bezel around it. `None` for a face already drawn in the middle and
/// filling the body, which needs neither.
pub fn face_box(kind: &PartKind, w: f32, h: f32) -> Option<(f32, f32, f32, f32)> {
    let PartKind::Chip { name, params } = kind else { return None };
    Some(match name.as_str() {
        "7seg" => {
            let (n, colon) = digit_layout(params);
            let dh = digit_height(params);
            // The segments are strokes on the digit's outline, so it
            // reaches half a stroke beyond the corners.
            let half = digit_stroke(dh) / 2.0;
            let y = (h - dh) / 2.0;
            (DIGITS_LEFT - half, y - half, DIGITS_LEFT + digit_span(n, colon, dh), y + dh + half)
        }
        "til311" => {
            let pitch = hex_pitch(params);
            let half = 3.5 * pitch;
            (HEX_LEFT, h / 2.0 - half, HEX_LEFT + HEX_SPAN * pitch, h / 2.0 + half)
        }
        "rgb_led" => (w - 3.2, h / 2.0 - 1.2, w - 0.8, h / 2.0 + 1.2),
        "keypad" => keypad_keys(params, w, h),
        "led_matrix" => {
            let (cols, rows) = matrix_size(params);
            let pitch = matrix_pitch(params);
            let (x, y) = matrix_origin(w, h, cols, rows, pitch);
            let r = matrix_led(pitch) / 2.0;
            let (x1, y1) = (x + (cols - 1) as f32 * pitch, y + (rows - 1) as f32 * pitch);
            (x - r, y - r, x1 + r, y1 + r)
        }
        "char_lcd" | "oled" | "nokia_lcd" => (LCD_LEFT, 0.25, w - 0.5, h - 0.25),
        _ => return None,
    })
}

/// How far left a panel moves a part's face to put it in the middle of
/// the body the pin names are no longer taking their share of.
pub fn face_shift(kind: &PartKind, w: f32, h: f32) -> f32 {
    face_box(kind, w, h).map_or(0.0, |(x0, _, x1, _)| (w - (x1 - x0)) / 2.0 - x0)
}

/// The dark front a display shows on a front panel, before rotation, as
/// `(x0, y0, x1, y1)` in its body before the face is moved to the middle
/// ([`face_shift`]): its face with a margin, within the body.
pub fn bezel_box(kind: &PartKind, w: f32, h: f32) -> Option<(f32, f32, f32, f32)> {
    let (x0, y0, x1, y1) = face_box(kind, w, h)?;
    let pad = (0.7_f32).max((y1 - y0) * 0.14);
    Some((x0 - pad, (y0 - pad).max(0.3), x1 + pad, (y1 + pad).min(h - 0.3)))
}

/// A styled row of switches, one per bit, the top bit on the left: how
/// much room it takes and where each switch sits in it. The body, the
/// drawing and the hit test all measure the row through this, so that a
/// click lands on the switch it looks as though it lands on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SwitchRow {
    /// Switches in the row.
    pub bits: u32,
    /// Extra room left between two of them.
    pub gap: f32,
    /// How many switches go between one gap and the next, counted from
    /// the right: 1 to leave the gap between every pair.
    pub group: u32,
}

impl SwitchRow {
    /// The row a styled switch or button is drawn as, if it is one.
    pub fn of(entry: &PartEntry) -> Option<SwitchRow> {
        let (_, bits) = styled_switch(entry)?;
        let gap = entry.spacing.unwrap_or(0.0).clamp(0.0, 20.0);
        let group = entry.group.unwrap_or(1).clamp(1, 64);
        Some(SwitchRow { bits, gap: if group >= bits { 0.0 } else { gap }, group })
    }

    /// True where a gap goes to the left of the switch in `place`,
    /// counting places from the left. There is none before the first
    /// switch, nor past the last: a row ends on a switch, not on air.
    fn gapped(&self, place: u32) -> bool {
        place > 0 && place < self.bits && self.gap > 0.0 && (self.bits - place).is_multiple_of(self.group)
    }

    /// How far across the row the switch in `place` starts.
    fn start(&self, place: u32) -> f32 {
        let gaps = (1..=place).filter(|&i| self.gapped(i)).count() as f32;
        place as f32 * SWITCH_CELL + gaps * self.gap
    }

    /// How wide the whole row is.
    pub fn width(&self) -> f32 {
        self.start(self.bits)
    }

    /// Where the middle of the switch for bit `b` sits across a body `w`
    /// wide, which the row is centered in.
    pub fn center(&self, w: f32, b: u32) -> f32 {
        let place = self.bits - 1 - b.min(self.bits - 1);
        (w - self.width()) / 2.0 + self.start(place) + SWITCH_CELL / 2.0
    }

    /// Which switch of the row is at `x` across a body `w` wide: the bit
    /// it sets.
    pub fn bit_at(&self, w: f32, x: f32) -> u32 {
        let x = x - (w - self.width()) / 2.0;
        let place = (0..self.bits).rev().find(|&p| x >= self.start(p)).unwrap_or(0).min(self.bits - 1);
        self.bits - 1 - place
    }
}

/// A DIP package: pin 1 at the top left, numbers running down the left
/// side and back up the right.
fn package_symbol(def: &crate::library::DipDef, rotation: u16) -> Symbol {
    use crate::library::DipPinKind;
    let all = def.pins();
    let half = all.len().div_ceil(2);
    let longest =
        |side: &[crate::library::DipPin]| side.iter().map(|p| p.name.len()).max().unwrap_or(0) as f32;
    let (left, right) = all.split_at(half);
    let w = ((longest(left) + longest(right)) * 0.45 + def.name.len() as f32 * 0.55 + 2.0).ceil() as i32;
    let h = 2 * half as i32;
    let quarters = ((rotation / 90) % 4) as u8;
    let mut pins = Vec::new();
    let mut package = Vec::new();
    for (i, p) in all.iter().enumerate() {
        let (at, side) = if i < half {
            (GridPos::new(0, 2 * i as i32 + 1), Side::Left)
        } else {
            (GridPos::new(w, 2 * (all.len() - 1 - i) as i32 + 1), Side::Right)
        };
        let offset = rotate(at, w, h, quarters);
        let side = side.rotated(quarters);
        let passive = matches!(p.kind, DipPinKind::Power | DipPinKind::NoConnect);
        if !passive {
            let dir = match p.kind {
                DipPinKind::Input => PinDir::In,
                DipPinKind::Bidir => PinDir::InOut,
                _ => PinDir::Out,
            };
            pins.push(PinGeom { name: p.name.to_string(), offset, side, dir, width: 1 });
        }
        package.push(PackagePin { number: p.number, name: p.name.to_string(), offset, side, passive });
    }
    let size = if quarters % 2 == 1 { GridPos::new(h, w) } else { GridPos::new(w, h) };
    Symbol { size, pins, quarters, mirrored: false, package }
}

/// A part's symbol and position together.
pub struct Placed {
    pub pos: GridPos,
    pub symbol: Symbol,
}

impl Placed {
    pub fn of(entry: &PartEntry) -> Placed {
        Placed { pos: entry.pos.unwrap_or_default().into(), symbol: symbol_of(entry) }
    }

    /// World position of a pin.
    pub fn pin_pos(&self, name: &str) -> Option<GridPos> {
        self.symbol.pin(name).map(|p| self.pos + p.offset)
    }

    /// A point (in grid units) in the part's own frame, before rotation.
    pub fn local(&self, x: f32, y: f32) -> (f32, f32) {
        let s = &self.symbol;
        let (rx, ry) = (x - self.pos.x as f32, y - self.pos.y as f32);
        // Unrotated width and height.
        let (w, h) = if s.quarters % 2 == 1 { (s.size.y, s.size.x) } else { (s.size.x, s.size.y) };
        let (w, h) = (w as f32, h as f32);
        let (x, y) = match s.quarters % 4 {
            0 => (rx, ry),
            1 => (ry, h - rx),
            2 => (w - rx, h - ry),
            _ => (w - ry, rx),
        };
        if s.mirrored { (w - x, y) } else { (x, y) }
    }

    /// How the face of `entry`, placed here, lies in its body, on a front
    /// panel or on the schematic: how far along the body it is moved from
    /// where it is measured ([`face_box`]), and whether it is then
    /// mirrored with the body. A face that is read from left to right is
    /// not, but still goes to the side the mirrored body has room on.
    pub fn face_lies(&self, entry: &PartEntry, panel: bool) -> (f32, bool) {
        let s = &self.symbol;
        let (w, h) = if s.quarters % 2 == 1 { (s.size.y, s.size.x) } else { (s.size.x, s.size.y) };
        let to_middle = face_shift(&entry.kind, w as f32, h as f32);
        let upright = s.mirrored && face_reads_across(entry, panel);
        let shift = match (panel, upright) {
            (true, _) => to_middle,
            // As far beyond the middle as it was short of it.
            (false, true) => 2.0 * to_middle,
            (false, false) => 0.0,
        };
        (shift, s.mirrored && !upright)
    }

    /// A point (in grid units) in the frame the part's face is measured
    /// in, wherever it lies ([`Placed::face_lies`]): what a click on the
    /// face goes by.
    pub fn face_local(&self, entry: &PartEntry, panel: bool, x: f32, y: f32) -> (f32, f32) {
        let s = &self.symbol;
        let (shift, mirrored) = self.face_lies(entry, panel);
        let (x, y) = self.local(x, y);
        let w = if s.quarters % 2 == 1 { s.size.y } else { s.size.x } as f32;
        (if mirrored == s.mirrored { x } else { w - x } - shift, y)
    }

    /// A point in the part's own frame, before rotation, back in the
    /// world: the inverse of [`Placed::local`].
    pub fn world(&self, x: f32, y: f32) -> (f32, f32) {
        let s = &self.symbol;
        let (w, h) = if s.quarters % 2 == 1 { (s.size.y, s.size.x) } else { (s.size.x, s.size.y) };
        let (w, h) = (w as f32, h as f32);
        let x = if s.mirrored { w - x } else { x };
        let (rx, ry) = match s.quarters % 4 {
            0 => (x, y),
            1 => (h - y, x),
            2 => (w - x, h - y),
            _ => (y, w - x),
        };
        (self.pos.x as f32 + rx, self.pos.y as f32 + ry)
    }

    /// What `entry`, placed here, shows on a front panel, as `(x0, y0,
    /// x1, y1)` in grid units: a display's dark front where it is drawn
    /// set in one, its body otherwise. Clicks, selection and the panel's
    /// size go by it, not by the body a display has for its pins.
    pub fn panel_box(&self, entry: &PartEntry) -> (f32, f32, f32, f32) {
        let (x, y) = (self.pos.x as f32, self.pos.y as f32);
        let body = (x, y, x + self.symbol.size.x as f32, y + self.symbol.size.y as f32);
        if panel_look(entry) != PanelLook::Bezel {
            return body;
        }
        let s = &self.symbol;
        let (w, h) = if s.quarters % 2 == 1 { (s.size.y, s.size.x) } else { (s.size.x, s.size.y) };
        let (w, h) = (w as f32, h as f32);
        let Some((x0, y0, x1, y1)) = bezel_box(&entry.kind, w, h) else { return body };
        let shift = face_shift(&entry.kind, w, h);
        let (ax, ay) = self.world(x0 + shift, y0);
        let (bx, by) = self.world(x1 + shift, y1);
        (ax.min(bx), ay.min(by), ax.max(bx), ay.max(by))
    }

    /// True if `p` (in grid units, fractional) is inside the body.
    pub fn contains(&self, x: f32, y: f32) -> bool {
        let (x0, y0) = (self.pos.x as f32, self.pos.y as f32);
        x >= x0 && y >= y0 && x <= x0 + self.symbol.size.x as f32 && y <= y0 + self.symbol.size.y as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn and2() -> PartKind {
        PartKind::And { inputs: 2, width: 1 }
    }

    /// Mirrored, an SPDT switch has its common pin on the right with `a`
    /// still at the top; turned too, wherever the turn takes them.
    #[test]
    fn a_mirrored_switch_faces_the_other_way() {
        let mut e = PartEntry::new(PartKind::Throw { poles: 1, width: 1, to_b: false, momentary: false });
        let pins = |e: &PartEntry| {
            let s = symbol_of(e);
            ["c", "a", "b"].map(|name| {
                let p = s.pin(name).unwrap();
                (p.offset.x, p.offset.y, p.side)
            })
        };
        assert_eq!(pins(&e), [(0, 2, Side::Left), (4, 1, Side::Right), (4, 3, Side::Right)]);
        e.mirror = true;
        assert_eq!(pins(&e), [(4, 2, Side::Right), (0, 1, Side::Left), (0, 3, Side::Left)]);
        e.rotation = 90;
        assert_eq!(pins(&e), [(2, 4, Side::Bottom), (3, 0, Side::Top), (1, 0, Side::Top)]);
        e.rotation = 180;
        assert_eq!(pins(&e), [(0, 2, Side::Left), (4, 3, Side::Right), (4, 1, Side::Right)]);
    }

    /// A mirrored gate has its output on the left, its inputs still in
    /// order from the top.
    #[test]
    fn a_mirrored_gate_faces_left() {
        let mut e = PartEntry::new(and2());
        let pins = |e: &PartEntry| {
            symbol_of(e).pins.iter().map(|p| (p.name.clone(), p.offset.y, p.side)).collect::<Vec<_>>()
        };
        let before = pins(&e);
        e.mirror = true;
        let after = pins(&e);
        for (b, a) in before.iter().zip(&after) {
            assert_eq!((&a.0, a.1), (&b.0, b.1));
            assert_eq!(a.2, if b.2 == Side::Left { Side::Right } else { Side::Left });
        }
    }

    /// The face of a mirrored display goes to the other side of its body,
    /// as far from that edge as it was from this one, and still reads
    /// from left to right; on a panel it is in the middle either way.
    #[test]
    fn a_mirrored_display_is_not_reversed() {
        let chip = |name: &str| PartKind::Chip { name: name.into(), params: Default::default() };
        for kind in ["7seg", "til311", "keypad", "led_matrix", "char_lcd", "oled", "rgb_led"].map(chip) {
            for rotation in [0, 90, 180, 270] {
                let mut e = PartEntry::new(kind.clone());
                e.rotation = rotation;
                let plain = Placed::of(&e);
                e.mirror = true;
                let placed = Placed::of(&e);
                let s = &placed.symbol;
                let (w, h) = if rotation % 180 == 90 { (s.size.y, s.size.x) } else { (s.size.x, s.size.y) };
                let (w, h) = (w as f32, h as f32);
                let (x0, _, x1, _) = face_box(&kind, w, h).unwrap();
                let (shift, mirrored) = placed.face_lies(&e, false);
                assert!(!mirrored, "{kind:?}");
                assert!((x0 + shift - (w - x1)).abs() < 0.001, "{kind:?}: {shift}");
                assert_eq!(plain.face_lies(&e, false), (0.0, false));
                assert_eq!(placed.face_lies(&e, true), plain.face_lies(&e, true));
                // A point is found again where the face is drawn.
                let at = plain.world(x0 + shift, 1.0);
                let (x, y) = placed.face_local(&e, false, at.0, at.1);
                assert!((x - x0).abs() < 0.001 && (y - 1.0).abs() < 0.001, "{kind:?} at {rotation}");
            }
        }
    }

    /// VCC has its pin below it and GND above it, and turning them turns
    /// the pin.
    #[test]
    fn supply_symbols_have_their_pin_at_the_end() {
        let at = |kind: PartKind, rotation| {
            let s = symbol(&kind, rotation);
            let p = s.pin("out").unwrap();
            (s.size, p.offset, p.side)
        };
        let size = GridPos::new(2, 2);
        assert_eq!(at(PartKind::Vcc, 0), (size, GridPos::new(1, 2), Side::Bottom));
        assert_eq!(at(PartKind::Gnd, 0), (size, GridPos::new(1, 0), Side::Top));
        assert_eq!(at(PartKind::Gnd, 90), (size, GridPos::new(2, 1), Side::Right));
    }

    /// A relay's coil pulls its contacts up, so in every pole `b`, which
    /// it closes, is nearer to the coil than `a`, where `c` rests.
    #[test]
    fn a_relay_has_the_contact_it_closes_next_to_its_coil() {
        let s = symbol(&PartKind::Relay { poles: 2, width: 1 }, 0);
        let at = |name: &str| s.pin(name).map(|p| (p.offset.x, p.offset.y)).unwrap();
        assert_eq!([at("coil1"), at("coil2")], [(0, 1), (4, 1)]);
        assert_eq!([at("b1"), at("c1"), at("a1")], [(4, 3), (0, 4), (4, 5)]);
        assert_eq!([at("b2"), at("c2"), at("a2")], [(4, 7), (0, 8), (4, 9)]);
    }

    #[test]
    fn a_styled_switch_row_maps_clicks_to_bits() {
        let mut e = PartEntry::new(PartKind::Input { width: 12, initial: None });
        e.style = Some(crate::SwitchStyle::Paddle);
        let s = symbol_of(&e);
        assert_eq!(s.size, GridPos::new(25, 4));
        let row = SwitchRow::of(&e).unwrap();
        assert_eq!(row.bit_at(25.0, 1.0), 11, "the left switch is the top bit");
        assert_eq!(row.bit_at(25.0, 24.0), 0);
        assert_eq!(row.bit_at(25.0, 3.0), 10);
        // Every rotation maps a point back to where it is on the part.
        for (rotation, mirror) in [0, 90, 180, 270].into_iter().flat_map(|r| [(r, false), (r, true)]) {
            e.mirror = mirror;
            e.rotation = rotation;
            e.pos = Some((5, 7));
            let placed = Placed::of(&e);
            let (w, h) = (placed.symbol.size.x as f32, placed.symbol.size.y as f32);
            let corners = [(5.0, 7.0), (5.0 + w, 7.0), (5.0, 7.0 + h), (5.0 + w, 7.0 + h)];
            let local: Vec<(f32, f32)> = corners.iter().map(|&(x, y)| placed.local(x, y)).collect();
            let mut xs: Vec<f32> = local.iter().map(|p| p.0).collect();
            xs.sort_by(f32::total_cmp);
            assert_eq!((xs[0], xs[3]), (0.0, 25.0), "rotation {rotation}, mirror {mirror}: {local:?}");
        }
    }

    fn chip(name: &str, params: &[(&str, &str)]) -> PartKind {
        PartKind::Chip {
            name: name.to_string(),
            params: params.iter().map(|&(k, v)| (k.to_string(), v.to_string())).collect(),
        }
    }

    /// A panel keeps the box only for a part that prints something on
    /// it; what a part really looks like stands on its own.
    #[test]
    fn a_panel_keeps_the_box_only_where_something_is_printed_on_it() {
        let look = |kind| panel_look(&PartEntry::new(kind));
        assert_eq!(look(PartKind::Led), PanelLook::Bare);
        assert_eq!(look(PartKind::Button { active_low: false }), PanelLook::Bare);
        assert_eq!(look(PartKind::Input { width: 1, initial: None }), PanelLook::Bare);
        assert_eq!(look(chip("rgb_led", &[])), PanelLook::Bare);
        assert_eq!(look(chip("7seg", &[("digits", "4")])), PanelLook::Bezel);
        assert_eq!(look(chip("char_lcd", &[])), PanelLook::Bezel);
        // A reading and a name need a face to be printed on.
        assert_eq!(look(PartKind::Probe { width: 8, format: Default::default() }), PanelLook::Body);
        assert_eq!(look(PartKind::Input { width: 8, initial: None }), PanelLook::Body);
        assert_eq!(look(chip("74138", &[])), PanelLook::Body);
        assert_eq!(look(and2()), PanelLook::Body);
        // A switch drawn in a style is the real thing, whatever it is.
        let mut dip = PartEntry::new(PartKind::Input { width: 8, initial: None });
        dip.style = Some(crate::SwitchStyle::Dip);
        assert_eq!(panel_look(&dip), PanelLook::Bare);
    }

    /// An LED's size makes its body bigger or smaller around it, its pin
    /// staying halfway down; medium is the size it always was.
    #[test]
    fn an_led_is_as_big_as_its_size() {
        let led = |size: Option<&str>| {
            let mut e = PartEntry::new(PartKind::Led);
            e.size = size.map(str::to_string);
            symbol_of(&e)
        };
        assert_eq!(led(None).size, GridPos::new(3, 2), "the size it always was");
        assert_eq!(led(Some("medium")).size, led(None).size);
        assert_eq!(led(Some("small")).size, GridPos::new(3, 2));
        for size in ["large", "5"] {
            let s = led(Some(size));
            let d =
                led_diameter(&PartEntry { size: Some(size.to_string()), ..PartEntry::new(PartKind::Led) });
            assert!(s.size.x as f32 >= d + 1.4 && s.size.y as f32 >= d, "{size}: {:?}", s.size);
            assert_eq!(s.pin("in").unwrap().offset, GridPos::new(0, s.size.y / 2), "{size}");
        }
    }

    /// An LED matrix's size spaces its LEDs out or packs them in, and
    /// the body follows; medium is the size it always was.
    #[test]
    fn an_led_matrix_is_as_big_as_its_size() {
        let size = |extra: &[(&str, &str)]| {
            let mut params = vec![("cols", "8"), ("rows", "8")];
            params.extend_from_slice(extra);
            symbol(&chip("led_matrix", &params), 0).size
        };
        assert_eq!(size(&[]), GridPos::new(11, 10), "the size it always was");
        assert_eq!(size(&[("size", "medium")]), size(&[]));
        assert_eq!(size(&[("size", "nonsense")]), size(&[]));
        let (small, large) = (size(&[("size", "small")]), size(&[("size", "large")]));
        assert!(small.x < 11 && large.x > 11, "{small:?} {large:?}");
        assert!(large.y > 10, "{large:?}");
        assert_eq!(matrix_pitch(&[("size".to_string(), "2.5".to_string())].into()), 2.5);
        assert_eq!(matrix_pitch(&[("size".to_string(), "99".to_string())].into()), 4.0);
    }

    /// The shift puts as much body to the left of a face as to its
    /// right, which is what the pin names leave it short of.
    #[test]
    fn a_panel_centers_a_face_the_pin_names_pushed_aside() {
        for kind in [
            chip("7seg", &[("digits", "1")]),
            chip("7seg", &[("digits", "4")]),
            chip("7seg", &[("digits", "clock")]),
            chip("til311", &[]),
            chip("til311", &[("size", "large")]),
            chip("rgb_led", &[]),
            chip("led_matrix", &[("cols", "8"), ("rows", "8")]),
            chip("led_matrix", &[("cols", "8"), ("rows", "8"), ("size", "small")]),
            chip("led_matrix", &[("cols", "5"), ("rows", "7"), ("size", "large")]),
            chip("led_matrix", &[("cols", "5"), ("rows", "7"), ("wiring", "rows")]),
            chip("led_matrix", &[("cols", "32"), ("rows", "32"), ("wiring", "columns"), ("size", "2")]),
            chip("led_matrix", &[("cols", "10"), ("size", "large")]),
            chip("led_matrix", &[("cols", "16"), ("rows", "3"), ("size", "0.45")]),
            chip("char_lcd", &[]),
            chip("oled", &[]),
        ] {
            let s = symbol(&kind, 0).size;
            let (w, h) = (s.x as f32, s.y as f32);
            let (x0, y0, x1, y1) = face_box(&kind, w, h).expect("a face drawn clear of the pin names");
            let shift = face_shift(&kind, w, h);
            assert!(shift < 0.0, "{kind:?}: the face was not drawn left of the middle ({shift})");
            let (left, right) = (x0 + shift, w - (x1 + shift));
            assert!((left - right).abs() < 0.001, "{kind:?}: {left} left of the face, {right} right");
            assert!(left > 0.0 && x1 + shift < w, "{kind:?}: the face hangs out of the body");
            assert!(y0 > 0.0 && y1 < h, "{kind:?}: the face is taller than the body");
        }
        // A part whose face already fills its body is left where it is.
        assert_eq!(face_shift(&PartKind::Led, 3.0, 4.0), 0.0);
        assert_eq!(face_shift(&chip("74138", &[]), 8.0, 8.0), 0.0);
    }

    /// Room between the switches goes where the colors already group
    /// them, and a click still lands on the switch it looks as though it
    /// lands on, however they are spread out.
    #[test]
    fn room_between_switches_goes_where_the_groups_are() {
        let mut e = PartEntry::new(PartKind::Input { width: 12, initial: None });
        e.style = Some(crate::SwitchStyle::Paddle);
        e.spacing = Some(1.0);
        e.group = Some(3);
        let row = SwitchRow::of(&e).unwrap();
        assert_eq!(row.width(), 12.0 * SWITCH_CELL + 3.0, "three gaps between four groups");
        let w = symbol_of(&e).size.x as f32;
        // The gap falls between bit 9 and bit 8, where the colors change.
        let step = |hi: u32, lo: u32| row.center(w, lo) - row.center(w, hi);
        assert_eq!(step(11, 10), SWITCH_CELL, "no room inside a group");
        assert_eq!(step(9, 8), SWITCH_CELL + 1.0, "room between groups");
        assert_eq!(step(6, 5), SWITCH_CELL + 1.0);
        assert_eq!(step(3, 2), SWITCH_CELL + 1.0);
        // Whatever the spacing, a click on a switch gives its own bit.
        for (gap, group) in [(0.0, 1), (1.0, 3), (0.5, 1), (4.0, 4), (2.0, 12)] {
            e.spacing = Some(gap);
            e.group = Some(group);
            let row = SwitchRow::of(&e).unwrap();
            let w = symbol_of(&e).size.x as f32;
            for b in 0..12 {
                let at = row.center(w, b);
                assert_eq!(row.bit_at(w, at), b, "gap {gap}, group {group}: bit {b} at {at}");
                assert_eq!(row.bit_at(w, at - 0.9), b, "gap {gap}, group {group}: left of bit {b}");
                assert_eq!(row.bit_at(w, at + 0.9), b, "gap {gap}, group {group}: right of bit {b}");
            }
        }
    }

    #[test]
    fn gate_layout() {
        let s = symbol(&and2(), 0);
        assert_eq!(s.size, GridPos::new(4, 4));
        assert_eq!(s.pin("in0").unwrap().offset, GridPos::new(0, 1));
        assert_eq!(s.pin("in1").unwrap().offset, GridPos::new(0, 3));
        let out = s.pin("out").unwrap();
        assert_eq!((out.offset, out.side), (GridPos::new(4, 2), Side::Right));
    }

    #[test]
    fn bottom_pins() {
        let s = symbol(&PartKind::TriState { width: 8 }, 0);
        let en = s.pin("en").unwrap();
        assert_eq!((en.offset, en.side, en.width), (GridPos::new(1, 2), Side::Bottom, 1));
        assert_eq!(s.pin("out").unwrap().width, 8);
    }

    /// A ROM has one pin on each side and `oe` underneath. Two rows tall
    /// it would write `oe` over the `ROM` in the middle, so it is four.
    #[test]
    fn a_body_with_a_name_underneath_has_room_for_it() {
        let s = symbol(
            &PartKind::Rom {
                addr_width: 13,
                data_width: 8,
                contents: None,
                image: None,
                byte_order: Default::default(),
                interface: Default::default(),
                write_time: None,
            },
            0,
        );
        assert_eq!(s.size.y, 4);
        assert_eq!(s.pin("addr").unwrap().offset, GridPos::new(0, 2));
        assert_eq!(s.pin("data").unwrap().offset, GridPos::new(s.size.x, 2));
        let oe = s.pin("oe").unwrap();
        assert_eq!((oe.offset.y, oe.side), (4, Side::Bottom));
    }

    #[test]
    fn rotation_keeps_pins_on_body_edges() {
        for rot in [0, 90, 180, 270] {
            for kind in [and2(), PartKind::Adder { width: 4 }, PartKind::TriState { width: 1 }] {
                let s = symbol(&kind, rot);
                for p in &s.pins {
                    let on_edge = match p.side {
                        Side::Left => p.offset.x == 0,
                        Side::Right => p.offset.x == s.size.x,
                        Side::Top => p.offset.y == 0,
                        Side::Bottom => p.offset.y == s.size.y,
                    };
                    assert!(on_edge, "{kind:?} rot {rot}: {p:?} size {:?}", s.size);
                }
            }
        }
    }

    #[test]
    fn rotate_90_moves_output_to_bottom() {
        let s = symbol(&and2(), 90);
        assert_eq!(s.size, GridPos::new(4, 4));
        let out = s.pin("out").unwrap();
        assert_eq!((out.offset, out.side), (GridPos::new(2, 4), Side::Bottom));
        let in0 = s.pin("in0").unwrap();
        assert_eq!((in0.offset, in0.side), (GridPos::new(3, 0), Side::Top));
    }

    #[test]
    fn many_input_gate_grows() {
        let s = symbol(&PartKind::Or { inputs: 5, width: 1 }, 0);
        assert_eq!(s.size.y, 10);
        assert_eq!(s.pin("out").unwrap().offset.y, 5);
    }

    #[test]
    fn a_splitter_fans_out_and_orders_its_fields() {
        let pin = |s: &Symbol, n: &str| s.pins.iter().find(|p| p.name == n).unwrap().offset;
        let mut e = new_entry(PartKind::Split { fields: vec![1, 3, 4] });
        // Left-handed: the bus at the top, low field first below it.
        let s = symbol_of(&e);
        assert_eq!(s.size, GridPos::new(2, 8));
        assert_eq!(pin(&s, "in"), GridPos::new(0, 1));
        assert_eq!([pin(&s, "out0").y, pin(&s, "out1").y, pin(&s, "out2").y], [3, 5, 7]);
        e.msb_first = true;
        let s = symbol_of(&e);
        assert_eq!([pin(&s, "out0").y, pin(&s, "out1").y, pin(&s, "out2").y], [7, 5, 3]);
        // Right-handed merger: the bus at the bottom right, fields on the left.
        let mut m = new_entry(PartKind::Merge { fields: vec![4, 4] });
        m.fan = Some(crate::FanStyle::Right);
        let s = symbol_of(&m);
        assert_eq!(pin(&s, "out"), GridPos::new(2, 5));
        assert_eq!([pin(&s, "in0"), pin(&s, "in1")], [GridPos::new(0, 1), GridPos::new(0, 3)]);
        // A box keeps its pin places; the order swaps which field is where.
        let mut b = PartEntry::new(PartKind::Split { fields: vec![2, 2] });
        let before = symbol_of(&b);
        b.msb_first = true;
        let after = symbol_of(&b);
        assert_eq!(pin(&after, "out0"), pin(&before, "out1"));
        assert_eq!(pin(&after, "in"), pin(&before, "in"));
        assert_eq!(field_ranges(&[1, 3, 4]), ["0", "1-3", "4-7"]);
    }

    #[test]
    fn a_bus_tap_is_drawn_as_a_split_its_pins_both_ways() {
        let pin = |s: &Symbol, n: &str| s.pins.iter().find(|p| p.name == n).unwrap().clone();
        let mut e = new_entry(PartKind::Tap { fields: vec![4, 4] });
        let s = symbol_of(&e);
        assert_eq!((pin(&s, "bus").offset, pin(&s, "f1").offset), (GridPos::new(0, 1), GridPos::new(2, 5)));
        assert!(s.pins.iter().all(|p| p.dir == PinDir::InOut));
        e.mirror = true;
        assert_eq!(pin(&symbol_of(&e), "bus").offset, GridPos::new(2, 1), "mirrored: the bus on the right");
        // As a box, too.
        e.fan = None;
        let s = symbol_of(&e);
        assert_eq!(pin(&s, "bus").side, Side::Right);
        assert_eq!(pin(&s, "f0").side, Side::Left);
    }
}
