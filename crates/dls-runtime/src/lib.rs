//! The window a compiled circuit runs in.
//!
//! [`run`] takes a [`Kernel`] running the code generated for a circuit and
//! runs it on a thread of its own, in step with the wall clock (or as
//! close to it as it can get), while the window shows the circuit's
//! screens, sends what is typed to its keyboards and plays its speakers.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use dls_compile::kernel::{Code, Kernel};
use dls_core::{SEC, Time};
use dls_gui::audio::{AudioOut, mix};
use dls_gui::devices::{image, keys_typed, picture};
use dls_parts::io::{Keyboard, MidiOut, Speaker};
use eframe::egui;
use parking_lot::{Mutex, MutexGuard};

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
const REPAINT: Duration = Duration::from_millis(15);

/// Runs `kernel` in a window titled `title` until the window is closed.
pub fn run<C: Code + Send + 'static>(kernel: Kernel<C>, title: &str) -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(title)
            .with_inner_size([820.0, 560.0])
            .with_min_inner_size([320.0, 240.0]),
        ..Default::default()
    };
    eframe::run_native(title, options, Box::new(move |_| Ok(Box::new(Window::new(kernel)))))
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

/// Runs the kernel in step with the wall clock until `stop` is set or it
/// fails.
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

/// A screen of the circuit, and its picture as last shown.
struct Screen {
    name: String,
    texture: Option<egui::TextureHandle>,
    /// The frame count of the picture shown.
    shown: u64,
    /// Width over height.
    aspect: f32,
}

struct Window<C: Code + Send + 'static> {
    shared: Arc<Mutex<Shared<C>>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    screens: Vec<Screen>,
    keyboards: Vec<String>,
    speakers: Vec<String>,
    synths: Vec<String>,
    audio: Option<AudioOut>,
    /// Why there is no sound, if there is none.
    audio_error: Option<String>,
    rate: Rate,
}

impl<C: Code + Send + 'static> Window<C> {
    fn new(kernel: Kernel<C>) -> Window<C> {
        let mut screens = kernel.parts_of_type("text_screen");
        screens.extend(kernel.parts_of_type("monitor"));
        let screens = screens
            .into_iter()
            .map(|name| Screen { name, texture: None, shown: 0, aspect: 4.0 / 3.0 })
            .collect();
        let keyboards = kernel.parts_of_type("keyboard");
        let speakers = kernel.parts_of_type("speaker");
        let synths = kernel.parts_of_type("midi_out");
        let shared = Arc::new(Mutex::new(Shared { kernel, error: None }));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (shared, stop) = (Arc::clone(&shared), Arc::clone(&stop));
            std::thread::spawn(move || drive(&shared, &stop))
        };
        Window {
            shared,
            stop,
            thread: Some(thread),
            screens,
            keyboards,
            speakers,
            synths,
            audio: None,
            audio_error: None,
            rate: Rate::default(),
        }
    }

    /// Sends `typed` to every keyboard.
    fn type_keys(&self, s: &mut Shared<C>, typed: &[u8]) {
        for name in &self.keyboards {
            let keyboard = s.kernel.component_mut(name).and_then(|c| c.as_any_mut());
            if let Some(keyboard) = keyboard.and_then(|k| k.downcast_mut::<Keyboard>()) {
                for &code in typed {
                    keyboard.press(code);
                }
            }
            if let Err(e) = s.kernel.wake_part(name) {
                s.error = Some(e.to_string());
            }
        }
    }

    /// Shows each screen's latest picture.
    fn update_screens(&mut self, ctx: &egui::Context, s: &Shared<C>) {
        for screen in &mut self.screens {
            let part = s.kernel.component(&screen.name).and_then(|c| c.as_any());
            let Some((frame, count, aspect)) = part.and_then(picture) else { continue };
            if screen.texture.is_some() && count == screen.shown && count != u64::MAX {
                continue;
            }
            let picture = image(frame);
            match &mut screen.texture {
                Some(texture) => texture.set(picture, egui::TextureOptions::NEAREST),
                None => {
                    let name = format!("screen {}", screen.name);
                    screen.texture = Some(ctx.load_texture(name, picture, egui::TextureOptions::NEAREST));
                }
            }
            (screen.shown, screen.aspect) = (count, aspect);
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

    /// Each screen, side by side, as large as fits.
    fn draw_screens(&self, ui: &mut egui::Ui) {
        let area = ui.max_rect();
        let width = area.width() / self.screens.len() as f32;
        for (i, screen) in self.screens.iter().enumerate() {
            let Some(texture) = &screen.texture else { continue };
            let cell = egui::Rect::from_min_size(
                area.min + egui::vec2(width * i as f32, 0.0),
                egui::vec2(width, area.height()),
            );
            let size = if cell.width() / cell.height() > screen.aspect {
                egui::vec2(cell.height() * screen.aspect, cell.height())
            } else {
                egui::vec2(cell.width(), cell.width() / screen.aspect)
            };
            let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            let at = egui::Rect::from_center_size(cell.center(), size);
            ui.painter().image(texture.id(), at, uv, egui::Color32::WHITE);
        }
    }
}

impl<C: Code + Send + 'static> eframe::App for Window<C> {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let typed = if self.keyboards.is_empty() { Vec::new() } else { ctx.input(|i| keys_typed(&i.events)) };
        let (now, error) = {
            let shared = Arc::clone(&self.shared);
            let mut s = shared.lock();
            if !typed.is_empty() {
                self.type_keys(&mut s, &typed);
            }
            self.update_screens(&ctx, &s);
            self.play(&mut s);
            (s.kernel.now(), s.error.clone())
        };
        let frames = self.screens.first().map_or(0, |s| s.shown);
        self.rate.measure(Instant::now(), now, if frames == u64::MAX { 0 } else { frames });
        egui::Panel::bottom("status").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(format!("{:.1} s: {}", now as f64 / SEC as f64, self.rate.text()));
                if let Some(e) = error.as_ref().or(self.audio_error.as_ref()) {
                    ui.colored_label(ui.visuals().error_fg_color, e);
                } else if !self.keyboards.is_empty() {
                    ui.weak("Typing goes to the circuit's keyboard.");
                }
            });
        });
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(egui::Color32::BLACK)).show(ui, |ui| {
            if self.screens.is_empty() {
                ui.centered_and_justified(|ui| ui.weak("This circuit has no screen."));
            } else {
                self.draw_screens(ui);
            }
        });
        if error.is_none() {
            ctx.request_repaint_after(REPAINT);
        }
    }
}

impl<C: Code + Send + 'static> Drop for Window<C> {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dls_core::MS;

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
