//! Colors for the UI and the schematic.
//!
//! Wire state colors come from the Okabe-Ito palette, which stays
//! distinguishable with the common forms of color blindness. Color is never
//! the only cue: unknown and high-impedance wires are also drawn with
//! different line styles.

use eframe::egui::{self, Color32};
use serde::{Deserialize, Serialize};

/// The user's theme choice.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemeChoice {
    #[default]
    Dark,
    Light,
    /// Black background, white text, thicker lines.
    HighContrastDark,
    /// White background, black text, thicker lines.
    HighContrastLight,
}

impl ThemeChoice {
    pub const ALL: [ThemeChoice; 4] = [
        ThemeChoice::Dark,
        ThemeChoice::Light,
        ThemeChoice::HighContrastDark,
        ThemeChoice::HighContrastLight,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ThemeChoice::Dark => "Dark",
            ThemeChoice::Light => "Light",
            ThemeChoice::HighContrastDark => "High contrast dark",
            ThemeChoice::HighContrastLight => "High contrast light",
        }
    }

    pub fn is_dark(self) -> bool {
        matches!(self, ThemeChoice::Dark | ThemeChoice::HighContrastDark)
    }

    pub fn is_high_contrast(self) -> bool {
        matches!(self, ThemeChoice::HighContrastDark | ThemeChoice::HighContrastLight)
    }

    /// Applies the egui widget style for this theme.
    pub fn apply(self, ctx: &egui::Context) {
        let mut v = if self.is_dark() { egui::Visuals::dark() } else { egui::Visuals::light() };
        if self.is_high_contrast() {
            let (bg, fg) = if self.is_dark() {
                (Color32::BLACK, Color32::WHITE)
            } else {
                (Color32::WHITE, Color32::BLACK)
            };
            v.override_text_color = Some(fg);
            v.weak_text_color = Some(fg);
            v.panel_fill = bg;
            v.window_fill = bg;
            v.extreme_bg_color = bg;
            v.faint_bg_color = bg;
            v.window_stroke = egui::Stroke::new(2.0, fg);
            for w in [
                &mut v.widgets.noninteractive,
                &mut v.widgets.inactive,
                &mut v.widgets.hovered,
                &mut v.widgets.active,
                &mut v.widgets.open,
            ] {
                w.fg_stroke = egui::Stroke::new(w.fg_stroke.width.max(1.5), fg);
                w.bg_stroke = egui::Stroke::new(w.bg_stroke.width.max(1.5), fg);
            }
            v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, fg);
            v.selection.stroke = egui::Stroke::new(2.0, fg);
        }
        // egui keeps a style for each theme and follows the system's by
        // default: a browser set to light would show the light style
        // beside a dark canvas. The editor's choice decides instead.
        let theme = if self.is_dark() { egui::Theme::Dark } else { egui::Theme::Light };
        ctx.set_theme(theme);
        ctx.set_visuals_of(theme, v);
    }

    pub fn palette(self) -> Palette {
        match self {
            ThemeChoice::Dark => Palette {
                background: Color32::from_rgb(0x1e, 0x1f, 0x22),
                grid: Color32::from_rgb(0x3a, 0x3c, 0x42),
                body_fill: Color32::from_rgb(0x2b, 0x2d, 0x31),
                body_stroke: Color32::from_rgb(0xc8, 0xcc, 0xd4),
                text: Color32::from_rgb(0xe6, 0xe8, 0xec),
                wire: Color32::from_rgb(0x9a, 0xa0, 0xaa),
                selection: Color32::from_rgb(0x56, 0xb4, 0xe9),
                zero: Color32::from_rgb(0x00, 0x72, 0xb2),
                one: Color32::from_rgb(0xe6, 0x9f, 0x00),
                unknown: Color32::from_rgb(0xd5, 0x5e, 0x00),
                high_z: Color32::from_rgb(0x88, 0x88, 0x88),
                bus: Color32::from_rgb(0x00, 0x9e, 0x73),
                error: Color32::from_rgb(0xff, 0x6b, 0x6b),
                line_scale: 1.0,
            },
            ThemeChoice::Light => Palette {
                background: Color32::from_rgb(0xfa, 0xfa, 0xf8),
                grid: Color32::from_rgb(0xcf, 0xd2, 0xd8),
                body_fill: Color32::WHITE,
                body_stroke: Color32::from_rgb(0x30, 0x33, 0x3a),
                text: Color32::from_rgb(0x1a, 0x1c, 0x20),
                wire: Color32::from_rgb(0x5a, 0x60, 0x6a),
                selection: Color32::from_rgb(0x00, 0x72, 0xb2),
                zero: Color32::from_rgb(0x00, 0x5a, 0x9c),
                one: Color32::from_rgb(0xc7, 0x7c, 0x00),
                unknown: Color32::from_rgb(0xc0, 0x40, 0x00),
                high_z: Color32::from_rgb(0x8a, 0x8a, 0x8a),
                bus: Color32::from_rgb(0x00, 0x7a, 0x58),
                error: Color32::from_rgb(0xc0, 0x00, 0x00),
                line_scale: 1.0,
            },
            ThemeChoice::HighContrastDark => Palette {
                background: Color32::BLACK,
                grid: Color32::from_rgb(0x60, 0x60, 0x60),
                body_fill: Color32::BLACK,
                body_stroke: Color32::WHITE,
                text: Color32::WHITE,
                wire: Color32::from_rgb(0xe0, 0xe0, 0xe0),
                selection: Color32::from_rgb(0xff, 0x40, 0xff),
                zero: Color32::from_rgb(0x56, 0xb4, 0xe9),
                one: Color32::from_rgb(0xf0, 0xe4, 0x42),
                unknown: Color32::from_rgb(0xff, 0x7a, 0x3d),
                high_z: Color32::from_rgb(0xb0, 0xb0, 0xb0),
                bus: Color32::from_rgb(0x30, 0xe0, 0xa8),
                error: Color32::from_rgb(0xff, 0x70, 0x70),
                line_scale: 1.6,
            },
            ThemeChoice::HighContrastLight => Palette {
                background: Color32::WHITE,
                grid: Color32::from_rgb(0x90, 0x90, 0x90),
                body_fill: Color32::WHITE,
                body_stroke: Color32::BLACK,
                text: Color32::BLACK,
                wire: Color32::from_rgb(0x20, 0x20, 0x20),
                selection: Color32::from_rgb(0xa0, 0x00, 0xa0),
                zero: Color32::from_rgb(0x00, 0x4d, 0x99),
                one: Color32::from_rgb(0x8a, 0x5a, 0x00),
                unknown: Color32::from_rgb(0xb0, 0x30, 0x00),
                high_z: Color32::from_rgb(0x60, 0x60, 0x60),
                bus: Color32::from_rgb(0x00, 0x66, 0x44),
                error: Color32::from_rgb(0xb0, 0x00, 0x00),
                line_scale: 1.6,
            },
        }
    }
}

/// Schematic colors.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub background: Color32,
    pub grid: Color32,
    pub body_fill: Color32,
    pub body_stroke: Color32,
    pub text: Color32,
    /// Wires when no simulation value is known.
    pub wire: Color32,
    pub selection: Color32,
    /// Single-bit `0`.
    pub zero: Color32,
    /// Single-bit `1`.
    pub one: Color32,
    /// `X`: unknown or contention.
    pub unknown: Color32,
    /// `Z`: not driven.
    pub high_z: Color32,
    /// Multi-bit buses with a known value.
    pub bus: Color32,
    pub error: Color32,
    /// Multiplier for line thickness.
    pub line_scale: f32,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The theme chosen holds whatever the system's is, as in a browser
    /// set to light.
    #[test]
    fn the_chosen_theme_holds_against_the_systems() {
        for (choice, system) in
            [(ThemeChoice::Dark, egui::Theme::Light), (ThemeChoice::Light, egui::Theme::Dark)]
        {
            let ctx = egui::Context::default();
            choice.apply(&ctx);
            let input = egui::RawInput { system_theme: Some(system), ..Default::default() };
            ctx.run_ui(input, |_| {}).textures_delta.clear();
            assert_eq!(ctx.theme() == egui::Theme::Dark, choice.is_dark(), "{choice:?}");
            assert_eq!(ctx.global_style().visuals.dark_mode, choice.is_dark(), "{choice:?}");
        }
    }

    /// WCAG relative luminance.
    fn luminance(c: Color32) -> f32 {
        let f = |v: u8| {
            let v = v as f32 / 255.0;
            if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
    }

    fn contrast(a: Color32, b: Color32) -> f32 {
        let (x, y) = (luminance(a), luminance(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    /// Text and wires stand out from the background: at least WCAG's 4.5:1
    /// for text in every theme, 7:1 in the high-contrast ones.
    #[test]
    fn colors_contrast_with_the_background() {
        for t in ThemeChoice::ALL {
            let p = t.palette();
            let need = if t.is_high_contrast() { 7.0 } else { 4.5 };
            assert!(contrast(p.text, p.background) >= need, "{t:?} text");
            assert!(contrast(p.body_stroke, p.background) >= need, "{t:?} outlines");
            for (name, c) in [("zero", p.zero), ("one", p.one), ("unknown", p.unknown), ("bus", p.bus)] {
                let need = if t.is_high_contrast() { 4.5 } else { 3.0 };
                assert!(contrast(c, p.background) >= need, "{t:?} {name}: {:.2}", contrast(c, p.background));
            }
        }
    }
}
