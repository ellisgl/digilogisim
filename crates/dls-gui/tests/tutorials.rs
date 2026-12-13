//! The tutorials in `docs/guide`, done step by step through simulated
//! mouse and keyboard input, so that what they say stays true.

use dls_gui::app::EditorApp;
use dls_gui::model::PinRef;
use dls_gui::symbol::GridPos;
use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

fn harness() -> Harness<'static, EditorApp> {
    let mut h = Harness::builder()
        .with_size([1000.0, 700.0])
        .with_step_dt(0.25)
        .build_ui_state(|ui, app: &mut EditorApp| app.frame(ui), EditorApp::for_tests());
    h.run();
    h
}

fn press(h: &mut Harness<'_, EditorApp>, at: Pos2, pressed: bool, modifiers: Modifiers) {
    h.event(Event::PointerMoved(at));
    h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers });
    h.step();
}

/// Clicks with `modifiers` held down.
fn click_with(h: &mut Harness<'_, EditorApp>, at: Pos2, modifiers: Modifiers) {
    h.event(Event::ModifiersChanged(modifiers));
    press(h, at, true, modifiers);
    press(h, at, false, modifiers);
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run();
}

fn drag(h: &mut Harness<'_, EditorApp>, from: Pos2, to: Pos2) {
    press(h, from, true, Modifiers::NONE);
    for i in 1..=8 {
        h.event(Event::PointerMoved(from + (to - from) * (i as f32 / 8.0)));
        h.step();
    }
    press(h, to, false, Modifiers::NONE);
    h.run();
}

fn grid(h: &Harness<'_, EditorApp>, x: i32, y: i32) -> Pos2 {
    h.state().screen_pos(GridPos::new(x, y))
}

/// Clicks a palette entry, then the canvas at each grid point, holding
/// Shift for all but the last to keep placing.
fn place(h: &mut Harness<'_, EditorApp>, label: &str, at: &[(i32, i32)]) {
    h.get_by_label(label).scroll_to_me();
    h.run();
    h.get_by_label(label).click();
    h.run();
    for (i, &(x, y)) in at.iter().enumerate() {
        let more = if i + 1 < at.len() { Modifiers::SHIFT } else { Modifiers::NONE };
        let p = grid(h, x, y);
        click_with(h, p, more);
    }
}

/// Selects a part by clicking its middle, and gives it a name.
fn rename(h: &mut Harness<'_, EditorApp>, part: &str, name: &str) {
    let placed = h.state().document().placed(part).unwrap_or_else(|| panic!("no part {part}"));
    let middle = placed.pos + GridPos::new(placed.symbol.size.x / 2, placed.symbol.size.y / 2);
    let p = h.state().screen_pos(middle);
    click_with(h, p, Modifiers::NONE);
    h.get_by_label("Name").focus();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.get_by_label("Name").type_text(name);
    h.key_press(Key::Enter);
    h.run();
    assert!(h.state().document().part(name).is_some(), "{part} renamed {name}");
}

fn wire(h: &mut Harness<'_, EditorApp>, a: (&str, &str), b: (&str, &str)) {
    let at = |h: &Harness<'_, EditorApp>, (part, pin): (&str, &str)| {
        let p = h.state().document().placed(part).unwrap().pin_pos(pin).unwrap();
        h.state().screen_pos(p)
    };
    let (from, to) = (at(h, a), at(h, b));
    drag(h, from, to);
    let doc = h.state().document();
    let net = doc.net_of(&PinRef::new(a.0, a.1));
    assert!(net.is_some() && net == doc.net_of(&PinRef::new(b.0, b.1)), "{a:?} not wired to {b:?}");
}

/// Tutorial 1: a half adder, built, played, tested and saved.
#[test]
fn tutorial_1_a_half_adder() {
    let mut h = harness();
    place(&mut h, "Switch", &[(4, 4), (4, 12)]);
    place(&mut h, "XOR", &[(16, 5)]);
    place(&mut h, "AND", &[(16, 13)]);
    place(&mut h, "LED", &[(28, 5), (28, 13)]);
    let parts: Vec<String> = h.state().document().file().parts.keys().cloned().collect();
    assert_eq!(parts, ["and1", "led1", "led2", "switch1", "switch2", "xor1"]);
    rename(&mut h, "switch1", "a");
    rename(&mut h, "switch2", "b");
    rename(&mut h, "led1", "sum");
    rename(&mut h, "led2", "carry");

    wire(&mut h, ("a", "out"), ("xor1", "in0"));
    wire(&mut h, ("b", "out"), ("xor1", "in1"));
    wire(&mut h, ("a", "out"), ("and1", "in0"));
    wire(&mut h, ("b", "out"), ("and1", "in1"));
    wire(&mut h, ("xor1", "out"), ("sum", "in"));
    wire(&mut h, ("and1", "out"), ("carry", "in"));
    h.state().document().file().build().expect("the half adder simulates");

    // Play it: the Interact tool flips a switch it clicks.
    h.key_press(Key::I);
    h.run();
    let lit = |h: &Harness<'_, EditorApp>, led: &str| h.state().part_value(led).and_then(|v| v.to_u64());
    let flip = |h: &mut Harness<'_, EditorApp>, switch: &str| {
        let placed = h.state().document().placed(switch).unwrap();
        let middle = placed.pos + GridPos::new(placed.symbol.size.x / 2, placed.symbol.size.y / 2);
        let p = h.state().screen_pos(middle);
        // Paused, the circuit settles at once.
        click_with(h, p, Modifiers::NONE);
    };
    assert_eq!((lit(&h, "sum"), lit(&h, "carry")), (Some(0), Some(0)));
    flip(&mut h, "a");
    assert_eq!((lit(&h, "sum"), lit(&h, "carry")), (Some(1), Some(0)));
    flip(&mut h, "b");
    assert_eq!((lit(&h, "sum"), lit(&h, "carry")), (Some(0), Some(1)));

    // Test it: record what it does as a truth table, and run it.
    h.key_press_modifiers(Modifiers::COMMAND, Key::T);
    h.run();
    h.get_by_label("Record truth table").click();
    h.run();
    h.get_by_label("Run all").click();
    h.run();
    assert!(h.query_by_label_contains("PASS").is_some(), "the recorded table passes");
    let tests = &h.state().document().file().tests;
    assert_eq!(tests.len(), 1);
    let table = tests[0].to_ron();
    assert!(table.contains("\"a\"") && table.contains("\"carry\""), "{table}");

    // Save it, and it opens again the same.
    let saved = save(&mut h, "half_adder");
    assert_eq!(saved.run_tests().iter().filter(|r| r.passed()).count(), 1);
}

/// Saves the circuit as `name.ron` and loads it again. With
/// `DLS_TUTORIAL_DIR` set, the file stays there: `examples/tutorial` has
/// them, as the tutorials end.
fn save(h: &mut Harness<'_, EditorApp>, name: &str) -> dls_format::CircuitFile {
    let keep = std::env::var_os("DLS_TUTORIAL_DIR").map(std::path::PathBuf::from);
    let dir = keep
        .clone()
        .unwrap_or_else(|| std::env::temp_dir().join(format!("dls-tutorials-{}", std::process::id())));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{name}.ron"));
    assert!(h.state_mut().save_to(&path));
    let saved = dls_format::CircuitFile::load(&path).unwrap();
    if keep.is_none() {
        std::fs::remove_dir_all(&dir).ok();
    }
    saved
}
