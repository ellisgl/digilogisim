//! Windows for the circuit's MIDI parts: a piano for each MIDI source,
//! played with the mouse or the computer keyboard, and a message log for
//! each instrument.

use std::collections::{BTreeMap, BTreeSet};

use dls_parts::io::{MidiIn, MidiOut};
use eframe::egui::{self, Color32, Rect, Sense, Stroke, vec2};

use super::EditorApp;

/// Keys of the computer keyboard, from C up: the home row for white keys
/// and the row above for black ones, as music programs lay them out.
const KEYS: [(egui::Key, u8); 17] = [
    (egui::Key::A, 0),
    (egui::Key::W, 1),
    (egui::Key::S, 2),
    (egui::Key::E, 3),
    (egui::Key::D, 4),
    (egui::Key::F, 5),
    (egui::Key::T, 6),
    (egui::Key::G, 7),
    (egui::Key::Y, 8),
    (egui::Key::H, 9),
    (egui::Key::U, 10),
    (egui::Key::J, 11),
    (egui::Key::K, 12),
    (egui::Key::O, 13),
    (egui::Key::L, 14),
    (egui::Key::P, 15),
    (egui::Key::Semicolon, 16),
];

/// Two octaves shown.
const OCTAVES: u8 = 2;

#[derive(Default)]
pub(super) struct MidiWindows {
    pianos: BTreeMap<String, Piano>,
    closed: BTreeSet<String>,
}

struct Piano {
    /// The lowest C shown, as a MIDI note.
    base: u8,
    /// Notes held down, by mouse or keyboard.
    held: BTreeSet<u8>,
    mouse: Option<u8>,
}

impl Default for Piano {
    fn default() -> Piano {
        Piano { base: 60, held: BTreeSet::new(), mouse: None }
    }
}

fn is_black(note: u8) -> bool {
    matches!(note % 12, 1 | 3 | 6 | 8 | 10)
}

/// The keys of a piano drawn in `rect`: each note with its rectangle,
/// black keys first (they are on top).
fn piano_keys(rect: Rect, base: u8) -> Vec<(u8, Rect)> {
    let whites: Vec<u8> = (base..base + 12 * OCTAVES + 1).filter(|&n| !is_black(n)).collect();
    let w = rect.width() / whites.len() as f32;
    let mut keys = Vec::new();
    for (i, &n) in whites.iter().enumerate() {
        if n + 1 < base + 12 * OCTAVES && is_black(n + 1) {
            let x = rect.left() + (i as f32 + 1.0) * w - w * 0.3;
            keys.push((
                n + 1,
                Rect::from_min_size(egui::pos2(x, rect.top()), vec2(w * 0.6, rect.height() * 0.6)),
            ));
        }
    }
    for (i, &n) in whites.iter().enumerate() {
        keys.push((
            n,
            Rect::from_min_size(egui::pos2(rect.left() + i as f32 * w, rect.top()), vec2(w, rect.height())),
        ));
    }
    keys
}

impl EditorApp {
    pub(super) fn midi_windows(&mut self, ctx: &egui::Context) {
        let Some(sim) = self.session.sim() else { return };
        let sources: Vec<_> =
            sim.parts_of_type("midi_in").into_iter().map(|id| (sim.part_name(id).to_string(), id)).collect();
        let synths: Vec<_> =
            sim.parts_of_type("midi_out").into_iter().map(|id| (sim.part_name(id).to_string(), id)).collect();
        self.midi.pianos.retain(|name, _| sources.iter().any(|(n, _)| n == name));
        for (i, (name, id)) in sources.into_iter().enumerate() {
            let key = format!("in {name}");
            if self.midi.closed.contains(&key) {
                continue;
            }
            let piano = self.midi.pianos.entry(name.clone()).or_default();
            let before = piano.held.clone();
            let mut open = true;
            let at = self.canvas_rect.left_bottom() + vec2(16.0 + 24.0 * i as f32, -200.0 - 24.0 * i as f32);
            egui::Window::new(format!("MIDI keyboard: {name}"))
                .id(egui::Id::unique(("midi in", &name)))
                .open(&mut open)
                .default_pos(at)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        if ui.button("Octave down").clicked() && piano.base >= 12 {
                            piano.base -= 12;
                            piano.held.clear();
                        }
                        ui.label(format!("C{}", piano.base as i32 / 12 - 1));
                        if ui.button("Octave up").clicked() && piano.base <= 96 {
                            piano.base += 12;
                            piano.held.clear();
                        }
                    });
                    let (rect, response) =
                        ui.allocate_exact_size(vec2(420.0, 110.0), Sense::click_and_drag());
                    let keys = piano_keys(rect, piano.base);
                    // The mouse plays the key under it while pressed.
                    let pointer =
                        response.interact_pointer_pos().filter(|_| response.is_pointer_button_down_on());
                    let under =
                        pointer.and_then(|p| keys.iter().find(|(_, r)| r.contains(p)).map(|(n, _)| *n));
                    if under != piano.mouse {
                        if let Some(n) = piano.mouse {
                            piano.held.remove(&n);
                        }
                        if let Some(n) = under {
                            piano.held.insert(n);
                        }
                        piano.mouse = under;
                    }
                    // Playing a key with the mouse also lets the computer
                    // keyboard play.
                    if response.is_pointer_button_down_on() && !response.has_focus() {
                        response.request_focus();
                    }
                    let focused = response.has_focus();
                    if focused {
                        ui.input(|input| {
                            for event in &input.events {
                                if let egui::Event::Key { key, pressed, repeat: false, .. } = event
                                    && let Some(&(_, offset)) = KEYS.iter().find(|(k, _)| k == key)
                                {
                                    let note = piano.base + offset;
                                    if *pressed {
                                        piano.held.insert(note);
                                    } else {
                                        piano.held.remove(&note);
                                    }
                                }
                            }
                        });
                    } else if piano.mouse.is_none() {
                        piano.held.clear();
                    }
                    let painter = ui.painter();
                    let stroke = Stroke::new(1.0, Color32::from_gray(40));
                    let lit = ui.visuals().selection.bg_fill;
                    for (n, r) in keys.iter().rev() {
                        let fill = if piano.held.contains(n) {
                            lit
                        } else if is_black(*n) {
                            Color32::from_gray(20)
                        } else {
                            Color32::from_gray(245)
                        };
                        painter.rect(*r, 2.0, fill, stroke, egui::StrokeKind::Inside);
                    }
                    if focused {
                        painter.rect_stroke(
                            rect,
                            0.0,
                            ui.visuals().selection.stroke,
                            egui::StrokeKind::Outside,
                        );
                        ui.weak("Keys A to ; play white notes, W E T Y U O P black ones.");
                    } else {
                        ui.weak("Click or drag on the keys; click to play from the computer keyboard.");
                    }
                });
            if !open {
                self.midi.closed.insert(key);
                piano.held.clear();
            }
            let after = piano.held.clone();
            if before != after {
                let off: Vec<_> = before.difference(&after).copied().collect();
                let on: Vec<_> = after.difference(&before).copied().collect();
                self.session.operate(id, move |source: &mut MidiIn| {
                    for &n in &off {
                        source.note_off(n);
                    }
                    for &n in &on {
                        source.note_on(n, 100);
                    }
                });
            }
        }
        let Some(sim) = self.session.sim() else { return };
        for (i, (name, id)) in synths.into_iter().enumerate() {
            let key = format!("out {name}");
            if self.midi.closed.contains(&key) {
                continue;
            }
            let Some(synth) = sim.component(id).and_then(|c| c.downcast_ref::<MidiOut>()) else { continue };
            let mut open = true;
            let at =
                self.canvas_rect.right_bottom() + vec2(-340.0 - 24.0 * i as f32, -260.0 - 24.0 * i as f32);
            egui::Window::new(format!("MIDI out: {name}"))
                .id(egui::Id::unique(("midi out", &name)))
                .open(&mut open)
                .default_pos(at)
                .default_size([320.0, 200.0])
                .show(ctx, |ui| {
                    let sound = if self.session.sound { "" } else { " (sound is off)" };
                    ui.weak(format!("{} notes held{sound}", synth.held()));
                    egui::ScrollArea::vertical().stick_to_bottom(true).auto_shrink([false, false]).show(
                        ui,
                        |ui| {
                            for line in synth.log() {
                                ui.monospace(line);
                            }
                        },
                    );
                });
            if !open {
                self.midi.closed.insert(key);
            }
        }
    }

    /// The messages a MIDI instrument has logged.
    pub fn midi_log(&self, name: &str) -> Vec<String> {
        let Some(sim) = self.session.sim() else { return Vec::new() };
        sim.part(name)
            .and_then(|id| sim.component(id))
            .and_then(|c| c.downcast_ref::<MidiOut>())
            .map(|m| m.log().map(str::to_string).collect())
            .unwrap_or_default()
    }

    /// Opens the MIDI windows that were closed.
    pub(super) fn show_midi(&mut self) {
        self.midi.closed.clear();
    }

    /// Opens the windows of the MIDI part `name` if they were closed.
    pub(super) fn show_midi_of(&mut self, name: &str) {
        self.midi.closed.remove(&format!("in {name}"));
        self.midi.closed.remove(&format!("out {name}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_piano_has_black_keys_over_white_ones() {
        let keys = piano_keys(Rect::from_min_size(egui::Pos2::ZERO, vec2(150.0, 100.0)), 60);
        let whites = keys.iter().filter(|(n, _)| !is_black(*n)).count();
        let blacks = keys.iter().filter(|(n, _)| is_black(*n)).count();
        assert_eq!((whites, blacks), (15, 10), "two octaves and the top C");
        // Between C and D, at the top, is C#; lower down, it is C or D.
        let at = |x: f32, y: f32| keys.iter().find(|(_, r)| r.contains(egui::pos2(x, y))).map(|(n, _)| *n);
        assert_eq!(at(10.0, 20.0), Some(61));
        assert_eq!(at(5.0, 90.0), Some(60));
        assert_eq!(at(149.0, 90.0), Some(84));
    }
}
