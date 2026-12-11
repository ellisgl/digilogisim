//! The editor window: menus, panels and the schematic canvas.

mod edit;
mod props;
mod session;

pub use session::Tool;

use std::path::{Path, PathBuf};

use dls_format::CircuitFile;
use eframe::egui::{self, Key, KeyboardShortcut, Modifiers, Sense, ViewportCommand};

use crate::canvas::{Scene, View, document_bounds};
use crate::model::Document;
use crate::route::{NetRoute, route_all};
use crate::theme::ThemeChoice;

/// Something that would discard unsaved changes, waiting for confirmation.
#[derive(Clone, Debug)]
enum Pending {
    New,
    Open(Option<PathBuf>),
    Quit,
}

const SHORTCUT_NEW: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::N);
const SHORTCUT_OPEN: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::O);
const SHORTCUT_SAVE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::S);
const SHORTCUT_SAVE_AS: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::S);

pub struct EditorApp {
    doc: Document,
    path: Option<PathBuf>,
    view: View,
    /// Fit the view to the circuit on the next frame (after a load).
    fit_pending: bool,
    theme: ThemeChoice,
    /// Message for the status bar, and whether it is an error.
    status: Option<(String, bool)>,
    pending: Option<Pending>,
    /// Routes for the document revision they were computed for.
    routes: (u64, Vec<NetRoute>),
    allow_close: bool,
    last_title: String,
    edit: edit::EditState,
    props: props::PropsState,
    session: session::Session,
    /// Canvas area in the last frame.
    canvas_rect: egui::Rect,
}

impl EditorApp {
    pub fn new(cc: &eframe::CreationContext<'_>, open: Option<PathBuf>) -> EditorApp {
        let mut app = EditorApp {
            doc: Document::new("untitled"),
            path: None,
            view: View::default(),
            fit_pending: false,
            theme: ThemeChoice::default(),
            status: None,
            pending: None,
            routes: (u64::MAX, Vec::new()),
            allow_close: false,
            last_title: String::new(),
            edit: edit::EditState::default(),
            props: props::PropsState::default(),
            session: session::Session::default(),
            canvas_rect: egui::Rect::NOTHING,
        };
        app.theme.apply(&cc.egui_ctx);
        if let Some(path) = open {
            app.open_path(&path);
        }
        app
    }

    /// An app with no window, for tests.
    pub fn for_tests() -> EditorApp {
        EditorApp {
            doc: Document::new("untitled"),
            path: None,
            view: View::default(),
            fit_pending: false,
            theme: ThemeChoice::default(),
            status: None,
            pending: None,
            routes: (u64::MAX, Vec::new()),
            allow_close: false,
            last_title: String::new(),
            edit: edit::EditState::default(),
            props: props::PropsState::default(),
            session: session::Session::default(),
            canvas_rect: egui::Rect::NOTHING,
        }
    }

    /// Screen position of a grid point in the last drawn frame (for tests
    /// and automation).
    pub fn screen_pos(&self, p: crate::symbol::GridPos) -> egui::Pos2 {
        self.view.grid_to_screen(self.canvas_rect, p)
    }

    /// The live value of a net, if the circuit simulates.
    pub fn net_value(&self, net: &str) -> Option<dls_core::Value> {
        self.session.net_value(net).cloned()
    }

    /// Names of the selected parts.
    pub fn selection(&self) -> impl Iterator<Item = &str> {
        self.edit.selection.iter().map(String::as_str)
    }

    /// Fits the view to the circuit on the next frame.
    pub fn fit_on_next_frame(&mut self) {
        self.fit_pending = true;
    }

    pub fn document(&self) -> &Document {
        &self.doc
    }

    fn set_status(&mut self, text: impl Into<String>) {
        self.status = Some((text.into(), false));
    }

    fn set_error(&mut self, text: impl Into<String>) {
        self.status = Some((text.into(), true));
    }

    // ---- Files ---------------------------------------------------------

    /// Loads a circuit file, replacing the current document.
    pub fn open_path(&mut self, path: &Path) {
        match CircuitFile::load(path) {
            Ok(file) => {
                self.doc = Document::from_file(file);
                self.session = session::Session::default();
                self.edit = edit::EditState::default();
                self.path = Some(path.to_path_buf());
                self.fit_pending = true;
                self.set_status(format!("Opened {}", path.display()));
            }
            Err(e) => self.set_error(format!("Could not open {}: {e}", path.display())),
        }
    }

    fn save_to(&mut self, path: &Path) -> bool {
        match std::fs::write(path, self.doc.file().to_ron()) {
            Ok(()) => {
                self.doc.mark_saved();
                self.path = Some(path.to_path_buf());
                self.set_status(format!("Saved {}", path.display()));
                true
            }
            Err(e) => {
                self.set_error(format!("Could not save {}: {e}", path.display()));
                false
            }
        }
    }

    fn save(&mut self) -> bool {
        match self.path.clone() {
            Some(p) => self.save_to(&p),
            None => self.save_as(),
        }
    }

    fn save_as(&mut self) -> bool {
        match pick_save_path(&self.doc.file().name) {
            Some(p) => self.save_to(&p),
            None => false,
        }
    }

    /// Runs `action`, asking first if it would discard unsaved changes.
    fn request(&mut self, action: Pending) {
        if self.doc.is_dirty() {
            self.pending = Some(action);
        } else {
            self.perform(action);
        }
    }

    fn perform(&mut self, action: Pending) {
        match action {
            Pending::New => {
                self.doc = Document::new("untitled");
                self.session = session::Session::default();
                self.edit = edit::EditState::default();
                self.path = None;
                self.view = View::default();
                self.set_status("New circuit");
            }
            Pending::Open(path) => {
                if let Some(p) = path.or_else(pick_open_path) {
                    self.open_path(&p);
                }
            }
            Pending::Quit => {
                self.allow_close = true;
            }
        }
    }

    // ---- Frame ---------------------------------------------------------

    fn routes(&mut self) -> &[NetRoute] {
        if self.routes.0 != self.doc.revision() {
            self.routes = (self.doc.revision(), route_all(self.doc.file()));
        }
        &self.routes.1
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let (new, open, save_as, save) = ctx.input_mut(|i| {
            (
                i.consume_shortcut(&SHORTCUT_NEW),
                i.consume_shortcut(&SHORTCUT_OPEN),
                i.consume_shortcut(&SHORTCUT_SAVE_AS),
                i.consume_shortcut(&SHORTCUT_SAVE),
            )
        });
        if new {
            self.request(Pending::New);
        }
        if open {
            self.request(Pending::Open(None));
        }
        if save_as {
            self.save_as();
        } else if save {
            self.save();
        }
    }

    fn menu_bar(&mut self, ui: &mut egui::Ui) {
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                if ui
                    .add(egui::Button::new("New").shortcut_text(ui.ctx().format_shortcut(&SHORTCUT_NEW)))
                    .clicked()
                {
                    self.request(Pending::New);
                }
                if ui
                    .add(egui::Button::new("Open...").shortcut_text(ui.ctx().format_shortcut(&SHORTCUT_OPEN)))
                    .clicked()
                {
                    self.request(Pending::Open(None));
                }
                if ui
                    .add(egui::Button::new("Save").shortcut_text(ui.ctx().format_shortcut(&SHORTCUT_SAVE)))
                    .clicked()
                {
                    self.save();
                }
                if ui
                    .add(
                        egui::Button::new("Save As...")
                            .shortcut_text(ui.ctx().format_shortcut(&SHORTCUT_SAVE_AS)),
                    )
                    .clicked()
                {
                    self.save_as();
                }
                ui.separator();
                if ui.button("Quit").clicked() {
                    ui.ctx().send_viewport_cmd(ViewportCommand::Close);
                }
            });
            ui.menu_button("Edit", |ui| self.edit_menu(ui));
            ui.menu_button("Simulation", |ui| self.simulation_menu(ui));
            ui.menu_button("View", |ui| {
                if ui.add(egui::Button::new("Fit circuit").shortcut_text("F")).clicked() {
                    self.fit_pending = true;
                }
                ui.separator();
                ui.label("Theme");
                for t in ThemeChoice::ALL {
                    if ui.radio(self.theme == t, t.label()).clicked() {
                        self.theme = t;
                        t.apply(ui.ctx());
                    }
                }
            });
        });
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            match &self.status {
                Some((text, true)) => {
                    ui.colored_label(self.theme.palette().error, text);
                }
                Some((text, false)) => {
                    ui.label(text);
                }
                None => {
                    ui.label("Ready");
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(format!("{:.0}%", self.view.scale / View::default().scale * 100.0));
                ui.separator();
                let f = self.doc.file();
                ui.label(format!("{} parts, {} nets", f.parts.len(), f.nets.len()));
            });
        });
    }

    fn canvas(&mut self, ui: &mut egui::Ui) {
        let (response, painter) = ui.allocate_painter(ui.available_size(), Sense::click_and_drag());
        let canvas = response.rect;
        self.canvas_rect = canvas;

        if self.fit_pending {
            if let Some((min, max)) = document_bounds(&self.doc) {
                self.view.fit(canvas, min, max);
            }
            self.fit_pending = false;
        }

        // Pan: middle or right drag, or scroll. Zoom: Ctrl + scroll, pinch.
        if response.dragged_by(egui::PointerButton::Middle)
            || response.dragged_by(egui::PointerButton::Secondary)
        {
            self.view.offset += response.drag_delta();
        }
        if response.hovered() {
            let (scroll, zoom, pointer) =
                ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta(), i.pointer.hover_pos()));
            if zoom != 1.0 {
                if let Some(p) = pointer {
                    self.view.zoom_at(canvas, p, zoom);
                }
            } else {
                self.view.offset += scroll;
            }
        }

        match self.session.tool {
            Tool::Edit => self.canvas_input(ui, &response, canvas),
            Tool::Interact => self.interact_input(ui, &response, canvas),
        }
        self.canvas_keys(ui.ctx(), canvas);

        let routes = self.routes().to_vec();
        let scene = Scene {
            doc: &self.doc,
            routes: &routes,
            palette: self.theme.palette(),
            view: self.view,
            canvas,
            selection: &self.edit.selection,
            selected_wire: self.edit.selected_wire.as_ref(),
            hovered_pin: self.edit.hovered_pin.as_ref(),
            net_look: &|net| self.session.look(net),
            part_value: &|name| self.session.part_value(self.doc.file(), name),
        };
        scene.draw(&painter);
        let pointer = response.hover_pos().or(response.interact_pointer_pos());
        self.draw_overlays(&painter, canvas, pointer);
    }

    fn confirm_dialog(&mut self, ctx: &egui::Context) {
        let Some(action) = self.pending.clone() else { return };
        let mut choice = None;
        egui::Modal::new(egui::Id::unique("confirm-discard")).show(ctx, |ui| {
            ui.heading("Unsaved changes");
            ui.label(format!("Save changes to \"{}\" first?", self.doc.file().name));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Save").clicked() {
                    choice = Some(1);
                }
                if ui.button("Discard").clicked() {
                    choice = Some(2);
                }
                if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                    choice = Some(0);
                }
            });
        });
        match choice {
            Some(1) => {
                self.pending = None;
                if self.save() {
                    self.perform(action);
                }
            }
            Some(2) => {
                self.pending = None;
                self.perform(action);
            }
            Some(_) => self.pending = None,
            None => {}
        }
    }

    fn update_title(&mut self, ctx: &egui::Context) {
        let name = self
            .path
            .as_ref()
            .and_then(|p| p.file_name())
            .map_or_else(|| self.doc.file().name.clone(), |n| n.to_string_lossy().into_owned());
        let title = format!("{}{} — Digilogisim", if self.doc.is_dirty() { "• " } else { "" }, name);
        if title != self.last_title {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.last_title = title;
        }
    }

    /// Draws one frame. Separate from [`eframe::App::ui`] so tests can
    /// drive it without a window.
    pub fn frame(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close && self.doc.is_dirty() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.pending = Some(Pending::Quit);
        }
        if self.allow_close {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        self.handle_shortcuts(&ctx);
        self.edit_shortcuts(&ctx);
        self.simulation_keys(&ctx);
        self.simulate(&ctx);
        egui::Panel::top("menu").show(ui, |ui| self.menu_bar(ui));
        egui::Panel::top("toolbar").show(ui, |ui| self.toolbar(ui));
        egui::Panel::bottom("status").show(ui, |ui| self.status_bar(ui));
        egui::Panel::left("palette")
            .resizable(true)
            .default_size(130.0)
            .show(ui, |ui| self.palette_panel(ui));
        egui::Panel::right("properties")
            .resizable(true)
            .default_size(220.0)
            .show(ui, |ui| self.properties_panel(ui));
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| self.canvas(ui));
        self.confirm_dialog(&ctx);
        self.update_title(&ctx);
    }
}

impl eframe::App for EditorApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.frame(ui);
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn file_dialog() -> rfd::FileDialog {
    rfd::FileDialog::new().add_filter("Digilogisim circuit", &["ron"])
}

#[cfg(not(target_arch = "wasm32"))]
fn pick_open_path() -> Option<PathBuf> {
    file_dialog().pick_file()
}

#[cfg(not(target_arch = "wasm32"))]
fn pick_save_path(name: &str) -> Option<PathBuf> {
    file_dialog().set_file_name(format!("{name}.ron")).save_file()
}

// Browser file access arrives with the web build (M6).
#[cfg(target_arch = "wasm32")]
fn pick_open_path() -> Option<PathBuf> {
    None
}

#[cfg(target_arch = "wasm32")]
fn pick_save_path(_name: &str) -> Option<PathBuf> {
    None
}
