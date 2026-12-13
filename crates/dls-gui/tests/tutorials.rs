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

/// Clicks the middle of a part.
fn click_part(h: &mut Harness<'_, EditorApp>, part: &str) {
    let placed = h.state().document().placed(part).unwrap_or_else(|| panic!("no part {part}"));
    let middle = placed.pos + GridPos::new(placed.symbol.size.x / 2, placed.symbol.size.y / 2);
    let p = h.state().screen_pos(middle);
    click_with(h, p, Modifiers::NONE);
}

/// Replaces the text of the field labelled `label`, and presses Enter.
fn type_into(h: &mut Harness<'_, EditorApp>, label: &str, text: &str) {
    h.get_by_label(label).focus();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.get_by_label(label).type_text(text);
    h.key_press(Key::Enter);
    h.run();
}

/// Selects a part, and gives it a name.
fn rename(h: &mut Harness<'_, EditorApp>, part: &str, name: &str) {
    click_part(h, part);
    type_into(h, "Name", name);
    assert!(h.state().document().part(name).is_some(), "{part} renamed {name}");
}

/// Selects the wire ending at `part.pin`, and names its net.
fn name_net(h: &mut Harness<'_, EditorApp>, (part, pin): (&str, &str), name: &str) {
    let sink = PinRef::new(part, pin);
    let on_it = h.state_mut().point_on_wire(&sink).expect("a wire ends there");
    let p = h.state().screen_pos(on_it);
    click_with(h, p, Modifiers::NONE);
    type_into(h, "Net name", name);
    assert_eq!(h.state().document().net_of(&sink), Some(name));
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
        // Paused, the circuit settles at once.
        click_part(h, switch);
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

/// Tutorial 2: a 4-bit counter, stepped, rewound, watched as waveforms,
/// stopped at a breakpoint and tested with a script.
#[test]
fn tutorial_2_a_counter() {
    let mut h = harness();
    place(&mut h, "Clock", &[(4, 4)]);
    place(&mut h, "Constant", &[(4, 14)]);
    h.get_by_label("Width").set_value_accesskit(4.0);
    h.run();
    type_into(&mut h, "Value", "1");
    place(&mut h, "Adder", &[(16, 12)]);
    place(&mut h, "Register", &[(28, 8)]);
    place(&mut h, "Probe", &[(40, 8)]);
    rename(&mut h, "probe1", "count");

    wire(&mut h, ("const1", "out"), ("adder1", "b"));
    wire(&mut h, ("adder1", "sum"), ("reg1", "d"));
    wire(&mut h, ("clock1", "out"), ("reg1", "clk"));
    wire(&mut h, ("reg1", "q"), ("count", "in"));
    wire(&mut h, ("reg1", "q"), ("adder1", "a"));
    name_net(&mut h, ("count", "in"), "count");
    name_net(&mut h, ("reg1", "clk"), "clk");
    h.state().document().file().build().expect("the counter simulates");
    let count = |h: &Harness<'_, EditorApp>| h.state().net_value("count").and_then(|v| v.to_u64());
    assert_eq!(count(&h), Some(0));

    // One clock tick at a time, and back.
    for _ in 0..3 {
        h.key_press(Key::Comma);
        h.run();
    }
    assert_eq!(count(&h), Some(3));
    h.key_press(Key::B);
    h.run();
    assert_eq!(count(&h), Some(2), "back one tick");

    // Waveforms of the count and the clock.
    h.key_press(Key::W);
    h.run();
    click_part(&mut h, "count");
    h.get_by_label("Add selected").click();
    h.run();
    type_into(&mut h, "Net", "clk");
    let tracks: Vec<&str> = h.state().waves().tracks().iter().map(|t| t.name.as_str()).collect();
    assert_eq!(tracks, ["count", "clk"]);

    // Run until the count reaches 9.
    click_part(&mut h, "count");
    h.key_press_modifiers(Modifiers::COMMAND, Key::B);
    h.run();
    h.get_by_label("Add breakpoint").click();
    h.run();
    type_into(&mut h, "Value", "9");
    h.key_press(Key::Escape);
    h.run();
    h.key_press(Key::Space);
    for _ in 0..400 {
        h.step();
        if count(&h) == Some(9) {
            break;
        }
    }
    h.run();
    assert_eq!(count(&h), Some(9));
    assert!(h.query_by_label("Run").is_some(), "paused");
    assert!(h.query_by_label_contains("count changed to").is_some(), "says why it stopped");

    // A script that runs it 5 us and checks the count.
    h.key_press_modifiers(Modifiers::COMMAND, Key::T);
    h.run();
    h.get_by_label("New script").click();
    h.run();
    // Its title: a blank result, then its name.
    h.get_by_label("      script").click();
    h.run();
    let definition = "Definition of script:";
    h.get_by_label(definition).focus();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.get_by_label(definition)
        .type_text(r#"Script(name: "counts to 5", steps: [Run("5us"), Expect({"count": "5"})])"#);
    h.run();
    h.get_by_label("Apply").click();
    h.run();
    h.get_by_label("Run all").click();
    h.run();
    assert!(h.query_by_label_contains("PASS  counts to 5").is_some(), "the script passes");

    let saved = save(&mut h, "counter");
    assert!(saved.run_tests().iter().all(|r| r.passed()));
}
