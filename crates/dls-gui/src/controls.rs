//! The pads that play a circuit's mice and joysticks, whatever runs the
//! circuit (the editor's simulator, or a compiled program).
//!
//! A mouse moves with the pointer over its pad ([`MousePad`]), and its
//! buttons are the pointer's buttons there. A joystick's pad
//! ([`joystick_pad`]) shows its controls; click them, or use the keyboard:
//! the arrow keys for the stick, Z, X, A, S for A, B, Y, X, Q and W for L
//! and R, Enter for Start and Space for Select. An analog stick also
//! follows a drag in its square.

use dls_parts::io::Mouse;
use dls_parts::io::joystick::{Kind, PadState};
use eframe::egui::{self, Color32, Key, Pos2, Rect, Sense, Stroke, vec2};

/// The keyboard's part of a controller.
pub fn keys_held(input: &egui::InputState) -> PadState {
    let k = |key| input.key_down(key);
    PadState {
        up: k(Key::ArrowUp),
        down: k(Key::ArrowDown),
        left: k(Key::ArrowLeft),
        right: k(Key::ArrowRight),
        a: k(Key::Z),
        b: k(Key::X),
        y: k(Key::A),
        x: k(Key::S),
        l: k(Key::Q),
        r: k(Key::W),
        start: k(Key::Enter),
        select: k(Key::Space),
        stick: None,
    }
}

/// What is held on `a` or `b`, the place of a stick from `a` first.
pub fn both(a: PadState, b: PadState) -> PadState {
    PadState {
        up: a.up || b.up,
        down: a.down || b.down,
        left: a.left || b.left,
        right: a.right || b.right,
        a: a.a || b.a,
        b: a.b || b.b,
        x: a.x || b.x,
        y: a.y || b.y,
        l: a.l || b.l,
        r: a.r || b.r,
        select: a.select || b.select,
        start: a.start || b.start,
        stick: a.stick.or(b.stick),
    }
}

/// On-screen controls of a pad: name, place (relative to a 300 x 120
/// area), and which field they press.
type Field = fn(&mut PadState) -> &mut bool;
const CONTROLS: [(&str, (f32, f32), Field); 12] = [
    ("Up", (50.0, 25.0), |s| &mut s.up),
    ("Down", (50.0, 95.0), |s| &mut s.down),
    ("Left", (15.0, 60.0), |s| &mut s.left),
    ("Right", (85.0, 60.0), |s| &mut s.right),
    ("Select", (125.0, 95.0), |s| &mut s.select),
    ("Start", (175.0, 95.0), |s| &mut s.start),
    ("Y", (215.0, 60.0), |s| &mut s.y),
    ("X", (250.0, 25.0), |s| &mut s.x),
    ("B", (250.0, 95.0), |s| &mut s.b),
    ("A", (285.0, 60.0), |s| &mut s.a),
    ("L", (125.0, 20.0), |s| &mut s.l),
    ("R", (175.0, 20.0), |s| &mut s.r),
];

/// The controls a kind has.
fn has_control(kind: Kind, name: &str) -> bool {
    match kind {
        Kind::Digital { .. } => matches!(name, "Up" | "Down" | "Left" | "Right" | "A"),
        Kind::Analog => matches!(name, "Up" | "Down" | "Left" | "Right" | "A" | "B"),
        Kind::Nes => !matches!(name, "X" | "Y" | "L" | "R"),
        Kind::Snes => true,
    }
}

/// What a control is called on a kind of controller.
fn control_label(kind: Kind, name: &str) -> &str {
    match (kind, name) {
        (Kind::Digital { .. } | Kind::Analog, "A") => "Fire",
        (Kind::Analog, "B") => "Fire 2",
        _ => name,
    }
}

/// The keys that play a controller of kind `kind`, to tell the user.
pub fn keys_hint(kind: Kind) -> &'static str {
    match kind {
        Kind::Digital { .. } => "Arrows steer; Z fires.",
        Kind::Analog => "Arrows steer; Z fires, X is Fire 2.",
        Kind::Nes => "Arrows; Z X for A B; Enter Start; Space Select.",
        Kind::Snes => "Arrows; Z X A S for A B Y X; Q W for L R; Enter Start; Space Select.",
    }
}

/// What the pointer did to a mouse.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MouseChange {
    /// Steps moved, right and down positive.
    steps: (i32, i32),
    buttons: [bool; 3],
}

impl MouseChange {
    /// Does it to `mouse`. Wake the part after.
    pub fn apply(self, mouse: &mut Mouse) {
        mouse.moved(self.steps.0, self.steps.1);
        mouse.buttons(self.buttons);
    }
}

/// The pad that moves a mouse.
#[derive(Default)]
pub struct MousePad {
    /// The pointer's last position over the pad.
    last: Option<Pos2>,
    /// Buttons last sent to the mouse.
    buttons: Option<[bool; 3]>,
}

impl MousePad {
    /// Shows the pad, and gives what changed for the mouse.
    pub fn show(&mut self, ui: &mut egui::Ui) -> Option<MouseChange> {
        let (rect, response) = ui.allocate_exact_size(vec2(300.0, 160.0), Sense::click_and_drag());
        let visuals = ui.visuals();
        ui.painter().rect(
            rect,
            6.0,
            visuals.extreme_bg_color,
            visuals.widgets.inactive.bg_stroke,
            egui::StrokeKind::Inside,
        );
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "Move and click here",
            egui::FontId::proportional(14.0),
            visuals.weak_text_color(),
        );
        let hover = response.hover_pos();
        let moved = hover.zip(self.last).map_or(egui::Vec2::ZERO, |(p, last)| p - last);
        self.last = hover;
        let mut buttons = [false; 3];
        if response.hovered() || response.is_pointer_button_down_on() {
            buttons =
                ui.input(|i| [i.pointer.primary_down(), i.pointer.secondary_down(), i.pointer.middle_down()]);
        }
        let steps = (moved.x.round() as i32, moved.y.round() as i32);
        if steps == (0, 0) && self.buttons == Some(buttons) {
            return None;
        }
        self.buttons = Some(buttons);
        Some(MouseChange { steps, buttons })
    }
}

/// What is done with the pad of a joystick.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Played {
    /// What is held, all told.
    pub state: PadState,
    /// The pointer is pressed on the pad.
    pub pressed: bool,
    /// The keyboard plays it.
    pub focused: bool,
}

/// Shows the pad of a joystick of kind `kind`, and gives what is done
/// with it. The keyboard plays it
/// too, while the pad has the focus, which a click gives it, or as
/// `keyboard` says, and `gamepad` is what is held on the game pad that
/// plays it, if one does.
pub fn joystick_pad(
    ui: &mut egui::Ui,
    kind: Kind,
    keyboard: Option<bool>,
    gamepad: Option<PadState>,
) -> Played {
    let (rect, response) = ui.allocate_exact_size(vec2(300.0, 120.0), Sense::click_and_drag());
    let pressed = response.is_pointer_button_down_on();
    if pressed && !response.has_focus() {
        response.request_focus();
    }
    if response.has_focus() {
        let filter =
            egui::EventFilter { tab: false, horizontal_arrows: true, vertical_arrows: true, escape: false };
        ui.memory_mut(|m| m.set_focus_lock_filter(response.id, filter));
    }
    let focused = keyboard.unwrap_or(response.has_focus());
    let mut state = gamepad.unwrap_or_default();
    if focused {
        state = both(state, ui.input(keys_held));
    }
    let pointer = response.interact_pointer_pos().filter(|_| pressed);
    let painter = ui.painter();
    let visuals = ui.visuals();
    let on = visuals.selection.bg_fill;
    let off = visuals.widgets.inactive.bg_fill;
    let stroke = Stroke::new(1.0, visuals.widgets.inactive.fg_stroke.color);
    for (control, (x, y), field) in CONTROLS {
        if !has_control(kind, control) {
            continue;
        }
        let r = Rect::from_center_size(rect.min + vec2(x, y), vec2(30.0, 24.0));
        if pointer.is_some_and(|p| r.contains(p)) {
            *field(&mut state) = true;
        }
        let fill = if *field(&mut state) { on } else { off };
        painter.rect(r, 5.0, fill, stroke, egui::StrokeKind::Inside);
        painter.text(
            r.center(),
            egui::Align2::CENTER_CENTER,
            control_label(kind, control),
            egui::FontId::proportional(10.0),
            visuals.text_color(),
        );
    }
    if kind == Kind::Analog {
        // A drag in the stick's square sets its position.
        let square = Rect::from_center_size(rect.min + vec2(160.0, 55.0), vec2(70.0, 70.0));
        painter.rect(square, 4.0, Color32::TRANSPARENT, stroke, egui::StrokeKind::Inside);
        if let Some(p) = pointer.filter(|p| square.contains(*p)) {
            let rel = (p - square.center()) / (square.width() / 2.0);
            state.stick = Some((rel.x, rel.y));
        }
        let (sx, sy) = match state.stick {
            Some(s) => s,
            None => (
                state.right as i32 as f32 - state.left as i32 as f32,
                state.down as i32 as f32 - state.up as i32 as f32,
            ),
        };
        let knob = square.center() + vec2(sx, sy) * square.width() / 2.0;
        painter.circle(knob, 7.0, on, stroke);
    }
    if focused {
        painter.rect_stroke(rect, 0.0, visuals.selection.stroke, egui::StrokeKind::Outside);
        ui.weak(keys_hint(kind));
    } else if gamepad.is_some() {
        ui.weak("Play it with the game pad, or click here for the keyboard.");
    } else {
        ui.weak("Click the controls, or click here to play from the keyboard.");
    }
    Played { state, pressed, focused }
}
