//! The editor window: menus, panels and the schematic canvas.

mod about;
mod arrange;
mod breakpoints;
#[cfg(target_arch = "wasm32")]
mod browser_files;
#[cfg(not(target_arch = "wasm32"))]
mod compile;
mod controls;
mod cycles;
mod decks;
mod describe;
#[cfg(not(target_arch = "wasm32"))]
mod desktop_files;
mod drawings;
mod edit;
#[cfg(not(target_arch = "wasm32"))]
mod examples;
mod find;
mod import;
mod inside;
#[cfg(all(feature = "updates", not(target_arch = "wasm32")))]
mod install;
mod keys;
mod make_sub;
#[cfg(not(target_arch = "wasm32"))]
pub mod measure;
mod memories;
mod midi;
mod nets;
mod picture;
mod plugins;
mod props;
#[cfg(not(target_arch = "wasm32"))]
mod recent;
#[cfg(not(target_arch = "wasm32"))]
mod recovery;
mod reference;
mod rewind;
mod run;
mod screens;
mod serial;
mod session;
mod sockets;
mod testing;
mod truth;
#[cfg(all(feature = "updates", not(target_arch = "wasm32")))]
pub mod updates;
mod waves_panel;
#[cfg(target_arch = "wasm32")]
mod web_save;
mod worker;

pub use reference::parts_reference;
pub use session::Tool;

use std::path::{Path, PathBuf};

use dls_format::CircuitFile;
use eframe::egui::{self, Key, KeyboardShortcut, Modifiers, Sense, ViewportCommand};

use crate::canvas::{Scene, View, document_bounds, panel_bounds};
use crate::model::Document;
use crate::route::{NetRoute, route_all};
use crate::theme::ThemeChoice;

/// Something that would discard unsaved changes, waiting for confirmation.
#[derive(Clone, Debug)]
enum Pending {
    New,
    Open(Option<PathBuf>),
    Quit,
    /// Quit, and start the version that was installed.
    #[cfg(all(feature = "updates", not(target_arch = "wasm32")))]
    Restart,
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
    routes: (u64, std::sync::Arc<Vec<NetRoute>>),
    allow_close: bool,
    last_title: String,
    edit: edit::EditState,
    /// The subcircuits looked into, from the outside in.
    inside: Vec<inside::Level>,
    /// What had the keyboard focus when the frame began.
    focused: Option<egui::Id>,
    show_help: bool,
    /// Help > About.
    show_about: bool,
    show_breakpoints: bool,
    find: find::Find,
    /// The egui context, kept for saving settings.
    ctx: Option<egui::Context>,
    props: props::PropsState,
    session: session::Session,
    /// Whether another thread runs the simulation on between frames. Tests
    /// look at it then.
    lends: bool,
    slot_menus: crate::slots::SlotMenus,
    tests: testing::TestsState,
    waves_view: waves_panel::WavesView,
    screens: screens::Screens,
    terminals: serial::Terminals,
    memories: memories::Memories,
    /// Edit > Make subcircuit, while its window is open.
    making: Option<make_sub::Making>,
    /// Simulation > Truth table, while its window is open.
    truth: Option<truth::Truth>,
    /// The cassette decks, by name, and whether the window of each is open.
    decks: std::collections::BTreeMap<String, bool>,
    /// The ROMs and card slots whose windows are open.
    sockets: std::collections::BTreeSet<String>,
    /// When the last frame began, in a window.
    #[cfg(not(target_arch = "wasm32"))]
    frame_began: Option<std::time::Instant>,
    midi: midi::MidiWindows,
    controls: controls::Controls,
    keys: keys::PanelKeys,
    /// Sound output, opened when a running circuit has a speaker.
    audio: Option<crate::audio::AudioOut>,
    /// Set when sound could not be opened, so it is tried only once.
    audio_failed: bool,
    /// The canvas as last drawn.
    drawn: crate::drawn::Kept,
    /// Canvas area in the last frame.
    canvas_rect: egui::Rect,
    /// Showing the front panel instead of the schematic.
    panel: bool,
    /// The view of the other one, kept while this one shows.
    other_view: Option<View>,
    /// File > Export picture.
    picture: picture::PictureDialog,
    /// File > Import.
    import: import::ImportDialog,
    /// File > Compile.
    #[cfg(not(target_arch = "wasm32"))]
    compile: compile::CompileDialog,
    #[cfg(not(target_arch = "wasm32"))]
    examples: examples::Examples,
    /// Unsaved changes, kept in case of a crash.
    #[cfg(not(target_arch = "wasm32"))]
    recovery: recovery::Recovery,
    /// File > Recent.
    #[cfg(not(target_arch = "wasm32"))]
    recent: recent::Recent,
    /// Help > Check for updates.
    #[cfg(all(feature = "updates", not(target_arch = "wasm32")))]
    updates: updates::Updates,
    /// Lines and labels on the canvas, heavier than usual by this much.
    weight: f32,
    /// The modules of the plugins loaded, to load when the editor next
    /// starts (desktop only: see [`plugins`]).
    plugins: Vec<PathBuf>,
    /// File > Save in the browser.
    #[cfg(target_arch = "wasm32")]
    save_dialog: web_save::SaveDialog,
    /// The name the circuit was opened or last saved under, in the
    /// browser, to save it under again.
    #[cfg(target_arch = "wasm32")]
    download_name: Option<String>,
}

/// Preferences kept between sessions.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: ThemeChoice,
    /// UI scale (egui zoom factor).
    pub ui_scale: f32,
    /// Simulated picoseconds per real second.
    pub speed: u64,
    /// Lines and labels on the canvas, heavier than usual by this much.
    pub canvas_weight: f32,
    /// Plugins' modules to load at start.
    pub plugins: Vec<PathBuf>,
    /// The Digilogisim source File > Compile builds against, if one was
    /// chosen.
    pub compile_source: Option<PathBuf>,
    /// The examples are saved in place.
    pub development: bool,
    /// The circuits opened or saved last, the latest first.
    pub recent: Vec<PathBuf>,
    pub updates: UpdateSettings,
}

/// What is kept of Help > Check for updates.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct UpdateSettings {
    /// Check once a day. `None` until the user has said so or not.
    pub daily: Option<bool>,
    /// When the last check was, in seconds since 1970.
    pub checked: u64,
    /// The version the user does not want to hear of.
    pub skipped: Option<String>,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            theme: ThemeChoice::default(),
            ui_scale: 1.0,
            speed: 10 * dls_core::US,
            canvas_weight: 1.0,
            plugins: Vec::new(),
            compile_source: None,
            development: false,
            recent: Vec::new(),
            updates: UpdateSettings::default(),
        }
    }
}

const SETTINGS_KEY: &str = "settings";

/// Weights offered for the canvas's lines and labels.
const WEIGHTS: [(f32, &str); 3] = [(1.0, "Normal"), (1.5, "Heavier"), (2.0, "Heaviest")];
pub const UI_SCALE_RANGE: std::ops::RangeInclusive<f32> = 0.75..=3.0;

impl EditorApp {
    pub fn new(cc: &eframe::CreationContext<'_>, open: Option<PathBuf>) -> EditorApp {
        let mut app = EditorApp {
            doc: Document::new(crate::model::UNTITLED),
            path: None,
            view: View::default(),
            fit_pending: false,
            theme: ThemeChoice::default(),
            status: None,
            pending: None,
            routes: (u64::MAX, Default::default()),
            allow_close: false,
            last_title: String::new(),
            edit: edit::EditState::default(),
            inside: Vec::new(),
            focused: None,
            show_help: false,
            show_about: false,
            show_breakpoints: false,
            find: find::Find::default(),
            ctx: None,
            props: props::PropsState::default(),
            session: session::Session::default(),
            // It needs a processor of its own; a browser does not say.
            lends: std::thread::available_parallelism().is_ok_and(|n| n.get() > 1),
            slot_menus: Default::default(),
            tests: testing::TestsState::default(),
            waves_view: waves_panel::WavesView::default(),
            screens: screens::Screens::default(),
            terminals: serial::Terminals::default(),
            memories: Default::default(),
            making: None,
            truth: None,
            decks: Default::default(),
            sockets: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            frame_began: None,
            midi: midi::MidiWindows::default(),
            controls: controls::Controls::new(crate::gamepads::GamePads::plugged_in()),
            keys: Default::default(),
            audio: None,
            audio_failed: false,
            drawn: Default::default(),
            canvas_rect: egui::Rect::NOTHING,
            panel: false,
            other_view: None,
            picture: Default::default(),
            import: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            compile: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            examples: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            recovery: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            recent: Default::default(),
            #[cfg(all(feature = "updates", not(target_arch = "wasm32")))]
            updates: Default::default(),
            weight: 1.0,
            plugins: Vec::new(),
            #[cfg(target_arch = "wasm32")]
            save_dialog: Default::default(),
            #[cfg(target_arch = "wasm32")]
            download_name: None,
        };
        let settings: Settings =
            cc.storage.and_then(|s| eframe::get_value(s, SETTINGS_KEY)).unwrap_or_default();
        #[cfg(not(target_arch = "wasm32"))]
        {
            app.compile.remember_source(settings.compile_source.clone());
            app.examples.development = settings.development;
            app.recent = recent::Recent::from_settings(settings.recent);
            app.examples.data = eframe::storage_dir(crate::APP);
            if let Some(data) = &app.examples.data {
                app.recovery = recovery::Recovery::in_folder(data.join("recovery"));
            }
            app.examples.folder = std::env::current_exe().ok().and_then(|p| examples::folder_of(&p));
        }
        #[cfg(all(feature = "updates", not(target_arch = "wasm32")))]
        {
            app.updates = updates::Updates::on_github(settings.updates.clone());
        }
        app.theme = settings.theme;
        app.session.speed = settings.speed;
        app.weight = settings.canvas_weight.clamp(1.0, 3.0);
        app.theme.apply(&cc.egui_ctx);
        cc.egui_ctx.set_zoom_factor(settings.ui_scale.clamp(*UI_SCALE_RANGE.start(), *UI_SCALE_RANGE.end()));
        // Before the circuit, which may use the plugins' chips.
        #[cfg(not(target_arch = "wasm32"))]
        app.load_remembered_plugins(settings.plugins);
        if let Some(path) = open {
            app.open_path(&path);
        }
        app
    }

    /// Has `gamepads` play the joysticks instead of those plugged in.
    pub fn set_gamepads(&mut self, gamepads: crate::gamepads::GamePads) {
        self.controls = controls::Controls::new(gamepads);
    }

    /// An app with no window, for tests.
    pub fn for_tests() -> EditorApp {
        EditorApp {
            doc: Document::new(crate::model::UNTITLED),
            path: None,
            view: View::default(),
            fit_pending: false,
            theme: ThemeChoice::default(),
            status: None,
            pending: None,
            routes: (u64::MAX, Default::default()),
            allow_close: false,
            last_title: String::new(),
            edit: edit::EditState::default(),
            inside: Vec::new(),
            focused: None,
            show_help: false,
            show_about: false,
            show_breakpoints: false,
            find: find::Find::default(),
            ctx: None,
            props: props::PropsState::default(),
            session: session::Session::default(),
            lends: false,
            slot_menus: Default::default(),
            tests: testing::TestsState::default(),
            waves_view: waves_panel::WavesView::default(),
            screens: screens::Screens::default(),
            terminals: serial::Terminals::default(),
            memories: Default::default(),
            making: None,
            truth: None,
            decks: Default::default(),
            sockets: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            frame_began: None,
            midi: midi::MidiWindows::default(),
            controls: controls::Controls::default(),
            keys: Default::default(),
            audio: None,
            audio_failed: false,
            drawn: Default::default(),
            canvas_rect: egui::Rect::NOTHING,
            panel: false,
            other_view: None,
            picture: Default::default(),
            import: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            compile: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            examples: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            recovery: Default::default(),
            #[cfg(not(target_arch = "wasm32"))]
            recent: Default::default(),
            #[cfg(all(feature = "updates", not(target_arch = "wasm32")))]
            updates: Default::default(),
            weight: 1.0,
            plugins: Vec::new(),
            #[cfg(target_arch = "wasm32")]
            save_dialog: Default::default(),
            #[cfg(target_arch = "wasm32")]
            download_name: None,
        }
    }

    /// What display part `name` shows now (for tests).
    pub fn part_face(&self, name: &str) -> Option<crate::canvas::Face> {
        self.session.part_face(self.doc.file(), "", name)
    }

    /// Screen position of a grid point in the last drawn frame (for tests
    /// and automation).
    pub fn screen_pos(&self, p: crate::symbol::GridPos) -> egui::Pos2 {
        self.view.grid_to_screen(self.canvas_rect, p)
    }

    /// The grid point in the middle of the canvas in the last drawn
    /// frame (for tests and automation).
    pub fn canvas_middle(&self) -> crate::symbol::GridPos {
        self.view.snap(self.canvas_rect, self.canvas_rect.center())
    }

    /// A grid point on the wire ending at `sink`, as drawn: the middle of
    /// its longest run (for tests and automation).
    pub fn point_on_wire(&mut self, sink: &crate::model::PinRef) -> Option<crate::symbol::GridPos> {
        let points = self.wire_points(sink)?;
        let run = points.windows(2).max_by_key(|w| (w[1].x - w[0].x).abs() + (w[1].y - w[0].y).abs())?;
        Some(crate::symbol::GridPos::new((run[0].x + run[1].x) / 2, (run[0].y + run[1].y) / 2))
    }

    /// The live value of a net, if the circuit simulates.
    pub fn net_value(&self, net: &str) -> Option<dls_core::Value> {
        self.session.net_value(net).cloned()
    }

    /// The value shown on a part: a switch's or button's setting, a
    /// light's input.
    pub fn part_value(&self, name: &str) -> Option<dls_core::Value> {
        self.session.part_value(self.doc.file(), name)
    }

    /// Names of the selected parts.
    pub fn selection(&self) -> impl Iterator<Item = &str> {
        self.edit.selection.iter().map(String::as_str)
    }

    /// Selects these parts and nothing else.
    pub fn select_these(&mut self, names: impl IntoIterator<Item = String>) {
        self.edit.selection = names.into_iter().collect();
        self.edit.selected_wire = None;
        self.edit.drawings.clear();
    }

    /// Selects one part (for tests and automation).
    pub fn select_only(&mut self, name: &str) {
        self.go_to_part(name);
        self.edit.net = None;
    }

    /// The names of the nets highlighted on the schematic.
    pub fn highlighted_nets(&self) -> std::collections::BTreeSet<String> {
        self.highlight().nets
    }

    /// Fits the view to the circuit on the next frame.
    /// Builds the simulation if needed and runs it for `time` (for tests).
    pub fn run_for(&mut self, time: dls_core::Time) -> Result<(), String> {
        self.session.saves.set_place(self.save_place());
        self.session.sync(self.doc.file(), self.doc.revision());
        self.session.run_for(time)
    }

    /// The simulated time; 0 without a working circuit.
    pub fn time(&self) -> dls_core::Time {
        self.session.now().unwrap_or(0)
    }

    /// Sets how many cycles Step clock runs, and of which net; any clock
    /// if that is empty.
    pub fn set_step_clock(&mut self, net: &str, cycles: u64) {
        self.session.step_clock = cycles::StepClock { cycles, net: net.to_string() };
    }

    pub fn fit_on_next_frame(&mut self) {
        self.fit_pending = true;
    }

    /// Switches between the schematic and the front panel, each keeping
    /// its own view.
    pub fn toggle_panel(&mut self) {
        self.go_out_to(0);
        self.panel = !self.panel;
        self.edit.placing = None;
        self.edit.placing_drawing = None;
        self.edit.drawings.clear();
        self.edit.selected_wire = None;
        self.edit.net = None;
        self.edit.drag = Default::default();
        match self.other_view.replace(self.view) {
            Some(view) => self.view = view,
            None => self.fit_pending = true,
        }
    }

    /// True while the front panel shows.
    pub fn showing_panel(&self) -> bool {
        self.panel
    }

    /// The nets shown in the waveform panel and their history.
    pub fn waves(&self) -> &crate::waves::Waves {
        &self.session.waves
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
    /// One of another simulator is shown in the import window instead.
    pub fn open_path(&mut self, path: &Path) {
        if import::can_import(path) {
            return self.import_path(path);
        }
        match CircuitFile::load(path) {
            Ok(file) => self.opened(file, Some(path.to_path_buf()), &path.display().to_string()),
            Err(e) => self.set_error(format!("Could not open {}: {e}", path.display())),
        }
    }

    /// Opens the circuit `text`, read from a file called `name` that is
    /// not on disk, as in the browser.
    pub fn open_text(&mut self, name: &str, text: &str) {
        match CircuitFile::from_ron(text) {
            Ok(file) => {
                self.opened(file, None, name);
                #[cfg(target_arch = "wasm32")]
                {
                    self.download_name = Some(name.to_string());
                    // Beside the files picked for it, as subcircuits.
                    self.doc.set_base_dir(Some(PathBuf::from(browser_files::FOLDER)));
                }
            }
            Err(e) => self.set_error(format!("Could not open {name}: {e}")),
        }
    }

    /// Replaces the document with `file`, from `path` (`name` for the
    /// status bar).
    fn opened(&mut self, file: CircuitFile, path: Option<PathBuf>, name: &str) {
        self.doc = Document::from_file(file);
        self.session = session::Session::default();
        self.edit = edit::EditState::default();
        self.inside.clear();
        self.path = path;
        #[cfg(target_arch = "wasm32")]
        {
            self.download_name = None;
        }
        self.fit_pending = true;
        self.panel = false;
        self.other_view = None;
        self.set_status(format!("Opened {name}"));
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(path) = &self.path {
            self.recent.add(path);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Err(e) = self.examples.opened(self.path.as_deref()) {
            self.set_error(e);
        }
    }

    /// File > Examples: the circuits built into the program
    /// ([`dls_format::files::build_in`]), as in the browser, which has no
    /// files of its own, or else those in the folder that came with it.
    /// Nothing if there are none.
    fn examples_menu(&mut self, ui: &mut egui::Ui) {
        #[cfg_attr(target_arch = "wasm32", expect(unused_mut))]
        let mut circuits: Vec<PathBuf> = dls_format::files::built_in()
            .into_iter()
            .filter(|p| p.extension().is_some_and(|e| e == "ron"))
            .collect();
        #[cfg_attr(target_arch = "wasm32", expect(unused_mut))]
        let mut folder = PathBuf::from("/examples");
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(own) = self.examples.folder.clone().filter(|_| circuits.is_empty()) {
            circuits = self.examples.circuits().to_vec();
            folder = own;
        }
        if circuits.is_empty() {
            return;
        }
        ui.menu_button("Examples", |ui| {
            // The list can be taller than the window: scroll what doesn't fit.
            let room = ui.ctx().content_rect().bottom() - ui.next_widget_position().y - 16.0;
            egui::ScrollArea::vertical().max_height(room.max(100.0)).show(ui, |ui| {
                for path in circuits {
                    let label = path.strip_prefix(&folder).unwrap_or(&path).display().to_string();
                    // The same on every system.
                    if ui.button(label.replace('\\', "/").trim_start_matches('/')).clicked() {
                        self.request(Pending::Open(Some(path)));
                    }
                }
            });
        });
    }

    /// Saves the document to `path`. Returns false (and reports why) on
    /// failure.
    pub fn save_to(&mut self, path: &Path) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        if let Err(e) = self.examples.prepare(self.doc.file(), path) {
            self.set_error(format!("Could not save {}: {e}", path.display()));
            return false;
        }
        self.doc.name_after(&path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default());
        match std::fs::write(path, self.doc.file().to_ron()) {
            Ok(()) => {
                self.doc.set_base_dir(path.parent().map(Path::to_path_buf));
                self.doc.mark_saved();
                self.set_status(format!("Saved {}", path.display()));
                // (Saved in place, what it keeps stays where it was.)
                #[cfg(not(target_arch = "wasm32"))]
                if self.path.as_deref() != Some(path)
                    && let Err(e) = self.examples.opened(Some(path))
                {
                    self.set_error(e);
                }
                self.path = Some(path.to_path_buf());
                #[cfg(not(target_arch = "wasm32"))]
                self.recent.add(path);
                true
            }
            Err(e) => {
                self.set_error(format!("Could not save {}: {e}", path.display()));
                false
            }
        }
    }

    /// Saves the circuit, and runs `then` once it is saved. A circuit
    /// with nowhere to go yet, or an example, is asked about first, and
    /// `then` waits for the answer ([`desktop_files`]).
    #[cfg(not(target_arch = "wasm32"))]
    fn save_then(&mut self, then: Option<Pending>) {
        match self.path.clone().filter(|_| !self.examples.is_protected()) {
            Some(p) => {
                if self.save_to(&p)
                    && let Some(action) = then
                {
                    self.perform(action);
                }
            }
            None => self.save_as_then(then),
        }
    }

    /// Asks where to save the circuit, and runs `then` once it is saved.
    #[cfg(not(target_arch = "wasm32"))]
    fn save_as_then(&mut self, then: Option<Pending>) {
        if let Some(ctx) = self.ctx.clone() {
            let own = self.examples.is_protected().then(examples::own_folder).flatten();
            desktop_files::save_as(&self.doc.file().name, own, then, ctx);
        }
    }

    /// Saves the circuit where the user has just said to, and runs what
    /// was waiting on the save.
    #[cfg(not(target_arch = "wasm32"))]
    fn take_save_path(&mut self) {
        let Some((path, then)) = desktop_files::take_save_path() else { return };
        if self.save_to(&path)
            && let Some(action) = then
        {
            self.perform(action);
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
                self.doc = Document::new(crate::model::UNTITLED);
                self.session = session::Session::default();
                self.edit = edit::EditState::default();
                self.inside.clear();
                self.path = None;
                #[cfg(not(target_arch = "wasm32"))]
                {
                    self.examples.opened(None).expect("there is nothing to take over");
                }
                #[cfg(target_arch = "wasm32")]
                {
                    self.download_name = None;
                }
                self.view = View::default();
                self.set_status("New circuit");
            }
            Pending::Open(Some(path)) => self.open_path(&path),
            // The dialog answers later, so that the window carries on
            // drawing while it is up: see `desktop_files`.
            Pending::Open(None) => {
                if let Some(ctx) = self.ctx.clone() {
                    #[cfg(target_arch = "wasm32")]
                    browser_files::open(ctx);
                    #[cfg(not(target_arch = "wasm32"))]
                    desktop_files::open(ctx);
                }
            }
            Pending::Quit => {
                self.allow_close = true;
            }
            #[cfg(all(feature = "updates", not(target_arch = "wasm32")))]
            Pending::Restart => {
                self.updates.restart(self.path.as_deref());
                self.allow_close = true;
            }
        }
    }

    // ---- Frame ---------------------------------------------------------

    fn routes(&mut self) -> &[NetRoute] {
        if self.routes.0 != self.shown().revision() {
            self.routes = (self.shown().revision(), route_all(self.shown().file()).into());
        }
        &self.routes.1
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let (new, open, save_as, save, tests, breakpoints, find) = ctx.input_mut(|i| {
            (
                i.consume_shortcut(&SHORTCUT_NEW),
                i.consume_shortcut(&SHORTCUT_OPEN),
                i.consume_shortcut(&SHORTCUT_SAVE_AS),
                i.consume_shortcut(&SHORTCUT_SAVE),
                i.consume_shortcut(&testing::SHORTCUT_TESTS),
                i.consume_shortcut(&breakpoints::SHORTCUT_BREAKPOINTS),
                i.consume_shortcut(&find::SHORTCUT_FIND),
            )
        });
        if find {
            self.open_find();
        }
        if breakpoints {
            self.toggle_breakpoints();
        }
        if tests {
            self.toggle_tests();
        }
        if new {
            self.request(Pending::New);
        }
        if open {
            self.request(Pending::Open(None));
        }
        #[cfg(not(target_arch = "wasm32"))]
        if save_as {
            self.save_as_then(None);
        } else if save {
            self.save_then(None);
        }
        // In the browser both ask for a name (see [`web_save`]).
        #[cfg(target_arch = "wasm32")]
        if save || save_as {
            self.ask_save(None);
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
                #[cfg(not(target_arch = "wasm32"))]
                self.recent_menu(ui);
                self.examples_menu(ui);
                if ui
                    .button("Import...")
                    .on_hover_text("A circuit made with Digital (.dig) or Logisim (.circ)")
                    .clicked()
                {
                    self.pick_import();
                }
                #[cfg(not(target_arch = "wasm32"))]
                {
                    if ui
                        .add(
                            egui::Button::new("Save").shortcut_text(ui.ctx().format_shortcut(&SHORTCUT_SAVE)),
                        )
                        .clicked()
                    {
                        self.save_then(None);
                    }
                    if ui
                        .add(
                            egui::Button::new("Save As...")
                                .shortcut_text(ui.ctx().format_shortcut(&SHORTCUT_SAVE_AS)),
                        )
                        .clicked()
                    {
                        self.save_as_then(None);
                    }
                    ui.checkbox(&mut self.examples.development, "Development mode").on_hover_text(
                        "Save changes to the example circuits in place. Otherwise they are protected: saved, an \
                         example becomes a circuit of your own",
                    );
                }
                #[cfg(target_arch = "wasm32")]
                if ui
                    .add(egui::Button::new("Save...").shortcut_text(ui.ctx().format_shortcut(&SHORTCUT_SAVE)))
                    .on_hover_text("As a download, under a name you give")
                    .clicked()
                {
                    self.ask_save(None);
                }
                ui.separator();
                if ui
                    .button("Export picture...")
                    .on_hover_text("As SVG, PNG or PDF, large print too")
                    .clicked()
                {
                    self.picture.open = true;
                }
                #[cfg(not(target_arch = "wasm32"))]
                if ui
                    .button("Compile...")
                    .on_hover_text("As a Rust program that runs the circuit as fast as it can")
                    .clicked()
                {
                    self.compile.open = true;
                }
                ui.menu_button("Plugins", |ui| self.plugins_menu(ui));
                // A browser tab closes itself; the page has no window to close.
                #[cfg(not(target_arch = "wasm32"))]
                {
                    ui.separator();
                    if ui.button("Quit").clicked() {
                        ui.ctx().send_viewport_cmd(ViewportCommand::Close);
                    }
                }
            });
            ui.menu_button("Edit", |ui| self.edit_menu(ui));
            ui.menu_button("Simulation", |ui| self.simulation_menu(ui));
            ui.menu_button("View", |ui| {
                if ui.add(egui::Button::new("Fit circuit").shortcut_text("F")).clicked() {
                    self.fit_pending = true;
                }
                let label = if self.panel { "Show schematic" } else { "Show front panel" };
                if ui.add(egui::Button::new(label).shortcut_text("P")).clicked() {
                    self.toggle_panel();
                }
                let label = if self.waves_view.open { "Hide waveforms" } else { "Show waveforms" };
                if ui.add(egui::Button::new(label).shortcut_text("W")).clicked() {
                    self.toggle_waves();
                }
                ui.menu_button("Memories", |ui| self.memories_menu(ui))
                    .response
                    .on_hover_text("See what a RAM, ROM or EEPROM holds");
                if ui.button("Show monitors").on_hover_text("Reopen closed monitor windows").clicked() {
                    self.show_screens();
                }
                if ui
                    .button("Show terminals")
                    .on_hover_text("Reopen closed serial terminal windows")
                    .clicked()
                {
                    self.show_terminals();
                }
                if ui
                    .button("Show cassette decks")
                    .on_hover_text("Reopen closed cassette deck windows")
                    .clicked()
                {
                    self.decks.values_mut().for_each(|open| *open = true);
                }
                if ui
                    .button("Show MIDI windows")
                    .on_hover_text("Reopen closed MIDI keyboard and log windows")
                    .clicked()
                {
                    self.show_midi();
                }
                if ui
                    .button("Show mouse and joystick windows")
                    .on_hover_text("Reopen closed mouse and joystick windows")
                    .clicked()
                {
                    self.show_controls();
                }
                ui.separator();
                ui.label("Theme");
                for t in ThemeChoice::ALL {
                    if ui.radio(self.theme == t, t.label()).clicked() {
                        self.theme = t;
                        t.apply(ui.ctx());
                    }
                }
                ui.separator();
                ui.label("Schematic lines and labels");
                for (weight, name) in WEIGHTS {
                    if ui
                        .radio(self.weight == weight, name)
                        .on_hover_text("Thicker lines and larger labels on the schematic, at any zoom")
                        .clicked()
                    {
                        self.weight = weight;
                    }
                }
                ui.separator();
                ui.label("Text and icon size");
                let ctx = ui.ctx().clone();
                let mut scale = ctx.zoom_factor();
                let slider = egui::Slider::new(&mut scale, UI_SCALE_RANGE)
                    .step_by(0.05)
                    .custom_formatter(|v, _| format!("{:.0}%", v * 100.0));
                if ui.add(slider).on_hover_text("Ctrl + / Ctrl - / Ctrl 0").changed() {
                    ctx.set_zoom_factor(scale);
                }
                if ui.add(egui::Button::new("Larger").shortcut_text("Ctrl +")).clicked() {
                    ctx.set_zoom_factor((scale + 0.1).min(*UI_SCALE_RANGE.end()));
                }
                if ui.add(egui::Button::new("Smaller").shortcut_text("Ctrl -")).clicked() {
                    ctx.set_zoom_factor((scale - 0.1).max(*UI_SCALE_RANGE.start()));
                }
                if ui.add(egui::Button::new("Normal size").shortcut_text("Ctrl 0")).clicked() {
                    ctx.set_zoom_factor(1.0);
                }
            });
            ui.menu_button("Help", |ui| {
                if ui
                    .button("User guide")
                    .on_hover_text("Tutorials and the parts reference, on the web")
                    .clicked()
                {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(USER_GUIDE));
                    ui.close();
                }
                if ui.add(egui::Button::new("Keyboard shortcuts").shortcut_text("F1")).clicked() {
                    self.show_help = true;
                }
                #[cfg(all(feature = "updates", not(target_arch = "wasm32")))]
                self.updates_menu(ui);
                ui.separator();
                if ui.button("About").on_hover_text("This version, and what it was built from").clicked() {
                    self.show_about = true;
                }
            });
        });
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            // The right end first, so that a long status is cut off before it.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(format!("{:.0}%", self.view.scale / View::default().scale * 100.0));
                ui.separator();
                let f = self.shown().file();
                ui.label(format!("{} parts, {} nets", f.parts.len(), f.nets.len()));
                #[cfg(not(target_arch = "wasm32"))]
                if self.examples.development {
                    ui.separator();
                    ui.label("Development mode")
                        .on_hover_text("Examples are saved in place. File > Development mode turns it off");
                } else if self.examples.is_protected() {
                    ui.separator();
                    ui.label("Example")
                        .on_hover_text("It is protected: saved, it becomes a circuit of your own");
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let text = match &self.status {
                        Some((text, true)) => egui::RichText::new(text).color(self.theme.palette().error),
                        Some((text, false)) => text.into(),
                        None => "Ready".into(),
                    };
                    // The pointer over it shows all of one that is cut off.
                    let status = ui.add(egui::Label::new(text).truncate());
                    // Read out when it changes.
                    ui.ctx().accesskit_node_builder(status.id, |node| {
                        node.set_live(egui::accesskit::Live::Polite);
                    });
                });
            });
        });
    }

    fn canvas(&mut self, ui: &mut egui::Ui) {
        let (response, painter) = ui.allocate_painter(ui.available_size(), Sense::click_and_drag());
        let canvas = response.rect;
        self.canvas_rect = canvas;
        // For screen readers: what it is, and the selection in words.
        let label = if self.panel { "Front panel" } else { "Schematic" };
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Canvas, true, label));
        let description = self.describe();
        ui.ctx().accesskit_node_builder(response.id, |node| node.set_description(description));
        if response.has_focus() {
            // The arrow keys move the selection, not the focus.
            let filter =
                egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() };
            ui.memory_mut(|m| m.set_focus_lock_filter(response.id, filter));
        }

        if self.fit_pending {
            let bounds = if self.panel { panel_bounds(&self.doc) } else { document_bounds(self.shown()) };
            if let Some((min, max)) = bounds {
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

        match self.tool() {
            _ if !self.inside.is_empty() => self.inside_input(&response, canvas),
            Tool::Edit => self.canvas_input(ui, &response, canvas),
            Tool::Interact => self.interact_input(ui, &response, canvas),
        }
        // Enter in a field gives up its focus, and is not for the canvas.
        let on_canvas = self.focused.is_none_or(|id| id == response.id);
        self.canvas_keys(ui.ctx(), canvas, on_canvas);

        self.routes();
        let routes = self.routes.1.clone();
        let highlight = self.highlight();
        let mut drawn = std::mem::take(&mut self.drawn);
        let prefix = self.full_name("");
        let scene = Scene {
            doc: self.shown(),
            routes: &routes,
            palette: self.theme.palette(),
            view: self.view,
            canvas,
            selection: &self.edit.selection,
            selected_wire: self.edit.selected_wire.as_ref(),
            highlight: &highlight,
            hovered_pin: self.edit.hovered_pin.as_ref(),
            net_look: &|net| self.session.look(&self.full_name(net)),
            part_value: &|name| self.shown_value(name),
            part_face: &|name| self.session.part_face(self.shown().file(), &prefix, name),
            panel: self.panel,
            grid: true,
            weight: self.weight,
        };
        scene.draw_changed(&painter, &mut drawn);
        self.drawn = drawn;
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
                #[cfg(not(target_arch = "wasm32"))]
                self.save_then(Some(action));
                #[cfg(target_arch = "wasm32")]
                self.ask_save(Some(action));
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
        self.take_back();
        let ctx = ui.ctx().clone();
        self.ctx.get_or_insert_with(|| ctx.clone());
        self.focused = ctx.memory(|m| m.focused());
        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close && self.doc.is_dirty() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.pending = Some(Pending::Quit);
        }
        if self.allow_close {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        #[cfg(target_arch = "wasm32")]
        match browser_files::take_opened() {
            Some(Ok((name, text))) => self.open_text(&name, &text),
            Some(Err(e)) => self.set_error(e),
            None => {}
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(path) = desktop_files::take_opened() {
            self.open_path(&path);
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.take_save_path();
        #[cfg(not(target_arch = "wasm32"))]
        self.take_exported_picture();
        #[cfg(not(target_arch = "wasm32"))]
        self.take_saved_waves();
        self.take_loaded_plugin();
        self.take_picked_subcircuit();
        self.panel_keys(&ctx);
        self.handle_shortcuts(&ctx);
        self.edit_shortcuts(&ctx);
        self.simulation_keys(&ctx);
        self.simulate(&ctx);
        self.report_plugin_errors();
        egui::Panel::top("menu").show(ui, |ui| self.menu_bar(ui));
        egui::Panel::top("toolbar").show(ui, |ui| self.toolbar(ui));
        if !self.inside.is_empty() {
            egui::Panel::top("inside").show(ui, |ui| self.inside_bar(ui));
        }
        egui::Panel::bottom("status").show(ui, |ui| self.status_bar(ui));
        if self.waves_view.open {
            egui::Panel::bottom("waves")
                .resizable(true)
                .default_size(180.0)
                .show(ui, |ui| self.waves_panel(ui));
        }
        egui::Panel::left("palette").resizable(true).default_size(130.0).show(ui, |ui| {
            // A running circuit cannot be edited.
            let editable = self.is_editable();
            ui.add_enabled_ui(editable, |ui| self.palette_panel(ui));
        });
        egui::Panel::right("properties").resizable(true).default_size(220.0).show(ui, |ui| {
            // A part can have many pins, and a net many parts.
            egui::ScrollArea::vertical()
                .id_salt("properties_scroll")
                .auto_shrink(false)
                .show(ui, |ui| self.properties_panel(ui));
        });
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| self.canvas(ui));
        if ctx.input(|i| i.key_pressed(egui::Key::F1)) {
            self.show_help = !self.show_help;
        }
        self.help_window(&ctx);
        self.about_window(&ctx);
        self.find_window(&ctx);
        self.make_subcircuit_window(&ctx);
        self.tests_window(&ctx);
        self.truth_window(&ctx);
        self.breakpoints_window(&ctx);
        self.screen_windows(&ctx);
        self.serial_windows(&ctx);
        self.memory_windows(&ctx);
        self.deck_windows(&ctx);
        self.socket_windows(&ctx);
        self.midi_windows(&ctx);
        self.control_windows(&ctx);
        self.picture_window(&ctx);
        self.import_window(&ctx);
        #[cfg(not(target_arch = "wasm32"))]
        self.compile_window(&ctx);
        #[cfg(all(feature = "updates", not(target_arch = "wasm32")))]
        self.updates_windows(&ctx);
        self.confirm_dialog(&ctx);
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.recovery_dialog(&ctx);
            self.keep_changes(&ctx);
        }
        #[cfg(target_arch = "wasm32")]
        self.save_dialog(&ctx);
        self.update_title(&ctx);
        self.drawn.check_letters(&ctx);
        if self.lends && !ctx.will_discard() {
            self.session.lend();
        }
    }

    /// Has the simulator back from where it ran since the last frame, and
    /// says what came of it.
    fn take_back(&mut self) {
        let result = self.session.take_back();
        self.advanced(result);
    }
}

/// Where Help > User guide goes.
const USER_GUIDE: &str = "https://github.com/ellisgl/digilogisim/blob/main/docs/guide/README.md";

/// Shortcuts listed in the Help window.
const SHORTCUTS: &[(&str, &[(&str, &str)])] = &[
    ("Files", &[("Ctrl+N", "New"), ("Ctrl+O", "Open"), ("Ctrl+S", "Save"), ("Ctrl+Shift+S", "Save as")]),
    (
        "Editing",
        &[
            ("Enter", "Place the part chosen in the palette at the pointer or view center"),
            ("Esc", "Cancel placing, or clear the selection"),
            ("Drag to the right", "Select what is inside the box (Shift: add to the selection)"),
            ("Drag to the left", "Select also what the box touches"),
            ("[ / ]", "Select the previous / next part"),
            ("N", "Highlight the net of the selected part's first pin, then of the next"),
            ("Enter / Backspace", "Look inside the selected subcircuit or memory / go back out"),
            ("Arrows", "Move the selection (Shift: 5 units)"),
            ("R", "Rotate the selection"),
            ("Y", "Mirror the selected parts left to right"),
            ("Delete", "Delete the selection or the selected wire"),
            ("Ctrl+Z / Ctrl+Shift+Z", "Undo / redo"),
            ("Ctrl+X / C / V", "Cut / copy / paste"),
            ("Ctrl+A", "Select all"),
            ("Ctrl+F", "Find parts, nets, tunnels and text by name"),
        ],
    ),
    (
        "Simulation",
        &[
            ("Space", "Run / pause (a running circuit cannot be edited)"),
            (".", "Step to the next event"),
            (",", "Step clock: run to the next rising edge, or as many as are set"),
            ("B", "Go back to an earlier moment"),
            ("T", "Flip the selected switches"),
            ("E / I", "Edit tool / Interact tool"),
            ("Ctrl+T", "Show / hide the tests"),
            ("Ctrl+B", "Show / hide the breakpoints"),
            ("W", "Show / hide the waveforms"),
        ],
    ),
    (
        "View",
        &[
            ("F", "Fit the circuit in the window"),
            ("P", "Show the front panel, or the schematic again"),
            ("Scroll, right or middle drag", "Pan"),
            ("Ctrl + scroll", "Zoom the schematic"),
            ("Ctrl + / Ctrl - / Ctrl 0", "Larger / smaller / normal text and icons"),
            ("Tab", "Move between controls"),
            ("F1", "This list"),
        ],
    ),
];

impl EditorApp {
    fn help_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_help;
        egui::Window::new("Keyboard shortcuts").open(&mut open).collapsible(false).show(ctx, |ui| {
            for (group, keys) in SHORTCUTS {
                ui.strong(*group);
                egui::Grid::new(*group).num_columns(2).spacing([16.0, 4.0]).show(ui, |ui| {
                    for (key, what) in *keys {
                        ui.monospace(*key);
                        ui.label(*what);
                        ui.end_row();
                    }
                });
                ui.add_space(6.0);
            }
        });
        self.show_help = open;
    }

    /// The current preferences, for saving.
    pub fn settings(&self, ctx: &egui::Context) -> Settings {
        Settings {
            theme: self.theme,
            ui_scale: ctx.zoom_factor(),
            speed: self.session.speed,
            canvas_weight: self.weight,
            plugins: self.plugins.clone(),
            #[cfg(not(target_arch = "wasm32"))]
            compile_source: self.compile.source.clone(),
            #[cfg(target_arch = "wasm32")]
            compile_source: None,
            #[cfg(not(target_arch = "wasm32"))]
            development: self.examples.development,
            #[cfg(target_arch = "wasm32")]
            development: false,
            #[cfg(not(target_arch = "wasm32"))]
            recent: self.recent.paths().to_vec(),
            #[cfg(target_arch = "wasm32")]
            recent: Vec::new(),
            #[cfg(all(feature = "updates", not(target_arch = "wasm32")))]
            updates: self.updates.settings.clone(),
            #[cfg(not(all(feature = "updates", not(target_arch = "wasm32"))))]
            updates: UpdateSettings::default(),
        }
    }
}

impl eframe::App for EditorApp {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        if let Some(ctx) = &self.ctx {
            eframe::set_value(storage, SETTINGS_KEY, &self.settings(ctx));
        }
    }

    fn on_exit(&mut self) {
        self.take_back();
        self.session.keep();
        // The user was asked about unsaved changes before it came to this.
        #[cfg(not(target_arch = "wasm32"))]
        self.recovery.clear();
        #[cfg(all(feature = "updates", not(target_arch = "wasm32")))]
        self.updates.finish();
    }

    #[cfg_attr(target_arch = "wasm32", expect(unused_variables))]
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        // A browser does not say how often the screen refreshes.
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(work) = frame.info().cpu_usage
            && let Some(monitor) = frame.winit_window().and_then(|w| w.current_monitor())
            && let Some(rate) = monitor.refresh_rate_millihertz().filter(|&r| r > 0)
        {
            let refresh = std::time::Duration::from_secs_f64(1e3 / f64::from(rate));
            let took = self.frame_began.map_or(refresh, |t| t.elapsed());
            self.session.fit_frame(std::time::Duration::from_secs_f32(work.max(0.0)), took, refresh);
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.frame_began = Some(std::time::Instant::now());
        }
        self.frame(ui);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_a_file_after_drawing_shows_its_wires() {
        let mut app = EditorApp::for_tests();
        assert!(app.routes().is_empty(), "the empty circuit has no wires");
        app.open_path(Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/counter.ron")));
        assert!(!app.routes().is_empty(), "wires of the opened file, not the cached empty ones");
    }

    /// The simulation runs on between frames, and is back for the next one
    /// and whenever the circuit is closed.
    #[test]
    fn frames_have_the_simulator_to_themselves() {
        let folder = std::env::temp_dir().join(format!("dls-lent-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("diary.ron");
        let circuit = r#"Circuit(format_version: 5, name: "diary",
            nets: { "clk": 1, "a": 8, "next": 8, "one": 8, "we": 1, "q": 8 },
            parts: {
                "clock": (kind: Clock(period: "1us"), pins: { "out": "clk" }, pos: (0, 0)),
                "one": (kind: Constant(width: 8, value: "1"), pins: { "out": "one" }, pos: (0, 6)),
                "we": (kind: Input(initial: "1"), pins: { "out": "we" }, pos: (0, 12)),
                "add": (kind: Adder(width: 8), pins: { "a": "a", "b": "one", "sum": "next" }, pos: (10, 12)),
                "reg": (kind: Register(width: 8, initial: "0"), pos: (20, 12),
                    pins: { "d": "next", "clk": "clk", "q": "a" }),
                "ram": (kind: Ram(addr_width: 8, data_width: 8), pos: (30, 4), saved: true,
                    pins: { "clk": "clk", "addr": "a", "d": "a", "we": "we", "q": "q" }),
            })"#;
        std::fs::write(&path, circuit).unwrap();
        let ctx = egui::Context::default();
        let mut app = EditorApp::for_tests();
        app.lends = true;
        let frame = |app: &mut EditorApp, key: Option<egui::Key>| {
            let press = |key| egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            };
            let input = egui::RawInput { events: key.map(press).into_iter().collect(), ..Default::default() };
            ctx.run_ui(input, |ui| app.frame(ui)).textures_delta.clear();
        };
        let save = folder.join("diary.ram.save.bin");
        for _ in 0..3 {
            let _ = std::fs::remove_file(&save);
            app.open_path(&path);
            // More than it can do, so that there is always something left.
            app.session.speed = 1000 * dls_core::SEC;
            frame(&mut app, None);
            assert!(app.session.sim().is_some(), "paused");
            let time = app.time();
            for _ in 0..3 {
                frame(&mut app, Some(egui::Key::Space));
                assert!(app.session.running && app.session.sim().is_none(), "{:?}", app.status);
                // A frame that reads and changes it.
                frame(&mut app, Some(egui::Key::T));
                assert!(app.session.sim().is_none());
                frame(&mut app, Some(egui::Key::Space));
                assert!(!app.session.running && app.time() > time);
            }
            let paused = app.time();
            frame(&mut app, None);
            assert_eq!(app.time(), paused);
            // Closed while it runs: what the memory holds is kept.
            frame(&mut app, Some(egui::Key::Space));
            assert!(app.session.sim().is_none() && !save.exists());
            app.open_path(&path);
            assert_eq!(std::fs::read(&save).unwrap(), (0..=255).collect::<Vec<u8>>());
        }
        std::fs::remove_dir_all(folder).unwrap();
    }
}
