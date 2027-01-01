//! Edit > Find: parts, nets, tunnels and text of the circuit, by name.

use dls_format::{PartKind, Shape};
use eframe::egui::{self, Key, KeyboardShortcut, Modifiers};

use super::EditorApp;

pub(super) const SHORTCUT_FIND: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::F);

/// No more results than this are listed.
const MOST: usize = 200;

/// The Find window.
#[derive(Default)]
pub(super) struct Find {
    open: bool,
    /// Put the cursor in the field on the next frame.
    focus: bool,
    text: String,
    /// The result gone to last, if the text is still the same.
    at: Option<usize>,
    /// Where the window is, while it is open: what is found should not be
    /// behind it.
    pub(super) covers: Option<egui::Rect>,
}

#[derive(Clone, Debug, PartialEq)]
enum Found {
    Part(String),
    Net(String),
    /// Tunnels, by their label.
    Tunnel(String),
    /// A text on the schematic, by its index among the drawings.
    Text(usize),
}

impl EditorApp {
    pub(super) fn open_find(&mut self) {
        self.find.open = true;
        self.find.focus = true;
    }

    /// What matches `text`, whatever its case, and how it is listed. Names
    /// that are the text come first, then those that start with it.
    fn find(&self, text: &str) -> Vec<(Found, String)> {
        let text = text.trim().to_lowercase();
        if text.is_empty() {
            return Vec::new();
        }
        // How well a name matches; less is better.
        let rank = |name: &str| {
            let name = name.to_lowercase();
            match name.find(&text)? {
                0 if name.len() == text.len() => Some(0),
                0 => Some(1),
                _ => Some(2),
            }
        };
        let file = self.shown().file();
        let mut found: Vec<(u8, Found, String)> = Vec::new();
        let mut labels = std::collections::BTreeMap::<&str, usize>::new();
        for (name, entry) in &file.parts {
            if let PartKind::Tunnel { label, .. } = &entry.kind {
                *labels.entry(label).or_default() += 1;
            }
            // By what it is as well: every 7400, or every register.
            let kind = match &entry.kind {
                PartKind::Chip { name, .. } => name.clone(),
                kind => super::props::type_label(kind).to_string(),
            };
            if let Some(rank) = rank(name).or_else(|| rank(&kind).map(|_| 3)) {
                found.push((rank, Found::Part(name.clone()), format!("{name} ({kind})")));
            }
        }
        for (label, count) in labels {
            if let Some(rank) = rank(label) {
                let s = if count == 1 { "" } else { "s" };
                found.push((rank, Found::Tunnel(label.to_string()), format!("{label} ({count} tunnel{s})")));
            }
        }
        for net in file.nets.keys() {
            if let Some(rank) = rank(net) {
                found.push((rank, Found::Net(net.clone()), format!("{net} (net)")));
            }
        }
        for (i, drawing) in file.drawings.iter().enumerate() {
            if let Shape::Text { text, .. } = &drawing.shape
                && let Some(rank) = rank(text)
            {
                let line = text.lines().find(|l| !l.trim().is_empty()).unwrap_or_default();
                let short: String = line.chars().take(40).collect();
                found.push((rank, Found::Text(i), format!("{short} (text)")));
            }
        }
        found.sort_by_key(|(rank, ..)| *rank);
        found.into_iter().map(|(_, what, shown)| (what, shown)).collect()
    }

    /// Selects or highlights what was found, and moves the view there.
    fn go_to_found(&mut self, found: &Found) {
        // Nets and texts are the schematic's; of parts, the panel has some.
        let here = self.panel && matches!(found, Found::Part(name) if self.doc.on_panel(name));
        if self.panel && !here {
            self.toggle_panel();
            // The view fits the circuit on the next frame, unless it is moved
            // to what was found.
            self.fit_pending = false;
        }
        match found {
            Found::Part(name) => {
                self.edit.net = None;
                self.go_to_part(name);
            }
            Found::Net(net) => self.go_to_net(net),
            Found::Tunnel(label) => {
                let mut tunnels = self
                    .doc
                    .file()
                    .parts
                    .iter()
                    .filter(|(_, e)| matches!(&e.kind, PartKind::Tunnel { label: l, .. } if l == label));
                let Some((name, entry)) = tunnels.next() else { return };
                let name = name.clone();
                match entry.pins.get("p").cloned() {
                    Some(net) => self.go_to_net(&net),
                    None => self.go_to_part(&name),
                }
            }
            Found::Text(i) => {
                self.edit.selection.clear();
                self.edit.selected_wire = None;
                self.edit.net = None;
                self.edit.drawings = [*i].into();
                if let Some(d) = self.shown().file().drawings.get(*i) {
                    let ((x0, y0), (x1, y1)) = d.bounds();
                    self.show_area(egui::Rect::from_min_max(egui::pos2(x0, y0), egui::pos2(x1, y1)));
                }
            }
        }
    }

    /// Highlights a net, and shows all of it.
    fn go_to_net(&mut self, net: &str) {
        self.edit.selection.clear();
        self.edit.drawings.clear();
        self.edit.selected_wire = None;
        self.edit.net = Some(net.to_string());
        let pins = self.highlight().pins;
        let points = pins.iter().map(|p| egui::pos2(p.x as f32, p.y as f32));
        let area = egui::Rect::from_points(&points.collect::<Vec<_>>());
        if area.is_finite() {
            self.show_area(area.expand(1.0));
        }
    }

    pub(super) fn find_window(&mut self, ctx: &egui::Context) {
        if !self.find.open {
            self.find.covers = None;
            return;
        }
        let mut results = Vec::new();
        let mut open = true;
        let mut go = None;
        let at = self.canvas_rect.left_top() + egui::vec2(16.0, 16.0);
        let window = egui::Window::new("Find in the circuit")
            .open(&mut open)
            .default_pos(at)
            .default_width(260.0)
            .show(ctx, |ui| {
                let label = ui.label("Name");
                let field = ui
                    .add(
                        egui::TextEdit::singleline(&mut self.find.text)
                            .hint_text("a part, net, tunnel or text")
                            .desired_width(f32::INFINITY),
                    )
                    .labelled_by(label.id);
                if std::mem::take(&mut self.find.focus) {
                    field.request_focus();
                }
                if field.changed() {
                    self.find.at = None;
                }
                results = self.find(&self.find.text);
                // Enter goes to the next one, and stays in the field.
                let (enter, back) = ui.input(|i| (i.key_pressed(Key::Enter), i.modifiers.shift));
                if field.lost_focus() && enter && !results.is_empty() {
                    let n = results.len();
                    go = Some(match (self.find.at, back) {
                        (None, false) => 0,
                        (None, true) => n - 1,
                        (Some(i), false) => (i + 1) % n,
                        (Some(i), true) => (i + n - 1) % n,
                    });
                    field.request_focus();
                }
                if self.find.text.trim().is_empty() {
                    ui.weak("Enter goes to the next one, Shift+Enter to the one before.");
                } else if results.is_empty() {
                    ui.label("Nothing has that name.");
                } else {
                    ui.label(format!("{} found", results.len()));
                }
                egui::ScrollArea::vertical().max_height(240.0).auto_shrink([false, true]).show(ui, |ui| {
                    for (i, (_, shown)) in results.iter().take(MOST).enumerate() {
                        let line = ui.selectable_label(self.find.at == Some(i), shown);
                        if go == Some(i) {
                            line.scroll_to_me(None);
                        }
                        if line.clicked() {
                            go = Some(i);
                        }
                    }
                    if results.len() > MOST {
                        ui.weak("Type more to see the others.");
                    }
                });
            });
        self.find.covers = window.map(|w| w.response.rect);
        if let Some(i) = go
            && let Some((found, shown)) = results.get(i)
        {
            self.find.at = Some(i);
            self.go_to_found(found);
            self.set_status(format!("{} of {}: {shown}", i + 1, results.len()));
        }
        self.find.open = open;
    }
}
