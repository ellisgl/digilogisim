//! The document being edited, and every operation the editor can do on it.
//!
//! The document is a [`CircuitFile`]: connectivity is the netlist (pins
//! mapped to named nets) and parts carry their schematic position. Each
//! operation records an undo snapshot first, so undo / redo restore the
//! exact previous file.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use dls_core::PinDir;
use dls_format::{CircuitFile, Corners, Drawing, PartEntry, PartKind, PortDir, TapFlow, Wire};

use crate::bend::{drawn_ends, follow};
use crate::symbol::{GridPos, Placed, symbol_of};

/// A pin of a named part.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PinRef {
    pub part: String,
    pub pin: String,
}

impl PinRef {
    pub fn new(part: impl Into<String>, pin: impl Into<String>) -> PinRef {
        PinRef { part: part.into(), pin: pin.into() }
    }

    /// Reads `part.pin`, as the file's `wires` are keyed.
    pub fn parse(text: &str) -> Option<PinRef> {
        let (part, pin) = text.rsplit_once('.')?;
        Some(PinRef::new(part, pin))
    }
}

impl fmt::Display for PinRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.part, self.pin)
    }
}

/// Short name prefix for new parts of a kind ("and", "switch", ...).
pub fn kind_prefix(kind: &PartKind) -> &'static str {
    match kind {
        PartKind::And { .. } => "and",
        PartKind::Or { .. } => "or",
        PartKind::Xor { .. } => "xor",
        PartKind::Nand { .. } => "nand",
        PartKind::Nor { .. } => "nor",
        PartKind::Xnor { .. } => "xnor",
        PartKind::Not { .. } => "not",
        PartKind::Buffer { .. } => "buf",
        PartKind::TriState { .. } => "tri",
        PartKind::Constant { .. } => "const",
        PartKind::Vcc => "vcc",
        PartKind::Gnd => "gnd",
        PartKind::Input { .. } => "switch",
        PartKind::Port { dir: PortDir::In, .. } => "in",
        PartKind::Port { dir: PortDir::Out, .. } => "out",
        PartKind::Subcircuit { .. } => "sub",
        PartKind::Chip { .. } => "chip",
        PartKind::Tunnel { .. } => "tunnel",
        PartKind::Button { .. } => "button",
        PartKind::Throw { poles: 1, momentary: false, .. } => "spdt",
        PartKind::Throw { momentary: false, .. } => "dpdt",
        PartKind::Throw { poles: 1, .. } => "spdt_button",
        PartKind::Throw { .. } => "dpdt_button",
        PartKind::Relay { .. } => "relay",
        PartKind::Clock { .. } => "clock",
        PartKind::PullUp { .. } => "pullup",
        PartKind::PullDown { .. } => "pulldown",
        PartKind::Adder { .. } => "adder",
        PartKind::Register { .. } => "reg",
        PartKind::Counter { .. } => "counter",
        PartKind::ShiftRegister { .. } => "sr",
        PartKind::Random { .. } => "random",
        PartKind::Rom { .. } => "rom",
        PartKind::Ram { .. } => "ram",
        PartKind::Mux { .. } => "mux",
        PartKind::Decoder { .. } => "decoder",
        PartKind::Encoder { .. } => "encoder",
        PartKind::Comparator { .. } => "cmp",
        PartKind::Multiplier { .. } => "mul",
        PartKind::Divider { .. } => "div",
        PartKind::Shifter { .. } => "shift",
        PartKind::Alu { .. } => "alu",
        PartKind::Split { .. } => "split",
        PartKind::Merge { .. } => "merge",
        PartKind::Tap { .. } => "tap",
        PartKind::DFlipFlop { .. } => "dff",
        PartKind::TFlipFlop { .. } => "tff",
        PartKind::JkFlipFlop { .. } => "jkff",
        PartKind::DLatch => "dlatch",
        PartKind::SrLatch => "srlatch",
        PartKind::Led => "led",
        PartKind::Probe { .. } => "probe",
    }
}

/// An open circuit with undo history.
pub struct Document {
    file: CircuitFile,
    undo: Vec<CircuitFile>,
    redo: Vec<CircuitFile>,
    /// Increases on every change (including undo / redo).
    revision: u64,
    /// Revision at the last save or load.
    saved_revision: u64,
}

const UNDO_LIMIT: usize = 200;

/// A revision number no document has had before. Caches keyed by revision
/// (wire routes, the simulator, test results) then also notice when one
/// document replaces another.
fn next_revision() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Starts the comment that says, in a clipboard fragment's text, which
/// folder the paths in it start from.
const FRAGMENT_FOLDER: &str = "// Paths are relative to: ";

/// The name of a new circuit, until it is first saved.
pub const UNTITLED: &str = "untitled";

impl Document {
    pub fn new(name: &str) -> Document {
        Document::from_file(CircuitFile::new(name))
    }

    /// Wraps a loaded file. Parts without a position are laid out in rows.
    pub fn from_file(mut file: CircuitFile) -> Document {
        auto_place(&mut file);
        Document::from_parts(file)
    }

    /// Wraps a file as it is, without laying out unplaced parts.
    fn from_parts(file: CircuitFile) -> Document {
        let revision = next_revision();
        Document { file, undo: Vec::new(), redo: Vec::new(), revision, saved_revision: revision }
    }

    pub fn file(&self) -> &CircuitFile {
        &self.file
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// True if there are changes since the last save or load.
    pub fn is_dirty(&self) -> bool {
        self.revision != self.saved_revision
    }

    /// Sets the directory memory image paths are relative to (after Save
    /// As). Not an edit: no undo step, and the document stays clean.
    pub fn set_base_dir(&mut self, dir: Option<std::path::PathBuf>) {
        self.file.base_dir = dir;
        let clean = !self.is_dirty();
        self.revision = next_revision();
        if clean {
            self.saved_revision = self.revision;
        }
    }

    /// The document has changes that its file has not, though none were
    /// made here.
    pub fn mark_unsaved(&mut self) {
        self.saved_revision = next_revision();
    }

    pub fn mark_saved(&mut self) {
        self.saved_revision = self.revision;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Names a new circuit after the file it is first saved as
    /// (`half_adder.ron` names it `half_adder`). A circuit with a name of
    /// its own keeps it.
    pub fn name_after(&mut self, file_name: &str) {
        let stem = file_name.rsplit(['/', '\\']).next().unwrap_or(file_name);
        let stem = stem.strip_suffix(".ron").unwrap_or(stem);
        if self.file.name == UNTITLED && !stem.is_empty() {
            self.file.name = stem.to_string();
            self.changed();
        }
    }

    /// Records the current state for undo. Call once before a change (for
    /// a drag, once at the start).
    pub fn checkpoint(&mut self) {
        self.undo.push(self.file.clone());
        if self.undo.len() > UNDO_LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// Puts `file` in place of the circuit, as one change.
    pub fn replace(&mut self, file: CircuitFile) {
        self.checkpoint();
        self.file = file;
        self.changed();
    }

    fn changed(&mut self) {
        // Saved revisions must never be reached again by new edits.
        self.revision = next_revision();
    }

    pub fn undo(&mut self) -> bool {
        let Some(mut prev) = self.undo.pop() else { return false };
        prev.base_dir = self.file.base_dir.clone(); // where the file is now
        prev.name = self.file.name.clone(); // not undone: it is the file's
        self.redo.push(std::mem::replace(&mut self.file, prev));
        self.changed();
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(mut next) = self.redo.pop() else { return false };
        next.base_dir = self.file.base_dir.clone();
        next.name = self.file.name.clone(); // not undone: it is the file's
        self.undo.push(std::mem::replace(&mut self.file, next));
        self.changed();
        true
    }

    // ---- Queries -------------------------------------------------------

    pub fn part(&self, name: &str) -> Option<&PartEntry> {
        self.file.parts.get(name)
    }

    pub fn placed(&self, name: &str) -> Option<Placed> {
        self.part(name).map(Placed::of)
    }

    /// Where a part is drawn: on the schematic, or on the front panel
    /// (`None` there for a part not on the panel).
    pub fn placed_in(&self, name: &str, panel: bool) -> Option<Placed> {
        if !panel {
            return self.placed(name);
        }
        let at = self.file.panel.as_ref()?.parts.get(name)?;
        let mut entry = self.part(name)?.clone();
        entry.pos = Some(at.pos);
        let mut placed = Placed::of(&entry);
        if let Some((w, h)) = crate::panel::own_size(&entry.kind) {
            let turned = placed.symbol.quarters % 2 == 1;
            placed.symbol.size = if turned { GridPos::new(h, w) } else { GridPos::new(w, h) };
        }
        Some(placed)
    }

    /// What part `name` shows on the front panel, as `(x0, y0, x1, y1)`
    /// in grid units (see [`Placed::panel_box`]); `None` for a part not
    /// on the panel.
    pub fn panel_box(&self, name: &str) -> Option<(f32, f32, f32, f32)> {
        Some(self.placed_in(name, true)?.panel_box(self.part(name)?))
    }

    /// Where part `name` is drawn, as `(x0, y0, x1, y1)` in grid units:
    /// on the front panel, what it shows there; on the schematic, its
    /// body.
    pub fn shown_box(&self, name: &str, panel: bool) -> Option<(f32, f32, f32, f32)> {
        if panel {
            return self.panel_box(name);
        }
        let p = self.placed(name)?;
        let (x, y) = (p.pos.x as f32, p.pos.y as f32);
        Some((x, y, x + p.symbol.size.x as f32, y + p.symbol.size.y as f32))
    }

    /// The parts drawn on the schematic, or on the front panel, with
    /// where they are.
    pub fn layout(&self, panel: bool) -> Vec<(String, Placed)> {
        let names: Vec<&String> = if panel {
            self.file.panel.as_ref().map(|p| p.parts.keys().collect()).unwrap_or_default()
        } else {
            self.file.parts.keys().collect()
        };
        names.into_iter().filter_map(|n| Some((n.clone(), self.placed_in(n, panel)?))).collect()
    }

    /// True if the part is on the front panel.
    pub fn on_panel(&self, name: &str) -> bool {
        self.file.panel.as_ref().is_some_and(|p| p.parts.contains_key(name))
    }

    /// The net a pin is connected to.
    pub fn net_of(&self, pin: &PinRef) -> Option<&str> {
        self.part(&pin.part)?.pins.get(&pin.pin).map(String::as_str)
    }

    /// Width of a pin, if the part and pin exist.
    pub fn pin_width(&self, pin: &PinRef) -> Option<u32> {
        let entry = self.part(&pin.part)?;
        symbol_of(entry).pin(&pin.pin).map(|p| p.width)
    }

    /// Every pin connected to `net`.
    pub fn pins_on(&self, net: &str) -> Vec<PinRef> {
        let mut out = Vec::new();
        for (part, entry) in &self.file.parts {
            for (pin, n) in &entry.pins {
                if n == net {
                    out.push(PinRef::new(part, pin));
                }
            }
        }
        out
    }

    /// `net` and the nets that tunnels join to it, by name.
    pub fn joined_nets(&self, net: &str) -> BTreeSet<String> {
        let tunnels: Vec<(&str, &str)> = self
            .file
            .parts
            .values()
            .filter_map(|entry| match &entry.kind {
                PartKind::Tunnel { label, .. } => Some((label.as_str(), entry.pins.get("p")?.as_str())),
                _ => None,
            })
            .collect();
        let mut nets = BTreeSet::from([net.to_string()]);
        // A net can have several tunnels, each joining it to more.
        loop {
            let labels: BTreeSet<&str> =
                tunnels.iter().filter(|(_, net)| nets.contains(*net)).map(|(label, _)| *label).collect();
            let before = nets.len();
            nets.extend(tunnels.iter().filter(|(l, _)| labels.contains(l)).map(|(_, net)| net.to_string()));
            if nets.len() == before {
                return nets;
            }
        }
    }

    fn unique_name(existing: &BTreeMap<String, impl Sized>, prefix: &str) -> String {
        (1..).map(|i| format!("{prefix}{i}")).find(|n| !existing.contains_key(n)).unwrap()
    }

    // ---- Edits ---------------------------------------------------------

    /// Adds a part at `pos` and returns its name.
    pub fn add_part(&mut self, kind: PartKind, pos: GridPos) -> String {
        self.checkpoint();
        let prefix = match &kind {
            // Named after the circuit it uses: full_adder1, full_adder2, ...
            PartKind::Subcircuit { path, .. } => std::path::Path::new(path)
                .file_stem()
                .map_or_else(|| "sub".to_string(), |s| s.to_string_lossy().into_owned()),
            _ => kind_prefix(&kind).to_string(),
        };
        let name = Self::unique_name(&self.file.parts, &prefix);
        let mut entry = crate::symbol::new_entry(kind);
        entry.pos = Some((pos.x, pos.y));
        self.file.parts.insert(name.clone(), entry);
        self.changed();
        name
    }

    /// Moves parts by `delta`, and wires drawn by hand with the pins at
    /// their ends, without recording undo (call
    /// [`Document::checkpoint`] when the drag starts).
    pub fn move_parts_by(&mut self, names: &BTreeSet<String>, delta: GridPos) {
        if delta == GridPos::default() {
            return;
        }
        self.move_parts_each(false, &names.iter().map(|n| (n.clone(), delta)).collect());
    }

    /// Moves each of some parts its own way, on the schematic or on the
    /// front panel, like [`Document::move_parts_by`].
    pub fn move_parts_each(&mut self, panel: bool, moves: &BTreeMap<String, GridPos>) {
        if panel {
            let Some(panel) = self.file.panel.as_mut() else { return };
            for (name, by) in moves {
                if let Some(at) = panel.parts.get_mut(name) {
                    at.pos = (at.pos.0 + by.x, at.pos.1 + by.y);
                }
            }
        } else {
            let ends = drawn_ends(&self.file);
            for (name, by) in moves {
                if let Some(e) = self.file.parts.get_mut(name) {
                    let (x, y) = e.pos.unwrap_or_default();
                    e.pos = Some((x + by.x, y + by.y));
                }
            }
            follow(&mut self.file, &ends);
        }
        self.changed();
    }

    /// True if every pin on the net of the wire ending at pin `key` is on
    /// one of `parts`.
    fn net_within(&self, key: &str, parts: &BTreeSet<String>) -> bool {
        let Some(net) = PinRef::parse(key).and_then(|p| self.net_of(&p).map(str::to_owned)) else {
            return false;
        };
        self.pins_on(&net).iter().all(|p| parts.contains(&p.part))
    }

    /// How the wire ending at `sink` is drawn, if not the usual way.
    pub fn wire(&self, sink: &PinRef) -> Option<&Wire> {
        self.file.wires.get(&sink.to_string())
    }

    /// Sets the points the wire ending at `sink` passes through (`None`
    /// to route it automatically), without recording undo: call
    /// [`Document::checkpoint`] when a drag starts.
    pub fn set_wire_via(&mut self, sink: &PinRef, via: Option<Vec<GridPos>>) {
        let via = via.map(|v| v.into_iter().map(|p| (p.x, p.y)).collect());
        self.edit_wire(sink, |w| w.via = via);
    }

    /// Sets how the wire ending at `sink` turns its corners.
    pub fn set_wire_corners(&mut self, sink: &PinRef, corners: Corners) {
        if self.wire(sink).map_or(Corners::Square, |w| w.corners) == corners {
            return;
        }
        self.checkpoint();
        self.edit_wire(sink, |w| w.corners = corners);
    }

    /// Gives the wires of `nets` a color, or takes it away.
    pub fn set_wire_color(&mut self, nets: &BTreeSet<String>, color: Option<&str>) {
        if nets.iter().all(|net| self.file.wire_colors.get(net).map(String::as_str) == color) {
            return;
        }
        self.checkpoint();
        for net in nets {
            match color {
                Some(color) => _ = self.file.wire_colors.insert(net.clone(), color.to_string()),
                None => _ = self.file.wire_colors.remove(net),
            }
        }
        self.changed();
    }

    fn edit_wire(&mut self, sink: &PinRef, change: impl FnOnce(&mut Wire)) {
        let key = sink.to_string();
        let mut wire = self.file.wires.remove(&key).unwrap_or_default();
        change(&mut wire);
        if wire != Wire::default() {
            self.file.wires.insert(key, wire);
        }
        self.changed();
    }

    /// Moves parts on the front panel, like [`Document::move_parts_by`].
    pub fn move_panel_parts_by(&mut self, names: &BTreeSet<String>, delta: GridPos) {
        if delta == GridPos::default() {
            return;
        }
        self.move_parts_each(true, &names.iter().map(|n| (n.clone(), delta)).collect());
    }

    /// Puts parts on the front panel, below what is already there, or
    /// takes them off. A panel left empty is removed.
    pub fn set_on_panel(&mut self, names: &BTreeSet<String>, on: bool) {
        let names: Vec<&String> =
            names.iter().filter(|n| self.file.parts.contains_key(*n) && self.on_panel(n) != on).collect();
        if names.is_empty() {
            return;
        }
        self.checkpoint();
        if on {
            let bottom =
                self.layout(true).iter().map(|(_, p)| p.pos.y + p.symbol.size.y + 3).max().unwrap_or(2);
            let mut x = 2;
            for name in names {
                let size = symbol_of(&self.file.parts[name]).size;
                let panel = self.file.panel.get_or_insert_default();
                panel
                    .parts
                    .insert(name.clone(), dls_format::PanelPart { pos: (x, bottom), ..Default::default() });
                x += size.x + 3;
            }
        } else if let Some(panel) = self.file.panel.as_mut() {
            for name in names {
                panel.parts.remove(name);
            }
            if panel.parts.is_empty() && panel.drawings.is_empty() {
                self.file.panel = None;
            }
        }
        self.changed();
    }

    /// Changes a part's entry on the front panel, if that changes anything.
    fn set_panel_part(&mut self, name: &str, change: impl FnOnce(&mut dls_format::PanelPart)) {
        let Some(current) = self.file.panel.as_ref().and_then(|p| p.parts.get(name)) else { return };
        let mut next = current.clone();
        change(&mut next);
        if next == *current {
            return;
        }
        self.checkpoint();
        if let Some(part) = self.file.panel.as_mut().and_then(|p| p.parts.get_mut(name)) {
            *part = next;
        }
        self.changed();
    }

    /// Sets the text under a part on the front panel: `None` for its
    /// name, empty for none.
    pub fn set_panel_label(&mut self, name: &str, label: Option<String>) {
        self.set_panel_part(name, |part| part.label = label);
    }

    /// Sets which side of a part on the front panel its label is on.
    pub fn set_panel_label_at(&mut self, name: &str, at: dls_format::LabelAt) {
        self.set_panel_part(name, |part| part.label_at = at);
    }

    /// Sets the key that works a part on the front panel, by its name.
    pub fn set_panel_key(&mut self, name: &str, key: Option<String>) {
        self.set_panel_part(name, |part| part.key = key);
    }

    /// Sets the key that works switch or key `place` of a part on the front
    /// panel that has several.
    pub fn set_panel_key_at(&mut self, name: &str, place: u32, key: Option<String>) {
        self.set_panel_part(name, |part| match key {
            Some(key) => _ = part.keys.insert(place, key),
            None => _ = part.keys.remove(&place),
        });
    }

    /// Takes away the keys of a part on the front panel that has several.
    pub fn clear_panel_keys(&mut self, name: &str) {
        self.set_panel_part(name, |part| part.keys.clear());
    }

    /// Sets the game pad button that works a part on the front panel.
    pub fn set_panel_pad(&mut self, name: &str, pad: Option<dls_format::PadButton>) {
        self.set_panel_part(name, |part| part.pad = pad);
    }

    /// Sets whether the front panel shows the keys of its parts.
    pub fn set_show_keys(&mut self, show: bool) {
        if self.file.panel.as_ref().is_none_or(|p| p.show_keys == show) {
            return;
        }
        self.checkpoint();
        if let Some(panel) = &mut self.file.panel {
            panel.show_keys = show;
        }
        self.changed();
    }

    // ---- Drawings: text and shapes ---------------------------------------

    /// The drawings of the schematic, or of the front panel.
    pub fn drawings(&self, panel: bool) -> &[Drawing] {
        if panel { self.file.panel.as_ref().map_or(&[], |p| &p.drawings) } else { &self.file.drawings }
    }

    fn drawings_mut(&mut self, panel: bool) -> &mut Vec<Drawing> {
        if panel { &mut self.file.panel.get_or_insert_default().drawings } else { &mut self.file.drawings }
    }

    /// Adds a drawing to the schematic or the front panel; returns its
    /// index.
    pub fn add_drawing(&mut self, panel: bool, d: Drawing) -> usize {
        self.checkpoint();
        let drawings = self.drawings_mut(panel);
        drawings.push(d);
        let i = drawings.len() - 1;
        self.changed();
        i
    }

    /// Replaces drawing `i` without recording undo (call
    /// [`Document::checkpoint`] first).
    pub fn set_drawing(&mut self, panel: bool, i: usize, d: Drawing) {
        if self.drawings(panel).get(i).is_none_or(|old| *old == d) {
            return;
        }
        self.drawings_mut(panel)[i] = d;
        self.changed();
    }

    /// Moves drawings by `delta` without recording undo, like
    /// [`Document::move_parts_by`].
    pub fn move_drawings_by(&mut self, panel: bool, which: &BTreeSet<usize>, delta: GridPos) {
        if delta == GridPos::default() || which.is_empty() || self.drawings(panel).is_empty() {
            return;
        }
        for (i, d) in self.drawings_mut(panel).iter_mut().enumerate() {
            if which.contains(&i) {
                d.pos = (d.pos.0 + delta.x, d.pos.1 + delta.y);
            }
        }
        self.changed();
    }

    /// Deletes drawings. A front panel left empty is removed.
    pub fn delete_drawings(&mut self, panel: bool, which: &BTreeSet<usize>) {
        let n = self.drawings(panel).len();
        if !which.iter().any(|&i| i < n) {
            return;
        }
        self.checkpoint();
        let drawings = self.drawings_mut(panel);
        for &i in which.iter().rev().filter(|&&i| i < n) {
            drawings.remove(i);
        }
        if self.file.panel.as_ref().is_some_and(|p| p.parts.is_empty() && p.drawings.is_empty()) {
            self.file.panel = None;
        }
        self.changed();
    }

    /// Mirrors a part left to right, about its own vertical axis.
    pub fn mirror(&mut self, name: &str) {
        if !self.file.parts.contains_key(name) {
            return;
        }
        self.checkpoint();
        let ends = drawn_ends(&self.file);
        let e = self.file.parts.get_mut(name).unwrap();
        e.mirror = !e.mirror;
        follow(&mut self.file, &ends);
        self.changed();
    }

    /// Rotates a part 90 degrees clockwise about its center.
    pub fn rotate(&mut self, name: &str) {
        let Some(e) = self.file.parts.get(name) else { return };
        let before = symbol_of(e).size;
        self.checkpoint();
        let ends = drawn_ends(&self.file);
        let e = self.file.parts.get_mut(name).unwrap();
        e.rotation = (e.rotation + 90) % 360;
        let after = symbol_of(e).size;
        let (x, y) = e.pos.unwrap_or_default();
        e.pos = Some((x + (before.x - after.x) / 2, y + (before.y - after.y) / 2));
        follow(&mut self.file, &ends);
        self.changed();
    }

    /// Draws a splitter or merger as a `fan` (a box when `None`), with its
    /// highest field first if `msb_first`, keeping its center.
    pub fn set_fan(&mut self, name: &str, fan: Option<dls_format::FanStyle>, msb_first: bool) {
        let Some(e) = self.file.parts.get(name) else { return };
        if e.fan == fan && e.msb_first == msb_first {
            return;
        }
        let before = symbol_of(e).size;
        self.checkpoint();
        let ends = drawn_ends(&self.file);
        let e = self.file.parts.get_mut(name).unwrap();
        e.fan = fan;
        e.msb_first = msb_first;
        let after = symbol_of(e).size;
        let (x, y) = e.pos.unwrap_or_default();
        e.pos = Some((x + (before.x - after.x) / 2, y + (before.y - after.y) / 2));
        follow(&mut self.file, &ends);
        self.changed();
    }

    /// Writes the part's name at `place` (above it when `None`).
    pub fn set_label(&mut self, name: &str, place: Option<dls_format::LabelPlace>) {
        let Some(e) = self.file.parts.get(name) else { return };
        if e.label == place {
            return;
        }
        self.checkpoint();
        self.file.parts.get_mut(name).unwrap().label = place;
        self.changed();
    }

    /// Keeps what a memory holds between runs or not, and write-protects it
    /// or not.
    pub fn set_memory_options(&mut self, name: &str, saved: bool, write_protected: bool) {
        let Some(e) = self.file.parts.get(name) else { return };
        if (e.saved, e.write_protected) == (saved, write_protected) {
            return;
        }
        self.checkpoint();
        let e = self.file.parts.get_mut(name).unwrap();
        (e.saved, e.write_protected) = (saved, write_protected);
        self.changed();
    }

    /// Draws a chip as its package, or as a block, keeping its center.
    pub fn set_package(&mut self, name: &str, package: bool) {
        let Some(e) = self.file.parts.get(name) else { return };
        if e.package == package {
            return;
        }
        let before = symbol_of(e).size;
        self.checkpoint();
        let ends = drawn_ends(&self.file);
        let e = self.file.parts.get_mut(name).unwrap();
        e.package = package;
        let after = symbol_of(e).size;
        let (x, y) = e.pos.unwrap_or_default();
        e.pos = Some((x + (before.x - after.x) / 2, y + (before.y - after.y) / 2));
        // Pins the new look does not have lose their connections.
        let names: Vec<String> = symbol_of(e).pins.iter().map(|p| p.name.clone()).collect();
        e.pins.retain(|pin, _| names.contains(pin));
        self.prune_nets();
        follow(&mut self.file, &ends);
        self.changed();
    }

    /// Sets how a switch or button looks, keeping its center.
    pub fn set_style(&mut self, name: &str, style: Option<dls_format::SwitchStyle>, color: Option<String>) {
        let Some(e) = self.file.parts.get(name) else { return };
        if e.style == style && e.color == color {
            return;
        }
        let before = symbol_of(e).size;
        self.checkpoint();
        let ends = drawn_ends(&self.file);
        let e = self.file.parts.get_mut(name).unwrap();
        e.style = style;
        e.color = color;
        let after = symbol_of(e).size;
        let (x, y) = e.pos.unwrap_or_default();
        e.pos = Some((x + (before.x - after.x) / 2, y + (before.y - after.y) / 2));
        follow(&mut self.file, &ends);
        self.changed();
    }

    /// Sets how far apart a styled row of switches sits, and after how
    /// many of them that room is left. The part keeps its middle, as its
    /// body grows or shrinks around the row.
    pub fn set_switch_spacing(&mut self, name: &str, spacing: Option<f32>, group: Option<u32>) {
        let Some(e) = self.file.parts.get(name) else { return };
        if e.spacing == spacing && e.group == group {
            return;
        }
        let before = symbol_of(e).size;
        self.checkpoint();
        let ends = drawn_ends(&self.file);
        let e = self.file.parts.get_mut(name).unwrap();
        e.spacing = spacing;
        e.group = group;
        let after = symbol_of(e).size;
        let (x, y) = e.pos.unwrap_or_default();
        e.pos = Some((x + (before.x - after.x) / 2, y + (before.y - after.y) / 2));
        follow(&mut self.file, &ends);
        self.changed();
    }

    /// Sets how big an LED is drawn (medium when `None`), keeping its
    /// center as its body grows or shrinks.
    pub fn set_size(&mut self, name: &str, size: Option<String>) {
        let Some(e) = self.file.parts.get(name) else { return };
        if e.size == size {
            return;
        }
        let before = symbol_of(e).size;
        self.checkpoint();
        let ends = drawn_ends(&self.file);
        let e = self.file.parts.get_mut(name).unwrap();
        e.size = size;
        let after = symbol_of(e).size;
        let (x, y) = e.pos.unwrap_or_default();
        e.pos = Some((x + (before.x - after.x) / 2, y + (before.y - after.y) / 2));
        follow(&mut self.file, &ends);
        self.changed();
    }

    /// Deletes parts and their connections.
    pub fn delete_parts(&mut self, names: &BTreeSet<String>) {
        if !names.iter().any(|n| self.file.parts.contains_key(n)) {
            return;
        }
        self.checkpoint();
        for n in names {
            self.file.parts.remove(n);
            if let Some(panel) = self.file.panel.as_mut() {
                panel.parts.remove(n);
            }
        }
        self.file.port_order.retain(|p| !names.contains(p));
        if self.file.panel.as_ref().is_some_and(|p| p.parts.is_empty() && p.drawings.is_empty()) {
            self.file.panel = None;
        }
        self.prune_nets();
        self.changed();
    }

    /// Connects two pins. Their nets are merged; widths must match.
    pub fn connect(&mut self, a: &PinRef, b: &PinRef) -> Result<(), String> {
        if a == b {
            return Ok(());
        }
        let (wa, wb) = match (self.pin_width(a), self.pin_width(b)) {
            (Some(wa), Some(wb)) => (wa, wb),
            _ => return Err("no such pin".into()),
        };
        if wa != wb {
            return Err(format!("cannot connect {a} ({wa} bit) to {b} ({wb} bit): widths differ"));
        }
        let (na, nb) = (self.net_of(a).map(str::to_owned), self.net_of(b).map(str::to_owned));
        if na.is_some() && na == nb {
            return Ok(());
        }
        self.checkpoint();
        match (na, nb) {
            (None, None) => {
                let net = Self::unique_name(&self.file.nets, "n");
                self.file.nets.insert(net.clone(), wa);
                self.set_pin(a, &net);
                self.set_pin(b, &net);
            }
            (Some(n), None) => self.set_pin(b, &n),
            (None, Some(n)) => self.set_pin(a, &n),
            (Some(x), Some(y)) => {
                // Keep a user-chosen name over an automatic one.
                let auto = |n: &str| n.starts_with('n') && n[1..].parse::<u32>().is_ok();
                let (keep, drop) = if auto(&x) && !auto(&y) { (y, x) } else { (x, y) };
                for p in self.pins_on(&drop) {
                    self.set_pin(&p, &keep);
                }
                self.file.nets.remove(&drop);
                if let Some(color) = self.file.wire_colors.remove(&drop) {
                    self.file.wire_colors.entry(keep).or_insert(color);
                }
            }
        }
        self.changed();
        Ok(())
    }

    fn set_pin(&mut self, pin: &PinRef, net: &str) {
        if let Some(e) = self.file.parts.get_mut(&pin.part) {
            e.pins.insert(pin.pin.clone(), net.to_string());
        }
    }

    /// Disconnects one pin from its net.
    pub fn disconnect(&mut self, pin: &PinRef) {
        if self.net_of(pin).is_none() {
            return;
        }
        self.checkpoint();
        self.file.parts.get_mut(&pin.part).unwrap().pins.remove(&pin.pin);
        self.prune_nets();
        self.changed();
    }

    /// Changes a part's kind (its parameters). Connections to pins that no
    /// longer exist, or whose width changed, are removed.
    pub fn set_kind(&mut self, name: &str, mut kind: PartKind) -> Result<(), String> {
        kind.resolve_ports(self.file.base_dir.as_deref().unwrap_or(std::path::Path::new(".")))?;
        kind.pin_specs()?;
        let Some(entry) = self.file.parts.get(name) else { return Err("no such part".into()) };
        if entry.kind == kind {
            return Ok(());
        }
        let new_symbol = symbol_of(&PartEntry { kind: kind.clone(), ..entry.clone() });
        self.checkpoint();
        let ends = drawn_ends(&self.file);
        let entry = self.file.parts.get_mut(name).unwrap();
        entry.kind = kind;
        let nets = &self.file.nets;
        entry.pins.retain(|pin, net| new_symbol.pin(pin).is_some_and(|g| nets.get(net) == Some(&g.width)));
        self.prune_nets();
        follow(&mut self.file, &ends);
        self.changed();
        Ok(())
    }

    /// How many tunnels have this label.
    pub fn tunnels(&self, label: &str) -> usize {
        let labelled = |e: &&PartEntry| matches!(&e.kind, PartKind::Tunnel { label: l, .. } if l == label);
        self.file.parts.values().filter(labelled).count()
    }

    /// Gives every tunnel labelled `old` the label `new`, as one change,
    /// so that they stay connected.
    pub fn rename_tunnels(&mut self, old: &str, new: &str) -> Result<(), String> {
        let new = new.trim();
        if new.is_empty() {
            return Err("a tunnel needs a label".into());
        }
        if new == old || self.tunnels(old) == 0 {
            return Ok(());
        }
        self.checkpoint();
        for entry in self.file.parts.values_mut() {
            if let PartKind::Tunnel { label, .. } = &mut entry.kind
                && label.as_str() == old
            {
                *label = new.to_string();
            }
        }
        self.changed();
        Ok(())
    }

    /// Sets a part's delay text (`None` for the part's default).
    pub fn set_delay(&mut self, name: &str, delay: Option<String>) -> Result<(), String> {
        if let Some(d) = &delay {
            dls_core::parse_time(d.split('/').next().unwrap_or("")).map_err(|e| e.to_string())?;
        }
        if self.part(name).is_none_or(|e| e.delay == delay) {
            return Ok(());
        }
        self.checkpoint();
        self.file.parts.get_mut(name).unwrap().delay = delay;
        self.changed();
        Ok(())
    }

    /// Replaces the circuit's tests.
    pub fn set_tests(&mut self, tests: Vec<dls_format::TestCase>) {
        if self.file.tests == tests {
            return;
        }
        self.checkpoint();
        self.file.tests = tests;
        self.changed();
    }

    /// Renames a part.
    pub fn rename_part(&mut self, old: &str, new: &str) -> Result<(), String> {
        let new = new.trim();
        if new == old {
            return Ok(());
        }
        if new.is_empty() {
            return Err("name cannot be empty".into());
        }
        if self.file.parts.contains_key(new) {
            return Err(format!("a part named {new:?} already exists"));
        }
        self.checkpoint();
        let entry = self.file.parts.remove(old).ok_or("no such part")?;
        self.file.parts.insert(new.to_string(), entry);
        if let Some(panel) = self.file.panel.as_mut()
            && let Some(at) = panel.parts.remove(old)
        {
            panel.parts.insert(new.to_string(), at);
        }
        for port in self.file.port_order.iter_mut().filter(|p| *p == old) {
            *port = new.to_string();
        }
        self.file.wires = std::mem::take(&mut self.file.wires)
            .into_iter()
            .map(|(key, w)| match PinRef::parse(&key) {
                Some(p) if p.part == old => (PinRef::new(new, p.pin).to_string(), w),
                _ => (key, w),
            })
            .collect();
        self.changed();
        Ok(())
    }

    /// Renames a net, in the pins on it and in the parameters that set its
    /// width.
    pub fn rename_net(&mut self, old: &str, new: &str) -> Result<(), String> {
        let new = new.trim();
        if new == old {
            return Ok(());
        }
        if new.is_empty() {
            return Err("name cannot be empty".into());
        }
        if self.file.nets.contains_key(new) {
            return Err(format!("a net named {new:?} already exists"));
        }
        let width = *self.file.nets.get(old).ok_or("no such net")?;
        self.checkpoint();
        self.file.nets.remove(old);
        self.file.nets.insert(new.to_string(), width);
        if let Some(color) = self.file.wire_colors.remove(old) {
            self.file.wire_colors.insert(new.to_string(), color);
        }
        for entry in self.file.parts.values_mut() {
            for net in entry.pins.values_mut().filter(|n| *n == old) {
                *net = new.to_string();
            }
        }
        for targets in self.file.params.values_mut() {
            for t in targets.iter_mut().filter(|t| t.strip_prefix("nets.") == Some(old)) {
                *t = format!("nets.{new}");
            }
        }
        self.changed();
        Ok(())
    }

    /// Removes nets with fewer than two pins (and the dangling pin
    /// mapping), and nets nothing refers to.
    fn prune_nets(&mut self) {
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for e in self.file.parts.values() {
            for n in e.pins.values() {
                *counts.entry(n.clone()).or_default() += 1;
            }
        }
        let keep = |n: &String| counts.get(n).copied().unwrap_or(0) >= 2;
        for e in self.file.parts.values_mut() {
            e.pins.retain(|_, n| keep(n));
        }
        self.file.nets.retain(|n, _| keep(n));
        self.file.wire_colors.retain(|n, _| keep(n));
        let parts = &self.file.parts;
        self.file.wires.retain(|key, _| {
            PinRef::parse(key)
                .is_some_and(|p| parts.get(&p.part).is_some_and(|e| e.pins.contains_key(&p.pin)))
        });
    }

    // ---- Clipboard -----------------------------------------------------

    /// Copies parts, and the connections between them, to a clipboard
    /// fragment.
    pub fn copy(&self, names: &BTreeSet<String>) -> CircuitFile {
        let mut frag = CircuitFile::new("clipboard");
        for n in names {
            if let Some(e) = self.file.parts.get(n) {
                frag.parts.insert(n.clone(), e.clone());
            }
        }
        for (key, w) in &self.file.wires {
            if self.net_within(key, names) {
                frag.wires.insert(key.clone(), w.clone());
            }
        }
        let mut frag_doc = Document::from_parts(frag);
        for (n, w) in &self.file.nets {
            frag_doc.file.nets.insert(n.clone(), *w);
        }
        frag_doc.file.wire_colors = self.file.wire_colors.clone();
        frag_doc.prune_nets();
        frag_doc.file.base_dir = self.file.base_dir.clone();
        frag_doc.file
    }

    /// A clipboard fragment (from [`Document::copy`]) as text for the
    /// system's clipboard: a circuit file. If its parts name files, a
    /// comment says which folder their paths start from.
    pub fn fragment_to_text(frag: &CircuitFile) -> String {
        let names_files = frag.parts.values().any(|e| e.kind.clone().file_path_mut().is_some());
        let folder = frag.base_dir.as_ref().filter(|_| names_files);
        let folder = folder.map(|dir| absolute(dir).to_string_lossy().into_owned());
        match folder.filter(|f| !f.contains(['\n', '\r'])) {
            Some(folder) => format!("{FRAGMENT_FOLDER}{folder}\n{}", frag.to_ron()),
            None => frag.to_ron(),
        }
    }

    /// Reads what [`Document::fragment_to_text`] wrote, here or in another
    /// window, or any other circuit file's text.
    pub fn fragment_from_text(text: &str) -> Result<CircuitFile, dls_format::LoadError> {
        let mut frag = CircuitFile::from_ron(text)?;
        frag.base_dir = text
            .lines()
            .next()
            .and_then(|line| line.strip_prefix(FRAGMENT_FOLDER))
            .map(|folder| std::path::PathBuf::from(folder.trim_end_matches('\r')));
        auto_place(&mut frag);
        Ok(frag)
    }

    /// Makes a clipboard fragment from a circuit in another folder fit for
    /// this one: the files its parts name are found from here, and its
    /// subcircuits' pins are read. Returns what went wrong, by part.
    pub fn adopt_fragment(&self, frag: &mut CircuitFile) -> Vec<(String, String)> {
        let here = self.file.base_dir.clone();
        if let Some(there) = frag.base_dir.take() {
            let real = |p: &std::path::Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
            let same = here
                .as_deref()
                .is_some_and(|here| absolute(here) == absolute(&there) || real(here) == real(&there));
            for path in frag.parts.values_mut().filter_map(|e| e.kind.file_path_mut()).filter(|_| !same) {
                let file = absolute(&there).join(&*path);
                let inside = here
                    .as_deref()
                    .and_then(|h| real(&file).strip_prefix(real(&absolute(h))).ok().map(Into::into));
                *path = inside.unwrap_or(file).to_string_lossy().replace('\\', "/");
            }
        }
        frag.base_dir = here;
        frag.resolve_subcircuits()
    }

    /// Pastes a clipboard fragment shifted by `offset`. Parts and nets are
    /// renamed where they would clash. Returns the new part names.
    pub fn paste(&mut self, frag: &CircuitFile, offset: GridPos) -> BTreeSet<String> {
        self.paste_into(frag, offset, false).0
    }

    /// Pastes like [`Document::paste`], with the fragment's drawings put
    /// on the schematic or the front panel. Returns the new part names and
    /// the indices of the new drawings.
    pub fn paste_into(
        &mut self,
        frag: &CircuitFile,
        offset: GridPos,
        panel: bool,
    ) -> (BTreeSet<String>, BTreeSet<usize>) {
        if frag.parts.is_empty() && frag.drawings.is_empty() {
            return Default::default();
        }
        self.checkpoint();
        let mut drawn = BTreeSet::new();
        if !frag.drawings.is_empty() {
            let drawings = self.drawings_mut(panel);
            for d in &frag.drawings {
                let mut d = d.clone();
                d.pos = (d.pos.0 + offset.x, d.pos.1 + offset.y);
                drawings.push(d);
                drawn.insert(drawings.len() - 1);
            }
        }
        let mut net_map = BTreeMap::new();
        for (n, &w) in &frag.nets {
            let name = if self.file.nets.contains_key(n) {
                Self::unique_name(&self.file.nets, "n")
            } else {
                n.clone()
            };
            self.file.nets.insert(name.clone(), w);
            if let Some(color) = frag.wire_colors.get(n) {
                self.file.wire_colors.insert(name.clone(), color.clone());
            }
            net_map.insert(n.clone(), name);
        }
        let mut added = BTreeSet::new();
        let mut part_map = BTreeMap::new();
        for (n, e) in &frag.parts {
            let mut e = e.clone();
            let (x, y) = e.pos.unwrap_or_default();
            e.pos = Some((x + offset.x, y + offset.y));
            e.pins =
                e.pins.into_iter().filter_map(|(p, net)| net_map.get(&net).map(|m| (p, m.clone()))).collect();
            let name = if self.file.parts.contains_key(n) {
                Self::unique_name(&self.file.parts, kind_prefix(&e.kind))
            } else {
                n.clone()
            };
            self.file.parts.insert(name.clone(), e);
            part_map.insert(n.clone(), name.clone());
            added.insert(name);
        }
        for (key, w) in &frag.wires {
            let Some(p) = PinRef::parse(key) else { continue };
            let Some(part) = part_map.get(&p.part) else { continue };
            let mut w = w.clone();
            if let Some(via) = &mut w.via {
                for q in via {
                    *q = (q.0 + offset.x, q.1 + offset.y);
                }
            }
            self.file.wires.insert(PinRef::new(part, p.pin).to_string(), w);
        }
        self.changed();
        (added, drawn)
    }
}

/// The whole path of a circuit's folder, whose path is empty for a file
/// named without one. (A browser has no current folder to start from, but
/// its files have a folder of their own.)
fn absolute(dir: &std::path::Path) -> std::path::PathBuf {
    let dir = if dir.as_os_str().is_empty() { std::path::Path::new(".") } else { dir };
    std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf())
}

/// Gives every part without a position a place, in columns by signal flow:
/// sources on the left, each part one column right of what drives it.
/// Edges out of sequential parts (registers) are ignored so feedback loops
/// do not push everything to the right. Unplaced parts go below any
/// positioned ones.
fn auto_place(file: &mut CircuitFile) {
    let unplaced: Vec<String> =
        file.parts.iter().filter(|(_, e)| e.pos.is_none()).map(|(n, _)| n.clone()).collect();
    if unplaced.is_empty() {
        return;
    }
    let top = file
        .parts
        .values()
        .filter_map(|e| e.pos.map(|(_, y)| y + symbol_of(e).size.y))
        .max()
        .map_or(0, |b| b + 4);

    let level = flow_levels(file, &unplaced);
    let columns = level.values().copied().max().unwrap_or(0) + 1;
    let mut x = 0;
    for col in 0..columns {
        let members: Vec<&String> = unplaced.iter().filter(|n| level[n.as_str()] == col).collect();
        let mut y = top;
        let mut width = 0;
        for name in members {
            let e = file.parts.get_mut(name.as_str()).unwrap();
            let size = symbol_of(e).size;
            e.pos = Some((x, y));
            y += size.y + 4;
            width = width.max(size.x);
        }
        x += width + 8;
    }
}

/// True if pin `pin` of part `part` drives its net: for a bus tap, a pin
/// on the side signals leave it by, as `flows` (from
/// [`CircuitFile::tap_flows`]) says; otherwise any pin but an input.
pub fn pin_drives(flows: &BTreeMap<String, TapFlow>, part: &str, pin: &str, dir: PinDir) -> bool {
    match flows.get(part) {
        Some(TapFlow::Split) => pin != "bus",
        Some(TapFlow::Merge) => pin == "bus",
        Some(TapFlow::Both) => true,
        None => dir != PinDir::In,
    }
}

/// True if pin `pin` of part `part` reads its net: for a bus tap, a pin
/// on the side signals come in by; otherwise any pin but an output.
pub fn pin_reads(flows: &BTreeMap<String, TapFlow>, part: &str, pin: &str, dir: PinDir) -> bool {
    match flows.get(part) {
        Some(TapFlow::Split) => pin == "bus",
        Some(TapFlow::Merge) => pin != "bus",
        Some(TapFlow::Both) => true,
        None => dir != PinDir::Out,
    }
}

/// A column for each part, by signal flow: a part sits right of every part
/// that drives one of its inputs, except where that would close a loop;
/// those connections become feedback wires. Loops are broken at
/// sequential parts (registers, flip-flops) where possible, since that is
/// where feedback really is.
fn flow_levels<'a>(file: &CircuitFile, parts: &'a [String]) -> BTreeMap<&'a str, usize> {
    let n = parts.len();
    // Drivers and readers of each net, and which parts end a combinational
    // path (sequential parts that have inputs; pure sources start one).
    let mut drivers: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    let mut readers: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    let mut sequential = vec![false; n];
    let flows = file.tap_flows();
    for (i, name) in parts.iter().enumerate() {
        let e = &file.parts[name];
        let Ok(pins) = e.kind.pin_specs() else { continue };
        let is_sequential = e.kind.instantiate_in(None).is_ok_and(|c| c.is_sequential());
        sequential[i] = is_sequential && pins.iter().any(|p| p.is_input());
        for spec in pins {
            let Some(net) = e.pins.get(spec.name.as_ref()) else { continue };
            if pin_drives(&flows, name, &spec.name, spec.dir) {
                drivers.entry(net.as_str()).or_default().push(i);
            }
            if pin_reads(&flows, name, &spec.name, spec.dir) {
                readers.entry(net.as_str()).or_default().push(i);
            }
        }
    }
    let mut edges: Vec<(usize, usize)> = Vec::new();
    for (net, ds) in &drivers {
        for &d in ds {
            for &r in readers.get(net).into_iter().flatten() {
                if r != d {
                    edges.push((d, r));
                }
            }
        }
    }
    edges.sort_unstable();
    edges.dedup();

    // Combinational edges first, then the others, each kept unless it
    // would close a loop.
    let mut kept: Vec<Vec<usize>> = vec![Vec::new(); n];
    let reaches = |kept: &Vec<Vec<usize>>, from: usize, to: usize| {
        let mut seen = vec![false; n];
        let mut stack = vec![from];
        while let Some(x) = stack.pop() {
            if x == to {
                return true;
            }
            if !std::mem::replace(&mut seen[x], true) {
                stack.extend(&kept[x]);
            }
        }
        false
    };
    let (comb, seq): (Vec<_>, Vec<_>) = edges.into_iter().partition(|&(d, _)| !sequential[d]);
    for (d, r) in comb.into_iter().chain(seq) {
        if !reaches(&kept, r, d) {
            kept[d].push(r);
        }
    }

    // Longest path over the kept (acyclic) edges, in topological order.
    let mut indegree = vec![0usize; n];
    for &r in kept.iter().flatten() {
        indegree[r] += 1;
    }
    let mut ready: Vec<usize> = (0..n).filter(|&i| indegree[i] == 0).collect();
    let mut level = vec![0usize; n];
    while let Some(x) = ready.pop() {
        for &r in &kept[x] {
            level[r] = level[r].max(level[x] + 1);
            indegree[r] -= 1;
            if indegree[r] == 0 {
                ready.push(r);
            }
        }
    }
    parts.iter().enumerate().map(|(i, name)| (name.as_str(), level[i])).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_order_of_ports_follows_their_names() {
        let mut d = Document::new("t");
        let port = PartKind::Port { dir: dls_format::PortDir::In, width: 1 };
        let a = d.add_part(port.clone(), GridPos::new(0, 0));
        let b = d.add_part(port, GridPos::new(0, 5));
        d.file.port_order = vec![b.clone(), a.clone()];
        d.rename_part(&b, "clk").unwrap();
        assert_eq!(d.file.port_order, ["clk", &a]);
        d.delete_parts(&BTreeSet::from([a]));
        assert_eq!(d.file.port_order, ["clk"]);
    }

    fn and2() -> PartKind {
        PartKind::And { inputs: 2, width: 1 }
    }

    fn doc_with_gates() -> (Document, String, String) {
        let mut d = Document::new("t");
        let a = d.add_part(and2(), GridPos::new(0, 0));
        let b = d.add_part(and2(), GridPos::new(10, 0));
        (d, a, b)
    }

    /// A wire drawn by hand keeps its corners square when one of the parts
    /// it joins is moved or turned, whatever else is on its net.
    #[test]
    fn wires_drawn_by_hand_follow_the_part_that_moves() {
        let (mut d, a, b) = doc_with_gates();
        let c = d.add_part(PartKind::Led, GridPos::new(20, 10));
        let (out, sink) = (PinRef::new(&a, "out"), PinRef::new(&b, "in0"));
        d.connect(&out, &sink).unwrap();
        d.connect(&out, &PinRef::new(&c, "in")).unwrap();
        let at = |d: &Document, p: &PinRef| {
            let placed = Placed::of(d.part(&p.part).unwrap());
            placed.pos + placed.symbol.pin(&p.pin).unwrap().offset
        };
        let (from, to) = (at(&d, &out), at(&d, &sink));
        d.set_wire_via(&sink, Some(vec![GridPos::new(6, from.y), GridPos::new(6, to.y)]));
        let via = |d: &Document| d.wire(&sink).unwrap().via.clone().unwrap();
        d.move_parts_by(&BTreeSet::from([b.clone()]), GridPos::new(3, 4));
        assert_eq!(via(&d), [(6, from.y), (6, to.y + 4)]);
        d.move_parts_by(&BTreeSet::from([a.clone()]), GridPos::new(-1, 2));
        assert_eq!(via(&d), [(6, from.y + 2), (6, to.y + 4)]);
        // Both ends, but not the LED on the same net.
        d.move_parts_by(&BTreeSet::from([a, b.clone()]), GridPos::new(5, 1));
        assert_eq!(via(&d), [(11, from.y + 3), (11, to.y + 5)]);
        d.rotate(&b);
        let mut points = vec![at(&d, &out)];
        points.extend(via(&d).into_iter().map(GridPos::from));
        points.push(at(&d, &sink));
        assert!(points.windows(2).all(|w| w[0].x == w[1].x || w[0].y == w[1].y), "{points:?}");
    }

    #[test]
    fn wires_drawn_by_hand_are_copied_and_pasted_with_their_parts() {
        let (mut d, a, b) = doc_with_gates();
        let c = d.add_part(PartKind::Led, GridPos::new(20, 0));
        d.connect(&PinRef::new(&a, "out"), &PinRef::new(&b, "in0")).unwrap();
        d.connect(&PinRef::new(&b, "out"), &PinRef::new(&c, "in")).unwrap();
        d.set_wire_via(&PinRef::new(&b, "in0"), Some(vec![GridPos::new(6, 5)]));
        d.set_wire_via(&PinRef::new(&c, "in"), Some(vec![GridPos::new(16, 5)]));
        // Copying the two gates takes their wire, not the one to the LED.
        let frag = d.copy(&BTreeSet::from([a.clone(), b.clone()]));
        assert_eq!(frag.wires.keys().collect::<Vec<_>>(), [&format!("{b}.in0")]);
        let added = d.paste(&frag, GridPos::new(0, 10));
        assert_eq!(added.len(), 2);
        let pasted = added.iter().find(|n| d.part(n).unwrap().pins.contains_key("in0")).unwrap();
        let wire = d.wire(&PinRef::new(pasted, "in0")).unwrap();
        assert_eq!(wire.via, Some(vec![(6, 15)]), "shifted with the parts");
        assert_eq!(d.file().wires.len(), 3);
        d.delete_parts(&BTreeSet::from([c]));
        assert_eq!(d.file().wires.len(), 2, "gone with the LED");
    }

    #[test]
    fn names_are_unique() {
        let (d, a, b) = doc_with_gates();
        assert_eq!((a.as_str(), b.as_str()), ("and1", "and2"));
        assert_eq!(d.file().parts.len(), 2);
    }

    #[test]
    fn connect_creates_and_merges_nets() {
        let (mut d, a, b) = doc_with_gates();
        let c = d.add_part(PartKind::Led, GridPos::new(20, 0));
        d.connect(&PinRef::new(&a, "out"), &PinRef::new(&b, "in0")).unwrap();
        assert_eq!(d.file().nets.len(), 1);
        d.connect(&PinRef::new(&c, "in"), &PinRef::new(&b, "out")).unwrap();
        assert_eq!(d.file().nets.len(), 2);
        // Joining the two nets merges them.
        d.connect(&PinRef::new(&a, "out"), &PinRef::new(&c, "in")).unwrap();
        assert_eq!(d.file().nets.len(), 1);
        let net = d.net_of(&PinRef::new(&a, "out")).unwrap().to_string();
        assert_eq!(d.pins_on(&net).len(), 4);
        d.file().build().expect("result simulates");
    }

    #[test]
    fn width_mismatch_is_refused() {
        let mut d = Document::new("t");
        let a = d.add_part(PartKind::Adder { width: 4 }, GridPos::new(0, 0));
        let led = d.add_part(PartKind::Led, GridPos::new(10, 0));
        let err = d.connect(&PinRef::new(&a, "sum"), &PinRef::new(&led, "in")).unwrap_err();
        assert!(err.contains("widths differ"), "{err}");
        assert!(d.file().nets.is_empty());
    }

    #[test]
    fn disconnect_prunes_single_pin_nets() {
        let (mut d, a, b) = doc_with_gates();
        d.connect(&PinRef::new(&a, "out"), &PinRef::new(&b, "in0")).unwrap();
        d.disconnect(&PinRef::new(&b, "in0"));
        assert!(d.file().nets.is_empty());
        assert!(d.part(&a).unwrap().pins.is_empty());
    }

    #[test]
    fn delete_part_prunes_its_nets() {
        let (mut d, a, b) = doc_with_gates();
        d.connect(&PinRef::new(&a, "out"), &PinRef::new(&b, "in0")).unwrap();
        d.delete_parts(&BTreeSet::from([b.clone()]));
        assert!(d.file().nets.is_empty());
        assert!(d.part(&a).unwrap().pins.is_empty());
    }

    #[test]
    fn set_kind_drops_invalid_connections() {
        let mut d = Document::new("t");
        let g = d.add_part(PartKind::Or { inputs: 3, width: 1 }, GridPos::new(0, 0));
        let s1 = d.add_part(PartKind::Input { width: 1, initial: None }, GridPos::new(-6, 0));
        let s2 = d.add_part(PartKind::Input { width: 1, initial: None }, GridPos::new(-6, 4));
        d.connect(&PinRef::new(&s1, "out"), &PinRef::new(&g, "in0")).unwrap();
        d.connect(&PinRef::new(&s2, "out"), &PinRef::new(&g, "in2")).unwrap();
        d.set_kind(&g, PartKind::Or { inputs: 2, width: 1 }).unwrap();
        assert_eq!(d.part(&g).unwrap().pins.len(), 1, "in2 is gone");
        assert!(d.set_kind(&g, PartKind::Constant { width: 1, value: "7".into() }).is_err());
    }

    #[test]
    fn undo_redo_restore_exact_state() {
        let (mut d, a, b) = doc_with_gates();
        let before = d.file().clone();
        d.connect(&PinRef::new(&a, "out"), &PinRef::new(&b, "in0")).unwrap();
        let after = d.file().clone();
        assert!(d.undo());
        assert_eq!(d.file(), &before);
        assert!(d.redo());
        assert_eq!(d.file(), &after);
        // Two undos back to the first add, and one more to empty.
        assert!(d.undo() && d.undo() && d.undo());
        assert!(d.file().parts.is_empty());
        assert!(!d.undo());
    }

    #[test]
    fn dirty_tracking() {
        let mut d = Document::new("t");
        assert!(!d.is_dirty());
        d.add_part(and2(), GridPos::new(0, 0));
        assert!(d.is_dirty());
        d.mark_saved();
        assert!(!d.is_dirty());
        d.undo();
        assert!(d.is_dirty());
        d.redo();
        assert!(d.is_dirty(), "redo after undo is a new revision, conservatively dirty");
    }

    #[test]
    fn rotate_about_center() {
        let mut d = Document::new("t");
        let r = d.add_part(PartKind::Register { width: 1, initial: None }, GridPos::new(0, 0));
        let center = |d: &Document| {
            let p = d.placed(&r).unwrap();
            (2 * p.pos.x + p.symbol.size.x, 2 * p.pos.y + p.symbol.size.y)
        };
        let c0 = center(&d);
        for _ in 0..4 {
            d.rotate(&r);
            assert!((center(&d).0 - c0.0).abs() <= 1 && (center(&d).1 - c0.1).abs() <= 1);
        }
        assert_eq!(d.part(&r).unwrap().rotation, 0);
    }

    #[test]
    fn copy_paste_keeps_internal_connections_only() {
        let (mut d, a, b) = doc_with_gates();
        let led = d.add_part(PartKind::Led, GridPos::new(20, 0));
        d.connect(&PinRef::new(&a, "out"), &PinRef::new(&b, "in0")).unwrap();
        d.connect(&PinRef::new(&b, "out"), &PinRef::new(&led, "in")).unwrap();
        let frag = d.copy(&BTreeSet::from([a.clone(), b.clone()]));
        assert_eq!(frag.nets.len(), 1, "only the a-b net is inside the selection");
        let added = d.paste(&frag, GridPos::new(0, 10));
        assert_eq!(added.len(), 2);
        assert_eq!(d.file().parts.len(), 5);
        assert_eq!(d.file().nets.len(), 3);
        for n in &added {
            assert_eq!(d.part(n).unwrap().pos.unwrap().1, 10);
        }
        d.file().build().expect("result simulates");
    }

    /// Parts that name files still find them when they are pasted into a
    /// circuit in another folder.
    #[test]
    fn a_fragment_from_another_folder_finds_its_files() {
        let root = std::env::temp_dir().join(format!("dls-fragment-{}", std::process::id()));
        let (a, b) = (root.join("a"), root.join("b"));
        std::fs::create_dir_all(a.join("sub")).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let inner = r#"Circuit(format_version: 4, name: "inner", nets: { "n": 1 }, parts: {
            "x": (kind: Port(dir: In), pins: { "out": "n" }),
            "y": (kind: Port(dir: Out), pins: { "in": "n" }) })"#;
        std::fs::write(a.join("sub/inner.ron"), inner).unwrap();
        std::fs::write(a.join("sub/rom.hex"), "1 2").unwrap();
        let text = r#"Circuit(format_version: 4, name: "outer", nets: {}, parts: {
            "u": (kind: Subcircuit(path: "sub/inner.ron"), pins: {}),
            "rom": (kind: Rom(addr_width: 1, data_width: 8, image: Some("sub/rom.hex")), pins: {}),
            "chip": (kind: Chip(name: "28C256", params: { "image": "sub/rom.hex" }), pins: {}) })"#;
        std::fs::write(a.join("outer.ron"), text).unwrap();
        let outer = Document::from_file(CircuitFile::load(a.join("outer.ron")).unwrap());
        let all: BTreeSet<String> = outer.file().parts.keys().cloned().collect();
        let text = Document::fragment_to_text(&outer.copy(&all));
        assert!(text.starts_with(FRAGMENT_FOLDER), "{text}");

        let paths = |dir: Option<&std::path::Path>| {
            let mut d = Document::new("t");
            d.set_base_dir(dir.map(Into::into));
            let mut frag = Document::fragment_from_text(&text).unwrap();
            assert_eq!(d.adopt_fragment(&mut frag), []);
            d.paste(&frag, GridPos::new(0, 0));
            assert_eq!(d.part("u").unwrap().kind.pin_specs().unwrap().len(), 2);
            d.file().build().unwrap();
            let mut parts = d.file().parts.clone();
            parts.values_mut().filter_map(|e| e.kind.file_path_mut().cloned()).collect::<Vec<_>>()
        };
        // From the same folder, one above, one beside, and none yet.
        assert_eq!(paths(Some(&a)), ["sub/rom.hex", "sub/rom.hex", "sub/inner.ron"]);
        assert_eq!(paths(Some(&root)), ["a/sub/rom.hex", "a/sub/rom.hex", "a/sub/inner.ron"]);
        for dir in [Some(b.as_path()), None] {
            assert!(paths(dir).iter().all(|p| std::path::Path::new(p).is_absolute()));
        }

        // A file that is gone is reported, and its part pasted all the same.
        std::fs::remove_file(a.join("sub/inner.ron")).unwrap();
        let mut frag = Document::fragment_from_text(&text).unwrap();
        assert_eq!(Document::new("t").adopt_fragment(&mut frag)[0].0, "u");
        // Parts that name no file do not say where they are from.
        let rest = BTreeSet::new();
        assert!(!Document::fragment_to_text(&outer.copy(&rest)).contains(FRAGMENT_FOLDER));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn drawings_are_added_moved_pasted_and_deleted_on_either_view() {
        use dls_format::Shape;
        let mut d = Document::new("t");
        let text = Drawing {
            shape: Shape::Text { text: "ALU".into(), size: None, fixed_width: false },
            pos: (1, 2),
            color: None,
        };
        assert_eq!(d.add_drawing(false, text.clone()), 0);
        assert!(d.file().panel.is_none(), "the schematic's own");
        let line = Drawing { shape: Shape::Line { to: (4, 0) }, pos: (0, 0), color: None };
        assert_eq!(d.add_drawing(true, line.clone()), 0);
        assert_eq!(d.drawings(true), std::slice::from_ref(&line));
        d.move_drawings_by(true, &BTreeSet::from([0]), GridPos::new(3, 1));
        assert_eq!(d.drawings(true)[0].pos, (3, 1));
        assert_eq!(d.drawings(false)[0].pos, (1, 2), "the other view's stay");

        let mut frag = CircuitFile::new("clipboard");
        frag.drawings.push(text.clone());
        let (parts, drawn) = d.paste_into(&frag, GridPos::new(2, 2), false);
        assert!(parts.is_empty());
        assert_eq!(drawn, BTreeSet::from([1]));
        assert_eq!(d.drawings(false)[1].pos, (3, 4));
        d.undo();
        assert_eq!(d.drawings(false).len(), 1, "a paste is one step");

        d.delete_drawings(true, &BTreeSet::from([0]));
        assert!(d.file().panel.is_none(), "a panel left empty goes");
        d.undo();
        assert_eq!(d.drawings(true).len(), 1);
    }

    #[test]
    fn nets_are_renamed_where_they_are_used() {
        let (mut d, a, b) = doc_with_gates();
        d.connect(&PinRef::new(&a, "out"), &PinRef::new(&b, "in0")).unwrap();
        let net = d.net_of(&PinRef::new(&a, "out")).unwrap().to_string();
        d.file.params.insert("width".into(), vec![format!("nets.{net}"), format!("{a}.width")]);
        d.rename_net(&net, " carry ").unwrap();
        assert_eq!(d.net_of(&PinRef::new(&b, "in0")), Some("carry"));
        assert!(!d.file().nets.contains_key(&net));
        assert_eq!(d.file().params["width"], ["nets.carry".to_string(), format!("{a}.width")]);
        d.connect(&PinRef::new(&a, "in0"), &PinRef::new(&b, "in1")).unwrap();
        let other = d.net_of(&PinRef::new(&a, "in0")).unwrap().to_string();
        assert!(d.rename_net(&other, "carry").is_err(), "names are unique");
        d.undo();
        d.undo();
        assert_eq!(d.net_of(&PinRef::new(&b, "in0")), Some(net.as_str()));
    }

    #[test]
    fn a_new_circuit_is_named_after_its_file() {
        let mut d = Document::new(UNTITLED);
        d.add_part(and2(), GridPos::new(0, 0));
        d.name_after("/home/me/half_adder.ron");
        assert_eq!(d.file().name, "half_adder");
        d.undo();
        assert_eq!(d.file().name, "half_adder", "a name is not undone");
        d.name_after("other.ron");
        assert_eq!(d.file().name, "half_adder", "only a new circuit is named");
    }

    #[test]
    fn auto_place_follows_flip_flop_outputs() {
        let text = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../examples/ripple_counter.ron"
        ))
        .unwrap();
        let d = Document::from_file(CircuitFile::from_ron(&text).unwrap());
        let x = |n: &str| d.part(n).unwrap().pos.unwrap().0;
        assert!(x("clock") < x("t0") && x("t0") < x("t1") && x("t1") < x("t2") && x("t2") < x("t3"));
        assert!(x("led0") > x("t0") && x("led3") > x("t3"), "indicators follow what they show");
    }

    #[test]
    fn auto_place_unpositioned_parts() {
        let text =
            std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/counter.ron"))
                .unwrap();
        let mut file = CircuitFile::from_ron(&text).unwrap();
        for part in file.parts.values_mut() {
            part.pos = None;
        }
        file.wires.clear();
        let d = Document::from_file(file);
        let placed: Vec<Placed> = d.file().parts.values().map(Placed::of).collect();
        assert!(d.file().parts.values().all(|e| e.pos.is_some()));
        // Signal flow left to right: constant, then adder, then register.
        let x = |n: &str| d.part(n).unwrap().pos.unwrap().0;
        assert!(x("plus_one") < x("add") && x("add") < x("reg"), "{:?}", d.file().parts);
        assert_eq!(x("clock"), x("plus_one"));
        for (i, p) in placed.iter().enumerate() {
            for q in &placed[i + 1..] {
                let overlap = p.pos.x < q.pos.x + q.symbol.size.x
                    && q.pos.x < p.pos.x + p.symbol.size.x
                    && p.pos.y < q.pos.y + q.symbol.size.y
                    && q.pos.y < p.pos.y + p.symbol.size.y;
                assert!(!overlap, "parts overlap after auto placement");
            }
        }
    }
}
