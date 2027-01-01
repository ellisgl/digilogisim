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

/// The folder a tutorial saves in. With `DLS_TUTORIAL_DIR` set, that
/// one: `examples/tutorial` has the files as the tutorials end.
fn folder(tutorial: &str) -> std::path::PathBuf {
    let dir = match std::env::var_os("DLS_TUTORIAL_DIR") {
        Some(dir) => std::path::PathBuf::from(dir),
        None => std::env::temp_dir().join(format!("dls-{tutorial}-{}", std::process::id())),
    };
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Saves the circuit as `name.ron` in `dir`, and loads it again.
fn save_in(h: &mut Harness<'_, EditorApp>, dir: &std::path::Path, name: &str) -> dls_format::CircuitFile {
    let path = dir.join(format!("{name}.ron"));
    assert!(h.state_mut().save_to(&path));
    dls_format::CircuitFile::load(&path).unwrap()
}

/// Saves the circuit as `name.ron` and loads it again (see [`folder`]).
fn save(h: &mut Harness<'_, EditorApp>, name: &str) -> dls_format::CircuitFile {
    let dir = folder(name);
    let saved = save_in(h, &dir, name);
    if std::env::var_os("DLS_TUTORIAL_DIR").is_none() {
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
    // The run keeps to the clock on the wall, however fast frames are drawn.
    let start = std::time::Instant::now();
    while h.query_by_label_contains("count changed to").is_none() {
        assert!(start.elapsed().as_secs() < 30, "the breakpoint did not stop the run");
        h.step();
    }
    h.run();
    assert_eq!(count(&h), Some(9));
    assert!(h.query_by_label("Run").is_some(), "paused");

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

/// Tutorial 3: the half adder as a part, with ports, and a full adder
/// made of two of them.
#[test]
fn tutorial_3_a_full_adder_from_half_adders() {
    let mut h = harness();
    let examples = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples"));
    h.state_mut().open_path(&examples.join("tutorial/half_adder.ron"));
    h.run();

    // Ports in place of the switches and the lights.
    for (part, port, at) in [
        ("a", "Input port", (4, 4)),
        ("b", "Input port", (4, 12)),
        ("sum", "Output port", (28, 5)),
        ("carry", "Output port", (28, 13)),
    ] {
        click_part(&mut h, part);
        h.key_press(Key::Delete);
        h.run();
        place(&mut h, port, &[at]);
        let new = h.state().selection().next().unwrap().to_string();
        rename(&mut h, &new, part);
    }
    wire(&mut h, ("a", "out"), ("xor1", "in0"));
    wire(&mut h, ("a", "out"), ("and1", "in0"));
    wire(&mut h, ("b", "out"), ("xor1", "in1"));
    wire(&mut h, ("b", "out"), ("and1", "in1"));
    wire(&mut h, ("xor1", "out"), ("sum", "in"));
    wire(&mut h, ("and1", "out"), ("carry", "in"));
    h.key_press_modifiers(Modifiers::COMMAND, Key::T);
    h.run();
    h.get_by_label("Run all").click();
    h.run();
    assert!(h.query_by_label_contains("PASS  truth table").is_some(), "its ports keep the table true");
    h.key_press_modifiers(Modifiers::COMMAND, Key::T);
    h.run();
    let dir = folder("tutorial-3");
    save_in(&mut h, &dir, "half");

    // A new circuit, saved beside it first, so it names it by its name.
    h.key_press_modifiers(Modifiers::COMMAND, Key::N);
    h.run();
    save_in(&mut h, &dir, "full_adder");
    place(&mut h, "Input port", &[(4, 4), (4, 10), (4, 18)]);
    rename(&mut h, "in1", "a");
    rename(&mut h, "in2", "b");
    rename(&mut h, "in3", "cin");
    h.state_mut().place_subcircuit(&dir.join("half.ron"), Some(&dir));
    h.run();
    let at = grid(&h, 14, 7);
    click_with(&mut h, at, Modifiers::NONE);
    h.state_mut().place_subcircuit(&dir.join("half.ron"), Some(&dir));
    h.run();
    let at = grid(&h, 24, 14);
    click_with(&mut h, at, Modifiers::NONE);
    place(&mut h, "OR", &[(32, 20)]);
    place(&mut h, "Output port", &[(40, 12), (40, 20)]);
    rename(&mut h, "out1", "sum");
    rename(&mut h, "out2", "cout");
    let pins: Vec<String> =
        h.state().document().placed("half1").unwrap().symbol.pins.iter().map(|p| p.name.clone()).collect();
    assert_eq!(pins.len(), 4, "a, b, sum and carry: {pins:?}");

    wire(&mut h, ("a", "out"), ("half1", "a"));
    wire(&mut h, ("b", "out"), ("half1", "b"));
    wire(&mut h, ("half1", "sum"), ("half2", "a"));
    wire(&mut h, ("cin", "out"), ("half2", "b"));
    wire(&mut h, ("half2", "sum"), ("sum", "in"));
    wire(&mut h, ("half1", "carry"), ("or1", "in0"));
    wire(&mut h, ("half2", "carry"), ("or1", "in1"));
    wire(&mut h, ("or1", "out"), ("cout", "in"));

    h.key_press_modifiers(Modifiers::COMMAND, Key::T);
    h.run();
    h.get_by_label("Record truth table").click();
    h.run();
    let saved = save_in(&mut h, &dir, "full_adder");
    let dls_format::TestCase::Table { inputs, outputs, rows, .. } = &saved.tests[0] else {
        panic!("a table")
    };
    assert_eq!((inputs.join(" "), outputs.join(" ")), ("a b cin".to_string(), "cout sum".to_string()));
    for row in rows {
        let bits: Vec<u32> =
            row.split_whitespace().filter(|c| *c != "|").map(|c| c.parse().unwrap()).collect();
        let total = bits[0] + bits[1] + bits[2];
        assert_eq!((bits[3], bits[4]), (total / 2, total % 2), "row {row}");
    }
    assert!(
        matches!(&saved.parts["half1"].kind, dls_format::PartKind::Subcircuit { path, .. } if path == "half.ron")
    );
    if std::env::var_os("DLS_TUTORIAL_DIR").is_none() {
        std::fs::remove_dir_all(&dir).ok();
    }
}

/// Tutorial 4: a front panel for the counter, with a reset button, a
/// backdrop and a title, played with the Interact tool.
#[test]
fn tutorial_4_a_front_panel() {
    let mut h = harness();
    let examples = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples"));
    h.state_mut().open_path(&examples.join("tutorial/counter.ron"));
    h.run();

    // A button that clears the count.
    place(&mut h, "Button", &[(28, 18)]);
    rename(&mut h, "button1", "reset");
    h.get_by_label("Style").click();
    h.run();
    h.get_by_label("Lit button").click();
    h.run();
    h.get_by_label("Color").click();
    h.run();
    h.get_by_label("red").click();
    h.run();
    wire(&mut h, ("reset", "out"), ("reg1", "clr"));

    // Slow enough to watch, in real time.
    click_part(&mut h, "clock1");
    type_into(&mut h, "Frequency", "2Hz");
    h.get_by_label("Speed").click();
    h.run();
    h.get_by_label("1 s/s (real time)").click();
    h.run();
    // Its test, which counted microseconds, fails now; give it seconds.
    h.key_press_modifiers(Modifiers::COMMAND, Key::T);
    h.run();
    h.get_by_label("Run all").click();
    h.run();
    h.get_by_label("FAIL  counts to 5").click();
    h.run();
    let definition = "Definition of counts to 5:";
    h.get_by_label(definition).focus();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.get_by_label(definition)
        .type_text(r#"Script(name: "counts to 5", steps: [Run("2500ms"), Expect({"count": "5"})])"#);
    h.run();
    h.get_by_label("Apply").click();
    h.run();
    h.get_by_label("Run all").click();
    h.run();
    assert!(h.query_by_label_contains("PASS  counts to 5").is_some(), "the script passes again");
    h.key_press_modifiers(Modifiers::COMMAND, Key::T);
    h.run();

    // Both on the panel.
    h.key_press(Key::F);
    h.run();
    click_part(&mut h, "count");
    let p = {
        let placed = h.state().document().placed("reset").unwrap();
        h.state().screen_pos(placed.pos + GridPos::new(placed.symbol.size.x / 2, placed.symbol.size.y / 2))
    };
    click_with(&mut h, p, Modifiers::SHIFT);
    h.get_by_label("Put on the front panel").click();
    h.run();
    h.key_press(Key::P);
    h.run();
    assert!(h.state().showing_panel());
    let on_panel: Vec<String> = h.state().document().layout(true).into_iter().map(|(n, _)| n).collect();
    assert_eq!(on_panel, ["count", "reset"]);
    for (part, label) in [("count", "COUNT"), ("reset", "RESET")] {
        let placed = h.state().document().placed_in(part, true).unwrap();
        let p = h
            .state()
            .screen_pos(placed.pos + GridPos::new(placed.symbol.size.x / 2, placed.symbol.size.y / 2));
        click_with(&mut h, p, Modifiers::NONE);
        type_into(&mut h, "Panel label", label);
    }

    // A navy backdrop, then a title on it.
    place(&mut h, "Rectangle", &[(0, -3)]);
    h.get_by_label("Width").set_value_accesskit(16.0);
    h.run();
    h.get_by_label("Height").set_value_accesskit(11.0);
    h.run();
    h.get_by_label("Filled").click();
    h.run();
    h.get_by_label("Color").click();
    h.run();
    h.get_by_label("navy").click();
    h.run();
    place(&mut h, "Text", &[(2, -2)]);
    h.get_by_role(eframe::egui::accesskit::Role::MultilineTextInput).focus();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.event(Event::Text("4-bit counter".into()));
    h.run();
    h.get_by_label("Size").set_value_accesskit(1.5);
    h.run();
    let drawings = h.state().document().drawings(true).to_vec();
    assert_eq!(drawings.len(), 2);
    assert_eq!(
        drawings[1].shape,
        dls_format::Shape::Text { text: "4-bit counter".into(), size: Some(1.5), fixed_width: false }
    );
    for (name, placed) in h.state().document().layout(true) {
        let ((x0, y0), (x1, y1)) = drawings[0].bounds();
        let end = placed.pos + placed.symbol.size;
        assert!(
            placed.pos.x as f32 >= x0
                && placed.pos.y as f32 >= y0
                && end.x as f32 <= x1
                && end.y as f32 + 2.0 <= y1,
            "the backdrop frames {name} and its label"
        );
    }

    // Play it: run, then hold RESET down.
    h.get_by_label("Interact").click();
    h.run();
    // It rises at 0.25 s, then every half second.
    h.state_mut().run_for(2500 * dls_core::MS).unwrap();
    let count = |h: &Harness<'_, EditorApp>| h.state().net_value("count").and_then(|v| v.to_u64());
    assert_eq!(count(&h), Some(5));
    let placed = h.state().document().placed_in("reset", true).unwrap();
    let p =
        h.state().screen_pos(placed.pos + GridPos::new(placed.symbol.size.x / 2, placed.symbol.size.y / 2));
    press(&mut h, p, true, Modifiers::NONE);
    h.state_mut().run_for(dls_core::SEC).unwrap();
    assert_eq!(count(&h), Some(0), "held at 0");
    press(&mut h, p, false, Modifiers::NONE);
    h.state_mut().run_for(dls_core::SEC).unwrap();
    assert_eq!(count(&h), Some(2), "counting again");

    let saved = save(&mut h, "counter_panel");
    assert!(saved.run_tests().iter().all(|r| r.passed()));
}
