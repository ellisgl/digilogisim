//! Windows that show what the circuit's memories hold while it runs, with
//! the word that is addressed marked. They only look: nothing in the
//! circuit changes. Of a large memory, only the rows in view are read.

use std::collections::BTreeMap;
use std::ops::Range;

use dls_core::Simulator;
use dls_format::storage::{self, Words};
use eframe::egui::{self, TextStyle, text::LayoutJob};

use super::EditorApp;

/// The windows that are open, by what the simulation calls the memory:
/// `cpu/ram`.
pub(super) type Memories = BTreeMap<String, MemoryView>;

/// One memory's window.
#[derive(Default)]
pub(super) struct MemoryView {
    /// Keep the word that is addressed in view.
    follow: bool,
    /// What is typed in Go to.
    go: String,
    /// The word gone to, marked until another is.
    gone_to: Option<usize>,
    /// Bring this word into view on the next frame.
    bring: Option<usize>,
    /// The rows in view in the last frame.
    shown: Range<usize>,
}

/// How many words there are in a row, for words of `width` bits.
fn words_in_row(width: u32) -> usize {
    match width {
        0..=8 => 16,
        9..=16 => 8,
        17..=32 => 4,
        _ => 2,
    }
}

/// How many hexadecimal digits `bits` bits take.
fn digits(bits: u32) -> usize {
    bits.div_ceil(4).max(1) as usize
}

/// How many digits the addresses of a memory of `len` words have.
fn address_digits(len: usize) -> usize {
    digits(len.next_power_of_two().trailing_zeros())
}

/// A word as it is listed: `3E`, or `XX` if it is not known.
fn word_text(word: Option<u64>, width: u32) -> String {
    let n = digits(width);
    word.map_or_else(|| "X".repeat(n), |w| format!("{w:0n$X}"))
}

/// The byte as text; a dot for what has no character, or is not known.
fn character(word: Option<u64>) -> char {
    match word {
        Some(b @ 0x20..=0x7e) => b as u8 as char,
        _ => '.',
    }
}

/// The address `text` gives: hexadecimal, as the list has them, with or
/// without `0x` or `$`.
fn parse_address(text: &str, len: usize) -> Result<usize, String> {
    let text = text.trim();
    let hex = text.strip_prefix("0x").or(text.strip_prefix("0X")).or(text.strip_prefix('$')).unwrap_or(text);
    match usize::from_str_radix(hex, 16) {
        Ok(a) if a < len => Ok(a),
        Ok(_) => Err(format!("The last address is {:X}", len - 1)),
        Err(_) => Err("An address in hexadecimal, like 1F0".into()),
    }
}

/// How the words of a row are marked.
struct Marks {
    /// The word on the address pins, or the next one of a serial memory.
    addressed: Option<usize>,
    /// Whether it is being read or written.
    active: bool,
    gone_to: Option<usize>,
}

/// One row: the address, the words, and for bytes the text they are.
fn row_job(ui: &egui::Ui, words: &Words<'_>, row: usize, marks: &Marks) -> LayoutJob {
    let (len, width, n) = (words.len(), words.width(), words_in_row(words.width()));
    let v = ui.visuals();
    let plain = egui::TextFormat::simple(TextStyle::Monospace.resolve(ui.style()), v.text_color());
    let weak = egui::TextFormat { color: v.weak_text_color(), ..plain.clone() };
    let format = |a: usize, unknown: bool| {
        let mut f = if unknown { weak.clone() } else { plain.clone() };
        if marks.gone_to == Some(a) {
            f.underline = egui::Stroke::new(1.0, v.text_color());
        }
        if marks.addressed == Some(a) {
            // Filled while it is used; otherwise only underlined.
            if marks.active {
                f.background = v.selection.bg_fill;
                f.color = v.selection.stroke.color;
            }
            f.underline = egui::Stroke::new(2.0, v.selection.stroke.color);
        }
        f
    };
    let first = row * n;
    let mut job = LayoutJob::default();
    job.append(&format!("{first:0w$X} ", w = address_digits(len)), 0.0, weak.clone());
    let all: Vec<_> = (first..first + n).map(|a| (a, (a < len).then(|| words.word(a)))).collect();
    for (i, &(a, word)) in all.iter().enumerate() {
        // A wider gap halfway helps the eye.
        job.append(if i == n / 2 && n > 2 { "  " } else { " " }, 0.0, plain.clone());
        match word {
            Some(word) => job.append(&word_text(word, width), 0.0, format(a, word.is_none())),
            None => job.append(&" ".repeat(digits(width)), 0.0, plain.clone()),
        }
    }
    if width == 8 {
        job.append("  ", 0.0, plain.clone());
        for (a, word) in all {
            if let Some(word) = word {
                job.append(&character(word).to_string(), 0.0, format(a, word.is_none()));
            }
        }
    }
    job
}

impl MemoryView {
    fn ui(&mut self, ui: &mut egui::Ui, name: &str, words: &Words<'_>, address: Option<(usize, bool)>) {
        let (len, width) = (words.len(), words.width());
        ui.horizontal_wrapped(|ui| {
            let noun = if width == 8 { "bytes".to_string() } else { format!("words of {width} bits") };
            ui.label(format!("{len} {noun}"));
            ui.separator();
            let label = ui.label("Go to");
            let field = ui
                .add(egui::TextEdit::singleline(&mut self.go).hint_text("address").desired_width(70.0))
                .labelled_by(label.id);
            if !self.go.trim().is_empty() {
                match parse_address(&self.go, len) {
                    Ok(a) if field.changed() => {
                        (self.gone_to, self.bring) = (Some(a), Some(a));
                        // It would go back at once.
                        self.follow = false;
                    }
                    Ok(_) => {}
                    Err(e) => _ = ui.colored_label(ui.visuals().error_fg_color, e),
                }
            } else {
                self.gone_to = None;
            }
            ui.checkbox(&mut self.follow, "Follow").on_hover_text("Keep the word that is addressed in view");
        });
        let n = words_in_row(width);
        if self.follow
            && let Some((a, true)) = address
            && !self.shown.contains(&(a / n))
        {
            self.bring = Some(a);
        }
        ui.separator();
        let height = ui.text_style_height(&TextStyle::Monospace);
        let step = height + ui.spacing().item_spacing.y;
        // Room for the line below.
        let room = (ui.available_height() - ui.text_style_height(&TextStyle::Body) - 16.0).max(step);
        let mut area =
            egui::ScrollArea::both().id_salt(("memory", name)).auto_shrink([false, false]).max_height(room);
        if let Some(a) = self.bring.take() {
            // In the middle.
            area = area.vertical_scroll_offset(((a / n) as f32 * step - (room - step) / 2.0).max(0.0));
        }
        let marks = Marks {
            addressed: address.map(|(a, _)| a),
            active: address.is_some_and(|(_, active)| active),
            gone_to: self.gone_to,
        };
        area.show_rows(ui, height, len.div_ceil(n), |ui, rows| {
            // The last one may be cut off.
            self.shown = rows.start..rows.end.saturating_sub(1).max(rows.start + 1);
            for row in rows {
                let job = row_job(ui, words, row, &marks);
                ui.add(egui::Label::new(job).wrap_mode(egui::TextWrapMode::Extend));
            }
        });
        ui.separator();
        ui.label(address_line(words, address));
    }
}

/// What the line below the list says.
fn address_line(words: &Words<'_>, address: Option<(usize, bool)>) -> String {
    let Some((a, active)) = address else { return "The address is not known".into() };
    let word = word_text(words.word(a), words.width());
    let idle = if active { "" } else { " (not read or written now)" };
    format!("Address {a:0w$X}: {word}{idle}", w = address_digits(words.len()))
}

/// The part `name` as a memory, and the address it is given.
fn look<'a>(sim: &'a Simulator, name: &str) -> Option<(Words<'a>, Option<(usize, bool)>)> {
    let part = sim.part(name)?;
    let words = storage::words(sim.component(part)?)?;
    let address = words.address(|pin| sim.pin_value(part, pin));
    Some((words, address))
}

impl EditorApp {
    /// True if the part `name` of the circuit shown is a memory that can be
    /// looked into.
    pub(super) fn is_memory(&self, name: &str) -> bool {
        self.session.sim().is_some_and(|sim| look(sim, &self.full_name(name)).is_some())
    }

    /// The selected part, if it is one memory.
    pub(super) fn selected_memory(&self) -> Option<String> {
        let mut names = self.edit.selection.iter();
        let (name, None) = (names.next()?, names.next()) else { return None };
        self.is_memory(name).then(|| name.clone())
    }

    /// Opens the window on the memory `name` of the circuit shown.
    pub fn show_memory(&mut self, name: &str) {
        self.open_memory(self.full_name(name));
    }

    fn open_memory(&mut self, full: String) {
        self.memories.entry(full).or_default();
    }

    /// The button that opens the selected memory's window.
    pub(super) fn memory_button(&mut self, ui: &mut egui::Ui) {
        let Some(name) = self.selected_memory() else { return };
        if ui
            .button("Show contents")
            .on_hover_text("See what it holds, also while the circuit runs (double click, or Enter)")
            .clicked()
        {
            self.show_memory(&name);
        }
    }

    /// View > Memories: every memory there is, also those in subcircuits.
    pub(super) fn memories_menu(&mut self, ui: &mut egui::Ui) {
        let Some(sim) = self.session.sim() else {
            ui.weak("The circuit has a problem, and does not run");
            return;
        };
        let names: Vec<String> = sim
            .parts()
            .filter(|&p| sim.component(p).and_then(storage::words).is_some())
            .map(|p| sim.part_name(p).to_string())
            .collect();
        if names.is_empty() {
            ui.weak("The circuit has no memory to look into");
        }
        egui::ScrollArea::vertical().max_height(400.0).show(ui, |ui| {
            for name in names {
                if ui.button(&name).clicked() {
                    self.open_memory(name);
                    ui.close();
                }
            }
        });
    }

    pub(super) fn memory_windows(&mut self, ctx: &egui::Context) {
        if self.memories.is_empty() {
            return;
        }
        // While a circuit cannot run, they wait for it.
        let Some(sim) = self.session.sim() else { return };
        let corner = self.canvas_rect.left_top();
        let mut i = 0.0;
        self.memories.retain(|name, view| {
            let Some((words, address)) = look(sim, name) else { return false };
            let mut open = true;
            egui::Window::new(format!("Memory: {name}"))
                .id(egui::Id::unique(("memory window", name)))
                .open(&mut open)
                .default_pos(corner + egui::vec2(16.0 + 24.0 * i, 16.0 + 24.0 * i))
                .default_size([620.0, 300.0])
                .resizable(true)
                .show(ctx, |ui| view.ui(ui, name, &words, address));
            i += 1.0;
            open
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_and_addresses_are_written_in_hexadecimal() {
        assert_eq!(word_text(Some(0x3e), 8), "3E");
        assert_eq!(word_text(Some(5), 12), "005");
        assert_eq!(word_text(None, 9), "XXX");
        assert_eq!([address_digits(16), address_digits(32768), address_digits(2)], [1, 4, 1]);
        assert_eq!([Some(0x41), Some(0x0d), None].map(character), ['A', '.', '.']);
        for text in ["1f0", " 0x1F0", "$1F0"] {
            assert_eq!(parse_address(text, 0x200), Ok(0x1f0));
        }
        assert_eq!(parse_address("200", 0x200), Err("The last address is 1FF".into()));
        assert!(parse_address("xyz", 0x200).is_err());
    }
}
