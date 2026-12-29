//! The game pads plugged into the computer, which play a circuit's
//! joysticks: any the system knows, through gilrs, or in a browser through
//! the page's Gamepad API.
//!
//! The D-pad and the left stick steer, and an analog joystick gets the
//! stick's position. The other buttons are the controller's of the same
//! name: A, B, X, Y, L and R (or the triggers below them), Start and
//! Select. Built without the `gamepad` feature there are none: on Linux it
//! needs libudev's headers to build.

use dls_parts::io::joystick::PadState;
use eframe::egui;

use crate::controls::both;

/// How far from the middle a stick must be, of 1, to count: at rest none
/// is quite there.
const DEAD: f32 = 0.2;

/// How far it must be to press a direction.
const PRESS: f32 = 0.5;

/// The part of the way it is pushed that must be along an axis to press a
/// direction there: the sine of 22.5 degrees, for eight equal directions.
const ALONG: f32 = 0.383;

/// The game pads. There are none by default, for tests to be alike on
/// every computer: see [`GamePads::plugged_in`].
#[derive(Default)]
pub struct GamePads {
    /// What is held on each, in the order they were plugged in.
    held: Vec<PadState>,
    #[cfg(feature = "gamepad")]
    source: Source,
}

#[cfg(feature = "gamepad")]
#[derive(Default)]
enum Source {
    #[default]
    None,
    /// To be opened when first read: most circuits have no joystick.
    Closed,
    Open(Box<gilrs::Gilrs>),
}

impl GamePads {
    /// Those plugged into this computer, now or later.
    pub fn plugged_in() -> GamePads {
        GamePads {
            held: Vec::new(),
            #[cfg(feature = "gamepad")]
            source: Source::Closed,
        }
    }

    /// Pads that hold `held`, for tests.
    pub fn holding(held: Vec<PadState>) -> GamePads {
        GamePads {
            held,
            #[cfg(feature = "gamepad")]
            source: Source::None,
        }
    }

    /// Reads what is held now. Call it for each picture while the circuit
    /// has joysticks. Nothing is held while another window has the focus.
    pub fn read(&mut self, ctx: &egui::Context) {
        #[cfg(feature = "gamepad")]
        {
            if let Source::Closed = self.source {
                self.source = match gilrs::Gilrs::new() {
                    Ok(gilrs) => Source::Open(Box::new(gilrs)),
                    Err(e) => {
                        eprintln!("game pads: {e}");
                        Source::None
                    }
                };
            }
            let Source::Open(gilrs) = &mut self.source else { return };
            // Also what tells it of pads plugged in or taken away.
            while gilrs.next_event().is_some() {}
            let focused = ctx.input(|i| i.focused);
            self.held.clear();
            self.held.extend(gilrs.gamepads().map(|(_, pad)| match focused {
                true => held(&pad),
                false => PadState::default(),
            }));
        }
        #[cfg(not(feature = "gamepad"))]
        let _ = ctx;
    }

    /// What is held on any of them.
    pub fn any(&self) -> PadState {
        self.held.iter().fold(PadState::default(), |all, &pad| both(all, pad))
    }

    /// What is held on the pad that plays joystick `i`, if one does: the
    /// first plays joystick `chosen`, the one the keyboard plays or last
    /// did, and the others the rest in order.
    pub fn playing(&self, i: usize, chosen: usize) -> Option<PadState> {
        let pad = match i.cmp(&chosen) {
            std::cmp::Ordering::Less => i + 1,
            std::cmp::Ordering::Equal => 0,
            std::cmp::Ordering::Greater => i,
        };
        self.held.get(pad).copied()
    }
}

#[cfg(feature = "gamepad")]
fn held(pad: &gilrs::Gamepad<'_>) -> PadState {
    use gilrs::{Axis, Button};
    let on = |button| pad.is_pressed(button);
    let mut state = steered(pad.value(Axis::LeftStickX), pad.value(Axis::LeftStickY));
    // Some pads have the D-pad as buttons, others as two axes.
    let (x, y) = (pad.value(Axis::DPadX), pad.value(Axis::DPadY));
    state.left |= on(Button::DPadLeft) || x < -PRESS;
    state.right |= on(Button::DPadRight) || x > PRESS;
    state.up |= on(Button::DPadUp) || y > PRESS;
    state.down |= on(Button::DPadDown) || y < -PRESS;
    state.a = on(Button::South);
    state.b = on(Button::East);
    // Linux's driver for Xbox pads has the codes of these two the other
    // way around. gilrs knows of it for the pads in its list only.
    let (x, y) = match pad.mapping_source() {
        gilrs::MappingSource::Driver if cfg!(target_os = "linux") && is_xbox(pad.os_name()) => {
            (Button::North, Button::West)
        }
        _ => (Button::West, Button::North),
    };
    state.x = on(x);
    state.y = on(y);
    state.l = on(Button::LeftTrigger) || on(Button::LeftTrigger2);
    state.r = on(Button::RightTrigger) || on(Button::RightTrigger2);
    state.start = on(Button::Start);
    state.select = on(Button::Select);
    state
}

/// Whether Linux's driver calls a pad `name` an Xbox one, or one like it.
#[cfg_attr(not(feature = "gamepad"), allow(dead_code))]
fn is_xbox(name: &str) -> bool {
    let name = name.to_lowercase();
    name.contains("xbox") || name.contains("x-box")
}

/// What a stick pushed to `x` (right positive) and `y` (up positive)
/// presses, and where it is.
#[cfg_attr(not(feature = "gamepad"), allow(dead_code))]
fn steered(x: f32, y: f32) -> PadState {
    let far = x.hypot(y);
    if far < DEAD {
        return PadState::default();
    }
    let to = |v: f32| far >= PRESS && v >= ALONG * far;
    // From 0 at the edge of the dead zone. In as many steps as an analog
    // joystick's outputs have, so as not to tell it of less.
    let place = |v: f32| {
        let v = v / far * ((far - DEAD) / (1.0 - DEAD)).min(1.0);
        (v * 127.0).round() / 127.0
    };
    PadState {
        up: to(y),
        down: to(-y),
        left: to(-x),
        right: to(x),
        stick: Some((place(x), place(-y))),
        ..PadState::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stick_steers_in_eight_directions() {
        let pressed = |x, y| {
            let s = steered(x, y);
            (s.up, s.down, s.left, s.right)
        };
        assert_eq!(steered(-0.003, -0.064), PadState::default(), "at rest");
        assert_eq!(pressed(0.0, 0.4), (false, false, false, false));
        assert_eq!(pressed(0.0, 1.0), (true, false, false, false));
        assert_eq!(pressed(-1.0, 0.3), (false, false, true, false));
        assert_eq!(pressed(0.7, -0.7), (false, true, false, true));
        assert_eq!(steered(1.0, 0.0).stick, Some((1.0, 0.0)));
        assert_eq!(steered(0.0, -1.0).stick, Some((0.0, 1.0)), "down is positive for a joystick");
        let (x, _) = steered(0.21, 0.0).stick.unwrap();
        assert!(x < 0.02, "it starts from the middle: {x}");
    }

    #[test]
    fn the_first_pad_plays_the_joystick_chosen() {
        let pad = |a, b| PadState { a, b, ..PadState::default() };
        let (first, second) = (pad(true, false), pad(false, true));
        let pads = GamePads::holding(vec![first, second]);
        let played = |chosen| [0, 1, 2].map(|i| pads.playing(i, chosen));
        assert_eq!(played(0), [Some(first), Some(second), None]);
        assert_eq!(played(1), [Some(second), Some(first), None]);
        assert_eq!(played(2), [Some(second), None, Some(first)]);
    }

    #[test]
    fn xbox_pads_are_known_by_name() {
        assert!(is_xbox("Generic X-Box pad") && is_xbox("Microsoft Xbox Series S|X Controller"));
        assert!(!is_xbox("Nintendo Switch Pro Controller"));
    }
}
