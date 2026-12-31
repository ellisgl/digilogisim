//! What the circuit's devices show and take, whatever runs the circuit
//! (the editor's simulator, or a compiled program): the pictures of
//! screens ([`dls_core::Device::picture`]), the faces of displays (each
//! of a part as [`dls_core::Simulator::component`] gives it), and typed
//! keys as ASCII codes.

use std::any::Any;

use dls_core::{Picture, Time};
use dls_parts::io::{LedMatrix, SevenSegment};
use eframe::egui;

use crate::canvas::Face;
use crate::deck::DeckStatus;

/// The most dots an enlarged picture may have: it is made and sent to the
/// graphics card for each picture of the screen.
const MOST_DOTS: usize = 1_500_000;

/// A screen's picture as an image to show, each of its dots `times` dots
/// across and down. A picture with fewer pixels than its size says is
/// black where they are missing.
fn image(picture: &Picture<'_>, times: [usize; 2]) -> egui::ColorImage {
    let size = [picture.width * times[0], picture.height * times[1]];
    let mut pixels = Vec::with_capacity(size[0] * size[1]);
    for y in 0..picture.height {
        let row = pixels.len();
        for x in 0..picture.width {
            let p = picture.pixels.get(y * picture.width + x).copied().unwrap_or(0);
            let color = egui::Color32::from_rgb((p >> 16) as u8, (p >> 8) as u8, p as u8);
            pixels.extend(std::iter::repeat_n(color, times[0]));
        }
        for _ in 1..times[1] {
            pixels.extend_from_within(row..row + size[0]);
        }
    }
    egui::ColorImage::new(size, pixels)
}

/// How many times to enlarge a picture of `width` by `height` dots that is
/// shown on `shown` dots of the display.
fn enlarged(width: usize, height: usize, shown: egui::Vec2) -> [usize; 2] {
    let mut times = [(shown.x, width), (shown.y, height)]
        .map(|(s, dots)| (s / dots.max(1) as f32).ceil().max(1.0) as usize);
    while width * times[0] * height * times[1] > MOST_DOTS && times != [1, 1] {
        times = times.map(|t| (t - 1).max(1));
    }
    times
}

/// A screen's picture on the graphics card.
///
/// A picture is seldom shown at a whole number of times its size. Its dots
/// must be alike all the same: taking the nearest for each dot of the
/// display makes some rows twice as high as others, and letters look cut
/// off. So it is enlarged a whole number of times first, to the size it is
/// shown at or more, and smoothed down from that, which only touches the
/// edges of its dots.
#[derive(Default)]
pub struct ScreenTexture {
    texture: Option<egui::TextureHandle>,
    /// The frame count of the picture, and how many times it is enlarged.
    holds: (u64, [usize; 2]),
    /// The size it was last shown at, in dots of the display.
    shown: egui::Vec2,
}

impl ScreenTexture {
    /// Takes `picture`, of the screen `name`, unless it has it already.
    pub fn update(&mut self, ctx: &egui::Context, name: &str, picture: &Picture<'_>) {
        let holds = (picture.frames, enlarged(picture.width, picture.height, self.shown));
        if self.texture.is_some() && holds == self.holds && picture.frames != u64::MAX {
            return;
        }
        let image = image(picture, holds.1);
        match &mut self.texture {
            Some(texture) => texture.set(image, egui::TextureOptions::LINEAR),
            None => {
                let name = format!("screen {name}");
                self.texture = Some(ctx.load_texture(name, image, egui::TextureOptions::LINEAR));
            }
        }
        self.holds = holds;
    }

    /// The texture to show at `size` points, if there is a picture.
    pub fn at_size(&mut self, ctx: &egui::Context, size: egui::Vec2) -> Option<&egui::TextureHandle> {
        self.shown = size * ctx.pixels_per_point();
        self.texture.as_ref()
    }

    /// The frame count of the picture.
    pub fn frames(&self) -> u64 {
        self.holds.0
    }
}

/// What a display part shows at `now`, with the light of the last
/// `window` of simulated time blended as the eye blends it.
pub fn face(part: &dyn Any, now: Time, window: Time) -> Option<Face> {
    if let Some(k) = part.downcast_ref::<dls_parts::io::Keypad>() {
        return Some(Face::Keys { held: k.held() });
    }
    if let Some(relay) = part.downcast_ref::<dls_parts::Relay>() {
        return Some(Face::Relay { pulled_in: relay.pulled_in() });
    }
    if let Some(deck) = part.downcast_ref::<dls_parts::io::Deck>() {
        return Some(Face::Deck { status: DeckStatus::of(deck, now), tape: String::new() });
    }
    if let Some(d) = part.downcast_ref::<SevenSegment>() {
        return Some(Face::Segments {
            lit: d.digits_lit(now, window),
            colon: d.colon_lit(now, window),
            color: d.color(),
        });
    }
    if let Some(hex) = part.downcast_ref::<dls_parts::io::HexDisplay>() {
        return Some(Face::Hex { lit: hex.lit(now, window), color: hex.color() });
    }
    if let Some(led) = part.downcast_ref::<dls_parts::io::RgbLed>() {
        return Some(Face::Rgb { lit: led.lit(now, window) });
    }
    if let Some(lcd) = part.downcast_ref::<dls_parts::io::CharLcd>() {
        let (ink, paper) = lcd.colors();
        return Some(Face::Lcd { dots: lcd.dots(now), ink, paper, backlight: lcd.backlight() });
    }
    if let Some(oled) = part.downcast_ref::<dls_parts::io::Oled>() {
        let (_, height) = oled.size();
        // Lower contrast dims the panel, never to black.
        let level = 0.35 + 0.65 * oled.controller().contrast() as f32 / 255.0;
        let dim = |c: u32| {
            let ch = |s: u32| ((c >> s & 0xff) as f32 * level) as u32;
            ch(16) << 16 | ch(8) << 8 | ch(0)
        };
        let colors = (0..height).map(|y| dim(oled.color().at(y))).collect();
        return Some(Face::Pixels { lit: oled.pixels(), colors, back: 0x08080a });
    }
    if let Some(lcd) = part.downcast_ref::<dls_parts::io::NokiaLcd>() {
        // More contrast, darker dots; the usual setting (0x3F) and up
        // look black.
        let level = (lcd.controller().contrast() as f32 / 63.0).min(1.0);
        let mix = |from: u32, to: u32| (from as f32 + (to as f32 - from as f32) * level) as u32;
        let ink = mix(0x9a, 0x18) << 16 | mix(0xa8, 0x20) << 8 | mix(0x90, 0x18);
        let colors = vec![ink; dls_parts::io::nokia_lcd::HEIGHT];
        return Some(Face::Pixels { lit: lcd.controller().pixels(), colors, back: 0x9aa890 });
    }
    if let Some(m) = part.downcast_ref::<LedMatrix>() {
        let (cols, rows) = m.size();
        return Some(Face::Leds { cols, rows, lit: m.lit(now, window), color: m.color() });
    }
    None
}

/// ASCII codes for the keys in `events`, `modifiers` held: text, Enter,
/// Backspace, Tab, Escape, Delete, and Ctrl with a letter for control
/// codes. Pasted text is typed too, its line ends as Enter.
///
/// Ctrl+C and Ctrl+X come as Copy and Cut events rather than as keys
/// (on a Mac, Cmd+C and Cmd+X do, and Ctrl+C comes as a key), so with
/// Ctrl held those are the control codes too: Ctrl+C stops a BASIC
/// program.
pub fn keys_typed(events: &[egui::Event], modifiers: egui::Modifiers) -> Vec<u8> {
    let mut out = Vec::new();
    for event in events {
        match event {
            egui::Event::Text(text) => out.extend(text.chars().filter(char::is_ascii).map(|c| c as u8)),
            egui::Event::Copy if modifiers.ctrl => out.push(0x03),
            egui::Event::Cut if modifiers.ctrl => out.push(0x18),
            egui::Event::Paste(text) => out.extend(crate::terminal::typed_text(text)),
            egui::Event::Key { key, pressed: true, modifiers, .. } => {
                let code = match key {
                    egui::Key::Enter => Some(0x0d),
                    egui::Key::Backspace => Some(0x08),
                    egui::Key::Tab => Some(0x09),
                    egui::Key::Escape => Some(0x1b),
                    egui::Key::Delete => Some(0x7f),
                    _ if modifiers.ctrl => {
                        let name = key.name();
                        let mut chars = name.chars();
                        match (chars.next(), chars.next()) {
                            (Some(c), None) if c.is_ascii_alphabetic() => {
                                Some(c.to_ascii_uppercase() as u8 - b'@')
                            }
                            _ => None,
                        }
                    }
                    _ => None,
                };
                out.extend(code);
            }
            _ => {}
        }
    }
    out
}

/// [`keys_typed`], and apart from it the text pasted: a circuit's serial
/// port is not as fast as that comes.
pub fn typed_and_pasted(events: &[egui::Event], modifiers: egui::Modifiers) -> (Vec<u8>, Vec<u8>) {
    let (pasted, typed): (Vec<_>, Vec<_>) =
        events.iter().cloned().partition(|e| matches!(e, egui::Event::Paste(_)));
    (keys_typed(&typed, modifiers), keys_typed(&pasted, modifiers))
}

/// Lines kept in a terminal window.
const MAX_LINES: usize = 2000;

/// The text a serial terminal shows: a glass teletype, with carriage return,
/// line feed, backspace and tab.
#[derive(Default)]
pub struct TextScreen {
    lines: Vec<String>,
    /// The last byte was a carriage return (so a line feed after it adds
    /// no second line).
    after_cr: bool,
}

impl TextScreen {
    /// Takes bytes the circuit sent.
    pub fn feed(&mut self, bytes: &[u8]) {
        if self.lines.is_empty() {
            self.lines.push(String::new());
        }
        for &b in bytes {
            // Some machines set bit 7 on every character.
            let b = b & 0x7f;
            let after_cr = std::mem::take(&mut self.after_cr);
            match b {
                b'\r' => {
                    self.lines.push(String::new());
                    self.after_cr = true;
                }
                b'\n' if after_cr => {}
                b'\n' => self.lines.push(String::new()),
                0x08 | 0x7f => {
                    self.lines.last_mut().unwrap().pop();
                }
                b'\t' => {
                    let line = self.lines.last_mut().unwrap();
                    let n = 8 - line.chars().count() % 8;
                    line.extend(std::iter::repeat_n(' ', n));
                }
                0x20..=0x7e => self.lines.last_mut().unwrap().push(b as char),
                _ => {}
            }
        }
        if self.lines.len() > MAX_LINES {
            self.lines.drain(..self.lines.len() - MAX_LINES);
        }
    }

    /// The lines shown, joined by line feeds.
    pub fn text(&self) -> String {
        self.lines.join("\n")
    }

    /// Draws the text in `color`. As on a terminal, a line too long for
    /// the width there is goes on in the next row, wherever that cuts it.
    pub fn show(&self, ui: &mut egui::Ui, color: egui::Color32) -> egui::Response {
        let font = egui::TextStyle::Monospace.resolve(ui.style());
        let mut job = egui::text::LayoutJob::simple(self.text(), font, color, ui.available_width());
        job.wrap.break_anywhere = true;
        ui.add(egui::Label::new(job))
    }
}

#[cfg(test)]
mod tests {
    /// Dots come out alike: enlarged a whole number of times, and never so
    /// far that a picture costs too much.
    #[test]
    fn a_picture_is_enlarged_a_whole_number_of_times() {
        use super::*;
        let picture =
            Picture { width: 2, height: 2, pixels: &[0xff0000, 0x00ff00, 0x0000ff], frames: 1, aspect: 1.0 };
        let (r, g, b, k) =
            (egui::Color32::RED, egui::Color32::GREEN, egui::Color32::BLUE, egui::Color32::BLACK);
        let larger = image(&picture, [2, 3]);
        assert_eq!(larger.resolution(), [4, 6]);
        let (top, bottom) = ([r, r, g, g], [b, b, k, k]);
        assert_eq!(larger.pixels(), [top, top, top, bottom, bottom, bottom].concat());
        assert_eq!(enlarged(284, 243, egui::vec2(466.0, 399.0)), [2, 2]);
        assert_eq!(enlarged(284, 243, egui::vec2(568.0, 486.0)), [2, 2]);
        assert_eq!(enlarged(284, 243, egui::vec2(100.0, 80.0)), [1, 1]);
        assert_eq!(enlarged(640, 480, egui::vec2(3840.0, 2160.0)), [2, 1]);
        assert_eq!(enlarged(2000, 1000, egui::vec2(3840.0, 2160.0)), [1, 1]);
    }

    use super::*;

    #[test]
    fn a_screen_handles_line_endings_and_backspace() {
        let mut s = TextScreen::default();
        s.feed(b"\\\r\nHELLX\x08O\rA\n\nB\tC");
        assert_eq!(s.text(), "\\\nHELLO\nA\n\nB       C");
        s.feed(&[0xc1, 0xc2]);
        assert!(s.text().ends_with("CAB"), "bit 7 is dropped");
    }

    #[test]
    fn keys_become_ascii() {
        let key = |key, ctrl| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers { ctrl, ..Default::default() },
        };
        let none = egui::Modifiers::default();
        let events = [egui::Event::Text("Hi!".into()), key(egui::Key::Enter, false), key(egui::Key::D, true)];
        assert_eq!(keys_typed(&events, none), b"Hi!\r\x04");
        // Ctrl+C and Ctrl+X, which arrive as Copy and Cut.
        let ctrl = egui::Modifiers { ctrl: true, ..Default::default() };
        assert_eq!(keys_typed(&[egui::Event::Copy, egui::Event::Cut], ctrl), b"\x03\x18");
        // Cmd+C on a Mac is a copy, not a control code.
        assert_eq!(keys_typed(&[egui::Event::Copy], egui::Modifiers::MAC_CMD), b"");
        let paste = egui::Event::Paste("10 PRINT 1\n20 GOTO 10\r\n".into());
        assert_eq!(keys_typed(std::slice::from_ref(&paste), ctrl), b"10 PRINT 1\r20 GOTO 10\r");
        let (typed, pasted) = typed_and_pasted(&[egui::Event::Text("A".into()), paste], none);
        assert_eq!((&typed[..], &pasted[..]), (&b"A"[..], &b"10 PRINT 1\r20 GOTO 10\r"[..]));
    }
}
