//! The window a compiled circuit runs in.
//!
//! [`run`] takes a [`Kernel`] running the code generated for a circuit and
//! runs it on a thread of its own, in step with the wall clock (or as
//! close to it as it can get), while the window shows the circuit's
//! screens, serial terminals and front panel, sends what is typed to its
//! keyboards or to a terminal, lets its joysticks, mice, switches and
//! buttons be used and plays its speakers. Its Machine menu
//! starts the machine again, with other images in its memories if asked.
//! What its saved memories hold is kept from one run to the next.
//!
//! In a browser, built for WebAssembly, [`start_web`] does the same on a
//! page's canvas. There are no threads there: the kernel runs a slice at
//! a time between the window's pictures instead.

mod memories;
mod pads;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(not(target_arch = "wasm32"))]
use std::thread::JoinHandle;

use web_time::{Duration, Instant};

use dls_compile::kernel::{Code, Kernel, KernelError};
use dls_core::{SEC, Time, Value};
use dls_format::{CircuitFile, ImageFile, Netlist, PartKind, PortDir, storage};
use dls_gui::audio::{AudioOut, mix};
use dls_gui::bindings::{self, Bindings};
use dls_gui::canvas::{Face, Scene, View, WireLook, panel_bounds};
use dls_gui::deck::{self, DeckStatus};
use dls_gui::devices::{ScreenTexture, TextScreen, face, typed_and_pasted};
use dls_gui::gamepads::GamePads;
use dls_gui::model::Document;
use dls_gui::panel::{
    deck_key_at, flipped, held_input, initial_input, is_keypad, keypad_key_at, momentary, part_at, poked,
    switch_bit_at,
};
use dls_gui::saves::{Place, Saves, SlotAction};
use dls_gui::sockets::{self, Socket};
use dls_gui::terminal::{Controls, PortAction, PortStatus};
use dls_gui::theme::ThemeChoice;
use dls_parts::io::{Deck, Keypad, MidiOut, SerialPort, Speaker};
use eframe::egui::{self, Rect};
use memories::{Asked, Memories};
use pads::Pads;
use parking_lot::Mutex;
#[cfg(not(target_arch = "wasm32"))]
use parking_lot::MutexGuard;

/// Simulated time run at a go: between two, the window may look at the
/// circuit.
const SLICE: Time = SEC / 1000;

/// How far a run may fall behind the wall clock before it gives up the
/// time owed: past that, it runs slower than real time rather than racing
/// to catch up.
const MAX_BEHIND: Duration = Duration::from_millis(100);

/// How long each measurement of the speed shown takes.
const RATE_WINDOW: Duration = Duration::from_millis(500);

/// The time between two pictures of the window, at most: about 60 a
/// second, where nothing else (a display's refresh) holds it to that.
#[cfg(not(target_arch = "wasm32"))]
const REPAINT: Duration = Duration::from_millis(15);

/// In a browser, a picture at every refresh of the screen, which holds it
/// to that. The wait counts from the end of a picture, so that any at all
/// can miss the next refresh, and the kernel stands still until the one
/// after.
#[cfg(target_arch = "wasm32")]
const REPAINT: Duration = Duration::ZERO;

/// In a browser, the wall time each picture may spend running the kernel:
/// what is left of a frame at 60 a second goes to drawing. A run that
/// needs more falls behind and runs slower than real time.
#[cfg(target_arch = "wasm32")]
const FRAME_BUDGET: Duration = Duration::from_millis(12);

/// Builds the kernel for a circuit, to start it again.
type Build<C> = fn(Netlist) -> Result<Kernel<C>, KernelError>;

/// A kernel that runs `netlist` with the generated code `C`.
fn build<C: Code + Default>(netlist: Netlist) -> Result<Kernel<C>, KernelError> {
    Kernel::with_code(netlist, C::default())
}

/// Runs `kernel`, built from `file`, in a window until the window is
/// closed. The circuit's saved memories are kept in the folder `saves`, or
/// with `None` beside the program.
#[cfg(not(target_arch = "wasm32"))]
pub fn run<C: Code + Default + Send + 'static>(
    kernel: Kernel<C>,
    file: CircuitFile,
    saves: Option<std::path::PathBuf>,
) -> eframe::Result {
    let program = std::env::current_exe().ok();
    let place = match (saves, &program) {
        (Some(folder), Some(program)) => Some(folder.join(program.file_name().unwrap_or_default())),
        (Some(folder), None) => Some(folder.join(&file.name)),
        (None, _) => program,
    };
    let place = place.as_deref().map(Place::beside);
    let title = file.name.clone();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(&title)
            .with_inner_size([820.0, 560.0])
            .with_min_inner_size([320.0, 240.0]),
        ..Default::default()
    };
    eframe::run_native(
        &title,
        options,
        Box::new(move |_| {
            Ok(Box::new(Window::new(kernel, file, build, place).with_gamepads(GamePads::plugged_in())))
        }),
    )
}

/// The simulated time due at each moment of the wall clock: as much as
/// has passed since a starting point, less any time given up.
struct Pace {
    wall: Instant,
    sim: Time,
}

impl Pace {
    fn new(wall: Instant, sim: Time) -> Pace {
        Pace { wall, sim }
    }

    /// The simulated time due at `wall`, for a run that has reached `now`.
    /// A run more than [`MAX_BEHIND`] behind gives up the time it owes
    /// past that.
    fn due(&mut self, wall: Instant, now: Time) -> Time {
        let due = self.sim + time_of(wall.saturating_duration_since(self.wall));
        let cap = now + time_of(MAX_BEHIND);
        if due > cap {
            (self.wall, self.sim) = (wall, cap);
            return cap;
        }
        due
    }
}

fn time_of(d: Duration) -> Time {
    d.as_nanos() as Time * dls_core::NS
}

/// What the run's thread and the window share.
struct Shared<C: Code> {
    kernel: Kernel<C>,
    /// Why the run stopped, if it did.
    error: Option<String>,
}

/// The page's canvas a circuit runs on in a browser.
#[cfg(target_arch = "wasm32")]
pub const CANVAS: &str = "digilogisim";

/// Runs `kernel`, built from `file`, on the page's canvas (the one with
/// id [`CANVAS`]), or shows `Err`'s reason on the page if the circuit
/// could not be built. An element with id `loading` is taken away once
/// it runs, or shows why it could not start.
#[cfg(target_arch = "wasm32")]
pub async fn start_web<C: Code + Default + Send + 'static>(
    circuit: Result<(Kernel<C>, CircuitFile), String>,
) -> Result<(), wasm_bindgen::JsValue> {
    use wasm_bindgen::JsCast;
    let document = web_sys::window().and_then(|w| w.document()).ok_or("no document")?;
    let say = |text: &str| {
        if let Some(loading) = document.get_element_by_id("loading") {
            loading.set_text_content(Some(text));
        }
    };
    let (kernel, file) = match circuit {
        Ok(circuit) => circuit,
        Err(e) => {
            say(&format!("The circuit could not start: {e}"));
            return Err(e.into());
        }
    };
    let canvas = document
        .get_element_by_id(CANVAS)
        .ok_or("the page has no canvas called digilogisim")?
        .dyn_into::<web_sys::HtmlCanvasElement>()?;
    let place = Some(Place::in_browser(&file.name));
    let started = eframe::WebRunner::new()
        .start(
            canvas,
            eframe::WebOptions::default(),
            Box::new(move |_| {
                Ok(Box::new(Window::new(kernel, file, build, place).with_gamepads(GamePads::plugged_in())))
            }),
        )
        .await;
    match &started {
        Ok(()) => {
            if let Some(loading) = document.get_element_by_id("loading") {
                loading.remove();
            }
        }
        Err(e) => say(&format!("The circuit could not start: {e:?}")),
    }
    started
}

/// Runs the kernel in step with the wall clock until `stop` is set or it
/// fails.
#[cfg(not(target_arch = "wasm32"))]
fn drive<C: Code>(shared: &Mutex<Shared<C>>, stop: &AtomicBool) {
    let mut pace = Pace::new(Instant::now(), shared.lock().kernel.now());
    while !stop.load(Ordering::Relaxed) {
        let mut s = shared.lock();
        if s.error.is_some() {
            return;
        }
        let now = s.kernel.now();
        let due = pace.due(Instant::now(), now);
        if due <= now {
            drop(s);
            std::thread::sleep(Duration::from_micros(500));
            continue;
        }
        if let Err(e) = s.kernel.run_until(due.min(now + SLICE)) {
            s.error = Some(e.to_string());
            return;
        }
        // The window, if it is waiting, goes next.
        MutexGuard::unlock_fair(s);
    }
}

/// A run's speed, measured about twice a second: simulated time per real
/// time, and the pictures its screens draw per second.
#[derive(Default)]
struct Rate {
    mark: Option<(Instant, Time, u64)>,
    speed: Option<f64>,
    fps: Option<f64>,
}

impl Rate {
    fn measure(&mut self, wall: Instant, now: Time, frames: u64) {
        match self.mark {
            Some((then, sim, drawn)) if wall.duration_since(then) >= RATE_WINDOW => {
                let secs = wall.duration_since(then).as_secs_f64();
                self.speed = Some(now.saturating_sub(sim) as f64 / SEC as f64 / secs);
                self.fps = Some(frames.saturating_sub(drawn) as f64 / secs);
                self.mark = Some((wall, now, frames));
            }
            Some(_) => {}
            None => self.mark = Some((wall, now, frames)),
        }
    }

    fn text(&self) -> String {
        let Some(speed) = self.speed else { return "Starting".into() };
        match self.fps {
            Some(fps) if fps > 0.0 => format!("{speed:.2}x real time, {fps:.0} frames a second"),
            _ => format!("{speed:.2}x real time"),
        }
    }
}

/// Builds the kernel for the circuit in `file`, its saved memories starting
/// with what is kept of them where `saves` has them, with the cards the user
/// put in there and what they write-protected.
fn power_on<C: Code>(
    file: &CircuitFile,
    build: Build<C>,
    saves: &Saves,
) -> Result<(Kernel<C>, Saves), String> {
    let mut netlist = file.netlist().map_err(|e| e.to_string())?;
    let saves = saves.reopen(&mut netlist);
    Ok((build(netlist).map_err(|e| e.to_string())?, saves))
}

/// The circuit's front panel, as the window shows it.
struct Panel {
    doc: Document,
    view: View,
    /// The switches and buttons as set, by part name.
    inputs: BTreeMap<String, Value>,
    /// The button held down, if one is.
    held: Option<String>,
    /// Let go of the button at the next frame: it was pressed and let go
    /// in one.
    release_next: bool,
    /// What the lights and probes show, and the displays' faces, as last
    /// read from the kernel.
    values: BTreeMap<String, Value>,
    faces: BTreeMap<String, Face>,
    /// What was asked of a cassette deck, by its name, for the window to do.
    deck: Option<(String, deck::Asked)>,
    /// The ROM or card slot that was clicked, for the window to open its own.
    socket: Option<String>,
    /// The keys and game pad buttons that work its parts.
    keys: Bindings,
}

impl Panel {
    fn new(file: CircuitFile) -> Panel {
        Panel {
            doc: Document::from_file(file),
            view: View::default(),
            inputs: BTreeMap::new(),
            held: None,
            release_next: false,
            values: BTreeMap::new(),
            faces: BTreeMap::new(),
            deck: None,
            socket: None,
            keys: Bindings::default(),
        }
    }

    /// Reads what the panel's parts show from the kernel.
    fn read<C: Code>(&mut self, kernel: &Kernel<C>, saves: &Saves, images: &BTreeMap<String, ImageFile>) {
        // The eye blends about 1/25 s of light.
        let window = (SEC / 25).min(dls_parts::io::lamps::PERSISTENCE);
        self.values.clear();
        self.faces.clear();
        for (name, _) in self.doc.layout(true) {
            let Some(entry) = self.doc.part(&name) else { continue };
            if matches!(
                entry.kind,
                PartKind::Led | PartKind::Probe { .. } | PartKind::Port { dir: PortDir::Out, .. }
            ) && let Some(n) = entry.pins.get("in").and_then(|net| kernel.net(net))
            {
                self.values.insert(name.clone(), Value::from_u64(kernel.net_width(n), kernel.value(n)));
            }
            if Socket::of(&entry.kind).is_some() {
                let holds = sockets::holds(&entry.kind, &name, saves, images);
                self.faces.insert(name, Face::Socket { holds });
                continue;
            }
            let part = kernel.component(&name).and_then(|c| c.as_any());
            if let Some(face) = part.and_then(|p| face(p, kernel.now(), window)) {
                let face = face.with_tape(&name, saves);
                self.faces.insert(name, face);
            }
        }
    }

    /// The value shown on a part: a switch's setting, a light's input.
    fn value(&self, name: &str) -> Option<Value> {
        let entry = self.doc.part(name)?;
        match &entry.kind {
            PartKind::Input { .. }
            | PartKind::Port { dir: PortDir::In, .. }
            | PartKind::Button { .. }
            | PartKind::Throw { .. } => {
                Some(self.inputs.get(name).cloned().unwrap_or_else(|| initial_input(&entry.kind)))
            }
            _ => self.values.get(name).cloned(),
        }
    }

    /// Sets switch or button `name` to `value`.
    fn set<C: Code>(&mut self, s: &mut Shared<C>, name: &str, value: Value) {
        let Some(bits) = value.to_u64() else { return };
        match s.kernel.set_input(name, bits) {
            Ok(()) => {
                self.inputs.insert(name.to_string(), value);
            }
            Err(e) => s.error = Some(e.to_string()),
        }
    }

    /// Sets the switches of a machine just started as they are on the
    /// panel. A button that was held is let go.
    fn power_on<C: Code>(&mut self, s: &mut Shared<C>) {
        if let Some(held) = self.held.take() {
            self.inputs.remove(&held);
        }
        self.release_next = false;
        for (name, value) in self.inputs.clone() {
            self.set(s, &name, value);
        }
        // A keypad's key is down as long as the one that works it.
        for (name, _) in self.doc.layout(true) {
            if let Some(key) = self.keys.held(&name)
                && self.doc.part(&name).is_some_and(|e| is_keypad(&e.kind))
            {
                hold_key(s, &name, Some(key));
            }
        }
    }

    /// The key of button or switch `name`, or of its switch or key `place`,
    /// went down, or up.
    fn key<C: Code>(&mut self, s: &mut Shared<C>, name: &str, place: Option<u32>, down: bool) {
        let Some(kind) = self.doc.part(name).map(|e| e.kind.clone()) else { return };
        if is_keypad(&kind) {
            hold_key(s, name, self.keys.held(name));
            return;
        }
        let next = match (momentary(&kind), down) {
            (true, true) => Some(held_input(&kind)),
            (true, false) => Some(initial_input(&kind)),
            (false, true) if place.is_some() => {
                self.value(name).zip(place).map(|(current, bit)| flipped(&current, bit))
            }
            (false, true) => self.value(name).and_then(|current| poked(&kind, &current)),
            (false, false) => None,
        };
        if let Some(next) = next {
            self.set(s, name, next);
        }
    }

    /// Presses the button, or flips the switch, at `at`.
    fn press<C: Code>(&mut self, s: &mut Shared<C>, rect: Rect, at: egui::Pos2) {
        let Some(name) = part_at(&self.doc, &self.view, rect, at) else { return };
        let Some(kind) = self.doc.part(&name).map(|e| e.kind.clone()) else { return };
        if momentary(&kind) {
            self.set(s, &name, held_input(&kind));
            self.held = Some(name);
            return;
        }
        if is_keypad(&kind) {
            if let Some(key) = keypad_key_at(&self.doc, &self.view, rect, at, &name, true) {
                hold_key(s, &name, Some(key));
                self.held = Some(name);
            }
            return;
        }
        if Socket::of(&kind).is_some() {
            self.socket = Some(name);
            return;
        }
        if let Some(Face::Deck { status, .. }) = self.faces.get(&name) {
            let key = deck_key_at(&self.doc, &self.view, rect, at, &name, status);
            self.deck = key.and_then(|key| key.asks(status)).map(|asked| (name, asked));
            return;
        }
        let current = self.value(&name).unwrap_or_else(|| initial_input(&kind));
        let next = match switch_bit_at(&self.doc, &self.view, rect, at, &name, true) {
            Some(bit) => Some(flipped(&current, bit)),
            None => poked(&kind, &current),
        };
        if let Some(next) = next {
            self.set(s, &name, next);
        }
    }

    /// Lets go of the button held down, if any.
    fn release<C: Code>(&mut self, s: &mut Shared<C>) {
        if let Some(name) = self.held.take() {
            if self.doc.part(&name).is_some_and(|e| is_keypad(&e.kind)) {
                hold_key(s, &name, None);
                return;
            }
            let rest = initial_input(&self.doc.part(&name).map_or(PartKind::Led, |e| e.kind.clone()));
            self.set(s, &name, rest);
        }
    }

    /// True if [`Panel::pointer`] has something to do.
    fn busy(&self, pressed: Option<egui::Pos2>, released: bool) -> bool {
        pressed.is_some() || released || self.release_next
    }

    /// A press of the pointer at `pressed`, and its release. A button
    /// pressed and let go in one frame stays down until the next, for the
    /// circuit to see it.
    fn pointer<C: Code>(
        &mut self,
        s: &mut Shared<C>,
        rect: Rect,
        pressed: Option<egui::Pos2>,
        released: bool,
    ) {
        if std::mem::take(&mut self.release_next) {
            self.release(s);
        }
        if let Some(at) = pressed {
            self.press(s, rect, at);
        }
        if released {
            if pressed.is_some() {
                self.release_next = true;
            } else {
                self.release(s);
            }
        }
    }

    fn draw(&mut self, painter: &egui::Painter, rect: Rect) {
        if let Some((min, max)) = panel_bounds(&self.doc) {
            self.view.fit(rect, min, max);
        }
        let selection = BTreeSet::new();
        let scene = Scene {
            doc: &self.doc,
            routes: &[],
            palette: ThemeChoice::Dark.palette(),
            view: self.view,
            canvas: rect,
            selection: &selection,
            selected_wire: None,
            highlight: &Default::default(),
            hovered_pin: None,
            net_look: &|_| WireLook::Plain,
            part_value: &|name| self.value(name),
            part_face: &|name| self.faces.get(name).cloned(),
            panel: true,
            grid: false,
            weight: 1.0,
        };
        scene.draw(painter);
    }
}

/// Holds key `key` of keypad `name` down, or lets go with `None`.
fn hold_key<C: Code>(s: &mut Shared<C>, name: &str, key: Option<usize>) {
    let part = s.kernel.component_mut(name).and_then(|c| c.as_any_mut());
    if let Some(pad) = part.and_then(|p| p.downcast_mut::<Keypad>()) {
        pad.hold(key);
    }
    if let Err(e) = s.kernel.wake_part(name) {
        s.error = Some(e.to_string());
    }
}

/// A screen of the circuit, and its picture as last shown.
struct Screen {
    name: String,
    texture: ScreenTexture,
    /// Width over height.
    aspect: f32,
}

/// A serial port of the circuit, and the text it has sent.
struct Terminal {
    name: String,
    screen: TextScreen,
    controls: Controls,
    status: Option<PortStatus>,
}

/// What runs the kernel: a thread of its own, or, in a browser, the
/// window between its pictures.
#[cfg(not(target_arch = "wasm32"))]
struct Runner {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

#[cfg(target_arch = "wasm32")]
struct Runner {
    pace: Option<Pace>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Runner {
    fn start<C: Code + Send + 'static>(shared: &Arc<Mutex<Shared<C>>>) -> Runner {
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (shared, stop) = (Arc::clone(shared), Arc::clone(&stop));
            std::thread::spawn(move || drive(&shared, &stop))
        };
        Runner { stop, thread: Some(thread) }
    }

    /// Stops the kernel, for good.
    fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }

    /// Nothing to do: the thread runs the kernel.
    fn frame<C: Code>(&mut self, _: &mut Shared<C>) {}
}

#[cfg(target_arch = "wasm32")]
impl Runner {
    fn start<C: Code>(_: &Arc<Mutex<Shared<C>>>) -> Runner {
        Runner { pace: None }
    }

    /// Nothing to do: the kernel only runs in [`Runner::frame`].
    fn stop(&mut self) {}

    /// Runs the kernel toward the time due, a slice at a time, for at
    /// most [`FRAME_BUDGET`] of wall time.
    fn frame<C: Code>(&mut self, s: &mut Shared<C>) {
        if s.error.is_some() {
            return;
        }
        let start = Instant::now();
        let pace = self.pace.get_or_insert_with(|| Pace::new(start, s.kernel.now()));
        loop {
            let now = s.kernel.now();
            let due = pace.due(Instant::now(), now);
            if due <= now || start.elapsed() >= FRAME_BUDGET {
                return;
            }
            if let Err(e) = s.kernel.run_until(due.min(now + SLICE)) {
                s.error = Some(e.to_string());
                return;
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for Runner {
    fn drop(&mut self) {
        self.stop();
    }
}

/// What the keyboard works. A click on a terminal, a screen or the pad of
/// a joystick moves it there. The keys of the front panel's parts work
/// too, unless there is something typing goes to.
#[derive(Clone, Copy, Debug, PartialEq)]
enum KeysTo {
    /// The circuit's keyboards, if it has any.
    Keyboards,
    Terminal(usize),
    Joystick(usize),
    /// Only the front panel's parts.
    Panel,
}

struct Window<C: Code + Send + 'static> {
    shared: Arc<Mutex<Shared<C>>>,
    runner: Runner,
    /// The circuit, with the images its memories start with.
    file: CircuitFile,
    build: Build<C>,
    memories: Memories,
    /// The memories kept from run to run.
    saves: Saves,
    screens: Vec<Screen>,
    panel: Option<Panel>,
    keyboards: Vec<String>,
    terminals: Vec<Terminal>,
    /// The pads of its joysticks and mice.
    pads: Pads,
    keys_to: KeysTo,
    /// The cassette decks, by name.
    decks: Vec<String>,
    speakers: Vec<String>,
    synths: Vec<String>,
    audio: Option<AudioOut>,
    /// Why there is no sound, if there is none.
    audio_error: Option<String>,
    rate: Rate,
}

impl<C: Code + Send + 'static> Window<C> {
    /// `kernel` was built from `file`; with saved memories, one that starts
    /// with what is kept of them at `place` runs instead.
    fn new(kernel: Kernel<C>, file: CircuitFile, build: Build<C>, place: Option<Place>) -> Window<C> {
        let mut memories = Memories::new(&file);
        let (mut kernel, saves) = match power_on(&file, build, &Saves::at(place.clone())) {
            Ok((other, saves)) if !saves.is_empty() => (other, saves),
            Ok(_) => (kernel, Saves::at(place)),
            Err(e) => {
                memories.error = Some(e);
                (kernel, Saves::at(place))
            }
        };
        // Any part may show a picture or take keys: see `dls_core::Device`.
        let (mut screens, mut keyboards) = (Vec::new(), Vec::new());
        for name in kernel.devices() {
            let Some(device) = kernel.component_mut(&name).and_then(|c| c.device()) else { continue };
            if device.takes_keys() {
                keyboards.push(name.clone());
            }
            if device.picture().is_some() {
                screens.push(Screen { name, texture: ScreenTexture::default(), aspect: 4.0 / 3.0 });
            }
        }
        let terminals: Vec<Terminal> = kernel
            .parts_of_type("serial")
            .into_iter()
            .map(|name| Terminal {
                name,
                screen: TextScreen::default(),
                controls: Controls::default(),
                status: None,
            })
            .collect();
        let pads = Pads::new(&kernel);
        let keys_to = if !keyboards.is_empty() {
            KeysTo::Keyboards
        } else if !terminals.is_empty() {
            KeysTo::Terminal(0)
        } else if pads.has_joystick() {
            KeysTo::Joystick(0)
        } else {
            KeysTo::Keyboards
        };
        let decks = kernel.parts_of_type("cassette");
        let speakers = kernel.parts_of_type("speaker");
        let synths = kernel.parts_of_type("midi_out");
        let shared = Arc::new(Mutex::new(Shared { kernel, error: None }));
        let runner = Runner::start(&shared);
        Window {
            shared,
            runner,
            memories,
            saves,
            screens,
            panel: file.panel.is_some().then(|| Panel::new(file.clone())),
            file,
            build,
            keyboards,
            terminals,
            pads,
            keys_to,
            decks,
            speakers,
            synths,
            audio: None,
            audio_error: None,
            rate: Rate::default(),
        }
    }

    /// Has `gamepads` play the joysticks.
    fn with_gamepads(mut self, gamepads: GamePads) -> Window<C> {
        self.pads.gamepads = gamepads;
        self
    }

    /// Does what the user asked of the Machine menu.
    fn machine(&mut self, asked: Asked) {
        let result = match asked {
            Asked::Restart => self.restart(None),
            Asked::Forget(name) => self.restart(Some(&name)),
            Asked::Protect(name, protected) => {
                self.saves.set_protected(&name, protected);
                let mut s = self.shared.lock();
                if let Some(part) = s.kernel.component_mut(&name).and_then(|c| c.as_any_mut()) {
                    storage::set_write_protected(part, protected);
                }
                s.kernel.wake_part(&name).map_err(|e| e.to_string())
            }
            Asked::Slot(name, action) => action.and_then(|action| self.change_slot(&name, action)),
            Asked::Load(name, image) => {
                let shown = image.as_ref().map(|i| i.name().to_string());
                let before = self.file.images.clone();
                match self.file.set_image(&name, image) {
                    Ok(()) => self.restart(None).inspect_err(|_| self.file.images = before),
                    Err(e) => Err(format!("{} does not go in {name}: {e}", shown.unwrap_or_default())),
                }
            }
        };
        self.memories.error = result.err();
    }

    /// Starts the machine again from time 0, as after its power was off.
    /// Its switches stay as they are, and its saved memories hold what they
    /// held, but for `forget`, which starts with its own contents. If it
    /// cannot start, the one that runs goes on.
    fn restart(&mut self, forget: Option<&str>) -> Result<(), String> {
        self.runner.stop();
        self.keep();
        let started = forget
            .map_or(Ok(()), |name| self.saves.forget(name))
            .and_then(|()| power_on(&self.file, self.build, &self.saves));
        let kernel = match started {
            Ok((kernel, saves)) => {
                self.saves = saves;
                kernel
            }
            Err(e) => {
                self.runner = Runner::start(&self.shared);
                return Err(e);
            }
        };
        {
            let mut s = self.shared.lock();
            *s = Shared { kernel, error: None };
            if let Some(panel) = &mut self.panel {
                panel.power_on(&mut s);
            }
        }
        self.pads.power_on();
        for screen in &mut self.screens {
            screen.texture = ScreenTexture::default();
        }
        for terminal in &mut self.terminals {
            terminal.screen = TextScreen::default();
        }
        for i in 0..self.terminals.len() {
            if let Some(action) = self.terminals[i].controls.started() {
                self.port_action(&mut self.shared.lock(), i, |port| action.apply(port));
            }
        }
        self.rate = Rate::default();
        self.runner = Runner::start(&self.shared);
        Ok(())
    }

    /// Does `action` to the slot `name`, while the machine runs.
    fn change_slot(&mut self, name: &str, action: SlotAction) -> Result<(), String> {
        self.keep();
        let change = self.saves.change(name, action)?;
        let mut s = self.shared.lock();
        let part = s.kernel.component_mut(name).and_then(|c| c.as_any_mut());
        if let Some(slot) = part {
            change.apply(slot);
        }
        s.kernel.wake_part(name).map_err(|e| e.to_string())
    }

    /// Keeps what the saved memories hold now.
    fn keep(&mut self) {
        if self.saves.is_empty() {
            return;
        }
        // The machine only waits while they are read, not for the disk.
        let held = {
            let mut s = self.shared.lock();
            self.saves.contents(|name| s.kernel.held(name))
        };
        self.saves.keep(&held);
    }

    /// Sends `typed` to every keyboard.
    fn type_keys(&self, s: &mut Shared<C>, typed: &[u8]) {
        for name in &self.keyboards {
            if let Some(keyboard) = s.kernel.component_mut(name).and_then(|c| c.device()) {
                for &code in typed {
                    keyboard.key(code);
                }
            }
            if let Err(e) = s.kernel.wake_part(name) {
                s.error = Some(e.to_string());
            }
        }
    }

    /// Sends `typed` down the serial line of terminal `i`.
    fn type_to_terminal(&self, s: &mut Shared<C>, i: usize, typed: &[u8]) {
        self.port_action(s, i, |port| port.send(typed));
    }

    /// Does `action` to the serial port of terminal `i`.
    fn port_action(&self, s: &mut Shared<C>, i: usize, action: impl FnOnce(&mut SerialPort)) {
        let Some(terminal) = self.terminals.get(i) else { return };
        let part = s.kernel.component_mut(&terminal.name).and_then(|c| c.as_any_mut());
        if let Some(port) = part.and_then(|p| p.downcast_mut::<SerialPort>()) {
            action(port);
        }
        if let Err(e) = s.kernel.wake_part(&terminal.name) {
            s.error = Some(e.to_string());
        }
    }

    /// The tape and buttons of each cassette deck, under the menu.
    fn draw_decks(&mut self, ui: &mut egui::Ui) {
        if self.decks.is_empty() {
            return;
        }
        let mut asked = None;
        egui::Panel::top("decks").show(ui, |ui| {
            for name in &self.decks {
                let status = {
                    let s = self.shared.lock();
                    let part = s.kernel.component(name).and_then(|c| c.as_any());
                    part.and_then(|p| p.downcast_ref::<Deck>()).map(|d| DeckStatus::of(d, s.kernel.now()))
                };
                let Some(status) = status else { continue };
                let slot = self.saves.slots().find(|s| s.name == name);
                if self.decks.len() > 1 {
                    ui.strong(name);
                }
                if let Some(this) = status.show(ui, slot.as_ref()) {
                    asked = Some((name.clone(), this));
                }
            }
        });
        if let Some((name, asked)) = asked {
            self.operate_deck(ui.ctx(), name, asked);
        }
    }

    /// Does what the user asked of deck `name`.
    fn operate_deck(&mut self, ctx: &egui::Context, name: String, asked: deck::Asked) {
        let press = match asked {
            deck::Asked::Press(press) => press,
            deck::Asked::Slot(action) => return self.machine(Asked::Slot(name, Ok(action))),
            deck::Asked::Save => {
                let wav = {
                    let s = self.shared.lock();
                    let part = s.kernel.component(&name).and_then(|c| c.as_any());
                    part.and_then(|p| p.downcast_ref::<Deck>()?.tape()).map(|t| t.to_wav())
                };
                if let Some(wav) = wav
                    && let Some(slot) = self.saves.slots().find(|s| s.name == name)
                {
                    self.memories.slot_menus.save_tape(&slot, wav, ctx);
                }
                return;
            }
            deck::Asked::Pick => {
                if let Some(slot) = self.saves.slots().find(|s| s.name == name) {
                    self.memories.slot_menus.pick(&slot, ctx);
                }
                return;
            }
        };
        let mut s = self.shared.lock();
        let part = s.kernel.component_mut(&name).and_then(|c| c.as_any_mut());
        if let Some(deck) = part.and_then(|p| p.downcast_mut::<Deck>()) {
            deck.press(press);
        }
        if let Err(e) = s.kernel.wake_part(&name) {
            s.error = Some(e.to_string());
        }
    }

    /// Takes what each serial port has received onto its terminal.
    fn update_terminals(&mut self, s: &mut Shared<C>) {
        for terminal in &mut self.terminals {
            let part = s.kernel.component_mut(&terminal.name).and_then(|c| c.as_any_mut());
            if let Some(port) = part.and_then(|p| p.downcast_mut::<SerialPort>()) {
                let received = port.take_received();
                terminal.screen.feed(&received);
                terminal.controls.received(&received);
                terminal.status = Some(PortStatus::of(port));
            }
        }
    }

    /// The text of each terminal under its controls, in `cells`, one each;
    /// a click on one sends typing to it.
    fn draw_terminals(&mut self, ui: &mut egui::Ui, cells: &[Rect]) {
        let mut actions = Vec::new();
        for (i, (terminal, &cell)) in self.terminals.iter_mut().zip(cells).enumerate() {
            let mut cell = cell.shrink(4.0);
            let mut color = None;
            if let Some(status) = &terminal.status {
                let mut top = ui.new_child(egui::UiBuilder::new().max_rect(cell));
                let asked = terminal.controls.show(&mut top, &terminal.name, status);
                actions.extend(asked.into_iter().map(|a| (i, a)));
                cell.min.y = top.min_rect().bottom() + 4.0;
                color = terminal.controls.color(status);
            }
            if color.is_some() {
                ui.painter().rect_filled(cell, 2.0, egui::Color32::BLACK);
            }
            let typing = self.keys_to == KeysTo::Terminal(i);
            let stroke = if typing {
                ui.visuals().selection.stroke
            } else {
                egui::Stroke::new(1.0, egui::Color32::from_gray(60))
            };
            ui.painter().rect_stroke(cell, 2.0, stroke, egui::StrokeKind::Inside);
            let response =
                ui.interact(cell, egui::Id::unique(("terminal", &terminal.name)), egui::Sense::click());
            if response.clicked() {
                self.keys_to = KeysTo::Terminal(i);
            }
            let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(cell.shrink(6.0)));
            egui::ScrollArea::vertical()
                .id_salt(("terminal text", &terminal.name))
                .stick_to_bottom(true)
                .auto_shrink([false, false])
                .show(&mut inner, |ui| {
                    let plain = egui::Color32::from_rgb(0x9f, 0xef, 0x9f);
                    terminal.screen.show(ui, color.unwrap_or(plain));
                });
        }
        for (i, action) in actions {
            self.port_action(&mut self.shared.lock(), i, |port| action.apply(port));
        }
    }

    /// Shows each screen's latest picture.
    fn update_screens(&mut self, ctx: &egui::Context, s: &mut Shared<C>) {
        for screen in &mut self.screens {
            let device = s.kernel.component_mut(&screen.name).and_then(|c| c.device());
            let Some(shown) = device.and_then(|d| d.picture()) else { continue };
            screen.texture.update(ctx, &screen.name, &shown);
            screen.aspect = shown.aspect;
        }
    }

    /// Plays the sound the speakers made since the last call.
    fn play(&mut self, s: &mut Shared<C>) {
        if self.speakers.is_empty() && self.synths.is_empty() {
            return;
        }
        if self.audio.is_none() && self.audio_error.is_none() {
            match AudioOut::open() {
                Ok(audio) => self.audio = Some(audio),
                Err(e) => self.audio_error = Some(format!("No sound: {e}")),
            }
        }
        let Some(audio) = &self.audio else { return };
        let now = s.kernel.now();
        let (mut mixed, mut samples) = (Vec::new(), Vec::new());
        for name in &self.speakers {
            let part = s.kernel.component_mut(name).and_then(|c| c.as_any_mut());
            if let Some(speaker) = part.and_then(|p| p.downcast_mut::<Speaker>()) {
                samples.clear();
                speaker.render(now, audio.rate(), &mut samples);
                mix(&mut mixed, &samples);
            }
        }
        for name in &self.synths {
            let part = s.kernel.component_mut(name).and_then(|c| c.as_any_mut());
            if let Some(synth) = part.and_then(|p| p.downcast_mut::<MidiOut>()) {
                samples.clear();
                synth.render(now, audio.rate(), &mut samples);
                mix(&mut mixed, &samples);
            }
        }
        audio.push(&mixed);
    }

    /// Each screen's picture, in `cells`, one each, as large as fits.
    fn draw_screens(&mut self, ui: &egui::Ui, cells: &[Rect]) {
        for (screen, &cell) in self.screens.iter_mut().zip(cells) {
            let size = if cell.width() / cell.height() > screen.aspect {
                egui::vec2(cell.height() * screen.aspect, cell.height())
            } else {
                egui::vec2(cell.width(), cell.width() / screen.aspect)
            };
            let Some(texture) = screen.texture.at_size(ui.ctx(), size) else { continue };
            let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            let at = egui::Rect::from_center_size(cell.center(), size);
            ui.painter().image(texture.id(), at, uv, egui::Color32::WHITE);
        }
    }
}

impl<C: Code + Send + 'static> eframe::App for Window<C> {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        self.show(ui);
    }

    fn on_exit(&mut self) {
        self.runner.stop();
        self.keep();
    }
}

impl<C: Code + Send + 'static> Window<C> {
    /// Draws the window, and does what was asked of it.
    fn show(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let chosen = egui::Panel::top("menu")
            .show(ui, |ui| {
                let bar = egui::MenuBar::new().ui(ui, |ui| {
                    let asked = self.memories.menu(ui, &self.file, &self.saves);
                    self.pads.menu(ui);
                    asked
                });
                bar.inner
            })
            .inner;
        if let Some(asked) = chosen.or_else(|| self.memories.take(&ctx, &self.saves)) {
            self.machine(asked);
        }
        self.draw_decks(ui);
        if self.saves.is_due() {
            self.keep();
        }
        let (mut typed, pasted) = if self.keyboards.is_empty() && self.terminals.is_empty() {
            Default::default()
        } else {
            ctx.input(|i| typed_and_pasted(&i.events, i.modifiers))
        };
        let bound = self.panel.as_ref().is_some_and(|p| bindings::has_pads(&p.doc));
        if bound || self.pads.has_joystick() {
            self.pads.gamepads.read(&ctx);
        }
        let changes = match &mut self.panel {
            Some(panel) => {
                let typing = match self.keys_to {
                    KeysTo::Keyboards => !self.keyboards.is_empty(),
                    KeysTo::Terminal(_) => true,
                    KeysTo::Joystick(_) | KeysTo::Panel => false,
                };
                panel.keys.changes(&panel.doc, &ctx, !typing, self.pads.gamepads.any())
            }
            None => Vec::new(),
        };
        let (now, error) = {
            let shared = Arc::clone(&self.shared);
            let mut s = shared.lock();
            self.runner.frame(&mut s);
            if !pasted.is_empty() {
                match self.keys_to {
                    KeysTo::Terminal(i) => {
                        self.port_action(&mut s, i, |port| PortAction::Text(pasted).apply(port));
                    }
                    KeysTo::Keyboards => typed.extend(pasted),
                    KeysTo::Joystick(_) | KeysTo::Panel => {}
                }
            }
            if !typed.is_empty() {
                match self.keys_to {
                    KeysTo::Terminal(i) => self.type_to_terminal(&mut s, i, &typed),
                    KeysTo::Keyboards => self.type_keys(&mut s, &typed),
                    KeysTo::Joystick(_) | KeysTo::Panel => {}
                }
            }
            if let Some(panel) = &mut self.panel {
                for ((name, place), down) in changes {
                    panel.key(&mut s, &name, place, down);
                }
            }
            self.update_screens(&ctx, &mut s);
            self.update_terminals(&mut s);
            self.play(&mut s);
            if let Some(panel) = &mut self.panel {
                panel.read(&s.kernel, &self.saves, &self.file.images);
            }
            (s.kernel.now(), s.error.clone())
        };
        let frames = self.screens.first().map_or(0, |s| s.texture.frames());
        self.rate.measure(Instant::now(), now, if frames == u64::MAX { 0 } else { frames });
        let beside = match self.panel.as_ref().is_some_and(|p| bindings::has_keys(&p.doc)) {
            true => " Click beside the panel's buttons to use their keys.",
            false => "",
        };
        egui::Panel::bottom("status").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(format!("{:.1} s: {}", now as f64 / SEC as f64, self.rate.text()));
                let problems = [&error, &self.memories.error, &self.saves.error, &self.audio_error];
                if let Some(e) = problems.into_iter().flatten().next() {
                    ui.colored_label(ui.visuals().error_fg_color, e);
                } else if let KeysTo::Terminal(i) = self.keys_to
                    && let Some(t) = self.terminals.get(i)
                {
                    ui.weak(format!("Typing goes to serial port {}.{beside}", t.name));
                } else if let KeysTo::Joystick(i) = self.keys_to
                    && let Some(hint) = self.pads.hint(i)
                {
                    ui.weak(hint);
                } else if self.keys_to == KeysTo::Panel {
                    ui.weak("The keys of the front panel's buttons and switches work them.");
                } else if !self.keyboards.is_empty() {
                    ui.weak(format!("Typing goes to the circuit's keyboard.{beside}"));
                } else if self.panel.is_some() {
                    ui.weak("Click the switches and buttons to use them.");
                }
            });
        });
        let playing = match self.keys_to {
            KeysTo::Joystick(i) => Some(i),
            _ => None,
        };
        if let Some(i) = self.pads.show(ui, &self.shared, playing) {
            self.keys_to = KeysTo::Joystick(i);
        }
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(egui::Color32::BLACK)).show(ui, |ui| {
            let area = ui.max_rect();
            let shows = self.screens.len() + self.terminals.len();
            let (screens, panel) = match (shows == 0, self.panel.is_some()) {
                (true, false) => {
                    ui.centered_and_justified(|ui| ui.weak("This circuit has no screen or front panel."));
                    return;
                }
                (false, false) => (area, None),
                (true, true) => (Rect::NOTHING, Some(area)),
                // The screens above, the panel below.
                (false, true) => {
                    let split = area.top() + area.height() * 0.6;
                    let (top, bottom) = area.split_top_bottom_at_y(split);
                    (top, Some(bottom))
                }
            };
            // Pictures, then terminals, side by side, a cell each.
            if shows > 0 {
                let width = screens.width() / shows as f32;
                let cells: Vec<Rect> = (0..shows)
                    .map(|i| {
                        Rect::from_min_size(
                            screens.min + egui::vec2(width * i as f32, 0.0),
                            egui::vec2(width, screens.height()),
                        )
                    })
                    .collect();
                let (pictures, terminals) = cells.split_at(self.screens.len());
                self.draw_screens(ui, pictures);
                self.draw_terminals(ui, terminals);
                // A click on a picture sends typing back to the keyboards.
                if !self.keyboards.is_empty()
                    && pictures.iter().enumerate().any(|(i, &r)| {
                        ui.interact(r, egui::Id::unique(("picture", i)), egui::Sense::click()).clicked()
                    })
                {
                    self.keys_to = KeysTo::Keyboards;
                }
            }
            if let Some(rect) = panel {
                let response =
                    ui.interact(rect, egui::Id::unique("front panel"), egui::Sense::click_and_drag());
                let (pressed, released) =
                    ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_released()));
                let at = response.hover_pos().filter(|_| pressed && response.hovered());
                if let Some(panel) = &mut self.panel {
                    // A click beside its parts gives it the keyboard, if
                    // typing has it and the parts have keys.
                    if at.is_some_and(|at| part_at(&panel.doc, &panel.view, rect, at).is_none())
                        && matches!(self.keys_to, KeysTo::Keyboards | KeysTo::Terminal(_))
                        && bindings::has_keys(&panel.doc)
                    {
                        self.keys_to = KeysTo::Panel;
                    }
                    if panel.busy(at, released) {
                        panel.pointer(&mut self.shared.lock(), rect, at, released);
                    }
                    panel.draw(&ui.painter_at(rect), rect);
                }
            }
        });
        if let Some((name, asked)) = self.panel.as_mut().and_then(|panel| panel.deck.take()) {
            self.operate_deck(&ctx, name, asked);
        }
        if let Some(name) = self.panel.as_mut().and_then(|panel| panel.socket.take()) {
            self.memories.open(name);
        }
        if let Some(asked) = self.memories.windows(&ctx, &self.file, &self.saves) {
            self.machine(asked);
        }
        if error.is_none() {
            ctx.request_repaint_after(REPAINT);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dls_core::MS;

    /// What is typed at a serial port's terminal goes down its line, and
    /// what comes back shows on it: here, the line loops back to itself.
    #[test]
    fn a_terminal_types_to_its_serial_port_and_shows_what_comes_back() {
        let file = CircuitFile::from_ron(
            r#"Circuit(
                format_version: 5,
                name: "loop",
                nets: { "line": 1 },
                parts: {
                    "port": (kind: Chip(name: "serial", params: { "baud": "115200" }),
                        pins: { "rx": "line", "tx": "line" }),
                },
            )"#,
        )
        .unwrap();
        let kernel = Kernel::new(file.netlist().unwrap()).unwrap();
        let mut window = Window::new(kernel, file, Kernel::new, None);
        assert_eq!(window.terminals.len(), 1);
        assert_eq!(window.keys_to, KeysTo::Terminal(0), "with no keyboard, typing goes to the terminal");
        let shared = Arc::clone(&window.shared);
        window.type_to_terminal(&mut shared.lock(), 0, b"hi\r");
        let start = Instant::now();
        while window.terminals[0].screen.text() != "hi\n" && start.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(5));
            window.update_terminals(&mut shared.lock());
        }
        assert_eq!(window.terminals[0].screen.text(), "hi\n");
    }

    /// Pasted text goes to the terminal at the circuit's pace, which shows
    /// what is left and can stop it.
    #[test]
    fn pasted_text_is_sent_at_the_circuits_pace_and_can_be_stopped() {
        use egui_kittest::{Harness, kittest::Queryable};
        let file = CircuitFile::from_ron(
            r#"Circuit(format_version: 5, name: "loop", nets: { "line": 1 }, parts: {
                "port": (kind: Chip(name: "serial"), pins: { "rx": "line", "tx": "line" }),
            })"#,
        )
        .unwrap();
        let kernel = Kernel::new(file.netlist().unwrap()).unwrap();
        let mut h = Harness::builder().with_size([820.0, 560.0]).build_ui_state(
            |ui, window: &mut Window<_>| window.show(ui),
            Window::new(kernel, file, Kernel::new, None),
        );
        h.run_steps(3);
        // At least 20 ms for each line: far longer than this test.
        h.event(egui::Event::Paste("one\ntwo\n".repeat(5000)));
        let start = Instant::now();
        while !h.state().terminals[0].screen.text().starts_with("one\ntwo\n") {
            assert!(start.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(5));
            h.step();
        }
        h.get_by_label_contains("Sending, ");
        h.get_by_label("Stop").click();
        h.run_steps(4);
        h.get_by_label("Send file…");
    }

    /// The keyboard plays the joystick without a click first, also with its
    /// pad put away, until typing goes to a terminal; a click on the pad
    /// takes it back. The machine started again hears of keys still held.
    #[test]
    fn a_joystick_is_played_from_the_keyboard_and_its_pad() {
        use egui_kittest::{Harness, kittest::Queryable};
        let file = |port: &str| {
            CircuitFile::from_ron(&format!(
                r#"Circuit(format_version: 5, name: "stick", nets: {{ "left": 1, "fire": 1, "line": 1 }}, parts: {{
                    "stick": (kind: Chip(name: "joystick"), pins: {{ "left": "left", "fire": "fire" }}),
                    {port}
                }})"#,
            ))
            .unwrap()
        };
        let start = |file: CircuitFile| {
            let kernel = Kernel::new(file.netlist().unwrap()).unwrap();
            let mut harness = Harness::builder().with_size([820.0, 560.0]).build_ui_state(
                |ui, window: &mut Window<_>| window.show(ui),
                Window::new(kernel, file, Kernel::new, None),
            );
            harness.run_steps(3);
            harness
        };
        // The lines are low while pressed.
        let lines = |harness: &mut Harness<Window<_>>| {
            harness.run_steps(3);
            let mut s = harness.state().shared.lock();
            let until = s.kernel.now() + MS;
            s.kernel.run_until(until).unwrap();
            ["left", "fire"].map(|net| s.kernel.value(s.kernel.net(net).unwrap()))
        };
        let mut h = start(file(""));
        assert_eq!(lines(&mut h), [1, 1]);
        h.key_down(egui::Key::ArrowLeft);
        assert_eq!(lines(&mut h), [0, 1]);
        h.state_mut().machine(Asked::Restart);
        assert_eq!(lines(&mut h), [0, 1]);
        h.key_up(egui::Key::ArrowLeft);
        h.key_down(egui::Key::Z);
        assert_eq!(lines(&mut h), [1, 0]);
        h.get_by_label("Joystick").click();
        assert_eq!(lines(&mut h), [1, 0], "with its pad put away");
        assert!(h.query_by_label("Arrows steer; Z fires.").is_none());
        // A window left forgets its keys.
        h.event(egui::Event::WindowFocused(false));
        assert_eq!(lines(&mut h), [1, 1]);

        let port = r#""port": (kind: Chip(name: "serial"), pins: { "rx": "line", "tx": "line" }),"#;
        let mut h = start(file(port));
        h.key_down(egui::Key::ArrowLeft);
        assert_eq!(lines(&mut h), [1, 1], "typing goes to the terminal");
        let hint = h.get_by_label("Click the controls, or click here to play from the keyboard.").rect();
        // The pad's fire button, 285 in and 60 down its 300 x 120 area.
        let fire = hint.left_top() + egui::vec2(285.0, -64.0);
        let button = |pressed| egui::Event::PointerButton {
            pos: fire,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        h.event(egui::Event::PointerMoved(fire));
        h.event(button(true));
        assert_eq!(lines(&mut h), [0, 0]);
        h.event(button(false));
        assert_eq!(lines(&mut h), [0, 1]);
        assert_eq!(h.state().keys_to, KeysTo::Joystick(0));
    }

    /// A game pad plays the joystick beside the keyboard, also while typing
    /// goes to a terminal, and an analog joystick follows its stick.
    #[test]
    fn a_game_pad_plays_the_joystick() {
        use dls_parts::io::joystick::PadState;
        use egui_kittest::{Harness, kittest::Queryable};
        let file = CircuitFile::from_ron(
            r#"Circuit(format_version: 5, name: "stick", nets: { "x": 8, "y": 8, "fire": 1, "line": 1 }, parts: {
                "stick": (kind: Chip(name: "joystick", params: { "kind": "analog" }),
                    pins: { "x": "x", "y": "y", "fire": "fire" }),
                "port": (kind: Chip(name: "serial"), pins: { "rx": "line", "tx": "line" }),
            })"#,
        )
        .unwrap();
        let kernel = Kernel::new(file.netlist().unwrap()).unwrap();
        let mut h = Harness::builder().with_size([820.0, 560.0]).build_ui_state(
            |ui, window: &mut Window<_>| window.show(ui),
            Window::new(kernel, file, Kernel::new, None),
        );
        let nets = |h: &mut Harness<Window<_>>, held: Vec<PadState>| {
            h.state_mut().pads.gamepads = GamePads::holding(held);
            h.run_steps(3);
            let mut s = h.state().shared.lock();
            let until = s.kernel.now() + MS;
            s.kernel.run_until(until).unwrap();
            ["x", "y", "fire"].map(|net| s.kernel.value(s.kernel.net(net).unwrap()))
        };
        let pushed = PadState { a: true, stick: Some((1.0, -1.0)), ..PadState::default() };
        assert_eq!(nets(&mut h, vec![PadState::default()]), [128, 128, 0]);
        assert_eq!(nets(&mut h, vec![pushed]), [255, 0, 1]);
        h.get_by_label("Play it with the game pad, or click here for the keyboard.");
        h.get_by_label("Joystick").click();
        assert_eq!(nets(&mut h, vec![pushed]), [255, 0, 1], "with its pad put away");
        assert_eq!(nets(&mut h, vec![]), [128, 128, 0], "the game pad is taken away");
    }

    /// Keys and game pad buttons work the front panel's parts: a button
    /// while held, a switch when pressed. Typing to a terminal keeps the
    /// keys until a click beside the parts.
    #[test]
    fn keys_work_the_front_panels_buttons_and_switches() {
        use dls_parts::io::joystick::PadState;
        use egui_kittest::Harness;
        let file = |port: &str| {
            CircuitFile::from_ron(&format!(
                r#"Circuit(format_version: 5, name: "keys", nets: {{ "b": 1, "s": 1, "line": 1 }}, parts: {{
                    "b": (kind: Button(active_low: true), pins: {{ "out": "b" }}),
                    "s": (kind: Input(), pins: {{ "out": "s" }}),
                    {port}
                }}, panel: (parts: {{
                    "b": (pos: (0, 0), key: "R", pad: Start), "s": (pos: (8, 0), key: "1"),
                }}))"#
            ))
            .unwrap()
        };
        let start = |file: CircuitFile| {
            let kernel = Kernel::new(file.netlist().unwrap()).unwrap();
            Harness::builder().with_size([820.0, 560.0]).build_ui_state(
                |ui, window: &mut Window<_>| window.show(ui),
                Window::new(kernel, file, Kernel::new, None),
            )
        };
        let nets = |h: &mut Harness<Window<_>>| {
            h.run_steps(3);
            let mut s = h.state().shared.lock();
            let until = s.kernel.now() + MS;
            s.kernel.run_until(until).unwrap();
            ["b", "s"].map(|net| s.kernel.value(s.kernel.net(net).unwrap()))
        };
        let mut h = start(file(""));
        assert_eq!(nets(&mut h), [1, 0]);
        h.key_down(egui::Key::R);
        h.key_down(egui::Key::Num1);
        assert_eq!(nets(&mut h), [0, 1]);
        h.state_mut().machine(Asked::Restart);
        assert_eq!(nets(&mut h), [0, 1]);
        h.key_up(egui::Key::R);
        h.key_up(egui::Key::Num1);
        assert_eq!(nets(&mut h), [1, 1], "a switch stays");
        h.key_down(egui::Key::Num1);
        assert_eq!(nets(&mut h), [1, 0]);
        let held = PadState { start: true, ..PadState::default() };
        h.state_mut().pads.gamepads = GamePads::holding(vec![PadState::default(), held]);
        assert_eq!(nets(&mut h), [0, 0]);
        h.state_mut().pads.gamepads = GamePads::default();
        assert_eq!(nets(&mut h), [1, 0]);

        let mut h =
            start(file(r#""port": (kind: Chip(name: "serial"), pins: { "rx": "line", "tx": "line" }),"#));
        h.key_down(egui::Key::R);
        assert_eq!(nets(&mut h), [1, 0], "typing goes to the terminal");
        h.key_up(egui::Key::R);
        let corner = egui::pos2(810.0, 520.0);
        for pressed in [true, false] {
            h.event(egui::Event::PointerMoved(corner));
            h.event(egui::Event::PointerButton {
                pos: corner,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
        }
        h.run_steps(3);
        assert_eq!(h.state().keys_to, KeysTo::Panel);
        h.key_down(egui::Key::R);
        assert_eq!(nets(&mut h), [0, 0]);
    }

    /// Each switch of a row has its own key, and so has each key of a
    /// keypad. Of those only one is down: the last pressed.
    #[test]
    fn keys_work_a_row_of_switches_and_a_keypad() {
        use egui_kittest::Harness;
        let file = CircuitFile::from_ron(
            r#"Circuit(format_version: 5, name: "keys", nets: { "s": 4, "code": 4, "down": 1 }, parts: {
                "row": (kind: Input(width: 4), style: Toggle, pins: { "out": "s" }),
                "pad": (kind: Chip(name: "keypad", params: { "wiring": "encoded" }),
                    pins: { "code": "code", "pressed": "down" }),
            }, panel: (parts: {
                "row": (pos: (0, 0), keys: { 3: "Q", 0: "R", 9: "Z" }),
                "pad": (pos: (0, 10), keys: { 0: "1", 5: "W", 77: "X" }),
            }))"#,
        )
        .unwrap();
        let kernel = Kernel::new(file.netlist().unwrap()).unwrap();
        let mut h = Harness::builder().with_size([820.0, 560.0]).build_ui_state(
            |ui, window: &mut Window<_>| window.show(ui),
            Window::new(kernel, file, Kernel::new, None),
        );
        let nets = |h: &mut Harness<Window<_>>| {
            h.run_steps(3);
            let mut s = h.state().shared.lock();
            let until = s.kernel.now() + MS;
            s.kernel.run_until(until).unwrap();
            ["s", "code", "down"].map(|net| s.kernel.value(s.kernel.net(net).unwrap()))
        };
        assert_eq!(nets(&mut h), [0, 0, 0]);
        for key in [egui::Key::Q, egui::Key::R, egui::Key::Z, egui::Key::X] {
            h.key_down(key);
            h.key_up(key);
        }
        assert_eq!(nets(&mut h), [0b1001, 0, 0]);
        h.key_down(egui::Key::Q);
        h.key_down(egui::Key::W);
        assert_eq!(nets(&mut h), [0b0001, 5, 1]);
        h.key_down(egui::Key::Num1);
        assert_eq!(nets(&mut h), [0b0001, 0, 1]);
        h.key_up(egui::Key::Num1);
        assert_eq!(nets(&mut h), [0b0001, 5, 1], "the one still down");
        h.state_mut().machine(Asked::Restart);
        assert_eq!(nets(&mut h), [0b0001, 5, 1]);
        h.key_up(egui::Key::W);
        h.key_up(egui::Key::Q);
        assert_eq!(nets(&mut h), [0b0001, 5, 0]);
    }

    /// A key throws a switch with contacts, and holds a push button's, and
    /// so does a click.
    #[test]
    fn switches_with_contacts_are_worked() {
        use egui_kittest::Harness;
        let file = CircuitFile::from_ron(
            r#"Circuit(format_version: 5, name: "contacts", nets: { "low": 1, "high": 1, "x": 1, "y": 1 }, parts: {
                "gnd": (kind: Constant(value: "0"), pins: { "out": "low" }),
                "vcc": (kind: Constant(value: "1"), pins: { "out": "high" }),
                "lever": (kind: Throw(), pins: { "c": "x", "a": "low", "b": "high" }),
                "push": (kind: Throw(momentary: true, to_b: true), pins: { "c": "y", "a": "low", "b": "high" }),
            }, panel: (parts: {
                "lever": (pos: (0, 0), key: "1"), "push": (pos: (12, 0), key: "R"),
            }))"#,
        )
        .unwrap();
        let kernel = Kernel::new(file.netlist().unwrap()).unwrap();
        let mut h = Harness::builder().with_size([820.0, 560.0]).build_ui_state(
            |ui, window: &mut Window<_>| window.show(ui),
            Window::new(kernel, file, Kernel::new, None),
        );
        let nets = |h: &mut Harness<Window<_>>| {
            h.run_steps(3);
            let mut s = h.state().shared.lock();
            let until = s.kernel.now() + MS;
            s.kernel.run_until(until).unwrap();
            ["x", "y"].map(|net| s.kernel.value(s.kernel.net(net).unwrap()))
        };
        assert_eq!(nets(&mut h), [0, 1]);
        h.key_down(egui::Key::Num1);
        h.key_down(egui::Key::R);
        assert_eq!(nets(&mut h), [1, 0]);
        h.key_up(egui::Key::Num1);
        h.key_up(egui::Key::R);
        assert_eq!(nets(&mut h), [1, 1], "a switch stays");
        h.state_mut().machine(Asked::Restart);
        assert_eq!(nets(&mut h), [1, 1]);
        // Clicks all over the panel find each of the two.
        let mut seen = [false; 2];
        for spot in 0..41 * 26 {
            let at = egui::pos2((spot % 41 * 20) as f32, (spot / 41 * 20 + 20) as f32);
            let before = nets(&mut h);
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            h.event(egui::Event::PointerMoved(at));
            h.event(button(true));
            let held = nets(&mut h);
            h.event(button(false));
            let after = nets(&mut h);
            if held[0] != before[0] {
                assert_eq!(after[0], held[0], "a switch stays");
                seen[0] = true;
            }
            if held[1] != before[1] {
                assert_eq!((held[1], after[1]), (0, 1), "a button goes back");
                seen[1] = true;
            }
            if seen == [true; 2] {
                return;
            }
        }
        panic!("not clicked: {seen:?}");
    }

    /// The pointer over a mouse's pad moves it, and its buttons are the
    /// mouse's.
    #[test]
    fn a_mouse_is_moved_on_its_pad() {
        use egui_kittest::Harness;
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/controls.ron");
        let file = CircuitFile::load(path).unwrap();
        let kernel = Kernel::new(file.netlist().unwrap()).unwrap();
        let mut h = Harness::builder().with_size([1000.0, 560.0]).build_ui_state(
            |ui, window: &mut Window<_>| window.show(ui),
            Window::new(kernel, file, Kernel::new, None),
        );
        h.run_steps(3);
        let nets = |h: &mut Harness<Window<_>>| {
            h.run_steps(3);
            let mut s = h.state().shared.lock();
            let until = s.kernel.now() + 20 * MS;
            s.kernel.run_until(until).unwrap();
            ["x", "y", "left"].map(|net| s.kernel.value(s.kernel.net(net).unwrap()))
        };
        // Right of the two joysticks, above the status line.
        let at = egui::pos2(780.0, 440.0);
        h.event(egui::Event::PointerMoved(at));
        assert_eq!(nets(&mut h), [0x80, 0x80, 0]);
        // The circuit counts one step in four.
        h.event(egui::Event::PointerMoved(at + egui::vec2(40.0, -20.0)));
        assert_eq!(nets(&mut h), [0x8a, 0x7b, 0]);
        h.event(egui::Event::PointerButton {
            pos: at + egui::vec2(40.0, -20.0),
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        });
        assert_eq!(nets(&mut h), [0x8a, 0x7b, 1]);
    }

    /// Loading an image starts the machine again with it, the switches as
    /// they were; one that does not fit leaves the machine running.
    #[test]
    fn an_image_is_loaded_and_the_machine_starts_again() {
        let file = CircuitFile::from_ron(
            r#"Circuit(
                format_version: 5,
                name: "rom",
                nets: { "a": 1, "d": 8 },
                parts: {
                    "a": (kind: Input(width: 1), pins: { "out": "a" }),
                    "rom": (kind: Rom(addr_width: 1, data_width: 8, contents: "11 22"),
                        pins: { "addr": "a", "data": "d" }),
                },
                panel: (parts: { "a": (pos: (0, 0)) }),
            )"#,
        )
        .unwrap();
        let kernel = Kernel::new(file.netlist().unwrap()).unwrap();
        let mut window = Window::new(kernel, file, Kernel::new, None);
        let data = |window: &Window<_>| {
            let mut s = window.shared.lock();
            let until = s.kernel.now() + MS;
            s.kernel.run_until(until).unwrap();
            s.kernel.value(s.kernel.net("d").unwrap())
        };
        {
            let shared = Arc::clone(&window.shared);
            window.panel.as_mut().unwrap().set(&mut shared.lock(), "a", Value::from_u64(1, 1));
        }
        assert_eq!(data(&window), 0x22);
        let load = |bytes: &[u8]| {
            Asked::Load("rom".into(), Some(dls_format::ImageFile::new("other.bin", bytes.to_vec())))
        };
        window.machine(load(&[0x33, 0x44]));
        assert_eq!(window.memories.error, None);
        assert_eq!(data(&window), 0x44);

        window.machine(load(&[0; 3]));
        let error = window.memories.error.clone().unwrap();
        assert!(error.contains("other.bin does not go in rom"), "{error}");
        assert_eq!(data(&window), 0x44);

        window.machine(Asked::Restart);
        assert_eq!((window.memories.error.clone(), data(&window)), (None, 0x44));
        window.machine(Asked::Load("rom".into(), None));
        assert_eq!(data(&window), 0x22);
    }

    /// The Machine menu lists the memories that start with something, and
    /// puts one back to its own image.
    #[test]
    fn the_machine_menu_puts_a_memory_back() {
        use egui_kittest::{Harness, kittest::Queryable};
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/BE-6502-SER/BE-6502-SER.ron");
        let mut file = CircuitFile::load(path).unwrap();
        let other = dls_format::ImageFile::new("other.bin", vec![0xea; 0x8000]);
        file.set_image("chip5", Some(other)).unwrap();
        let kernel = Kernel::new(file.netlist().unwrap()).unwrap();
        let mut harness = Harness::builder().with_size([820.0, 560.0]).build_ui_state(
            |ui, window: &mut Window<_>| window.show(ui),
            Window::new(kernel, file, Kernel::new, None),
        );
        harness.run_steps(3);
        harness.get_by_label("Machine").click();
        harness.run_steps(3);
        assert!(harness.query_by_label_contains("chip2").is_none(), "the RAM starts empty, and is not kept");
        harness.get_by_label_contains("chip5 (28C256): other.bin").click();
        harness.run_steps(3);
        harness.get_by_label("Back to basic.bin").click();
        harness.run_steps(3);
        assert!(harness.state().file.images.is_empty());
        // The speed and color chosen for a terminal stay when the machine starts
        // again.
        harness.get_by_value("Auto").click();
        harness.run_steps(3);
        harness.get_by_label("2400").click();
        harness.run_steps(3);
        harness.get_by_value("Plain").click();
        harness.run_steps(3);
        harness.get_by_label("Green").click();
        harness.run_steps(3);
        harness.state_mut().machine(Asked::Restart);
        harness.run_steps(3);
        harness.get_by_value("Green");
        let status = harness.state().terminals[0].status.unwrap();
        assert_eq!((status.auto, status.config.baud), (false, 2400));
        assert_eq!(harness.state().memories.error, None);
    }

    /// A saved memory starts with what it held when the program was closed;
    /// write-protected, it is not written, and it can be made to forget.
    #[test]
    fn a_saved_memory_is_kept_from_run_to_run() {
        let folder = std::env::temp_dir().join(format!("dls-runtime-saves-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let file = CircuitFile::from_ron(
            r#"Circuit(
                format_version: 5,
                name: "kept",
                nets: { "we": 1, "a": 1, "d": 8, "in": 8, "drive": 1, "clk": 1, "q": 8 },
                parts: {
                    "we": (kind: Input(initial: "1"), pins: { "out": "we" }),
                    "clk": (kind: Input(), pins: { "out": "clk" }),
                    "drive": (kind: Input(), pins: { "out": "drive" }),
                    "a": (kind: Constant(width: 1, value: "0"), pins: { "out": "a" }),
                    "in": (kind: Constant(width: 8, value: "0x5a"), pins: { "out": "in" }),
                    "buffer": (kind: TriState(width: 8), pins: { "in": "in", "en": "drive", "out": "d" }),
                    "eeprom": (kind: Rom(addr_width: 1, data_width: 8, contents: "11", interface: Bus,
                        write_time: "0s"), pins: { "a": "a", "d": "d", "ce_n": "a", "oe_n": "a", "we_n": "we" },
                        saved: true),
                    "ram": (kind: Ram(addr_width: 1, data_width: 8), pins: { "addr": "a", "d": "in",
                        "we": "drive", "clk": "clk", "q": "q" }, saved: true),
                },
            )"#,
        )
        .unwrap();
        let start = || {
            let kernel = Kernel::new(file.netlist().unwrap()).unwrap();
            Window::new(kernel, file.clone(), Kernel::new, Some(Place::beside(&folder.join("kept"))))
        };
        let write = |window: &Window<_>| {
            let mut s = window.shared.lock();
            for (part, value) in [("drive", 1), ("we", 0), ("clk", 1), ("we", 1), ("clk", 0), ("drive", 0)] {
                s.kernel.set_input(part, value).unwrap();
                let until = s.kernel.now() + MS;
                s.kernel.run_until(until).unwrap();
            }
        };
        let held = |window: &Window<_>| {
            let mut s = window.shared.lock();
            ["eeprom", "ram"].map(|name| match s.kernel.held(name) {
                Some(storage::Held::Words(words)) => words[0].unwrap(),
                other => panic!("{name} holds {other:?}"),
            })
        };
        let mut window = start();
        assert_eq!(held(&window), [0x11, 0]);
        window.machine(Asked::Protect("eeprom".into(), true));
        write(&window);
        assert_eq!(held(&window), [0x11, 0x5a], "the EEPROM is write-protected");
        window.machine(Asked::Restart);
        write(&window);
        assert_eq!(held(&window), [0x11, 0x5a], "and still is when it starts again");
        window.machine(Asked::Protect("eeprom".into(), false));
        write(&window);
        assert_eq!(held(&window), [0x5a, 0x5a]);
        eframe::App::on_exit(&mut window);

        let mut window = start();
        assert_eq!(held(&window), [0x5a, 0x5a]);
        window.machine(Asked::Forget("eeprom".into()));
        assert_eq!(held(&window), [0x11, 0x5a]);
        assert_eq!((&window.memories.error, &window.saves.error), (&None, &None));
        eframe::App::on_exit(&mut window);
        assert_eq!(held(&start()), [0x11, 0x5a]);
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// The Machine menu takes a card out of its slot and puts one in while
    /// the machine runs, which its card detect switch tells the circuit.
    #[test]
    fn a_card_is_changed_while_the_machine_runs() {
        use egui_kittest::{Harness, kittest::Queryable};
        let file = CircuitFile::from_ron(
            r#"Circuit(format_version: 5, name: "slot", nets: { "gone": 1, "wp": 1 }, parts: {
                "card": (kind: Chip(name: "sd_card"), pins: { "cd_n": "gone", "wp": "wp" }),
            })"#,
        )
        .unwrap();
        let kernel = Kernel::new(file.netlist().unwrap()).unwrap();
        let mut harness = Harness::builder().with_size([820.0, 560.0]).build_ui_state(
            |ui, window: &mut Window<_>| window.show(ui),
            Window::new(kernel, file, Kernel::new, None),
        );
        let net = |harness: &Harness<Window<_>>, name: &str| {
            let mut s = harness.state().shared.lock();
            let until = s.kernel.now() + MS;
            s.kernel.run_until(until).unwrap();
            s.kernel.value(s.kernel.net(name).unwrap())
        };
        harness.run_steps(3);
        assert_eq!(net(&harness, "gone"), 0);
        let choose = |harness: &mut Harness<Window<_>>, item: &str| {
            harness.get_by_label("Machine").click();
            harness.run_steps(3);
            harness.get_by_label_contains("card: empty card").click();
            harness.run_steps(3);
            harness.get_by_label(item).click();
            harness.run_steps(3);
        };
        choose(&mut harness, "Write-protected");
        assert_eq!(net(&harness, "wp"), 1);
        choose(&mut harness, "Eject");
        assert_eq!((net(&harness, "gone"), net(&harness, "wp")), (1, 0));

        let now = harness.state().shared.lock().kernel.now();
        let image = dls_format::ImageFile::new("disk.img", vec![1; 512]);
        harness.state_mut().machine(Asked::Slot("card".into(), Ok(SlotAction::Insert(image))));
        assert_eq!(net(&harness, "gone"), 0);
        assert!(harness.state().shared.lock().kernel.now() >= now, "it was not started again");
        // Started again, it still has the card put in.
        harness.state_mut().machine(Asked::Restart);
        assert_eq!(net(&harness, "gone"), 0);
        assert_eq!(harness.state().saves.slots().next().unwrap().holds.as_deref(), Some("disk.img"));
        assert_eq!(harness.state().memories.error, None);
    }

    /// A deck's buttons record what the circuit does and play it back, and
    /// what was recorded is in a WAV file for the next run.
    #[test]
    fn a_deck_records_and_plays_with_its_buttons() {
        use egui_kittest::{Harness, kittest::Queryable};
        let folder = std::env::temp_dir().join(format!("dls-runtime-deck-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let file = CircuitFile::from_ron(
            r#"Circuit(format_version: 5, name: "tape", nets: { "in": 1, "out": 1 }, parts: {
                "key": (kind: Input(), pins: { "out": "in" }),
                "deck": (kind: Chip(name: "cassette"), pins: { "in": "in", "out": "out" }),
            })"#,
        )
        .unwrap();
        let place = Some(Place::beside(&folder.join("tape")));
        let kernel = Kernel::new(file.netlist().unwrap()).unwrap();
        let mut harness = Harness::builder().with_size([820.0, 560.0]).build_ui_state(
            |ui, window: &mut Window<_>| window.show(ui),
            Window::new(kernel, file, Kernel::new, place),
        );
        // The machine only runs when told to, so that its time is known.
        harness.state_mut().runner.stop();
        let run = |harness: &mut Harness<Window<_>>, key: Option<u64>, time| {
            let mut s = harness.state().shared.lock();
            if let Some(key) = key {
                s.kernel.set_input("key", key).unwrap();
            }
            let until = s.kernel.now() + time;
            s.kernel.run_until(until).unwrap();
            s.kernel.value(s.kernel.net("out").unwrap())
        };
        harness.run_steps(3);
        harness.get_by_label("Record").click();
        harness.run_steps(3);
        run(&mut harness, None, 20 * MS);
        run(&mut harness, Some(1), 30 * MS);
        run(&mut harness, Some(0), 20 * MS);
        harness.get_by_label("Stop").click();
        harness.run_steps(3);
        harness.get_by_label("Rewind").click();
        harness.run_steps(3);
        harness.get_by_label("Play").click();
        harness.run_steps(3);
        let heard: Vec<u64> = (0..4).map(|_| run(&mut harness, None, 15 * MS)).collect();
        assert_eq!(heard, [0, 1, 1, 0]);

        harness.state_mut().keep();
        assert_eq!(harness.state().saves.error, None);
        let wav = std::fs::read(folder.join("tape.deck.save.wav")).unwrap();
        assert!(wav.starts_with(b"RIFF") && wav.len() > 44 + 1500, "{}", wav.len());
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// The keys of a deck on the front panel work it, and its face has the
    /// name of its tape.
    #[test]
    fn a_deck_on_the_front_panel_is_worked_by_its_keys() {
        use dls_parts::io::cassette::Button;
        use egui_kittest::Harness;
        let file = CircuitFile::from_ron(
            r#"Circuit(format_version: 5, name: "tape", nets: { "in": 1, "out": 1 }, parts: {
                "key": (kind: Input(), pins: { "out": "in" }),
                "deck": (kind: Chip(name: "cassette"), pins: { "in": "in", "out": "out" }),
            }, panel: (parts: { "deck": (pos: (0, 0)) }))"#,
        )
        .unwrap();
        let kernel = Kernel::new(file.netlist().unwrap()).unwrap();
        let mut harness = Harness::builder().with_size([820.0, 560.0]).build_ui_state(
            |ui, window: &mut Window<_>| window.show(ui),
            Window::new(kernel, file, Kernel::new, None),
        );
        harness.state_mut().runner.stop();
        harness.run_steps(3);
        // Where the panel was drawn is known from its middle.
        let mut press = |key: deck::Key| {
            let i = deck::Key::ALL.iter().position(|&k| k == key).unwrap();
            let (x0, y0, x1, y1) = deck::Key::place(i);
            let status = {
                let window = harness.state_mut();
                let panel = window.panel.as_mut().unwrap();
                let rect = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(820.0, 560.0));
                let (min, max) = panel_bounds(&panel.doc).unwrap();
                panel.view.fit(rect, min, max);
                let at = panel.view.to_screen(rect, (x0 + x1) / 2.0, (y0 + y1) / 2.0);
                let shared = Arc::clone(&window.shared);
                panel.press(&mut shared.lock(), rect, at);
                panel.faces["deck"].clone()
            };
            harness.run_steps(2);
            let mut s = harness.state().shared.lock();
            let until = s.kernel.now() + 5 * MS;
            s.kernel.run_until(until).unwrap();
            drop(s);
            harness.run_steps(2);
            let Face::Deck { tape, .. } = status else { panic!("{status:?}") };
            let panel = harness.state().panel.as_ref().unwrap();
            let Face::Deck { status, .. } = panel.faces["deck"].clone() else { panic!() };
            (tape, status)
        };
        let (tape, status) = press(deck::Key::Record);
        assert_eq!((tape.as_str(), status.button, status.turns), ("blank tape", Button::Record, true));
        let (_, status) = press(deck::Key::Stop);
        assert_eq!((status.button, status.turns), (Button::Stop, false));
        assert!(status.length > Some(0), "something is recorded");
        let (_, status) = press(deck::Key::Eject);
        assert_eq!(status.length, None);
    }

    /// A click on a ROM on the front panel opens its window; another image
    /// starts the machine with it, and shows on the panel.
    #[test]
    fn a_rom_on_the_front_panel_is_changed_in_its_window() {
        use egui_kittest::{Harness, kittest::Queryable};
        let file = CircuitFile::from_ron(
            r#"Circuit(format_version: 5, name: "rom", nets: { "a": 1, "d": 8 }, parts: {
                "key": (kind: Input(), pins: { "out": "a" }),
                "rom": (kind: Rom(addr_width: 1, data_width: 8), pins: { "addr": "a", "data": "d" }),
            }, panel: (parts: { "rom": (pos: (0, 0)) }))"#,
        )
        .unwrap();
        let kernel = Kernel::new(file.netlist().unwrap()).unwrap();
        let mut harness = Harness::builder().with_size([820.0, 560.0]).build_ui_state(
            |ui, window: &mut Window<_>| window.show(ui),
            Window::new(kernel, file, Kernel::new, None),
        );
        harness.state_mut().runner.stop();
        harness.run_steps(3);
        let holds = |window: &Window<_>| match &window.panel.as_ref().unwrap().faces["rom"] {
            Face::Socket { holds } => holds.clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!(holds(harness.state()), None, "it is blank");
        assert!(harness.query_by_label("Load image…").is_none());
        // The panel fills the window, and the ROM the panel.
        let at = egui::pos2(410.0, 290.0);
        harness.hover_at(at);
        harness.drag_at(at);
        harness.drop_at(at);
        harness.run_steps(3);
        harness.get_by_label("Load image…");
        let image = ImageFile::new("new.bin", [0x5a, 0xa5]);
        harness.state_mut().machine(Asked::Load("rom".into(), Some(image)));
        harness.state_mut().runner.stop();
        harness.run_steps(2);
        assert_eq!(holds(harness.state()).as_deref(), Some("new.bin"));
        harness.get_by_label("Back to nothing").click();
        harness.run_steps(3);
        harness.state_mut().runner.stop();
        assert_eq!(holds(harness.state()), None);
    }

    #[test]
    fn time_is_due_as_the_wall_clock_runs() {
        let start = Instant::now();
        let mut pace = Pace::new(start, 0);
        assert_eq!(pace.due(start, 0), 0);
        assert_eq!(pace.due(start + Duration::from_millis(20), 0), 20 * MS);
        assert_eq!(pace.due(start + Duration::from_millis(30), 25 * MS), 30 * MS);
    }

    #[test]
    fn a_run_far_behind_gives_up_the_time_owed() {
        let start = Instant::now();
        let mut pace = Pace::new(start, 0);
        // A second in, the run has reached 300 ms: it is due 100 ms on.
        let late = start + Duration::from_secs(1);
        assert_eq!(pace.due(late, 300 * MS), 400 * MS);
        // And from there, in step with the clock again.
        assert_eq!(pace.due(late + Duration::from_millis(50), 400 * MS), 450 * MS);
    }

    #[test]
    fn a_run_keeps_to_the_wall_clock() {
        let file = dls_format::CircuitFile::load(std::path::Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../examples/counter.ron"
        )))
        .unwrap();
        let kernel = Kernel::new(file.netlist().unwrap()).unwrap();
        let shared = Arc::new(Mutex::new(Shared { kernel, error: None }));
        let stop = Arc::new(AtomicBool::new(false));
        let start = Instant::now();
        let thread = {
            let (shared, stop) = (Arc::clone(&shared), Arc::clone(&stop));
            std::thread::spawn(move || drive(&shared, &stop))
        };
        std::thread::sleep(Duration::from_millis(50));
        let now = shared.lock().kernel.now();
        let wall = time_of(start.elapsed());
        stop.store(true, Ordering::Relaxed);
        thread.join().unwrap();
        assert!(now > 0, "it runs");
        assert!(now <= wall, "never ahead of the clock: {now} ps after {wall} ps");
    }
}
