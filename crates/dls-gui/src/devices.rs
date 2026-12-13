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

/// A screen's picture as an image to show. A picture with fewer pixels
/// than its size says is black where they are missing.
pub fn image(picture: &Picture<'_>) -> egui::ColorImage {
    let size = picture.width * picture.height;
    let pixels = picture
        .pixels
        .iter()
        .map(|&p| egui::Color32::from_rgb((p >> 16) as u8, (p >> 8) as u8, p as u8))
        .chain(std::iter::repeat(egui::Color32::BLACK))
        .take(size)
        .collect();
    egui::ColorImage::new([picture.width, picture.height], pixels)
}

/// What a display part shows at `now`, with the light of the last
/// `window` of simulated time blended as the eye blends it.
pub fn face(part: &dyn Any, now: Time, window: Time) -> Option<Face> {
    if let Some(d) = part.downcast_ref::<SevenSegment>() {
        return Some(Face::Segments {
            lit: d.digits_lit(now, window),
            colon: d.colon_lit(now, window),
            color: d.color(),
        });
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

/// ASCII codes for the keys in `events`: text, Enter, Backspace, Tab,
/// Escape, Delete, and Ctrl with a letter for control codes.
pub fn keys_typed(events: &[egui::Event]) -> Vec<u8> {
    let mut out = Vec::new();
    for event in events {
        match event {
            egui::Event::Text(text) => out.extend(text.chars().filter(char::is_ascii).map(|c| c as u8)),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_become_ascii() {
        let key = |key, ctrl| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers { ctrl, ..Default::default() },
        };
        let events = [egui::Event::Text("Hi!".into()), key(egui::Key::Enter, false), key(egui::Key::C, true)];
        assert_eq!(keys_typed(&events), b"Hi!\r\x03");
    }
}
