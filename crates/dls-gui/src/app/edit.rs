//! Editing on the canvas: the parts palette, placement, selection, moving,
//! rotating, deleting, wiring, undo / redo and the clipboard.

use std::collections::{BTreeMap, BTreeSet};

use dls_format::{CircuitFile, PartKind, Shift};
use eframe::egui::{self, Key, KeyboardShortcut, Modifiers, Pos2, Rect, Response, Stroke, Vec2};
use web_time::{Duration, Instant};

use super::EditorApp;
use crate::canvas::View;
use crate::model::{Document, PinRef};
use crate::route::distance_to_segment;
use crate::symbol::{GridPos, Placed, new_entry, symbol_of};

pub(super) const SHORTCUT_UNDO: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Z);
pub(super) const SHORTCUT_REDO: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::Z);
pub(super) const SHORTCUT_REDO_ALT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Y);
pub(super) const SHORTCUT_SELECT_ALL: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::A);

/// A palette entry: label, and the kind placed with its defaults.
pub(super) struct PaletteItem {
    pub label: &'static str,
    pub kind: fn() -> PartKind,
    pub help: &'static str,
}

const BUILT_IN: &[(&str, &[PaletteItem])] = &[
    (
        "Inputs",
        &[
            PaletteItem {
                label: "Switch",
                kind: || PartKind::Input { width: 1, initial: None },
                help: "Toggle switch (input)",
            },
            PaletteItem {
                label: "Button",
                kind: || PartKind::Button { active_low: false },
                help: "Momentary push button (1 while pressed)",
            },
            PaletteItem {
                label: "SPDT switch",
                kind: || PartKind::Throw { poles: 1, width: 1, to_b: false, momentary: false },
                help: "Switch with real contacts: common pin c thrown to a or b, passing signals both ways",
            },
            PaletteItem {
                label: "SPDT button",
                kind: || PartKind::Throw { poles: 1, width: 1, to_b: false, momentary: true },
                help: "Push button with real contacts: common pin c meets a, or b while it is pressed",
            },
            PaletteItem {
                label: "Clock",
                kind: || PartKind::Clock {
                    frequency: Some("1MHz".into()),
                    period: None,
                    duty: None,
                    phase: None,
                },
                help: "Free-running clock",
            },
            PaletteItem {
                label: "Constant",
                kind: || PartKind::Constant { width: 1, value: "1".into() },
                help: "Fixed value",
            },
            PaletteItem { label: "VCC", kind: || PartKind::Vcc, help: "The supply: always 1" },
            PaletteItem { label: "GND", kind: || PartKind::Gnd, help: "Ground: always 0" },
        ],
    ),
    (
        "Gates",
        &[
            PaletteItem { label: "AND", kind: || PartKind::And { inputs: 2, width: 1 }, help: "AND gate" },
            PaletteItem { label: "OR", kind: || PartKind::Or { inputs: 2, width: 1 }, help: "OR gate" },
            PaletteItem {
                label: "XOR",
                kind: || PartKind::Xor { inputs: 2, width: 1 },
                help: "Exclusive-OR gate",
            },
            PaletteItem { label: "NAND", kind: || PartKind::Nand { inputs: 2, width: 1 }, help: "NAND gate" },
            PaletteItem { label: "NOR", kind: || PartKind::Nor { inputs: 2, width: 1 }, help: "NOR gate" },
            PaletteItem {
                label: "XNOR",
                kind: || PartKind::Xnor { inputs: 2, width: 1 },
                help: "Exclusive-NOR gate",
            },
            PaletteItem { label: "NOT", kind: || PartKind::Not { width: 1 }, help: "Inverter" },
            PaletteItem {
                label: "Buffer",
                kind: || PartKind::Buffer { width: 1 },
                help: "Non-inverting buffer",
            },
            PaletteItem {
                label: "Tri-state",
                kind: || PartKind::TriState { width: 1 },
                help: "Tri-state buffer (out = in while en = 1, else Z)",
            },
        ],
    ),
    (
        "Arithmetic",
        &[
            PaletteItem {
                label: "Adder",
                kind: || PartKind::Adder { width: 4 },
                help: "Binary adder with carry",
            },
            PaletteItem {
                label: "ALU",
                kind: || PartKind::Alu { width: 8 },
                help: "op: 0 add, 1 subtract, 2 and, 3 or, 4 xor, 5 not, 6 shift left, 7 shift right",
            },
            PaletteItem {
                label: "Multiplier",
                kind: || PartKind::Multiplier { width: 8, signed: false },
                help: "a * b + add, unsigned or signed, in two halves",
            },
            PaletteItem {
                label: "Divider",
                kind: || PartKind::Divider { width: 8, signed: false },
                help: "a / b, unsigned or signed: quotient q and remainder r. high: the upper half of a \
                       dividend twice as wide",
            },
            PaletteItem {
                label: "Shifter",
                kind: || PartKind::Shifter { width: 8, shift: Shift::Left },
                help: "Shifts or rotates by any number of bits, either way",
            },
            PaletteItem {
                label: "Comparator",
                kind: || PartKind::Comparator { width: 4, signed: false },
                help: "Compares two numbers, unsigned or signed: lt, eq, gt",
            },
        ],
    ),
    (
        "Memory",
        &[
            PaletteItem {
                label: "Register",
                kind: || PartKind::Register { width: 4, initial: Some("0".into()) },
                help: "Rising-edge register with enable and clear",
            },
            PaletteItem {
                label: "Counter",
                kind: || PartKind::Counter { width: 4, initial: Some("0".into()) },
                help: "Binary counter with load, enable, clear and carry out",
            },
            PaletteItem {
                label: "Shift register",
                kind: || PartKind::ShiftRegister { width: 1, length: 8, initial: Some("0".into()) },
                help: "Shifts in towards out on the rising clock edge, with load, enable and clear",
            },
            PaletteItem {
                label: "Random source",
                kind: || PartKind::Random { width: 8, seed: 0 },
                help: "A new random number on each rising clock edge, the same ones in every run",
            },
            PaletteItem {
                label: "ROM",
                kind: || PartKind::Rom {
                    addr_width: 4,
                    data_width: 8,
                    contents: None,
                    image: None,
                    byte_order: Default::default(),
                    interface: Default::default(),
                    write_time: None,
                },
                help: "Read-only memory; contents as hex words or an image file. With the bus interface and a write time, an EEPROM",
            },
            PaletteItem {
                label: "RAM",
                kind: || PartKind::Ram {
                    addr_width: 4,
                    data_width: 8,
                    contents: None,
                    image: None,
                    byte_order: Default::default(),
                    interface: Default::default(),
                },
                help: "Memory written on the rising clock edge while we is 1, or with the bus interface while ce_n and we_n are low",
            },
        ],
    ),
    (
        "Selection",
        &[
            PaletteItem {
                label: "Multiplexer",
                kind: || PartKind::Mux { width: 1, select: 1 },
                help: "out = the input numbered by sel",
            },
            PaletteItem {
                label: "Decoder",
                kind: || PartKind::Decoder { select: 2 },
                help: "Sets the output numbered by its input",
            },
            PaletteItem {
                label: "Priority encoder",
                kind: || PartKind::Encoder { select: 2 },
                help: "out = number of the highest input that is 1",
            },
        ],
    ),
    (
        "Flip-flops & latches",
        &[
            PaletteItem {
                label: "D flip-flop",
                kind: || PartKind::DFlipFlop { initial: Some("0".into()) },
                help: "q takes d on each rising clock edge; set / reset act at once",
            },
            PaletteItem {
                label: "T flip-flop",
                kind: || PartKind::TFlipFlop { initial: Some("0".into()) },
                help: "q toggles on each rising clock edge while t is 1",
            },
            PaletteItem {
                label: "JK flip-flop",
                kind: || PartKind::JkFlipFlop { initial: Some("0".into()) },
                help: "jk: 00 hold, 01 reset, 10 set, 11 toggle, on rising clock edges",
            },
            PaletteItem { label: "D latch", kind: || PartKind::DLatch, help: "q follows d while en is 1" },
            PaletteItem { label: "SR latch", kind: || PartKind::SrLatch, help: "s sets q, r resets it" },
        ],
    ),
    (
        "Outputs",
        &[
            PaletteItem { label: "LED", kind: || PartKind::Led, help: "1-bit LED" },
            PaletteItem {
                label: "Probe",
                kind: || PartKind::Probe { width: 4, format: Default::default() },
                help: "Shows a value",
            },
        ],
    ),
    (
        "Subcircuits",
        &[
            PaletteItem {
                label: "Input port",
                kind: || PartKind::Port { dir: dls_format::PortDir::In, width: 1 },
                help: "An input pin of this circuit when another circuit uses it",
            },
            PaletteItem {
                label: "Output port",
                kind: || PartKind::Port { dir: dls_format::PortDir::Out, width: 1 },
                help: "An output pin of this circuit when another circuit uses it",
            },
        ],
    ),
    (
        "Wiring",
        &[
            PaletteItem {
                label: "Relay",
                kind: || PartKind::Relay { poles: 1, width: 1 },
                help: "Contacts moved by a coil: c meets a, or b while one end of the coil is high and the other low",
            },
            PaletteItem {
                label: "Tunnel",
                kind: || PartKind::Tunnel { label: "bus".into(), width: 1 },
                help: "Tunnels with the same label are connected without a wire",
            },
            PaletteItem {
                label: "Bus tap",
                kind: || PartKind::Tap { fields: vec![1, 1, 1, 1] },
                help: "Joins a bus to its fields (low bits first), whichever way signals go",
            },
            PaletteItem {
                label: "Pull-up",
                kind: || PartKind::PullUp { width: 1 },
                help: "Weak 1 on undriven bits",
            },
            PaletteItem {
                label: "Pull-down",
                kind: || PartKind::PullDown { width: 1 },
                help: "Weak 0 on undriven bits",
            },
        ],
    ),
];

/// A part in the palette, built-in or from the chip library.
pub(super) struct PaletteEntry {
    pub label: String,
    pub help: String,
    pub kind: PartKind,
}

type Palette = [(String, Vec<PaletteEntry>)];

/// The palette: built-in parts, then the library's chips by category. It
/// is made again when a plugin is installed, so its chips join it.
pub(super) fn palette() -> &'static Palette {
    static PALETTE: std::sync::Mutex<(usize, &'static Palette)> = std::sync::Mutex::new((usize::MAX, &[]));
    let plugins = dls_format::library::installed().len();
    let mut palette = PALETTE.lock().unwrap_or_else(|e| e.into_inner());
    if palette.0 != plugins {
        // Kept for the life of the program: once, and once a plugin.
        *palette = (plugins, Vec::leak(make_palette()));
    }
    palette.1
}

fn make_palette() -> Vec<(String, Vec<PaletteEntry>)> {
    let mut groups: Vec<(String, Vec<PaletteEntry>)> = BUILT_IN
        .iter()
        .map(|(group, items)| {
            let entries = items
                .iter()
                .map(|i| PaletteEntry { label: i.label.into(), help: i.help.into(), kind: (i.kind)() })
                .collect();
            (group.to_string(), entries)
        })
        .collect();
    for chip in dls_format::library::chips() {
        let entry = PaletteEntry {
            label: chip.name.into(),
            help: chip.description.into(),
            kind: PartKind::Chip { name: chip.name.into(), params: Default::default() },
        };
        match groups.iter_mut().find(|(g, _)| g == chip.category) {
            Some((_, entries)) => entries.push(entry),
            None => groups.push((chip.category.into(), vec![entry])),
        }
    }
    groups
}

/// What a primary-button drag on the canvas is doing.
#[derive(Clone, Debug, Default)]
pub(super) enum Drag {
    #[default]
    None,
    /// Moving the selection; `last` is the grid point under the pointer.
    Move { last: GridPos },
    /// Drawing a wire from a pin.
    Wire { from: PinRef, from_pos: GridPos },
    /// Rubber-band selection from a screen point: to the right, of what is
    /// inside the box; to the left, also of what it touches.
    Box { start: Pos2 },
    /// Moving corner `index` of the wire ending at `sink`, drawing it by
    /// hand.
    Bend { sink: PinRef, index: usize },
}

/// How long the Edit menu waits for the system's clipboard.
const PASTE_WAIT: Duration = Duration::from_millis(300);

/// Editing state that is not part of the document.
#[derive(Default)]
pub(super) struct EditState {
    pub selection: BTreeSet<String>,
    /// A selected wire branch, identified by the pin it ends at.
    pub selected_wire: Option<PinRef>,
    /// A net picked by one of its pins, or while the circuit runs, to
    /// highlight (see [`super::nets`]).
    pub net: Option<String>,
    pub drag: Drag,
    /// A part kind being placed (follows the pointer until clicked).
    pub placing: Option<PartKind>,
    /// What was copied or pasted last.
    pub clipboard: Option<CircuitFile>,
    /// When the Edit menu asked for what the system's clipboard holds.
    pub paste_asked: Option<Instant>,
    pub hovered_pin: Option<PinRef>,
    /// Text in the palette's search field.
    pub palette_filter: String,
    /// How wide and high each button of the palette was last, by its group
    /// and its place there.
    pub palette_sizes: BTreeMap<(usize, usize), Vec2>,
    /// Where the pointer was last seen on the canvas, in grid units.
    pub pointer_grid: Option<GridPos>,
    /// Selected drawings of the view showing, by index.
    pub drawings: BTreeSet<usize>,
    /// A drawing being placed (follows the pointer until clicked).
    pub placing_drawing: Option<dls_format::Shape>,
}

/// What lies under a canvas point.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Hit {
    Pin(PinRef, GridPos),
    Part(String),
    Wire(PinRef),
    /// A corner of the selected wire: its index among the wire's inner
    /// points.
    Corner(PinRef, usize),
    /// A drawing of the view showing, by index.
    Drawing(usize),
    Nothing,
}

impl EditorApp {
    /// The thing under a screen point: pins first, then parts, then
    /// wires, then drawings.
    pub(super) fn hit_test(&mut self, canvas: Rect, at: Pos2) -> Hit {
        let (x, y) = self.view.to_grid(canvas, at);
        let drawing_radius = (5.0 / self.view.scale).max(0.3);
        // A front panel shows parts and drawings: no pins or wires to pick.
        if self.panel {
            return match crate::panel::part_at(self.shown(), &self.view, canvas, at) {
                Some(name) => Hit::Part(name),
                None => self.drawing_at(x, y, drawing_radius).map_or(Hit::Nothing, Hit::Drawing),
            };
        }
        let handle_radius = (6.0 / self.view.scale).max(0.4);
        if let Some(sink) = self.edit.selected_wire.clone()
            && let Some(points) = self.wire_points(&sink)
        {
            let inner = &points[1..points.len().saturating_sub(1)];
            if let Some(i) = inner
                .iter()
                .position(|p| ((p.x as f32 - x).powi(2) + (p.y as f32 - y).powi(2)).sqrt() <= handle_radius)
            {
                return Hit::Corner(sink, i);
            }
        }
        let pin_radius = (6.0 / self.view.scale).max(0.4);
        let mut best_pin: Option<(f32, PinRef, GridPos)> = None;
        for (name, entry) in &self.shown().file().parts {
            let placed = Placed::of(entry);
            for pin in &placed.symbol.pins {
                let p = placed.pos + pin.offset;
                let d = ((p.x as f32 - x).powi(2) + (p.y as f32 - y).powi(2)).sqrt();
                if d <= pin_radius && best_pin.as_ref().is_none_or(|b| d < b.0) {
                    best_pin = Some((d, PinRef::new(name, &pin.name), p));
                }
            }
        }
        if let Some((_, pin, p)) = best_pin {
            return Hit::Pin(pin, p);
        }
        // Topmost (last drawn) part first.
        for (name, entry) in self.shown().file().parts.iter().rev() {
            if Placed::of(entry).contains(x, y) {
                return Hit::Part(name.clone());
            }
        }
        let wire_radius = (5.0 / self.view.scale).max(0.3);
        for route in self.routes() {
            for branch in &route.branches {
                for w in branch.points.windows(2) {
                    if distance_to_segment(x, y, w[0], w[1]) <= wire_radius {
                        return Hit::Wire(branch.sink.clone());
                    }
                }
            }
        }
        self.drawing_at(x, y, drawing_radius).map_or(Hit::Nothing, Hit::Drawing)
    }

    /// The points of the wire ending at `sink`, as drawn: from the net's
    /// driver to `sink`.
    pub(super) fn wire_points(&mut self, sink: &PinRef) -> Option<Vec<GridPos>> {
        self.routes().iter().flat_map(|r| &r.branches).find(|b| &b.sink == sink).map(|b| b.points.clone())
    }

    /// Starts drawing the wire ending at `sink` by hand: its inner points
    /// as drawn now become its own, with a new corner at `at` if the press
    /// was on a run rather than a corner. Returns the corner to drag.
    fn start_bend(
        &mut self,
        sink: &PinRef,
        corner: Option<usize>,
        at: (f32, f32),
        snapped: GridPos,
    ) -> Option<usize> {
        let points = self.wire_points(sink)?;
        let mut inner = points[1..points.len() - 1].to_vec();
        let index = match corner {
            Some(i) => i,
            None => {
                // After the corner that starts the nearest run.
                let run = (0..points.len() - 1).min_by(|&i, &j| {
                    let d = |k: usize| distance_to_segment(at.0, at.1, points[k], points[k + 1]);
                    d(i).total_cmp(&d(j))
                })?;
                inner.insert(run, snapped);
                run
            }
        };
        self.doc.checkpoint();
        self.doc.set_wire_via(sink, Some(inner));
        self.edit.selection.clear();
        self.edit.selected_wire = Some(sink.clone());
        Some(index)
    }

    /// Takes corner `index` out of the wire ending at `sink`.
    fn remove_corner(&mut self, sink: &PinRef, index: usize) {
        let Some(points) = self.wire_points(sink) else { return };
        let mut inner = points[1..points.len() - 1].to_vec();
        if index < inner.len() {
            inner.remove(index);
            self.doc.checkpoint();
            self.doc.set_wire_via(sink, Some(inner));
            self.set_status("Removed a corner");
        }
    }

    /// The parts palette (left panel).
    pub(super) fn palette_panel(&mut self, ui: &mut egui::Ui) {
        // Search: "/" focuses it; Enter picks the first match.
        let search_id = egui::Id::unique("palette_search");
        if !ui.ctx().egui_wants_keyboard_input() && ui.input(|i| i.key_pressed(Key::Slash)) {
            ui.memory_mut(|m| m.request_focus(search_id));
        }
        let label = ui.label("Find a part (/)");
        let search = ui
            .add(
                egui::TextEdit::singleline(&mut self.edit.palette_filter)
                    .id(search_id)
                    .hint_text("e.g. flip")
                    .desired_width(f32::INFINITY),
            )
            .labelled_by(label.id);
        let filter = self.edit.palette_filter.trim().to_lowercase();
        let matches = |item: &PaletteEntry| {
            filter.is_empty()
                || item.label.to_lowercase().contains(&filter)
                || item.help.to_lowercase().contains(&filter)
        };
        // The front panel's parts come from the schematic: only drawings
        // are placed on it.
        let parts = !self.panel;
        if search.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            let item = palette().iter().flat_map(|(_, items)| items.iter()).find(|i| parts && matches(i));
            let shape = super::drawings::shapes()
                .into_iter()
                .map(|(s, _)| s)
                .find(|s| filter.is_empty() || s.name().to_lowercase().contains(&filter));
            if let Some(item) = item {
                self.start_placing(item);
            } else if let Some(shape) = shape {
                self.start_placing_drawing(shape);
            }
            self.edit.palette_filter.clear();
            return;
        }
        if parts
            && ui
                .button("Use a circuit file...")
                .on_hover_text("Place another circuit as a part (its ports become pins)")
                .clicked()
        {
            self.pick_subcircuit();
        }
        // While nobody can use the buttons, as the circuit runs, those out of
        // sight are only the room they take: laying all of them out is much
        // of the work of a frame. A screen reader still gets them all.
        let read = ui.ctx().accesskit_node_builder(label.id, |_| ()).is_some();
        let skip = !ui.is_enabled() && !read;
        egui::ScrollArea::vertical().show(ui, |ui| {
            for (g, (group, items)) in palette().iter().enumerate().filter(|_| parts) {
                if !items.iter().any(matches) {
                    continue;
                }
                // Collapsible; a search shows every group with a match.
                let header = egui::CollapsingHeader::new(egui::RichText::new(group.as_str()).strong())
                    .id_salt(("palette group", group))
                    .default_open(true)
                    .open(if filter.is_empty() { None } else { Some(true) });
                header.show(ui, |ui| {
                    for (i, item) in items.iter().enumerate().filter(|(_, item)| matches(item)) {
                        let width = ui.available_width();
                        if skip
                            && let Some(&size) = self.edit.palette_sizes.get(&(g, i))
                            && size.x == width
                            && !ui.is_rect_visible(Rect::from_min_size(ui.cursor().min, size))
                        {
                            ui.allocate_space(size);
                            continue;
                        }
                        let selected = self.edit.placing.as_ref() == Some(&item.kind);
                        let response = ui
                            .add_sized([width, 0.0], egui::Button::selectable(selected, item.label.as_str()))
                            .on_hover_text(item.help.as_str());
                        let size = egui::vec2(width, response.rect.height());
                        self.edit.palette_sizes.insert((g, i), size);
                        if response.clicked() {
                            if selected {
                                self.edit.placing = None;
                            } else {
                                self.start_placing(item);
                            }
                        }
                    }
                });
            }
            self.drawings_palette(ui, &filter);
        });
    }

    /// Asks for a circuit file to use as a subcircuit; the dialog answers
    /// later, in [`EditorApp::take_picked_subcircuit`].
    fn pick_subcircuit(&mut self) {
        if let Some(ctx) = self.ctx.clone() {
            #[cfg(target_arch = "wasm32")]
            super::browser_files::pick_subcircuit(ctx);
            #[cfg(not(target_arch = "wasm32"))]
            super::desktop_files::pick_subcircuit(ctx);
        }
    }

    /// Starts placing the subcircuit the user picked, once the dialog has
    /// answered.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn take_picked_subcircuit(&mut self) {
        let Some(path) = super::desktop_files::take_subcircuit() else { return };
        let base = self.doc.file().base_dir.clone();
        self.place_subcircuit(&path, base.as_deref());
    }

    /// Starts placing the subcircuit the user picked in the browser. Its
    /// file goes beside the circuit, so the circuit names it by its name
    /// alone, as it will on a disk once both are downloaded to one folder.
    #[cfg(target_arch = "wasm32")]
    pub(super) fn take_picked_subcircuit(&mut self) {
        let Some((name, bytes)) = super::browser_files::take_subcircuit() else { return };
        let base = match self.doc.file().base_dir.clone() {
            Some(dir) => dir,
            None => {
                let dir = std::path::PathBuf::from(super::browser_files::FOLDER);
                self.doc.set_base_dir(Some(dir.clone()));
                dir
            }
        };
        let path = base.join(&name);
        dls_format::files::add(&path, bytes);
        self.place_subcircuit(&path, Some(&base));
    }

    /// Starts placing `file` as a subcircuit. The path is stored relative
    /// to `base` (the circuit's folder) when the file is inside it.
    pub fn place_subcircuit(&mut self, file: &std::path::Path, base: Option<&std::path::Path>) {
        let relative = base
            .and_then(|b| file.strip_prefix(b.canonicalize().unwrap_or_else(|_| b.to_path_buf())).ok())
            .or_else(|| base.and_then(|b| file.strip_prefix(b).ok()));
        let path = relative.unwrap_or(file).to_string_lossy().replace('\\', "/");
        let mut kind = PartKind::Subcircuit {
            path,
            params: Default::default(),
            form: Default::default(),
            ports: Vec::new(),
            param_names: Vec::new(),
            has_behavioral: false,
        };
        let dir = base.unwrap_or(std::path::Path::new("."));
        match kind.resolve_ports(dir) {
            Ok(()) => {
                self.set_status(format!("Placing {}: click on the canvas", file.display()));
                self.edit.placing = Some(kind);
            }
            Err(e) => self.set_error(e),
        }
    }

    fn start_placing(&mut self, item: &PaletteEntry) {
        self.edit.placing_drawing = None;
        self.edit.placing = Some(item.kind.clone());
        self.set_status(format!(
            "Placing {}: click on the canvas (Enter places at the pointer or center, Esc cancels)",
            item.label
        ));
    }

    /// Places the part being placed with its top-left at `at`.
    fn place_at(&mut self, at: GridPos, keep_placing: bool) {
        let Some(kind) = self.edit.placing.clone() else { return };
        if !self.can_edit() {
            return;
        }
        let size = symbol_of(&new_entry(kind.clone())).size;
        let pos = GridPos::new(at.x - size.x / 2, at.y - size.y / 2);
        let name = self.doc.add_part(kind, pos);
        self.edit.selection = BTreeSet::from([name.clone()]);
        self.edit.selected_wire = None;
        self.set_status(format!("Added {name}"));
        if !keep_placing {
            self.edit.placing = None;
        }
    }

    /// Pointer interaction with the canvas.
    pub(super) fn canvas_input(&mut self, ui: &egui::Ui, response: &Response, canvas: Rect) {
        let pointer = response.hover_pos().or(response.interact_pointer_pos());
        self.edit.pointer_grid = pointer.map(|p| self.view.snap(canvas, p));
        self.edit.hovered_pin = match pointer.map(|p| self.hit_test(canvas, p)) {
            Some(Hit::Pin(pin, _)) => Some(pin),
            _ => None,
        };
        let shift = ui.input(|i| i.modifiers.shift);
        let toggle = ui.input(|i| i.modifiers.command || i.modifiers.shift);

        // Placement mode: a click places the part.
        if self.edit.placing.is_some() {
            if response.clicked()
                && let Some(p) = pointer
            {
                self.place_at(self.view.snap(canvas, p), shift);
            }
            return;
        }
        if self.edit.placing_drawing.is_some() {
            if response.clicked()
                && let Some(p) = pointer
            {
                self.place_drawing_at(self.view.snap(canvas, p), shift);
            }
            return;
        }

        if response.drag_started_by(egui::PointerButton::Primary)
            && let Some(start) = response.interact_pointer_pos()
        {
            // The press position, not where the drag threshold was crossed.
            let press = ui.input(|i| i.pointer.press_origin()).unwrap_or(start);
            self.edit.net = None;
            self.edit.drag = match self.hit_test(canvas, press) {
                Hit::Pin(pin, pos) => Drag::Wire { from: pin, from_pos: pos },
                Hit::Part(name) => {
                    if !self.edit.selection.contains(&name) {
                        if !toggle {
                            self.edit.selection.clear();
                            self.edit.drawings.clear();
                        }
                        self.edit.selection.insert(name);
                    }
                    self.edit.selected_wire = None;
                    self.doc.checkpoint();
                    Drag::Move { last: self.view.snap(canvas, press) }
                }
                Hit::Drawing(i) => {
                    if !self.edit.drawings.contains(&i) {
                        if !toggle {
                            self.edit.selection.clear();
                            self.edit.drawings.clear();
                        }
                        self.edit.drawings.insert(i);
                    }
                    self.edit.selected_wire = None;
                    self.doc.checkpoint();
                    Drag::Move { last: self.view.snap(canvas, press) }
                }
                Hit::Corner(sink, i) => {
                    let at = self.view.to_grid(canvas, press);
                    match self.start_bend(&sink, Some(i), at, self.view.snap(canvas, press)) {
                        Some(index) => Drag::Bend { sink, index },
                        None => Drag::None,
                    }
                }
                Hit::Wire(sink) => {
                    let at = self.view.to_grid(canvas, press);
                    match self.start_bend(&sink, None, at, self.view.snap(canvas, press)) {
                        Some(index) => Drag::Bend { sink, index },
                        None => Drag::None,
                    }
                }
                Hit::Nothing => {
                    if !toggle {
                        self.edit.selection.clear();
                        self.edit.drawings.clear();
                    }
                    Drag::Box { start: press }
                }
            };
        }

        if response.dragged_by(egui::PointerButton::Primary)
            && let Some(p) = response.interact_pointer_pos()
            && let Drag::Bend { sink, index } = &self.edit.drag
        {
            let (sink, index) = (sink.clone(), *index);
            let now = self.view.snap(canvas, p);
            if let Some(mut via) = self.doc.wire(&sink).and_then(|w| w.via.clone())
                && let Some(corner) = via.get_mut(index)
                && *corner != (now.x, now.y)
            {
                *corner = (now.x, now.y);
                self.doc
                    .set_wire_via(&sink, Some(via.into_iter().map(|(x, y)| GridPos::new(x, y)).collect()));
            }
        }

        if response.dragged_by(egui::PointerButton::Primary)
            && let Some(p) = response.interact_pointer_pos()
            && let Drag::Move { last } = self.edit.drag
        {
            let now = self.view.snap(canvas, p);
            let selection = self.edit.selection.clone();
            self.move_selection_by(&selection, now - last);
            self.edit.drag = Drag::Move { last: now };
        }

        if response.drag_stopped() {
            match std::mem::take(&mut self.edit.drag) {
                Drag::Wire { from, .. } => {
                    if let Some(Hit::Pin(to, _)) = pointer.map(|p| self.hit_test(canvas, p)) {
                        match self.doc.connect(&from, &to) {
                            Ok(()) => self.set_status(format!("Connected {from} to {to}")),
                            Err(e) => self.set_error(e),
                        }
                    }
                }
                Drag::Box { start } => {
                    if let Some(end) = pointer {
                        let rect = Rect::from_two_pos(start, end);
                        let (x0, y0) = self.view.to_grid(canvas, rect.min);
                        let (x1, y1) = self.view.to_grid(canvas, rect.max);
                        let touching = takes_touched(start, end);
                        let takes = |(a, b, c, d): (f32, f32, f32, f32)| {
                            if touching {
                                a <= x1 && b <= y1 && c >= x0 && d >= y0
                            } else {
                                a >= x0 && b >= y0 && c <= x1 && d <= y1
                            }
                        };
                        for (name, _) in self.doc.layout(self.panel) {
                            if self.doc.shown_box(&name, self.panel).is_some_and(takes) {
                                self.edit.selection.insert(name);
                            }
                        }
                        let inside: Vec<usize> = (self.view_drawings().iter().enumerate())
                            .filter(|(_, d)| {
                                let ((a, b), (c, e)) = d.bounds();
                                // A box drawn within a frame does not touch it.
                                let around = touching
                                    && matches!(
                                        d.shape,
                                        dls_format::Shape::Rect { filled: false, .. }
                                            | dls_format::Shape::Ellipse { filled: false, .. }
                                    )
                                    && a < x0
                                    && b < y0
                                    && c > x1
                                    && e > y1;
                                takes((a, b, c, e)) && !around
                            })
                            .map(|(i, _)| i)
                            .collect();
                        self.edit.drawings.extend(inside);
                    }
                }
                Drag::Bend { sink, .. } => self.set_status(format!("Drew the wire to {sink} by hand")),
                Drag::Move { .. } | Drag::None => {}
            }
        }

        if self.inside_double_click(response, canvas, false) {
            return;
        }
        if response.double_clicked()
            && let Some(p) = pointer
            && let Hit::Corner(sink, i) = self.hit_test(canvas, p)
        {
            // Not a click as well: the wire stays selected.
            self.remove_corner(&sink, i);
            return;
        }

        if response.clicked()
            && let Some(p) = pointer
        {
            self.edit.net = None;
            match self.hit_test(canvas, p) {
                Hit::Part(name) => {
                    self.edit.selected_wire = None;
                    if toggle {
                        if !self.edit.selection.remove(&name) {
                            self.edit.selection.insert(name);
                        }
                    } else {
                        self.edit.selection = BTreeSet::from([name]);
                        self.edit.drawings.clear();
                    }
                }
                Hit::Drawing(i) => {
                    self.edit.selected_wire = None;
                    if toggle {
                        if !self.edit.drawings.remove(&i) {
                            self.edit.drawings.insert(i);
                        }
                    } else {
                        self.edit.selection.clear();
                        self.edit.drawings = BTreeSet::from([i]);
                    }
                }
                Hit::Wire(sink) | Hit::Corner(sink, _) => {
                    self.edit.selection.clear();
                    self.edit.drawings.clear();
                    self.edit.selected_wire = Some(sink);
                }
                hit @ (Hit::Pin(..) | Hit::Nothing) => {
                    if !toggle {
                        self.edit.selection.clear();
                        self.edit.drawings.clear();
                    }
                    self.edit.selected_wire = None;
                    if let Hit::Pin(pin, _) = hit {
                        self.edit.net = self.doc.net_of(&pin).map(str::to_string);
                    }
                }
            }
        }
    }

    /// Overlays for the current interaction: wire being drawn, selection
    /// box, part being placed.
    pub(super) fn draw_overlays(&self, painter: &egui::Painter, canvas: Rect, pointer: Option<Pos2>) {
        let palette = self.theme.palette();
        let stroke = Stroke::new(2.0, palette.selection);
        match &self.edit.drag {
            Drag::Wire { from_pos, .. } => {
                if let Some(p) = pointer {
                    painter.line_segment([self.view.grid_to_screen(canvas, *from_pos), p], stroke);
                }
            }
            Drag::Box { start } => {
                if let Some(p) = pointer {
                    let r = Rect::from_two_pos(*start, p);
                    painter.rect_filled(r, 0.0, palette.selection.gamma_multiply(0.15));
                    let edge = Stroke::new(1.0, palette.selection);
                    if takes_touched(*start, p) {
                        // Dashed: open to what reaches over it.
                        let corners =
                            [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
                        painter.extend(egui::Shape::dashed_line(&corners, edge, 6.0, 4.0));
                    } else {
                        painter.rect_stroke(r, 0.0, edge, egui::StrokeKind::Middle);
                    }
                }
            }
            _ => {}
        }
        if let (Some(kind), Some(at)) = (&self.edit.placing, self.edit.pointer_grid) {
            let size = symbol_of(&new_entry(kind.clone())).size;
            let min = GridPos::new(at.x - size.x / 2, at.y - size.y / 2);
            let r = Rect::from_two_pos(
                self.view.grid_to_screen(canvas, min),
                self.view.grid_to_screen(canvas, min + size),
            );
            painter.rect(r, 2.0, palette.selection.gamma_multiply(0.2), stroke, egui::StrokeKind::Middle);
        }
        // Selection outlines.
        for name in &self.edit.selection {
            if let Some((x0, y0, x1, y1)) = self.shown().shown_box(name, self.panel) {
                let r = Rect::from_two_pos(
                    self.view.to_screen(canvas, x0, y0),
                    self.view.to_screen(canvas, x1, y1),
                )
                .expand(4.0);
                painter.rect_stroke(r, 3.0, Stroke::new(1.0, palette.selection), egui::StrokeKind::Middle);
            }
        }
        self.drawing_overlays(painter, canvas);
    }

    /// Canvas keyboard commands. Skipped while a text field has focus;
    /// `on_canvas` says that no button has it either, which Enter would
    /// press.
    pub(super) fn canvas_keys(&mut self, ctx: &egui::Context, canvas: Rect, on_canvas: bool) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        if on_canvas && self.inside_keys(ctx) {
            return;
        }
        let (esc, enter, delete, rotate, mirror, fit, next, prev, arrows, big, panel, net) = ctx.input(|i| {
            let plain = i.modifiers.is_none() || i.modifiers.shift_only();
            let d = |k| i.key_pressed(k) && plain;
            (
                i.key_pressed(Key::Escape),
                i.key_pressed(Key::Enter),
                i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace),
                d(Key::R),
                d(Key::Y),
                d(Key::F),
                d(Key::CloseBracket),
                d(Key::OpenBracket),
                GridPos::new(
                    d(Key::ArrowRight) as i32 - d(Key::ArrowLeft) as i32,
                    d(Key::ArrowDown) as i32 - d(Key::ArrowUp) as i32,
                ),
                i.modifiers.shift,
                i.modifiers.is_none() && i.key_pressed(Key::P),
                i.modifiers.is_none() && i.key_pressed(Key::N),
            )
        });
        if panel {
            self.toggle_panel();
        }
        if net && !self.panel {
            self.next_net();
        }
        if esc {
            if self.edit.placing.take().is_some() || self.edit.placing_drawing.take().is_some() {
                self.set_status("Placement cancelled");
            } else {
                self.edit.selection.clear();
                self.edit.drawings.clear();
                self.edit.selected_wire = None;
                self.edit.net = None;
            }
        }
        if enter && (self.edit.placing.is_some() || self.edit.placing_drawing.is_some()) {
            let at = self.edit.pointer_grid.unwrap_or_else(|| view_center(&self.view, canvas));
            if self.edit.placing.is_some() {
                self.place_at(at, false);
            } else {
                self.place_drawing_at(at, false);
            }
        }
        if delete {
            self.delete_selection();
        }
        if rotate {
            self.rotate_selection();
        }
        if mirror {
            self.mirror_selection();
        }
        if fit {
            self.fit_pending = true;
        }
        if next || prev {
            self.cycle_selection(next);
        }
        let selected = !self.edit.selection.is_empty() || !self.edit.drawings.is_empty();
        if arrows != GridPos::default() && selected && self.can_edit() {
            let step = if big { 5 } else { 1 };
            self.doc.checkpoint();
            let selection = self.edit.selection.clone();
            self.move_selection_by(&selection, GridPos::new(arrows.x * step, arrows.y * step));
        }
    }

    /// Moves parts, and the selected drawings, on whichever of the
    /// schematic and the panel shows.
    fn move_selection_by(&mut self, names: &BTreeSet<String>, delta: GridPos) {
        if self.panel {
            self.doc.move_panel_parts_by(names, delta);
        } else {
            self.doc.move_parts_by(names, delta);
        }
        self.doc.move_drawings_by(self.panel, &self.edit.drawings, delta);
    }

    /// Selects the next / previous part by name (keyboard navigation).
    fn cycle_selection(&mut self, forward: bool) {
        let layout = self.shown().layout(self.panel);
        let names: Vec<&String> = layout.iter().map(|(n, _)| n).collect();
        if names.is_empty() {
            return;
        }
        let current = self.edit.selection.iter().next().and_then(|s| names.iter().position(|n| *n == s));
        let next = match (current, forward) {
            (None, true) => 0,
            (None, false) => names.len() - 1,
            (Some(i), true) => (i + 1) % names.len(),
            (Some(i), false) => (i + names.len() - 1) % names.len(),
        };
        let name = names[next].clone();
        self.set_status(format!("Selected {}", self.part_summary(&name)));
        self.edit.selection = BTreeSet::from([name]);
        self.edit.drawings.clear();
        self.edit.net = None;
        self.edit.selected_wire = None;
    }

    pub(super) fn delete_selection(&mut self) {
        let nothing = self.edit.selection.is_empty()
            && self.edit.selected_wire.is_none()
            && self.edit.drawings.is_empty();
        if nothing || !self.can_edit() {
            return;
        }
        if !self.edit.drawings.is_empty() {
            let drawings = std::mem::take(&mut self.edit.drawings);
            self.doc.delete_drawings(self.panel, &drawings);
            if self.edit.selection.is_empty() {
                self.set_status(format!("Deleted {} drawing(s)", drawings.len()));
                return;
            }
        }
        if let Some(sink) = self.edit.selected_wire.take() {
            self.doc.disconnect(&sink);
            self.set_status(format!("Disconnected {sink}"));
        } else if self.panel && !self.edit.selection.is_empty() {
            // On the panel, Delete takes parts off it but keeps them.
            let selection = std::mem::take(&mut self.edit.selection);
            self.doc.set_on_panel(&selection, false);
            self.set_status(format!("Took {} part(s) off the panel", selection.len()));
        } else if !self.edit.selection.is_empty() {
            let selection = std::mem::take(&mut self.edit.selection);
            self.doc.delete_parts(&selection);
            self.set_status(format!("Deleted {} part(s)", selection.len()));
        }
    }

    pub(super) fn rotate_selection(&mut self) {
        if self.edit.selection.is_empty() || !self.can_edit() {
            return;
        }
        for name in self.edit.selection.clone() {
            self.doc.rotate(&name);
        }
    }

    /// Mirrors the selected parts, each about its own vertical axis.
    pub(super) fn mirror_selection(&mut self) {
        if self.edit.selection.is_empty() || !self.can_edit() {
            return;
        }
        for name in self.edit.selection.clone() {
            self.doc.mirror(&name);
        }
    }

    pub(super) fn undo(&mut self) {
        if self.doc.can_undo() && self.can_edit() && self.doc.undo() {
            self.edit.selection.retain(|n| self.doc.part(n).is_some());
            self.edit.selected_wire = None;
            self.keep_drawing_selection();
            self.set_status("Undone");
        }
    }

    pub(super) fn redo(&mut self) {
        if self.doc.can_redo() && self.can_edit() && self.doc.redo() {
            self.edit.selection.retain(|n| self.doc.part(n).is_some());
            self.edit.selected_wire = None;
            self.keep_drawing_selection();
            self.set_status("Redone");
        }
    }

    pub(super) fn copy(&mut self, ctx: &egui::Context) -> bool {
        if self.edit.selection.is_empty() && self.edit.drawings.is_empty() {
            return false;
        }
        let mut frag = self.shown().copy(&self.edit.selection);
        let drawings = self.view_drawings();
        frag.drawings = self.edit.drawings.iter().filter_map(|&i| drawings.get(i).cloned()).collect();
        // As text, for the editor's other windows and for other programs.
        ctx.copy_text(Document::fragment_to_text(&frag));
        self.set_status(format!("Copied {}", count(frag.parts.len(), frag.drawings.len())));
        self.edit.clipboard = Some(frag);
        true
    }

    pub(super) fn cut(&mut self, ctx: &egui::Context) {
        if self.can_edit() && self.copy(ctx) {
            let selection = std::mem::take(&mut self.edit.selection);
            self.doc.delete_parts(&selection);
            let drawings = std::mem::take(&mut self.edit.drawings);
            self.doc.delete_drawings(self.panel, &drawings);
        }
    }

    /// Pastes `text`, what the system's clipboard holds: parts copied in
    /// this window or another, or a circuit file's text. Where it holds no
    /// text, what was copied here last.
    pub(super) fn paste_text(&mut self, text: &str) {
        if !text.trim().is_empty() {
            match Document::fragment_from_text(text) {
                Ok(frag) => self.edit.clipboard = Some(frag),
                Err(e @ dls_format::LoadError::TooNew { .. }) => return self.set_error(e.to_string()),
                Err(_) => return self.set_status("Nothing pasted: the clipboard holds no parts"),
            }
        }
        self.paste();
    }

    fn paste(&mut self) {
        let Some(mut frag) = self.edit.clipboard.clone() else {
            return self.set_status("Nothing to paste");
        };
        if !self.can_edit() {
            return;
        }
        let problems = self.doc.adopt_fragment(&mut frag);
        // The copy goes where the pointer is, or in the middle of the
        // view when the pointer is off the canvas (on the Edit menu, say).
        let at = self.edit.pointer_grid.unwrap_or_else(|| view_center(&self.view, self.canvas_rect));
        let offset = match fragment_middle(&frag, self.panel) {
            Some(middle) => GridPos::new(at.x - middle.x, at.y - middle.y),
            None => GridPos::new(2, 2),
        };
        let (added, drawn) = self.doc.paste_into(&frag, offset, self.panel);
        match problems.first() {
            Some((part, why)) => self.set_error(format!("Pasted, but {part} has no pins: {why}")),
            None => self.set_status(format!("Pasted {}", count(added.len(), drawn.len()))),
        }
        self.edit.selection = added;
        self.edit.drawings = drawn;
        self.edit.selected_wire = None;
    }

    pub(super) fn select_all(&mut self) {
        self.edit.selection = self.shown().file().parts.keys().cloned().collect();
        self.edit.drawings = (0..self.view_drawings().len()).collect();
    }

    /// Clipboard and undo shortcuts. Copy / cut / paste arrive as events.
    pub(super) fn edit_shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let (undo, redo, select_all, copy, cut, paste) = ctx.input_mut(|i| {
            let redo = i.consume_shortcut(&SHORTCUT_REDO) | i.consume_shortcut(&SHORTCUT_REDO_ALT);
            let undo = i.consume_shortcut(&SHORTCUT_UNDO);
            let select_all = i.consume_shortcut(&SHORTCUT_SELECT_ALL);
            let mut copy = false;
            let mut cut = false;
            let mut paste = None;
            for e in &i.events {
                match e {
                    egui::Event::Copy => copy = true,
                    egui::Event::Cut => cut = true,
                    egui::Event::Paste(text) => paste = Some(text.clone()),
                    _ => {}
                }
            }
            (undo, redo, select_all, copy, cut, paste)
        });
        if undo {
            self.undo();
        }
        if redo {
            self.redo();
        }
        if select_all {
            self.select_all();
        }
        if copy {
            self.copy(ctx);
        }
        if cut {
            self.cut(ctx);
        }
        // What the Edit menu asked for is in the system's clipboard. Without
        // an answer in time, that holds no text.
        let asked = self.edit.paste_asked.map(|at| at.elapsed());
        if let Some(text) = paste {
            self.edit.paste_asked = None;
            self.paste_text(&text);
        } else if let Some(waited) = asked {
            if waited < PASTE_WAIT {
                ctx.request_repaint_after(PASTE_WAIT - waited);
            } else {
                self.edit.paste_asked = None;
                self.paste();
            }
        }
    }

    /// The Edit menu.
    pub(super) fn edit_menu(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let has_selection = !self.edit.selection.is_empty() || !self.edit.drawings.is_empty();
        // A running circuit cannot be edited.
        let editable = self.is_editable();
        if !editable {
            ui.weak(self.why_not_editable());
            ui.separator();
        }
        let sc = |s: &KeyboardShortcut| ctx.format_shortcut(s);
        if ui
            .add_enabled(
                editable && self.doc.can_undo(),
                egui::Button::new("Undo").shortcut_text(sc(&SHORTCUT_UNDO)),
            )
            .clicked()
        {
            self.undo();
        }
        if ui
            .add_enabled(
                editable && self.doc.can_redo(),
                egui::Button::new("Redo").shortcut_text(sc(&SHORTCUT_REDO)),
            )
            .clicked()
        {
            self.redo();
        }
        ui.separator();
        if ui
            .add_enabled(editable && has_selection, egui::Button::new("Cut").shortcut_text("Ctrl+X"))
            .clicked()
        {
            self.cut(&ctx);
        }
        if ui.add_enabled(has_selection, egui::Button::new("Copy").shortcut_text("Ctrl+C")).clicked() {
            self.copy(&ctx);
        }
        // (A page may read the browser's clipboard only on Ctrl+V.)
        let can_paste = !cfg!(target_arch = "wasm32") || self.edit.clipboard.is_some();
        if ui.add_enabled(editable && can_paste, egui::Button::new("Paste").shortcut_text("Ctrl+V")).clicked()
        {
            if cfg!(target_arch = "wasm32") {
                self.paste();
            } else {
                // It arrives as an event some frames later.
                self.edit.paste_asked = Some(Instant::now());
                ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
            }
        }
        if ui
            .add_enabled(
                editable && (has_selection || self.edit.selected_wire.is_some()),
                egui::Button::new("Delete").shortcut_text("Del"),
            )
            .clicked()
        {
            self.delete_selection();
        }
        ui.separator();
        let has_parts = !self.edit.selection.is_empty();
        if ui.add_enabled(editable && has_parts, egui::Button::new("Rotate").shortcut_text("R")).clicked() {
            self.rotate_selection();
        }
        if ui
            .add_enabled(editable && has_parts, egui::Button::new("Mirror").shortcut_text("Y"))
            .on_hover_text("Mirror each selected part left to right, its text still readable")
            .clicked()
        {
            self.mirror_selection();
        }
        ui.menu_button("Align and space", |ui| self.arrange_menu(ui));
        if ui
            .add_enabled(editable && has_parts && !self.panel, egui::Button::new("Make subcircuit..."))
            .on_hover_text(
                "Move the selected parts to a circuit file of their own, with a subcircuit in their place",
            )
            .clicked()
        {
            self.make_subcircuit();
        }
        if ui.add(egui::Button::new("Select all").shortcut_text(sc(&SHORTCUT_SELECT_ALL))).clicked() {
            self.select_all();
        }
        ui.separator();
        if ui.add(egui::Button::new("Find...").shortcut_text(sc(&super::find::SHORTCUT_FIND))).clicked() {
            self.open_find();
        }
    }
}

/// Whether a selection box dragged from `start` to `end` takes what it
/// touches, and not only what is inside.
fn takes_touched(start: Pos2, end: Pos2) -> bool {
    end.x < start.x
}

/// "2 part(s)", "1 drawing(s)", or both.
fn count(parts: usize, drawings: usize) -> String {
    match (parts, drawings) {
        (p, 0) => format!("{p} part(s)"),
        (0, d) => format!("{d} drawing(s)"),
        (p, d) => format!("{p} part(s) and {d} drawing(s)"),
    }
}

/// The grid point at the center of the visible canvas.
/// The middle of what a clipboard fragment shows in the view it is
/// pasted into, on the grid: its parts and drawings on the schematic, its
/// drawings on the front panel (which shows no pasted part). `None` if it
/// shows nothing there.
fn fragment_middle(frag: &dls_format::CircuitFile, panel: bool) -> Option<GridPos> {
    let parts = frag.parts.values().filter(|_| !panel).map(|e| {
        let (x, y) = e.pos.unwrap_or_default();
        let size = crate::symbol::symbol_of(e).size;
        ((x as f32, y as f32), ((x + size.x) as f32, (y + size.y) as f32))
    });
    let (min, max) = parts
        .chain(frag.drawings.iter().map(|d| d.bounds()))
        .reduce(|(a0, a1), (b0, b1)| ((a0.0.min(b0.0), a0.1.min(b0.1)), (a1.0.max(b1.0), a1.1.max(b1.1))))?;
    Some(GridPos::new(((min.0 + max.0) / 2.0).round() as i32, ((min.1 + max.1) / 2.0).round() as i32))
}

fn view_center(view: &View, canvas: Rect) -> GridPos {
    view.snap(canvas, canvas.center())
}
