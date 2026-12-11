//! Drives the editor through simulated mouse and keyboard input.

use dls_gui::app::EditorApp;
use dls_gui::model::PinRef;
use dls_gui::symbol::GridPos;
use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

fn harness() -> Harness<'static, EditorApp> {
    let mut h = Harness::builder()
        .with_size([1000.0, 700.0])
        .build_ui_state(|ui, app: &mut EditorApp| app.frame(ui), EditorApp::for_tests());
    h.run();
    h
}

fn screen(h: &Harness<'_, EditorApp>, x: i32, y: i32) -> Pos2 {
    h.state().screen_pos(GridPos::new(x, y))
}

fn press(h: &mut Harness<'_, EditorApp>, at: Pos2, pressed: bool) {
    h.event(Event::PointerMoved(at));
    h.event(Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    });
    h.step();
}

fn click(h: &mut Harness<'_, EditorApp>, at: Pos2) {
    press(h, at, true);
    press(h, at, false);
    h.run();
}

fn drag(h: &mut Harness<'_, EditorApp>, from: Pos2, to: Pos2) {
    press(h, from, true);
    for i in 1..=8 {
        h.event(Event::PointerMoved(from + (to - from) * (i as f32 / 8.0)));
        h.step();
    }
    press(h, to, false);
    h.run();
}

/// Places a part from the palette with its center at grid (x, y).
fn place(h: &mut Harness<'_, EditorApp>, label: &str, x: i32, y: i32) {
    h.get_by_label(label).click();
    h.run();
    let at = screen(h, x, y);
    click(h, at);
}

fn pos_of(h: &Harness<'_, EditorApp>, part: &str) -> (i32, i32) {
    h.state().document().part(part).unwrap_or_else(|| panic!("no part {part}")).pos.unwrap()
}

#[test]
fn place_parts_from_palette() {
    let mut h = harness();
    place(&mut h, "AND", 10, 10);
    place(&mut h, "LED", 20, 10);
    let doc = h.state().document();
    assert_eq!(doc.file().parts.len(), 2);
    // A 4x4 AND centered on (10, 10) has its top-left at (8, 8).
    assert_eq!(pos_of(&h, "and1"), (8, 8));
    assert_eq!(h.state().selection().collect::<Vec<_>>(), vec!["led1"]);
}

#[test]
fn wire_by_dragging_between_pins() {
    let mut h = harness();
    place(&mut h, "Switch", 4, 10); // 3x2 at (3, 9): out pin at (6, 10)
    place(&mut h, "LED", 14, 10); // 3x2 at (13, 9): in pin at (13, 10)
    let (from, to) = (screen(&h, 6, 10), screen(&h, 13, 10));
    drag(&mut h, from, to);
    let doc = h.state().document();
    let net = doc.net_of(&PinRef::new("switch1", "out")).expect("connected");
    assert_eq!(doc.net_of(&PinRef::new("led1", "in")), Some(net));
    doc.file().build().expect("simulates");
}

#[test]
fn move_by_dragging_then_undo() {
    let mut h = harness();
    place(&mut h, "AND", 10, 10);
    let (from, to) = (screen(&h, 10, 10), screen(&h, 15, 12));
    drag(&mut h, from, to);
    assert_eq!(pos_of(&h, "and1"), (13, 10));
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(pos_of(&h, "and1"), (8, 8), "one undo reverts the whole drag");
    h.key_press_modifiers(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::Z);
    h.run();
    assert_eq!(pos_of(&h, "and1"), (13, 10));
}

#[test]
fn keyboard_rotate_move_delete() {
    let mut h = harness();
    place(&mut h, "Register", 10, 10);
    h.key_press(Key::R);
    h.run();
    assert_eq!(h.state().document().part("reg1").unwrap().rotation, 90);
    let before = pos_of(&h, "reg1");
    h.key_press(Key::ArrowRight);
    h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowDown);
    h.run();
    assert_eq!(pos_of(&h, "reg1"), (before.0 + 1, before.1 + 5));
    h.key_press(Key::Delete);
    h.run();
    assert!(h.state().document().file().parts.is_empty());
}

#[test]
fn keyboard_place_and_cycle_selection() {
    let mut h = harness();
    // Enter places at the pointer, or the view center without one.
    h.get_by_label("NOT").click();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    h.get_by_label("LED").click();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(h.state().document().file().parts.len(), 2);
    h.key_press(Key::Escape);
    h.key_press(Key::CloseBracket);
    h.run();
    assert_eq!(h.state().selection().collect::<Vec<_>>(), vec!["led1"]);
    h.key_press(Key::CloseBracket);
    h.run();
    assert_eq!(h.state().selection().collect::<Vec<_>>(), vec!["not1"]);
}

#[test]
fn box_select_copy_paste() {
    let mut h = harness();
    place(&mut h, "Switch", 4, 10);
    place(&mut h, "LED", 14, 10);
    let (from, to) = (screen(&h, 6, 10), screen(&h, 13, 10));
    drag(&mut h, from, to);
    // Box-select both from empty space.
    let (a, b) = (screen(&h, 1, 7), screen(&h, 18, 13));
    drag(&mut h, a, b);
    assert_eq!(h.state().selection().count(), 2);
    h.event(Event::Copy);
    h.run();
    h.event(Event::Paste(String::new()));
    h.run();
    let doc = h.state().document();
    assert_eq!(doc.file().parts.len(), 4);
    assert_eq!(doc.file().nets.len(), 2, "the pasted pair keeps its own wire");
}

#[test]
fn delete_selected_wire() {
    let mut h = harness();
    place(&mut h, "Switch", 4, 10);
    place(&mut h, "LED", 14, 10);
    let (from, to) = (screen(&h, 6, 10), screen(&h, 13, 10));
    drag(&mut h, from, to);
    let mid = screen(&h, 10, 10);
    click(&mut h, mid);
    h.key_press(Key::Delete);
    h.run();
    let doc = h.state().document();
    assert!(doc.file().nets.is_empty());
    assert_eq!(doc.file().parts.len(), 2, "deleting a wire keeps the parts");
}

/// Types into a labelled property field and presses Enter.
fn set_field(h: &mut Harness<'_, EditorApp>, label: &str, text: &str) {
    h.get_by_label(label).focus();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run();
    h.get_by_label(label).type_text(text);
    h.run();
    h.key_press(Key::Enter);
    h.run();
}

#[test]
fn properties_rename_and_parameters() {
    let mut h = harness();
    place(&mut h, "Register", 10, 10);
    set_field(&mut h, "Name", "acc");
    let doc = h.state().document();
    assert!(doc.part("acc").is_some(), "{:?}", doc.file().parts.keys().collect::<Vec<_>>());
    assert_eq!(h.state().selection().collect::<Vec<_>>(), vec!["acc"]);

    set_field(&mut h, "Initial", "0x5");
    set_field(&mut h, "Delay", "3ns");
    let reg = h.state().document().part("acc").unwrap().clone();
    assert_eq!(reg.kind, dls_format::PartKind::Register { width: 4, initial: Some("0x5".into()) });
    assert_eq!(reg.delay.as_deref(), Some("3ns"));

    // A bad value is refused and the document is unchanged.
    set_field(&mut h, "Delay", "soon");
    assert_eq!(h.state().document().part("acc").unwrap().delay.as_deref(), Some("3ns"));
}

#[test]
fn properties_clock_frequency() {
    let mut h = harness();
    place(&mut h, "Clock", 10, 10);
    set_field(&mut h, "Period", "250ns");
    assert_eq!(
        h.state().document().part("clock1").unwrap().kind,
        dls_format::PartKind::Clock {
            frequency: None,
            period: Some("250ns".into()),
            duty: None,
            phase: None
        }
    );
}

#[test]
fn interact_tool_flips_a_switch() {
    let mut h = harness();
    place(&mut h, "Switch", 4, 10);
    place(&mut h, "LED", 14, 10);
    let (from, to) = (screen(&h, 6, 10), screen(&h, 13, 10));
    drag(&mut h, from, to);
    let net = h.state().document().net_of(&PinRef::new("led1", "in")).unwrap().to_string();
    let led = |h: &Harness<'_, EditorApp>| h.state().net_value(&net).and_then(|v| v.to_u64());
    assert_eq!(led(&h), Some(0));
    h.key_press(Key::I);
    h.run();
    let sw = screen(&h, 4, 10);
    click(&mut h, sw);
    assert_eq!(led(&h), Some(1));
    click(&mut h, sw);
    assert_eq!(led(&h), Some(0));
    // Back in the Edit tool, a click selects instead.
    h.key_press(Key::E);
    h.run();
    click(&mut h, sw);
    assert_eq!(led(&h), Some(0));
    assert_eq!(h.state().selection().collect::<Vec<_>>(), vec!["switch1"]);
}

#[test]
fn ui_scale_from_the_keyboard() {
    let mut h = harness();
    let zoom = |h: &Harness<'_, EditorApp>| h.ctx.zoom_factor();
    assert_eq!(zoom(&h), 1.0);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Plus);
    h.run();
    assert!(zoom(&h) > 1.0);
    let settings = h.state().settings(&h.ctx);
    assert_eq!(settings.ui_scale, zoom(&h));
    h.key_press_modifiers(Modifiers::COMMAND, Key::Num0);
    h.run();
    assert_eq!(zoom(&h), 1.0);
}

#[test]
fn shortcuts_window() {
    let mut h = harness();
    h.key_press(Key::F1);
    h.run();
    h.get_by_label("Keyboard shortcuts");
    assert!(h.query_by_label("Run / pause").is_some());
}
