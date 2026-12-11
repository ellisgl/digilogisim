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
}

impl ThemeChoice {
    pub const ALL: [ThemeChoice; 2] = [ThemeChoice::Dark, ThemeChoice::Light];

    pub fn label(self) -> &'static str {
        match self {
            ThemeChoice::Dark => "Dark",
            ThemeChoice::Light => "Light",
        }
    }

    pub fn is_dark(self) -> bool {
        matches!(self, ThemeChoice::Dark)
    }

    /// Applies the egui widget style for this theme.
    pub fn apply(self, ctx: &egui::Context) {
        ctx.set_visuals(if self.is_dark() { egui::Visuals::dark() } else { egui::Visuals::light() });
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
        }
    }
}

/// Schematic colors.
#[derive(Clone, Copy, Debug)]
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
