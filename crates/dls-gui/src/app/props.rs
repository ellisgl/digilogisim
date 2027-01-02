//! The properties panel: edits the parameters of the selected part.

use std::collections::{BTreeMap, BTreeSet};

use dls_format::{ByteOrder, Form, LabelAt, MemoryInterface, NumberFormat, PartKind, PortDir, Shift};
use eframe::egui;

use super::EditorApp;
use super::keys::Setting;
use crate::model::PinRef;

/// A text property of a part.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Field {
    Name,
    Delay,
    Value,
    Initial,
    Frequency,
    Period,
    Duty,
    Phase,
    Fields,
    Contents,
    Image,
    WriteTime,
    Path,
    Label,
    PanelLabel,
    Poles,
    Seed,
}

impl Field {
    fn label(self) -> &'static str {
        match self {
            Field::Name => "Name",
            Field::Delay => "Delay",
            Field::Value => "Value",
            Field::Initial => "Initial",
            Field::Frequency => "Frequency",
            Field::Period => "Period",
            Field::Duty => "Duty",
            Field::Phase => "Phase",
            Field::Fields => "Fields",
            Field::Contents => "Contents",
            Field::Image => "Image file",
            Field::WriteTime => "Write time",
            Field::Path => "Circuit file",
            Field::Label => "Label",
            Field::PanelLabel => "Panel label",
            Field::Poles => "Poles",
            Field::Seed => "Seed",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Field::Delay => "default",
            Field::Value => "e.g. 1, 0b1010, 0xFF",
            Field::Initial => "e.g. 0",
            Field::Frequency => "e.g. 1MHz",
            Field::Period => "e.g. 1us",
            Field::Duty => "0.5",
            Field::Phase => "default",
            Field::Fields => "bit widths, low first: 4, 4",
            Field::Contents => "hex words: 1e 2f 3*0",
            Field::Image => "path, relative to the circuit",
            Field::WriteTime => "empty: read-only; e.g. 10ms",
            Field::Path => "path, relative to this circuit",
            Field::Label => "tunnels with one label connect",
            Field::Poles => "1 for SPDT, 2 for DPDT",
            Field::Seed => "a number: others for each",
            Field::Name | Field::PanelLabel => "",
        }
    }
}

/// Text being edited in the panel. Reloaded from the document whenever the
/// selected part or the document changes.
#[derive(Default)]
pub(super) struct PropsState {
    /// (part, document revision) the buffers were loaded from.
    loaded: Option<(String, u64)>,
    text: BTreeMap<Field, String>,
    /// Subcircuit parameter values by name; empty for the default.
    params: BTreeMap<String, String>,
    /// What each pin is to be connected to, being typed: `part.pin` or a
    /// net's name.
    connect: BTreeMap<String, String>,
    /// The drawing being edited, (panel, index, revision after the last
    /// change): changes in a row are one undo step.
    pub(super) drawing_edit: Option<(bool, usize, u64)>,
    /// The selected wire's net, and its name as being typed.
    net_name: Option<(String, String)>,
    /// A tunnel's new label goes to all that share the old one.
    all_tunnels: bool,
}

/// Human-readable part type.
pub(super) fn type_label(kind: &PartKind) -> &'static str {
    use PartKind::*;
    match kind {
        And { .. } => "AND gate",
        Or { .. } => "OR gate",
        Xor { .. } => "XOR gate",
        Nand { .. } => "NAND gate",
        Nor { .. } => "NOR gate",
        Xnor { .. } => "XNOR gate",
        Not { .. } => "Inverter",
        Buffer { .. } => "Buffer",
        TriState { .. } => "Tri-state buffer",
        Constant { .. } => "Constant",
        Vcc => "VCC",
        Gnd => "GND",
        Input { .. } => "Switch",
        Button { .. } => "Button",
        Throw { poles: 1, momentary: false, .. } => "SPDT switch",
        Throw { poles: 2, momentary: false, .. } => "DPDT switch",
        Throw { momentary: false, .. } => "Double-throw switch",
        Throw { poles: 1, .. } => "SPDT button",
        Throw { poles: 2, .. } => "DPDT button",
        Throw { .. } => "Double-throw button",
        Relay { .. } => "Relay",
        Clock { .. } => "Clock",
        PullUp { .. } => "Pull-up",
        PullDown { .. } => "Pull-down",
        Adder { .. } => "Adder",
        Register { .. } => "Register",
        DFlipFlop { .. } => "D flip-flop",
        TFlipFlop { .. } => "T flip-flop",
        JkFlipFlop { .. } => "JK flip-flop",
        DLatch => "D latch",
        SrLatch => "SR latch",
        Counter { .. } => "Counter",
        ShiftRegister { .. } => "Shift register",
        Random { .. } => "Random source",
        Rom { .. } => "ROM",
        Port { dir: dls_format::PortDir::In, .. } => "Input port",
        Port { dir: dls_format::PortDir::Out, .. } => "Output port",
        Subcircuit { .. } => "Subcircuit",
        Chip { .. } => "Chip",
        Tunnel { .. } => "Tunnel",
        Ram { .. } => "RAM",
        Mux { .. } => "Multiplexer",
        Decoder { .. } => "Decoder",
        Encoder { .. } => "Priority encoder",
        Comparator { .. } => "Comparator",
        Multiplier { .. } => "Multiplier",
        Divider { .. } => "Divider",
        Shifter { .. } => "Shifter",
        Alu { .. } => "ALU",
        Split { .. } => "Bus splitter",
        Merge { .. } => "Bus splitter",
        Tap { .. } => "Bus tap",
        Led => "LED",
        Probe { .. } => "Probe",
    }
}

fn interface_label(interface: MemoryInterface) -> &'static str {
    match interface {
        MemoryInterface::Basic => "Basic",
        MemoryInterface::Bus => "Bus (as chips)",
    }
}

fn byte_order_label(order: ByteOrder) -> &'static str {
    match order {
        ByteOrder::LowFirst => "Low byte first",
        ByteOrder::HighFirst => "High byte first",
    }
}

fn shift_label(shift: Shift) -> &'static str {
    match shift {
        Shift::Left => "Left",
        Shift::Right => "Right",
        Shift::Arithmetic => "Right, signed",
        Shift::RotateLeft => "Rotate left",
        Shift::RotateRight => "Rotate right",
    }
}

fn form_label(form: Form) -> &'static str {
    match form {
        Form::Gates => "Gate level",
        Form::Behavioral => "Behavioral",
    }
}

/// The parameter text fields a kind has (besides name and delay).
fn kind_fields(kind: &PartKind) -> &'static [Field] {
    match kind {
        PartKind::Constant { .. } => &[Field::Value],
        PartKind::Input { .. }
        | PartKind::Register { .. }
        | PartKind::Counter { .. }
        | PartKind::ShiftRegister { .. }
        | PartKind::DFlipFlop { .. }
        | PartKind::TFlipFlop { .. }
        | PartKind::JkFlipFlop { .. } => &[Field::Initial],
        PartKind::Split { .. } | PartKind::Merge { .. } | PartKind::Tap { .. } => &[Field::Fields],
        PartKind::Rom { interface: MemoryInterface::Bus, .. } => {
            &[Field::Contents, Field::Image, Field::WriteTime]
        }
        PartKind::Rom { .. } | PartKind::Ram { .. } => &[Field::Contents, Field::Image],
        PartKind::Subcircuit { .. } => &[Field::Path],
        PartKind::Tunnel { .. } => &[Field::Label],
        PartKind::Throw { .. } | PartKind::Relay { .. } => &[Field::Poles],
        PartKind::Random { .. } => &[Field::Seed],
        PartKind::Clock { .. } => &[Field::Frequency, Field::Period, Field::Duty, Field::Phase],
        _ => &[],
    }
}

/// Current text of a parameter field ("" when unset).
fn get_text(kind: &PartKind, field: Field) -> String {
    let opt = |o: &Option<String>| o.clone().unwrap_or_default();
    match (kind, field) {
        (PartKind::Constant { value, .. }, Field::Value) => value.clone(),
        (
            PartKind::Input { initial, .. }
            | PartKind::Register { initial, .. }
            | PartKind::Counter { initial, .. }
            | PartKind::ShiftRegister { initial, .. }
            | PartKind::DFlipFlop { initial }
            | PartKind::TFlipFlop { initial }
            | PartKind::JkFlipFlop { initial },
            Field::Initial,
        ) => opt(initial),
        (PartKind::Clock { frequency, .. }, Field::Frequency) => opt(frequency),
        (PartKind::Clock { period, .. }, Field::Period) => opt(period),
        (PartKind::Clock { duty, .. }, Field::Duty) => duty.map(|d| d.to_string()).unwrap_or_default(),
        (PartKind::Clock { phase, .. }, Field::Phase) => opt(phase),
        (
            PartKind::Split { fields } | PartKind::Merge { fields } | PartKind::Tap { fields },
            Field::Fields,
        ) => fields.iter().map(u32::to_string).collect::<Vec<_>>().join(", "),
        (PartKind::Rom { contents, .. } | PartKind::Ram { contents, .. }, Field::Contents) => opt(contents),
        (PartKind::Rom { image, .. } | PartKind::Ram { image, .. }, Field::Image) => opt(image),
        (PartKind::Rom { write_time, .. }, Field::WriteTime) => opt(write_time),
        (PartKind::Subcircuit { path, .. }, Field::Path) => path.clone(),
        (PartKind::Tunnel { label, .. }, Field::Label) => label.clone(),
        (PartKind::Throw { poles, .. } | PartKind::Relay { poles, .. }, Field::Poles) => poles.to_string(),
        (PartKind::Random { seed, .. }, Field::Seed) => seed.to_string(),
        _ => String::new(),
    }
}

/// The kind with a parameter field set from text. Setting a clock's
/// frequency clears its period and the other way round.
pub(super) fn with_text(kind: &PartKind, field: Field, text: &str) -> Result<PartKind, String> {
    let text = text.trim();
    let opt = || (!text.is_empty()).then(|| text.to_string());
    let mut kind = kind.clone();
    match (&mut kind, field) {
        (PartKind::Constant { value, .. }, Field::Value) => {
            if text.is_empty() {
                return Err("a constant needs a value".into());
            }
            *value = text.to_string();
        }
        (
            PartKind::Input { initial, .. }
            | PartKind::Register { initial, .. }
            | PartKind::Counter { initial, .. }
            | PartKind::ShiftRegister { initial, .. }
            | PartKind::DFlipFlop { initial }
            | PartKind::TFlipFlop { initial }
            | PartKind::JkFlipFlop { initial },
            Field::Initial,
        ) => *initial = opt(),
        (PartKind::Clock { frequency, period, .. }, Field::Frequency) => {
            *frequency = opt();
            if frequency.is_some() {
                *period = None;
            }
        }
        (PartKind::Clock { frequency, period, .. }, Field::Period) => {
            *period = opt();
            if period.is_some() {
                *frequency = None;
            }
        }
        (PartKind::Clock { duty, .. }, Field::Duty) => {
            *duty = if text.is_empty() {
                None
            } else {
                Some(
                    text.parse::<f64>()
                        .map_err(|_| format!("bad duty cycle {text:?}: give a fraction like 0.5"))?,
                )
            };
        }
        (PartKind::Clock { phase, .. }, Field::Phase) => *phase = opt(),
        (PartKind::Rom { contents, .. } | PartKind::Ram { contents, .. }, Field::Contents) => {
            *contents = opt()
        }
        (PartKind::Rom { image, .. } | PartKind::Ram { image, .. }, Field::Image) => *image = opt(),
        (PartKind::Rom { write_time, .. }, Field::WriteTime) => *write_time = opt(),
        (PartKind::Tunnel { label, .. }, Field::Label) => {
            if text.is_empty() {
                return Err("a tunnel needs a label".into());
            }
            *label = text.to_string();
        }
        (PartKind::Throw { poles, .. } | PartKind::Relay { poles, .. }, Field::Poles) => {
            *poles = match text.parse::<u32>() {
                Ok(n @ 1..=8) => n,
                _ => return Err(format!("bad number of poles {text:?}: give 1 to 8")),
            };
        }
        (PartKind::Random { seed, .. }, Field::Seed) => {
            *seed = text.parse().map_err(|_| format!("bad seed {text:?}: give a whole number, 0 or more"))?;
        }
        (PartKind::Subcircuit { path, .. }, Field::Path) => {
            if text.is_empty() {
                return Err("give the circuit file to use".into());
            }
            *path = text.to_string();
        }
        (
            PartKind::Split { fields } | PartKind::Merge { fields } | PartKind::Tap { fields },
            Field::Fields,
        ) => {
            *fields = text
                .split(|c: char| c == ',' || c.is_whitespace())
                .filter(|t| !t.is_empty())
                .map(|t| {
                    t.parse::<u32>().map_err(|_| format!("bad field width {t:?}: give widths like 4, 4"))
                })
                .collect::<Result<_, _>>()?;
        }
        _ => return Err(format!("{} does not apply to this part", field.label())),
    }
    Ok(kind)
}

impl EditorApp {
    /// The properties panel (right). Shows the selected part, if exactly
    /// one is selected.
    pub(super) fn properties_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("Properties");
        // A running circuit cannot be edited.
        let editable = self.is_editable();
        if !self.inside.is_empty() {
            self.inside_properties(ui);
            self.inside_button(ui);
            self.memory_button(ui);
            self.net_section(ui);
            return;
        }
        if !editable && !self.edit.selection.is_empty() {
            ui.weak("Pause the simulation (Space) to edit.");
        }
        ui.add_enabled_ui(editable, |ui| self.part_properties(ui));
        self.inside_button(ui);
        self.memory_button(ui);
        self.net_section(ui);
    }

    /// The rows for the key and the game pad button that work the button
    /// or switch `name` on the front panel.
    fn key_properties(&mut self, ui: &mut egui::Ui, name: &str) {
        let Some(panel) = &self.doc.file().panel else { return };
        let Some(part) = panel.parts.get(name) else { return };
        let (key, was) = (part.key.clone(), part.pad);

        ui.label("Key");
        ui.horizontal(|ui| {
            let setting = self.keys.setting.as_ref().is_some_and(|s| s.name == name);
            let text = match &key {
                _ if setting => "Press a key...".to_string(),
                Some(key) => key.clone(),
                None => "Set...".to_string(),
            };
            let button = ui.button(text).on_hover_text(
                "The key that works it while the circuit runs. Click, then press the key, or a \
                 button of a game pad (Esc: leave it as it is)",
            );
            if button.clicked() {
                self.set_key(ui.ctx(), Setting { name: name.to_string(), place: None, in_turn: false });
            }
            if key.is_some() && ui.button("No key").on_hover_text("Take its key away").clicked() {
                self.doc.set_panel_key(name, None);
            }
        });
        ui.end_row();

        let label = ui.label("Pad button");
        let mut pad = was;
        egui::ComboBox::from_id_salt("panel_pad")
            .selected_text(pad.map_or("None", |b| b.name()))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut pad, None, "None");
                for button in dls_format::PadButton::ALL {
                    ui.selectable_value(&mut pad, Some(button), button.name());
                }
            })
            .response
            .labelled_by(label.id)
            .on_hover_text("The game pad button that works it while the circuit runs");
        ui.end_row();
        if pad != was {
            self.doc.set_panel_pad(name, pad);
        }
        self.show_keys_property(ui);
    }

    /// The rows for the keys that work the switches or keys `places` of
    /// `name` on the front panel.
    fn keys_properties(&mut self, ui: &mut egui::Ui, name: &str, places: &[(u32, String)]) {
        let Some(part) = self.doc.file().panel.as_ref().and_then(|p| p.parts.get(name)) else { return };
        let keys = part.keys.clone();
        let setting = |place, in_turn| Setting { name: name.to_string(), place: Some(place), in_turn };

        let label = ui.label("All keys");
        ui.horizontal(|ui| {
            let button = ui.button("Set in turn...").labelled_by(label.id).on_hover_text(
                "Click, then press the key for each, from the left and the top (Esc: leave the rest as they are)",
            );
            if button.clicked() {
                self.set_key(ui.ctx(), setting(places[0].0, true));
            }
            if !keys.is_empty() && ui.button("No keys").on_hover_text("Take all its keys away").clicked() {
                self.doc.clear_panel_keys(name);
            }
        });
        ui.end_row();
        for (place, what) in places {
            let label = ui.label(format!("Key for {what}"));
            ui.horizontal(|ui| {
                let key = keys.get(place);
                let waits = self.keys.setting.as_ref().is_some_and(|s| s.name == name && s.place == Some(*place));
                let text = match key {
                    _ if waits => "Press a key...",
                    Some(key) => key,
                    None => "Set...",
                };
                let button = ui.button(text).labelled_by(label.id).on_hover_text(
                    "The key that works it while the circuit runs. Click, then press the key (Esc: leave it as \
                     it is)",
                );
                if waits {
                    button.scroll_to_me(None);
                }
                if button.clicked() {
                    self.set_key(ui.ctx(), setting(*place, false));
                }
                if key.is_some() && ui.button("No key").on_hover_text("Take its key away").clicked() {
                    self.doc.set_panel_key_at(name, *place, None);
                }
            });
            ui.end_row();
        }
        self.show_keys_property(ui);
    }

    /// The row to show the keys of all parts on the front panel.
    fn show_keys_property(&mut self, ui: &mut egui::Ui) {
        let label = ui.label("Keys");
        let mut show = self.doc.file().panel.as_ref().is_some_and(|p| p.show_keys);
        let changed = ui
            .checkbox(&mut show, "Shown on the panel")
            .labelled_by(label.id)
            .on_hover_text(
                "Show the key of every button and switch beside its label, and those of a keypad on its keys",
            )
            .changed();
        ui.end_row();
        if changed {
            self.doc.set_show_keys(show);
        }
    }

    /// The selected wire's properties: how it is drawn.
    fn wire_properties(&mut self, ui: &mut egui::Ui, sink: &crate::model::PinRef) {
        use dls_format::Corners;
        let net = self.doc.net_of(sink).unwrap_or("").to_string();
        ui.label(format!("Wire to {sink}"));
        if self.props.net_name.as_ref().is_none_or(|(n, _)| *n != net) {
            self.props.net_name = Some((net.clone(), net.clone()));
        }
        let mut renamed = None;
        ui.horizontal(|ui| {
            let label = ui.label("Net name");
            let Some((_, text)) = self.props.net_name.as_mut() else { return };
            let field = ui
                .add(egui::TextEdit::singleline(text).desired_width(120.0))
                .labelled_by(label.id)
                .on_hover_text("The name of the net this wire is part of");
            if field.lost_focus() && text.trim() != net {
                renamed = Some(text.trim().to_string());
            }
        });
        if let Some(new) = renamed {
            match self.doc.rename_net(&net, &new) {
                Ok(()) => {
                    self.session.waves.rename(&net, &new);
                    for bp in self.session.breakpoints.iter_mut().filter(|b| b.net.trim() == net) {
                        bp.net = new.clone();
                    }
                }
                Err(e) => {
                    self.set_error(format!("{net}: {e}"));
                    self.props.net_name = None;
                }
            }
        }
        let wire = self.doc.wire(sink).cloned().unwrap_or_default();
        let mut corners = wire.corners;
        ui.horizontal(|ui| {
            let label = ui.label("Corners");
            egui::ComboBox::from_id_salt("wire_corners")
                .selected_text(match corners {
                    Corners::Square => "Square",
                    Corners::Bevel => "45 degrees",
                    Corners::Round => "Round",
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut corners, Corners::Square, "Square");
                    ui.selectable_value(&mut corners, Corners::Bevel, "45 degrees");
                    ui.selectable_value(&mut corners, Corners::Round, "Round");
                })
                .response
                .labelled_by(label.id);
        });
        if corners != wire.corners {
            self.doc.set_wire_corners(sink, corners);
        }
        if wire.via.is_some() {
            ui.weak("Drawn by hand.");
            if ui.button("Route automatically").on_hover_text("Forget the corners drawn by hand").clicked() {
                self.doc.checkpoint();
                self.doc.set_wire_via(sink, None);
            }
        } else {
            ui.weak("Routed automatically.");
        }
        ui.weak("Drag the wire to bend it, or a corner to move it; double-click a corner to take it out.");
    }

    /// The selected part's properties.
    fn part_properties(&mut self, ui: &mut egui::Ui) {
        let name = match self.edit.selection.len() {
            1 => self.edit.selection.iter().next().cloned().unwrap(),
            0 => {
                match (self.edit.selected_wire.clone(), self.edit.drawings.len()) {
                    (Some(sink), _) => self.wire_properties(ui, &sink),
                    (None, 1) => {
                        let i = *self.edit.drawings.first().unwrap();
                        self.drawing_properties(ui, i);
                    }
                    (None, 0) => {
                        ui.weak("Select a part to edit it.");
                    }
                    (None, n) => {
                        ui.weak(format!("{n} drawings selected."));
                        ui.menu_button("Align and space", |ui| self.arrange_menu(ui));
                    }
                }
                return;
            }
            n => {
                ui.weak(format!("{n} parts selected."));
                ui.menu_button("Align and space", |ui| self.arrange_menu(ui));
                let selection = self.edit.selection.clone();
                let all_on = selection.iter().all(|n| self.doc.on_panel(n));
                let label = if all_on { "Take off the front panel" } else { "Put on the front panel" };
                if ui.button(label).clicked() {
                    self.doc.set_on_panel(&selection, !all_on);
                }
                if !self.panel && ui.button("Make subcircuit...").clicked() {
                    self.make_subcircuit();
                }
                if ui.button("Truth table...").clicked() {
                    self.show_truth_table(true);
                }
                return;
            }
        };
        let Some(entry) = self.doc.part(&name).cloned() else { return };

        // Reload the text buffers when the part or document changed.
        let key = (name.clone(), self.doc.revision());
        if self.props.loaded.as_ref() != Some(&key) {
            let mut text = BTreeMap::new();
            text.insert(Field::Name, name.clone());
            text.insert(Field::Delay, entry.delay.clone().unwrap_or_default());
            for &f in kind_fields(&entry.kind) {
                text.insert(f, get_text(&entry.kind, f));
            }
            let params = match &entry.kind {
                PartKind::Subcircuit { params, param_names, .. } => param_names
                    .iter()
                    .map(|p| (p.clone(), params.get(p).cloned().unwrap_or_default()))
                    .collect(),
                PartKind::Chip { name, params } => dls_format::library::chip(name)
                    .map(|chip| {
                        chip.params
                            .iter()
                            .map(|p| (p.name.to_string(), params.get(p.name).cloned().unwrap_or_default()))
                            .collect()
                    })
                    .unwrap_or_default(),
                _ => BTreeMap::new(),
            };
            self.props = PropsState {
                loaded: Some(key),
                text,
                params,
                connect: BTreeMap::new(),
                all_tunnels: self.props.all_tunnels,
                ..Default::default()
            };
        }

        ui.label(format!("Type: {}", type_label(&entry.kind)));
        if let Some(level) = match entry.kind {
            PartKind::Vcc => Some(1),
            PartKind::Gnd => Some(0),
            _ => None,
        } {
            ui.weak(format!("Always {level}. It has no settings."));
            return;
        }
        let chip = match &entry.kind {
            PartKind::Chip { name, .. } => dls_format::library::chip(name),
            _ => None,
        };
        if let Some(chip) = chip {
            ui.label(chip.description);
            if WINDOWED.contains(&chip.name)
                && ui.button("Show window").on_hover_text("Open this part's window again").clicked()
            {
                self.show_screen(&name);
                self.show_terminal(&name);
                self.show_deck(&name);
                self.show_midi_of(&name);
                self.show_control(&name);
            }
        }
        ui.add_space(4.0);
        let mut commit: Option<Field> = None;
        let mut commit_params = false;
        egui::Grid::new("props").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
            let mut fields = vec![Field::Name];
            fields.extend_from_slice(kind_fields(&entry.kind));
            fields.push(Field::Delay);
            for f in fields {
                let label = ui.label(f.label());
                let buffer = self.props.text.entry(f).or_default();
                let response = ui
                    .add(egui::TextEdit::singleline(buffer).hint_text(f.hint()).desired_width(120.0))
                    .labelled_by(label.id);
                let response = if f == Field::Delay && matches!(entry.kind, PartKind::Relay { .. }) {
                    response.on_hover_text(
                        "How long the contacts take to move, e.g. 5ms, or to pull in and to let go as 5ms/3ms",
                    )
                } else if f == Field::Delay {
                    response.on_hover_text("Propagation delay, e.g. 10ns, or rise/fall as 8ns/12ns")
                } else {
                    response
                };
                if response.lost_focus() {
                    commit = Some(f);
                }
                ui.end_row();
                if let (Field::Label, PartKind::Tunnel { label, .. }) = (f, &entry.kind) {
                    let same = self.doc.tunnels(label);
                    if same > 1 {
                        ui.label("");
                        ui.checkbox(&mut self.props.all_tunnels, format!("Rename all {same}")).on_hover_text(
                            format!(
                                "A new label goes to all {same} tunnels named {label}, so they stay \
                                 connected. Without it, only this one leaves them"
                            ),
                        );
                        ui.end_row();
                    }
                }
            }
            for (param, value) in &mut self.props.params {
                let label = ui.label(param.as_str());
                let info = chip.and_then(|c| c.params.iter().find(|p| p.name == param));
                let (hint, help) = match info {
                    Some(p) => (p.default, p.description),
                    None => ("default", "A parameter of the subcircuit; leave empty for its own value"),
                };
                if let Some(info) = info.filter(|p| !p.choices.is_empty()) {
                    // A fixed set of values: a drop-down, with the default
                    // first.
                    let shown = |v: &str| {
                        if v.is_empty() {
                            if info.default.is_empty() {
                                "default".to_string()
                            } else {
                                format!("{} (default)", info.default)
                            }
                        } else {
                            v.to_string()
                        }
                    };
                    let before = value.clone();
                    egui::ComboBox::from_id_salt(("param", param.as_str()))
                        .selected_text(shown(value))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(value, String::new(), shown(""));
                            for &choice in info.choices.iter().filter(|&&c| c != info.default) {
                                ui.selectable_value(value, choice.to_string(), choice);
                            }
                        })
                        .response
                        .labelled_by(label.id)
                        .on_hover_text(help);
                    if *value != before {
                        commit_params = true;
                    }
                    ui.end_row();
                    continue;
                }
                let response = ui
                    .add(egui::TextEdit::singleline(value).hint_text(hint).desired_width(120.0))
                    .labelled_by(label.id)
                    .on_hover_text(help);
                if response.lost_focus() {
                    commit_params = true;
                }
                ui.end_row();
            }

            let mut kind = entry.kind.clone();
            // A double-throw switch or a relay switches one bit a pole, as
            // a real one; files may still give a width.
            let contacts = matches!(kind, PartKind::Throw { .. } | PartKind::Relay { .. });
            let width = if contacts { None } else { kind.width_mut() };
            if let Some(width) = width {
                let label = ui.label("Width");
                let r = ui.add(egui::DragValue::new(width).range(1..=4096).speed(0.1)).labelled_by(label.id);
                ui.end_row();
                if r.changed() {
                    self.apply_kind(&name, kind.clone());
                }
            }
            let mut kind = entry.kind.clone();
            if let Some(addr) = kind.addr_width_mut() {
                let label = ui.label("Address bits");
                let r = ui
                    .add(egui::DragValue::new(addr).range(1..=dls_format::MAX_ADDR_WIDTH).speed(0.05))
                    .labelled_by(label.id);
                ui.end_row();
                if r.changed() {
                    self.apply_kind(&name, kind);
                }
            }
            let mut kind = entry.kind.clone();
            if let Some(select) = kind.select_mut() {
                let label = ui.label("Select bits");
                let r = ui.add(egui::DragValue::new(select).range(1..=8).speed(0.05)).labelled_by(label.id);
                ui.end_row();
                if r.changed() {
                    self.apply_kind(&name, kind);
                }
            }
            let mut kind = entry.kind.clone();
            if let Some(length) = kind.length_mut() {
                let label = ui.label("Stages");
                let r = ui.add(egui::DragValue::new(length).range(1..=4096).speed(0.1)).labelled_by(label.id);
                ui.end_row();
                if r.changed() {
                    self.apply_kind(&name, kind);
                }
            }
            let mut kind = entry.kind.clone();
            if let Some(inputs) = kind.inputs_mut() {
                let label = ui.label("Inputs");
                let r = ui.add(egui::DragValue::new(inputs).range(2..=32).speed(0.1)).labelled_by(label.id);
                ui.end_row();
                if r.changed() {
                    self.apply_kind(&name, kind);
                }
            }

            let mut kind = entry.kind.clone();
            if let Some(signed) = kind.signed_mut() {
                let label = ui.label("Numbers");
                let before = *signed;
                ui.horizontal(|ui| {
                    ui.selectable_value(signed, false, "Unsigned");
                    ui.selectable_value(signed, true, "Signed");
                })
                .response
                .labelled_by(label.id)
                .on_hover_text("Signed: two's complement, the highest bit is the sign");
                ui.end_row();
                if *signed != before {
                    self.apply_kind(&name, kind);
                }
            }

            if let PartKind::Button { active_low } = entry.kind {
                let label = ui.label("Default value");
                let mut low = active_low;
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut low, false, "0");
                    ui.selectable_value(&mut low, true, "1");
                })
                .response
                .labelled_by(label.id)
                .on_hover_text("What the button gives while it is not pressed; pressed, it gives the other");
                ui.end_row();
                if low != active_low {
                    self.apply_kind(&name, PartKind::Button { active_low: low });
                }
            }

            if let PartKind::Throw { to_b, momentary, .. } = entry.kind {
                let label = ui.label("Default value");
                let mut b = to_b;
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut b, false, "0: a");
                    ui.selectable_value(&mut b, true, "1: b");
                })
                .response
                .labelled_by(label.id)
                .on_hover_text(if momentary {
                    "Where the common pin rests; pressed, it is thrown to the other"
                } else {
                    "Where the common pin is thrown at the start"
                });
                ui.end_row();
                if b != to_b {
                    let mut kind = entry.kind.clone();
                    if let PartKind::Throw { to_b, .. } = &mut kind {
                        *to_b = b;
                    }
                    self.apply_kind(&name, kind);
                }
            }

            if let PartKind::Subcircuit { form, has_behavioral: true, .. } = &entry.kind {
                let label = ui.label("Form");
                let mut chosen = *form;
                egui::ComboBox::from_id_salt("subcircuit_form")
                    .selected_text(form_label(chosen))
                    .show_ui(ui, |ui| {
                        for f in [Form::Gates, Form::Behavioral] {
                            ui.selectable_value(&mut chosen, f, form_label(f));
                        }
                    })
                    .response
                    .labelled_by(label.id)
                    .on_hover_text("Simulate this instance with its gates, or as its faster behavioral part");
                ui.end_row();
                if chosen != *form {
                    let mut kind = entry.kind.clone();
                    if let PartKind::Subcircuit { form, .. } = &mut kind {
                        *form = chosen;
                    }
                    self.apply_kind(&name, kind);
                }
            }

            let mut kind = entry.kind.clone();
            if let PartKind::Shifter { shift, .. } = &mut kind {
                let label = ui.label("Shift");
                let before = *shift;
                egui::ComboBox::from_id_salt("shift")
                    .selected_text(shift_label(before))
                    .show_ui(ui, |ui| {
                        use Shift::*;
                        for s in [Left, Right, Arithmetic, RotateLeft, RotateRight] {
                            ui.selectable_value(shift, s, shift_label(s));
                        }
                    })
                    .response
                    .labelled_by(label.id)
                    .on_hover_text(
                        "Left and right: zeros come in. Right, signed: copies of the highest bit, the \
                         sign, come in. Rotate: the bits that go out come in at the other end",
                    );
                ui.end_row();
                if *shift != before {
                    self.apply_kind(&name, kind);
                }
            }

            // (One bit is 0 or 1 in any of them.)
            let mut kind = entry.kind.clone();
            if let PartKind::Probe { width: 2.., format } = &mut kind {
                let label = ui.label("Number format");
                let before = *format;
                egui::ComboBox::from_id_salt("probe_format")
                    .selected_text(before.name())
                    .show_ui(ui, |ui| {
                        for f in NumberFormat::ALL {
                            ui.selectable_value(format, f, f.name());
                        }
                    })
                    .response
                    .labelled_by(label.id)
                    .on_hover_text("Automatic: binary up to 4 bits, hexadecimal above");
                ui.end_row();
                if *format != before {
                    self.apply_kind(&name, kind);
                }
            }

            // (Of one byte a word, there is nothing to order.)
            let mut kind = entry.kind.clone();
            if let PartKind::Rom { data_width: 9.., byte_order, .. }
            | PartKind::Ram { data_width: 9.., byte_order, .. } = &mut kind
            {
                let label = ui.label("Byte order");
                let before = *byte_order;
                egui::ComboBox::from_id_salt("memory_byte_order")
                    .selected_text(byte_order_label(before))
                    .show_ui(ui, |ui| {
                        for o in [ByteOrder::LowFirst, ByteOrder::HighFirst] {
                            ui.selectable_value(byte_order, o, byte_order_label(o));
                        }
                    })
                    .response
                    .labelled_by(label.id)
                    .on_hover_text(
                        "Which byte of a word comes first in an image file of bytes (.bin or Intel HEX)",
                    );
                ui.end_row();
                if *byte_order != before {
                    self.apply_kind(&name, kind);
                }
            }

            if let PartKind::Rom { interface, .. } | PartKind::Ram { interface, .. } = &entry.kind {
                let label = ui.label("Interface");
                let mut chosen = *interface;
                egui::ComboBox::from_id_salt("memory_interface")
                    .selected_text(interface_label(chosen))
                    .show_ui(ui, |ui| {
                        for i in [MemoryInterface::Basic, MemoryInterface::Bus] {
                            ui.selectable_value(&mut chosen, i, interface_label(i));
                        }
                    })
                    .response
                    .labelled_by(label.id)
                    .on_hover_text(
                        "Basic: separate pins, active high. Bus: as memory chips have, a shared data bus d \
                         and active-low ce_n, oe_n and we_n",
                    );
                ui.end_row();
                if chosen != *interface {
                    let mut kind = entry.kind.clone();
                    match &mut kind {
                        PartKind::Rom { interface, write_time, .. } => {
                            *interface = chosen;
                            if chosen == MemoryInterface::Basic {
                                *write_time = None;
                            }
                        }
                        PartKind::Ram { interface, .. } => *interface = chosen,
                        _ => {}
                    }
                    self.apply_kind(&name, kind);
                }
            }

            let memory = match &entry.kind {
                PartKind::Rom { .. } | PartKind::Ram { .. } => true,
                _ => chip.is_some_and(|c| c.params.iter().any(|p| p.name == "image")),
            };
            // What it is depends on its parameters: a ROM with a write
            // time can be written.
            let memory = memory.then(|| entry.kind.instantiate_in(None).ok()).flatten();
            if let Some(memory) = memory.as_ref().and_then(|m| m.as_any()) {
                let (mut saved, mut protected) = (entry.saved, entry.write_protected);
                if dls_format::storage::is_memory(memory) {
                    let label = ui.label("When off");
                    ui.checkbox(&mut saved, "Keep contents").labelled_by(label.id).on_hover_text(
                        "What is written to it goes to a save file beside the circuit, and it starts with \
                     that the next time. Its image is never changed. Simulation > Forget kept memory \
                     goes back to it",
                    );
                    ui.end_row();
                }
                if dls_format::storage::write_protected(memory).is_some() {
                    let label = ui.label("Writing");
                    ui.checkbox(&mut protected, "Write-protected")
                        .labelled_by(label.id)
                        .on_hover_text("The circuit can read it but not write to it");
                    ui.end_row();
                }
                self.doc.set_memory_options(&name, saved, protected);
            }

            if chip.is_some_and(|c| c.dip.is_some()) {
                let label = ui.label("Look");
                let mut package = entry.package;
                let changed = ui
                    .checkbox(&mut package, "Package")
                    .labelled_by(label.id)
                    .on_hover_text("Draw the chip as its package, pins in datasheet order, or as a block")
                    .changed();
                ui.end_row();
                if changed {
                    self.doc.set_package(&name, package);
                }
            }

            if matches!(
                entry.kind,
                PartKind::Input { .. }
                    | PartKind::Port { dir: PortDir::In, .. }
                    | PartKind::Button { .. }
                    | PartKind::Throw { .. }
            ) {
                let label = ui.label("Style");
                let mut style = entry.style;
                egui::ComboBox::from_id_salt("switch style")
                    .selected_text(style.map_or("Plain", |s| s.name()))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut style, None, "Plain");
                        for s in dls_format::SwitchStyle::ALL {
                            ui.selectable_value(&mut style, Some(s), s.name());
                        }
                    })
                    .response
                    .labelled_by(label.id)
                    .on_hover_text("How the switch looks; a multi-bit switch shows one per bit");
                ui.end_row();
                if style != entry.style {
                    self.doc.set_style(&name, style, entry.color.clone());
                }
                if let Some(s) = style {
                    let label = ui.label("Color");
                    let mut color = entry.color.clone();
                    egui::ComboBox::from_id_salt("switch color")
                        .selected_text(color.as_deref().unwrap_or("Default"))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut color, None, "Default");
                            for &c in SWITCH_COLORS {
                                ui.selectable_value(&mut color, Some(c.to_string()), c);
                            }
                            if s == dls_format::SwitchStyle::Paddle {
                                for &c in PANEL_GROUPS {
                                    ui.selectable_value(&mut color, Some(c.to_string()), c);
                                }
                            }
                        })
                        .response
                        .labelled_by(label.id)
                        .on_hover_text(
                            "The switch color. In the file, any name or #rrggbb; several, comma-separated, \
                             color groups of three bits",
                        );
                    ui.end_row();
                    if color != entry.color {
                        self.doc.set_style(&name, style, color);
                    }
                    if crate::symbol::SwitchRow::of(&entry).is_some_and(|r| r.bits > 1) {
                        let label = ui.label("Spacing");
                        let mut gap = entry.spacing.unwrap_or(0.0);
                        let changed = ui
                            .add(egui::DragValue::new(&mut gap).speed(0.1).range(0.0..=20.0))
                            .labelled_by(label.id)
                            .on_hover_text("Grid squares of room between the switches")
                            .changed();
                        ui.end_row();
                        let label = ui.label("Group");
                        let mut group = entry.group.unwrap_or(1);
                        let changed = ui
                            .add(egui::DragValue::new(&mut group).speed(0.1).range(1..=64))
                            .labelled_by(label.id)
                            .on_hover_text(
                                "Leave that room only after every this many switches, counted from \
                                 the right: 3 for the groups of an octal panel",
                            )
                            .changed()
                            || changed;
                        ui.end_row();
                        if changed {
                            let gap = (gap > 0.0).then_some(gap);
                            self.doc.set_switch_spacing(&name, gap, (group > 1).then_some(group));
                        }
                    }
                }
            }

            if crate::symbol::splitter(&entry).is_some() {
                let label = ui.label("Look");
                let mut fan = entry.fan;
                egui::ComboBox::from_id_salt("splitter look")
                    .selected_text(fan.map_or("Box", |f| f.name()))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut fan, None, "Box");
                        for f in dls_format::FanStyle::ALL {
                            ui.selectable_value(&mut fan, Some(f), f.name());
                        }
                    })
                    .response
                    .labelled_by(label.id)
                    .on_hover_text("A box, or a fan of wires with the bus at the top, bottom or middle");
                ui.end_row();
                let label = ui.label("Bit order");
                let mut msb_first = entry.msb_first;
                egui::ComboBox::from_id_salt("splitter order")
                    .selected_text(if msb_first { "High bits first" } else { "Low bits first" })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut msb_first, false, "Low bits first");
                        ui.selectable_value(&mut msb_first, true, "High bits first");
                    })
                    .response
                    .labelled_by(label.id)
                    .on_hover_text("Which field comes first, at the top");
                ui.end_row();
                if fan != entry.fan || msb_first != entry.msb_first {
                    self.doc.set_fan(&name, fan, msb_first);
                }
            }

            if matches!(entry.kind, PartKind::Led) {
                let label = ui.label("Color");
                let mut color = entry.color.clone();
                egui::ComboBox::from_id_salt("led color")
                    .selected_text(color.as_deref().unwrap_or("Default"))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut color, None, "Default");
                        for &c in LED_COLORS {
                            ui.selectable_value(&mut color, Some(c.to_string()), c);
                        }
                    })
                    .response
                    .labelled_by(label.id)
                    .on_hover_text("The color of the lit LED. In the file, any name or #rrggbb");
                ui.end_row();
                if color != entry.color {
                    self.doc.set_style(&name, entry.style, color);
                }
                let label = ui.label("Size");
                let mut size = entry.size.clone();
                egui::ComboBox::from_id_salt("led size")
                    .selected_text(size.as_deref().unwrap_or("medium"))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut size, Some("small".to_string()), "small");
                        ui.selectable_value(&mut size, None, "medium");
                        ui.selectable_value(&mut size, Some("large".to_string()), "large");
                    })
                    .response
                    .labelled_by(label.id)
                    .on_hover_text(
                        "How big the LED is drawn. In the file, also a number of grid squares across",
                    );
                ui.end_row();
                if size != entry.size {
                    self.doc.set_size(&name, size);
                }
            }

            let label = ui.label("Name label");
            let mut place = entry.label;
            let default = dls_format::LabelPlace::default_for(&entry.kind);
            egui::ComboBox::from_id_salt("label place")
                .selected_text(place.unwrap_or(default).name())
                .show_ui(ui, |ui| {
                    for p in dls_format::LabelPlace::ALL {
                        let value = if p == default { None } else { Some(p) };
                        ui.selectable_value(&mut place, value, p.name());
                    }
                })
                .response
                .labelled_by(label.id)
                .on_hover_text("Where the part's name is written on the schematic");
            ui.end_row();
            if place != entry.label {
                self.doc.set_label(&name, place);
            }

            ui.label("Rotation");
            ui.horizontal(|ui| {
                ui.label(format!("{} deg", entry.rotation));
                if ui.button("Rotate").on_hover_text("Rotate 90 degrees clockwise (R)").clicked() {
                    self.doc.rotate(&name);
                }
            });
            ui.end_row();

            let label = ui.label("Mirror");
            let mut mirror = entry.mirror;
            let changed = ui
                .checkbox(&mut mirror, "Mirrored")
                .labelled_by(label.id)
                .on_hover_text("Mirrored left to right, about its own vertical axis (Y)")
                .changed();
            ui.end_row();
            if changed {
                self.doc.mirror(&name);
            }

            let label = ui.label("Panel");
            let mut on = self.doc.on_panel(&name);
            let changed = ui
                .checkbox(&mut on, "On the front panel")
                .labelled_by(label.id)
                .on_hover_text("Show the part on the front panel (View > Show front panel, P)")
                .changed();
            ui.end_row();
            if changed {
                self.doc.set_on_panel(&BTreeSet::from([name.clone()]), on);
            }
            if on {
                let label = ui.label("Panel label");
                let current = self.doc.file().panel.as_ref().and_then(|p| p.parts.get(&name)?.label.clone());
                let text = self
                    .props
                    .text
                    .entry(Field::PanelLabel)
                    .or_insert_with(|| current.unwrap_or(name.clone()));
                let response = ui
                    .text_edit_singleline(text)
                    .labelled_by(label.id)
                    .on_hover_text("The text under the part on the panel; clear it for none");
                ui.end_row();
                if response.lost_focus() {
                    let text = text.trim().to_string();
                    let label = (text != name).then_some(text);
                    self.doc.set_panel_label(&name, label);
                }
                let side = ui.label("Label at");
                let was = self
                    .doc
                    .file()
                    .panel
                    .as_ref()
                    .and_then(|p| p.parts.get(&name))
                    .map_or_else(LabelAt::default, |p| p.label_at);
                let mut at = was;
                egui::ComboBox::from_id_salt("panel_label_at")
                    .selected_text(match at {
                        LabelAt::Below => "Below",
                        LabelAt::Above => "Above",
                        LabelAt::Left => "Left",
                        LabelAt::Right => "Right",
                    })
                    .show_ui(ui, |ui| {
                        for (v, text) in [
                            (LabelAt::Below, "Below"),
                            (LabelAt::Above, "Above"),
                            (LabelAt::Left, "Left"),
                            (LabelAt::Right, "Right"),
                        ] {
                            ui.selectable_value(&mut at, v, text);
                        }
                    })
                    .response
                    .labelled_by(side.id)
                    .on_hover_text("Which side of the part its label is on");
                ui.end_row();
                if at != was {
                    self.doc.set_panel_label_at(&name, at);
                }
                let places = crate::bindings::places(&entry);
                if !places.is_empty() {
                    self.keys_properties(ui, &name, &places);
                } else if crate::bindings::bindable(&entry) {
                    self.key_properties(ui, &name);
                }
            }
        });

        if let Some(field) = commit {
            self.commit_field(&name, field);
        }
        if commit_params {
            let params: BTreeMap<String, String> = self
                .props
                .params
                .iter()
                .filter(|(_, v)| !v.trim().is_empty())
                .map(|(k, v)| (k.clone(), v.trim().to_string()))
                .collect();
            let kind = match &entry.kind {
                PartKind::Subcircuit { path, form, .. } => PartKind::Subcircuit {
                    path: path.clone(),
                    params,
                    form: *form,
                    ports: Vec::new(),
                    param_names: Vec::new(),
                    has_behavioral: false,
                },
                PartKind::Chip { name, .. } => PartKind::Chip { name: name.clone(), params },
                other => other.clone(),
            };
            if let Err(e) = self.doc.set_kind(&name, kind) {
                self.set_error(format!("{name}: {e}"));
                self.props.loaded = None;
            }
        }

        if let PartKind::Subcircuit { path, .. } = &entry.kind {
            ui.add_space(4.0);
            if ui.button("Open subcircuit").on_hover_text("Edit the circuit this part uses").clicked() {
                let dir = self.doc.file().base_dir.clone().unwrap_or_else(|| ".".into());
                self.request(super::Pending::Open(Some(dir.join(path))));
            }
        }

        ui.add_space(8.0);
        ui.separator();
        ui.strong("Pins");
        ui.weak("Type part.pin or a net's name to connect a pin, then Enter.");
        let Some(placed) = self.doc.placed(&name) else { return };
        let mut connect = None;
        let mut disconnect = None;
        egui::Grid::new("pins").num_columns(2).show(ui, |ui| {
            for pin in &placed.symbol.pins {
                let net = entry.pins.get(&pin.name);
                let label =
                    ui.label(format!("{} [{}]: {}", pin.name, pin.width, net.map_or("-", |n| n.as_str())));
                ui.horizontal(|ui| {
                    let text = self.props.connect.entry(pin.name.clone()).or_default();
                    let field = ui
                        .add(egui::TextEdit::singleline(text).hint_text("part.pin").desired_width(90.0))
                        .labelled_by(label.id)
                        .on_hover_text(format!("Connect {} to a pin or a net", pin.name));
                    if field.lost_focus()
                        && ui.input(|i| i.key_pressed(egui::Key::Enter))
                        && !text.trim().is_empty()
                    {
                        connect = Some((pin.name.clone(), text.trim().to_string()));
                    }
                    if net.is_some()
                        && ui
                            .button("Disconnect")
                            .on_hover_text(format!("Take {} off its net", pin.name))
                            .clicked()
                    {
                        disconnect = Some(pin.name.clone());
                    }
                });
                ui.end_row();
            }
        });
        if let Some((pin, target)) = connect {
            self.connect_by_name(&PinRef::new(&name, &pin), &target);
        }
        if let Some(pin) = disconnect {
            let pin = PinRef::new(&name, pin);
            self.doc.disconnect(&pin);
            self.set_status(format!("Disconnected {pin}"));
        }
    }

    /// Connects `pin` to `target`: a pin as `part.pin`, or a net by name.
    fn connect_by_name(&mut self, pin: &PinRef, target: &str) {
        let other = match PinRef::parse(target) {
            Some(p) if self.doc.pin_width(&p).is_some() => Some(p),
            _ => self.doc.pins_on(target).into_iter().find(|p| p != pin),
        };
        let Some(other) = other else {
            self.set_error(format!("No pin or net named {target:?}"));
            return;
        };
        match self.doc.connect(pin, &other) {
            Ok(()) => {
                self.props.connect.remove(&pin.pin);
                let net = self.doc.net_of(pin).unwrap_or("").to_string();
                self.set_status(format!("Connected {pin} to {target}, on net {net}"));
            }
            Err(e) => self.set_error(e),
        }
    }

    fn apply_kind(&mut self, name: &str, kind: PartKind) {
        match self.doc.set_kind(name, kind) {
            Ok(()) => {}
            Err(e) => self.set_error(format!("{name}: {e}")),
        }
    }

    /// Gives a tunnel a new label, or all that share its label.
    fn rename_tunnel(&mut self, name: &str, new: &str) -> Result<(), String> {
        let Some(PartKind::Tunnel { label: old, width }) = self.doc.part(name).map(|e| e.kind.clone()) else {
            return Ok(());
        };
        if new == old {
            return Ok(());
        }
        let (same, there) = (self.doc.tunnels(&old), self.doc.tunnels(new));
        let all = self.props.all_tunnels && same > 1;
        if all {
            self.doc.rename_tunnels(&old, new)?;
        } else {
            self.doc.set_kind(
                name,
                with_text(&PartKind::Tunnel { label: old.clone(), width }, Field::Label, new)?,
            )?;
        }
        let mut said = match (all, same) {
            (true, _) => format!("Renamed all {same} tunnels {old} to {new}"),
            (false, 1) => format!("Renamed the tunnel {old} to {new}"),
            (false, _) => format!("Renamed one tunnel to {new}; {} still named {old}", same - 1),
        };
        if there > 0 {
            said += &format!(", now connected to the {there} named {new} before");
        }
        self.set_status(said);
        Ok(())
    }

    /// Applies an edited text field to the document.
    fn commit_field(&mut self, name: &str, field: Field) {
        let text = self.props.text.get(&field).cloned().unwrap_or_default();
        let result = match field {
            Field::Name => self.doc.rename_part(name, &text).map(|()| {
                let new = text.trim().to_string();
                if self.edit.selection.remove(name) {
                    self.edit.selection.insert(new);
                }
            }),
            Field::Delay => {
                let t = text.trim();
                self.doc.set_delay(name, (!t.is_empty()).then(|| t.to_string()))
            }
            Field::Label if matches!(self.doc.part(name), Some(e) if matches!(e.kind, PartKind::Tunnel { .. })) => {
                self.rename_tunnel(name, text.trim())
            }
            _ => match self.doc.part(name).map(|e| with_text(&e.kind, field, &text)) {
                Some(Ok(kind)) => self.doc.set_kind(name, kind),
                Some(Err(e)) => Err(e),
                None => Ok(()),
            },
        };
        if let Err(e) = result {
            self.set_error(format!("{}: {e}", field.label()));
            // Show the document's value again.
            self.props.loaded = None;
        }
    }
}

/// Chips that show a window while the simulation runs.
const WINDOWED: &[&str] = &[
    "monitor",
    "text_screen",
    "serial",
    "midi_in",
    "midi_out",
    "mouse",
    "joystick",
    "cassette",
    "TMS9918A",
    "TMS9929A",
];

/// Colors offered for an LED.
const LED_COLORS: &[&str] = &["red", "green", "yellow", "amber", "blue", "white"];

/// Colors offered for a styled switch.
const SWITCH_COLORS: &[&str] =
    &["red", "orange", "amber", "yellow", "green", "blue", "navy", "purple", "white", "grey", "black"];

/// Two-color sets for a row of paddles, alternating in groups of three bits.
const PANEL_GROUPS: &[&str] = &["orange,yellow", "red,white", "blue,white", "brown,beige"];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_frequency_and_period_exclude_each_other() {
        let clock = PartKind::Clock { frequency: Some("1MHz".into()), period: None, duty: None, phase: None };
        let k = with_text(&clock, Field::Period, "2us").unwrap();
        assert_eq!(
            k,
            PartKind::Clock { frequency: None, period: Some("2us".into()), duty: None, phase: None }
        );
        let k = with_text(&k, Field::Frequency, "4MHz").unwrap();
        assert_eq!(get_text(&k, Field::Frequency), "4MHz");
        assert_eq!(get_text(&k, Field::Period), "");
        assert!(with_text(&k, Field::Duty, "half").is_err());
        assert_eq!(get_text(&with_text(&k, Field::Duty, "0.25").unwrap(), Field::Duty), "0.25");
    }

    #[test]
    fn empty_text_clears_optional_fields() {
        let reg = PartKind::Register { width: 4, initial: Some("0".into()) };
        assert_eq!(
            with_text(&reg, Field::Initial, " ").unwrap(),
            PartKind::Register { width: 4, initial: None }
        );
        let c = PartKind::Constant { width: 1, value: "1".into() };
        assert!(with_text(&c, Field::Value, "").is_err());
    }
}
