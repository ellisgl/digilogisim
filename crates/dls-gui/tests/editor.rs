//! Drives the editor through simulated mouse and keyboard input.

use dls_format::{PartKind, Shift};
use dls_gui::app::EditorApp;
use dls_gui::model::PinRef;
use dls_gui::symbol::GridPos;
use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

fn harness() -> Harness<'static, EditorApp> {
    harness_stepping(0.25)
}

/// A harness whose frames are `step_dt` seconds apart (a quarter second
/// is too slow for a double click).
fn harness_stepping(step_dt: f32) -> Harness<'static, EditorApp> {
    let mut h = Harness::builder()
        .with_size([1000.0, 700.0])
        .with_step_dt(step_dt)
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
    h.get_by_label(label).scroll_to_me();
    h.run();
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
    h.get_by_label("LED").scroll_to_me();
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

/// Copies the selection and returns the text the system's clipboard gets.
fn copied_text(h: &mut Harness<'_, EditorApp>) -> String {
    h.event(Event::Copy);
    h.step();
    let commands = h.output().platform_output.commands.clone();
    h.run();
    commands
        .into_iter()
        .find_map(|c| match c {
            eframe::egui::OutputCommand::CopyText(text) => Some(text),
            _ => None,
        })
        .expect("the parts are offered as text")
}

#[test]
fn parts_are_pasted_from_another_window() {
    let mut first = harness();
    place(&mut first, "Switch", 4, 10);
    place(&mut first, "LED", 14, 10);
    let (from, to) = (screen(&first, 6, 10), screen(&first, 13, 10));
    drag(&mut first, from, to);
    first.key_press_modifiers(Modifiers::COMMAND, Key::A);
    first.run();
    let text = copied_text(&mut first);

    let mut second = harness();
    place(&mut second, "NOT", 10, 10);
    second.event(Event::Paste(text.replace('\n', "\r\n")));
    second.run();
    let file = second.state().document().file();
    assert_eq!((file.parts.len(), file.nets.len()), (3, 1), "{}", file.to_ron());

    // What is no circuit is left alone, and the next paste is not an old one.
    second.event(Event::Paste("just some words".into()));
    second.run();
    assert_eq!(second.state().document().file().parts.len(), 3);
    assert!(second.query_by_label_contains("the clipboard holds no parts").is_some());

    // The menu's entry: the system's answer takes a few frames, and is
    // pasted once.
    let choose_paste = |h: &mut Harness<'_, EditorApp>| {
        h.get_all_by_label("Edit").next().unwrap().click();
        h.run();
        h.get_by_label_contains("Ctrl+V").click();
        h.run();
    };
    let wait = |h: &mut Harness<'_, EditorApp>| {
        std::thread::sleep(std::time::Duration::from_millis(350));
        h.run();
    };
    choose_paste(&mut second);
    assert_eq!(second.state().document().file().parts.len(), 3);
    second.event(Event::Paste(text));
    second.run();
    wait(&mut second);
    assert_eq!(second.state().document().file().parts.len(), 5);
    // Without an answer, what was last copied.
    choose_paste(&mut second);
    wait(&mut second);
    assert_eq!(second.state().document().file().parts.len(), 7);
}

/// A paste lands where the pointer is, the copy's middle under it; with
/// the pointer off the canvas, in the middle of the view.
#[test]
fn paste_goes_to_the_pointer_or_the_middle_of_the_view() {
    let mut h = harness();
    place(&mut h, "LED", 10, 10);
    let led = pos_of(&h, "led1");
    let on_led = screen(&h, led.0 + 1, led.1 + 1);
    click(&mut h, on_led);
    h.event(Event::Copy);
    h.run();

    // An LED is 3 by 2: its middle is 1.5 right of and 1 below its corner.
    let at = screen(&h, 30, 20);
    h.event(Event::PointerMoved(at));
    h.run();
    h.event(Event::Paste(String::new()));
    h.run();
    let pasted = h.state().selection().next().unwrap().to_string();
    let (x, y) = pos_of(&h, &pasted);
    assert!((x + 1 - 30).abs() <= 1 && y + 1 == 20, "pasted at ({x}, {y}), not around (30, 20)");

    h.event(Event::PointerGone);
    h.run();
    h.event(Event::Paste(String::new()));
    h.run();
    let pasted = h.state().selection().next().unwrap().to_string();
    let (x, y) = pos_of(&h, &pasted);
    let middle = h.state().canvas_middle();
    assert!(
        (x + 1 - middle.x).abs() <= 1 && y + 1 == middle.y,
        "pasted at ({x}, {y}), not around {middle:?}"
    );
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

#[test]
fn wires_are_drawn_by_hand_with_their_own_corners() {
    let mut h = harness_stepping(0.05);
    place(&mut h, "Switch", 4, 10);
    place(&mut h, "LED", 14, 10);
    let (from, to) = (screen(&h, 6, 10), screen(&h, 13, 10));
    drag(&mut h, from, to);
    let via = |h: &Harness<'_, EditorApp>| {
        h.state().document().file().wires.get("led1.in").and_then(|w| w.via.clone())
    };
    assert_eq!(via(&h), None, "routed automatically");

    // Dragging the wire bends it at a new corner.
    let (from, to) = (screen(&h, 10, 10), screen(&h, 10, 14));
    drag(&mut h, from, to);
    assert_eq!(via(&h), Some(vec![(10, 14)]));
    // Its corner moves.
    let (from, to) = (screen(&h, 10, 14), screen(&h, 8, 15));
    drag(&mut h, from, to);
    assert_eq!(via(&h), Some(vec![(8, 15)]));
    // A second bend, on the run from the corner to the LED.
    let (from, to) = (screen(&h, 13, 10).lerp(screen(&h, 8, 15), 0.4), screen(&h, 12, 16));
    drag(&mut h, from, to);
    assert_eq!(via(&h), Some(vec![(8, 15), (12, 16)]));
    // Double-clicking a corner takes it out.
    let at = screen(&h, 12, 16);
    for _ in 0..2 {
        press(&mut h, at, true);
        press(&mut h, at, false);
    }
    h.run();
    assert_eq!(via(&h), Some(vec![(8, 15)]));

    // Round corners, from the properties.
    h.get_by_label("Corners").click();
    h.run();
    h.get_by_label("Round").click();
    h.run();
    let wire = h.state().document().file().wires["led1.in"].clone();
    assert_eq!(wire.corners, dls_format::Corners::Round);

    // Moving both parts moves the corner with them.
    let (a, b) = (screen(&h, 1, 7), screen(&h, 18, 13));
    drag(&mut h, a, b);
    assert_eq!(h.state().selection().count(), 2);
    let (from, to) = (screen(&h, 4, 10), screen(&h, 6, 11));
    drag(&mut h, from, to);
    assert_eq!(via(&h), Some(vec![(10, 16)]));

    // Back to automatic routing, keeping the round corners.
    let at = screen(&h, 10, 16);
    click(&mut h, at);
    h.get_by_label("Route automatically").click();
    h.run();
    assert_eq!(via(&h), None);
    assert!(h.state().document().file().wires.contains_key("led1.in"), "the corners stay");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(via(&h), Some(vec![(10, 16)]), "undo");

    // Renamed with its part; gone with the connection.
    let body = screen(&h, 17, 11);
    click(&mut h, body);
    set_field(&mut h, "Name", "lamp");
    assert!(h.state().document().file().wires.contains_key("lamp.in"));
    let run = screen(&h, 10, 16).lerp(screen(&h, 15, 11), 0.5);
    click(&mut h, run);
    h.key_press(Key::Delete);
    h.run();
    assert!(h.state().document().file().nets.is_empty());
    assert!(h.state().document().file().wires.is_empty());
}

#[test]
fn exports_pictures_of_the_schematic_and_the_front_panel() {
    let examples = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples"));
    let mut h = harness();
    h.state_mut().open_path(&examples.join("front_panel.ron"));
    h.run();
    let (name, svg) = h.state_mut().picture().unwrap();
    assert_eq!(name, "front_panel.svg");
    let svg = String::from_utf8(svg).unwrap();
    assert!(svg.starts_with("<svg"));
    assert!(svg.contains(r##"fill="#ffffff""##), "print colors: a white page");
    assert!(svg.contains(">lights</text>"), "part names are text");

    // PDF, in large print, from the export window.
    h.get_by_label("File").click();
    h.run();
    h.get_by_label("Export picture...").click();
    h.run();
    h.get_by_label("Format").click();
    h.run();
    h.get_by_label("PDF (to print)").click();
    h.run();
    h.get_by_label("Size").click();
    h.run();
    h.get_by_label("Large print").click();
    h.run();
    let (name, pdf) = h.state_mut().picture().unwrap();
    assert_eq!(name, "front_panel.pdf");
    assert!(pdf.starts_with(b"%PDF"));

    // The front panel, as a PNG.
    h.key_press(Key::P);
    h.run();
    h.get_by_label("Format").click();
    h.run();
    h.get_by_label("PNG (an image)").click();
    h.run();
    let (name, png) = h.state_mut().picture().unwrap();
    assert_eq!(name, "front_panel panel.png");
    assert_eq!(&png[1..4], b"PNG");
}

#[test]
fn the_canvas_describes_the_selection_for_screen_readers() {
    use egui_kittest::kittest::NodeT;
    let examples = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples"));
    let mut h = harness();
    h.state_mut().open_path(&examples.join("drawn_wires.ron"));
    h.run();
    let words = |h: &Harness<'_, EditorApp>| {
        h.get_by_role(eframe::egui::accesskit::Role::Canvas)
            .accesskit_node()
            .description()
            .unwrap_or_default()
            .to_string()
    };
    assert!(words(&h).starts_with("drawn_wires with 6 parts and 4 nets."), "{}", words(&h));

    // ] steps to the first part by name, and says what it is.
    h.key_press(Key::CloseBracket);
    h.run();
    let and = words(&h);
    assert!(and.starts_with("and, AND"), "{and}");
    assert!(and.contains("Pin in0 on net a"), "{and}");
    assert!(and.contains("to in_a.out, xor.in0"), "{and}");
    assert!(and.contains("Pin out on net carry"), "{and}");
    assert!(h.query_by_label_contains("Selected and, AND").is_some(), "the status says so too");

    // While it runs, the values.
    h.key_press(Key::Space);
    h.step();
    h.key_press(Key::Space);
    h.run();
    assert!(words(&h).contains("Pin in0 on net a, now 0"), "{}", words(&h));

    // A wire: where it comes from and goes, and how it is drawn.
    h.key_press(Key::Escape);
    let at = screen(&h, 7, 7) + eframe::egui::vec2(5.0, 5.0);
    click(&mut h, at);
    assert_eq!(
        words(&h),
        "Wire of net a, now 0, from in_a.out to and.in0, drawn by hand, with 45 degree corners."
    );
}

/// Controls a screen reader would read out with no name.
fn unnamed_controls(h: &Harness<'_, EditorApp>) -> Vec<String> {
    use eframe::egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    let controls = [
        Role::Button,
        Role::CheckBox,
        Role::ComboBox,
        Role::TextInput,
        Role::MultilineTextInput,
        Role::Slider,
        Role::SpinButton,
        Role::RadioButton,
        Role::Tab,
        Role::MenuItem,
        Role::Link,
        Role::Canvas,
    ];
    h.root()
        .children_recursive()
        .map(|n| n.accesskit_node())
        .filter(|n| controls.contains(&n.role()) && !n.is_hidden())
        .filter(|n| n.label().is_none_or(|l| l.trim().is_empty()) && n.labelled_by().next().is_none())
        .map(|n| format!("{:?} {:?} in {:?}", n.role(), n.value(), n.parent().and_then(|p| p.label())))
        .collect()
}

#[test]
fn every_control_has_a_name() {
    let examples = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples"));
    let mut h = harness();
    h.state_mut().open_path(&examples.join("sap1/sap1.ron"));
    h.run();
    let mut missing = Vec::new();
    let mut check = |h: &Harness<'_, EditorApp>, what: &str| {
        missing.extend(unnamed_controls(h).into_iter().map(|m| format!("{what}: {m}")));
    };
    check(&h, "editor");
    // A part's properties.
    h.key_press(Key::CloseBracket);
    h.run();
    check(&h, "properties");
    // A wire's.
    h.key_press(Key::Escape);
    h.run();
    for (window, key, modifiers) in [
        ("help", Key::F1, Modifiers::NONE),
        ("tests", Key::T, Modifiers::COMMAND),
        ("breakpoints", Key::B, Modifiers::COMMAND),
        ("find", Key::F, Modifiers::COMMAND),
        ("waveforms", Key::W, Modifiers::NONE),
    ] {
        h.key_press_modifiers(modifiers, key);
        h.run();
        check(&h, window);
        h.key_press_modifiers(modifiers, key);
        h.run();
    }
    h.get_by_label("File").click();
    h.run();
    check(&h, "file menu");
    h.get_by_label("Export picture...").click();
    h.run();
    check(&h, "export");
    h.key_press(Key::P);
    h.run();
    check(&h, "front panel");
    assert!(missing.is_empty(), "{missing:#?}");
}

#[test]
fn a_circuit_is_built_and_wired_from_the_keyboard() {
    let mut h = harness();
    // Find a part (/), pick the first match (Enter), place it (Enter).
    for part in ["Switch", "LED"] {
        h.key_press(Key::Slash);
        h.run();
        h.get_by_label("Find a part (/)").type_text(part);
        h.run();
        h.key_press(Key::Enter);
        h.run();
        h.key_press(Key::Enter);
        h.run();
        // Out of the way of the next one.
        for _ in 0..8 {
            h.key_press(Key::ArrowLeft);
        }
        h.run();
    }
    assert_eq!(h.state().document().file().parts.len(), 2);
    // ] goes from part to part by name: led1, then switch1.
    h.key_press(Key::Escape);
    h.key_press(Key::CloseBracket);
    h.key_press(Key::CloseBracket);
    h.run();
    assert_eq!(h.state().selection().collect::<Vec<_>>(), vec!["switch1"]);
    set_field(&mut h, "out [1]: -", "led1.in");
    let doc = h.state().document();
    let net = doc.net_of(&PinRef::new("switch1", "out")).expect("connected").to_string();
    assert_eq!(doc.net_of(&PinRef::new("led1", "in")), Some(net.as_str()));
    assert!(h.query_by_label_contains("Connected switch1.out to led1.in").is_some());

    // And off again.
    h.get_by_label("Disconnect").click();
    h.run();
    assert!(h.state().document().file().nets.is_empty());
    // A net by name, or nothing by that name.
    set_field(&mut h, "out [1]: -", "nowhere");
    assert!(h.query_by_label_contains("No pin or net named").is_some());
}

#[test]
fn schematic_lines_and_labels_can_be_heavier() {
    let mut h = harness();
    assert_eq!(h.state().settings(&h.ctx).canvas_weight, 1.0);
    h.get_by_label("View").click();
    h.run();
    h.get_by_label("Heaviest").click();
    h.run();
    assert_eq!(h.state().settings(&h.ctx).canvas_weight, 2.0, "kept between sessions");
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

/// The editor asks once whether to check for updates, and checks if told
/// to; it shows a newer version until the user says to skip it.
#[test]
fn a_new_version_is_shown_once_the_user_agrees_to_checks() {
    let mut h = harness();
    assert!(h.query_by_label("Check for updates?").is_none(), "not in tests");
    h.state_mut().set_update_source(|| Ok(("999.0.0".into(), "## New\n\n- **Faster** parts".into())));
    h.run();
    h.get_by_label("Check for updates?");
    assert!(h.query_by_label("Digilogisim 999.0.0 is out").is_none(), "not before the user agreed");
    h.get_by_label("Check once a day").click();
    for _ in 0..200 {
        h.step();
        if h.query_by_label("Digilogisim 999.0.0 is out").is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    h.get_by_label("Digilogisim 999.0.0 is out");
    h.get_by_label("•  Faster parts");
    assert!(h.query_by_label("Check for updates?").is_none());
    h.get_by_label("Skip this version").click();
    h.run();
    assert!(h.query_by_label("Digilogisim 999.0.0 is out").is_none());
    let kept = h.state().settings(&h.ctx).updates;
    assert_eq!((kept.daily, kept.skipped.as_deref()), (Some(true), Some("999.0.0")));
    assert!(kept.checked > 0);
}

/// An example says that it is one, and the File menu turns development
/// mode on, which is kept between sessions.
#[test]
fn development_mode_is_turned_on_in_the_file_menu() {
    let mut h = harness();
    assert!(h.query_by_label("Example").is_none());
    let example = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/counter.ron");
    h.state_mut().open_path(std::path::Path::new(example));
    h.run();
    h.get_by_label("Example");
    assert!(!h.state().settings(&h.ctx).development);
    h.get_by_label("File").click();
    h.run();
    h.get_by_label("Development mode").click();
    h.run();
    h.key_press(Key::Escape);
    h.run();
    h.get_by_label("Development mode");
    assert!(h.query_by_label("Example").is_none());
    assert!(h.state().settings(&h.ctx).development);
}

/// VCC and GND are placed like any part, but have nothing to set.
#[test]
fn supply_symbols_have_no_settings() {
    let mut h = harness();
    for (label, part, level) in [("VCC", "vcc1", 1), ("GND", "gnd1", 0)] {
        place(&mut h, label, 10, 10 + 10 * level);
        assert_eq!(h.state().selection().collect::<Vec<_>>(), vec![part]);
        h.get_by_label(&format!("Always {level}. It has no settings."));
        for setting in ["Name", "Delay", "Width", "Value", "Name label"] {
            assert!(h.query_by_label(setting).is_none(), "{label} has {setting}");
        }
    }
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

/// A button whose default value is 1 gives 0 only while it is held down.
#[test]
fn a_button_with_a_default_of_one() {
    let mut h = harness();
    place(&mut h, "Button", 4, 10);
    place(&mut h, "LED", 14, 10);
    let (from, to) = (screen(&h, 6, 10), screen(&h, 13, 10));
    drag(&mut h, from, to);
    let net = h.state().document().net_of(&PinRef::new("led1", "in")).unwrap().to_string();
    let led = |h: &Harness<'_, EditorApp>| h.state().net_value(&net).and_then(|v| v.to_u64());
    assert_eq!(led(&h), Some(0));
    let button = screen(&h, 4, 10);
    click(&mut h, button);
    h.get_by_label("1").click();
    h.run();
    let kind = &h.state().document().part("button1").unwrap().kind;
    assert_eq!(*kind, dls_format::PartKind::Button { active_low: true });
    assert_eq!(led(&h), Some(1), "released");
    h.key_press(Key::I);
    h.run();
    press(&mut h, button, true);
    h.run();
    assert_eq!(led(&h), Some(0), "held down");
    press(&mut h, button, false);
    h.run();
    assert_eq!(led(&h), Some(1), "let go");
}

/// An SPDT button is thrown to its other contact only while it is held
/// down, and its default value says which it rests on.
#[test]
fn an_spdt_button_is_thrown_while_held() {
    let mut h = harness();
    place(&mut h, "SPDT button", 10, 10);
    let thrown = |h: &Harness<'_, EditorApp>| h.state().part_value("spdt_button1").and_then(|v| v.to_u64());
    assert_eq!(thrown(&h), Some(0), "resting on a");
    h.key_press(Key::I);
    h.run();
    let button = screen(&h, 10, 10);
    press(&mut h, button, true);
    h.run();
    assert_eq!(thrown(&h), Some(1), "held down: thrown to b");
    press(&mut h, button, false);
    h.run();
    assert_eq!(thrown(&h), Some(0), "let go");
    h.key_press(Key::E);
    h.run();
    h.get_by_label("1: b").click();
    h.run();
    assert_eq!(thrown(&h), Some(1), "resting on b");
    h.key_press(Key::I);
    h.run();
    press(&mut h, button, true);
    h.run();
    assert_eq!(thrown(&h), Some(0), "held down: thrown to a");
    press(&mut h, button, false);
    h.run();
    assert_eq!(thrown(&h), Some(1));
}

/// Y mirrors the selected part, whatever it is, and undo puts it back.
#[test]
fn y_mirrors_a_part() {
    let mut h = harness();
    let mirrored = |h: &Harness<'_, EditorApp>, part: &str| h.state().document().part(part).unwrap().mirror;
    place(&mut h, "SPDT switch", 10, 10);
    h.key_press(Key::Y);
    h.run();
    assert!(mirrored(&h, "spdt1"));
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!(!mirrored(&h, "spdt1"));
    place(&mut h, "AND", 20, 10);
    h.key_press(Key::Y);
    h.run();
    assert!(mirrored(&h, "and1"));
    let doc = h.state().document();
    let (out, a) = (
        doc.placed("and1").unwrap().pin_pos("out").unwrap(),
        doc.placed("and1").unwrap().pin_pos("in0").unwrap(),
    );
    assert!(out.x < a.x, "the output on the left");
    h.key_press(Key::Y);
    h.run();
    assert!(!mirrored(&h, "and1"), "and back");
}

/// A mirrored row of switches and a mirrored keypad are worked where they
/// are drawn, and neither is reversed: the top bit and the first key stay
/// on the left.
#[test]
fn mirrored_switches_and_keys_are_not_reversed() {
    let mut h = harness();
    h.state_mut().open_text(
        "mirrored.ron",
        r#"Circuit(
            format_version: 5,
            name: "mirrored",
            nets: { "code": 4, "s": 4 },
            parts: {
                "pad": (kind: Chip(name: "keypad", params: { "wiring": "encoded" }),
                    pins: { "code": "code" }, pos: (10, 4), mirror: true),
                "row": (kind: Input(width: 4), style: Toggle, pins: { "out": "s" }, pos: (10, 24), mirror: true),
            },
            panel: (parts: { "pad": (pos: (4, 4)), "row": (pos: (4, 24)) }),
        )"#,
    );
    h.run();
    h.key_press(Key::I);
    h.run();
    let value = |h: &Harness<'_, EditorApp>, net: &str| h.state().net_value(net).and_then(|v| v.to_u64());
    let pad = h.state().document().part("pad").unwrap().clone();
    let PartKind::Chip { params, .. } = &pad.kind else { unreachable!() };
    let size = dls_gui::symbol::symbol_of(&pad).size;
    let (w, tall) = (size.x as f32, size.y as f32);
    let (x0, y0, x1, _) = dls_gui::symbol::keypad_keys(params, w, tall);
    let pitch = dls_gui::symbol::keypad_pitch(params);
    let row = h.state().document().part("row").unwrap().clone();
    let row_size = dls_gui::symbol::symbol_of(&row).size;
    let switches = dls_gui::symbol::SwitchRow::of(&row).unwrap();
    for (at, panel) in [(10.0, false), (4.0, true)] {
        let origin = h.state().screen_pos(GridPos::new(0, 0));
        let unit = h.state().screen_pos(GridPos::new(1, 0)).x - origin.x;
        // The first key of the second row, a 4: on the schematic the keys
        // are as far from the right edge as they were from the left.
        let left = if panel { (w - (x1 - x0)) / 2.0 } else { w - x1 };
        let four = eframe::egui::vec2(at + left + 0.5 * pitch, 4.0 + y0 + 1.5 * pitch);
        press(&mut h, origin + four * unit, true);
        h.run();
        assert_eq!(value(&h, "code"), Some(3), "the key 4, on the panel: {panel}");
        press(&mut h, origin + four * unit, false);
        h.run();
        // The leftmost switch is the top bit.
        let before = value(&h, "s").unwrap();
        let top = switches.center(row_size.x as f32, 3);
        let top = eframe::egui::vec2(at + top, 24.0 + row_size.y as f32 / 2.0);
        assert!(top.x < at + row_size.x as f32 / 2.0);
        press(&mut h, origin + top * unit, true);
        press(&mut h, origin + top * unit, false);
        h.run();
        assert_eq!(value(&h, "s"), Some(before ^ 8), "the top bit, on the panel: {panel}");
        h.key_press(Key::P);
        h.run();
    }
}

/// While the simulation runs, the circuit cannot be edited: the canvas
/// works its switches, and edits wait until it is paused.
#[test]
fn a_running_circuit_cannot_be_edited() {
    let mut h = harness();
    place(&mut h, "Switch", 4, 10);
    place(&mut h, "LED", 14, 10);
    let (from, to) = (screen(&h, 6, 10), screen(&h, 13, 10));
    drag(&mut h, from, to);
    let net = h.state().document().net_of(&PinRef::new("led1", "in")).unwrap().to_string();
    let led = |h: &Harness<'_, EditorApp>| h.state().net_value(&net).and_then(|v| v.to_u64());
    let revision = h.state().document().revision();
    h.get_by_label("Run").click();
    h.step();
    // In the Edit tool, a click on the switch flips it.
    let sw = screen(&h, 4, 10);
    press(&mut h, sw, true);
    press(&mut h, sw, false);
    assert_eq!(led(&h), Some(1));
    // Dragging the LED (still selected), deleting, rotating, moving and
    // undoing change nothing.
    let at = screen(&h, 14, 10);
    press(&mut h, at, true);
    for i in 1..=8 {
        h.event(Event::PointerMoved(at + eframe::egui::vec2(8.0 * i as f32, 0.0)));
        h.step();
    }
    press(&mut h, at + eframe::egui::vec2(64.0, 0.0), false);
    for key in [Key::Delete, Key::R, Key::ArrowRight] {
        h.key_press(key);
        h.step();
    }
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.step();
    assert_eq!(h.state().document().revision(), revision, "the circuit is unchanged");
    assert_eq!(h.state().selection().collect::<Vec<_>>(), vec!["led1"]);
    assert!(h.query_all_by_label_contains("to edit the circuit").next().is_some(), "says why");
    // Paused, it edits again.
    h.get_by_label("Pause").click();
    h.run();
    h.key_press(Key::Delete);
    h.run();
    assert!(h.state().document().part("led1").is_none());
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
    assert!(h.query_by_label_contains("Run / pause").is_some());
}

/// Drags a wire between two pins, found from the document.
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

/// The settings of the parts that work with numbers are in the panel.
#[test]
fn number_parts_have_their_settings() {
    let mut h = harness();
    let part = |h: &Harness<'_, EditorApp>, name: &str| h.state().document().part(name).unwrap().kind.clone();
    place(&mut h, "Divider", 4, 4);
    h.get_by_label("Signed").click();
    h.run();
    assert_eq!(part(&h, "div1"), PartKind::Divider { width: 8, signed: true });
    place(&mut h, "Shifter", 20, 4);
    h.get_by_role_and_label(eframe::egui::accesskit::Role::ComboBox, "Shift").click();
    h.run();
    h.get_by_label("Rotate right").click();
    h.run();
    assert_eq!(part(&h, "shift1"), PartKind::Shifter { width: 8, shift: Shift::RotateRight });
    place(&mut h, "Shift register", 36, 4);
    h.get_by_label("Stages").set_value_accesskit(12.0);
    h.run();
    let stages = PartKind::ShiftRegister { width: 1, length: 12, initial: Some("0".into()) };
    assert_eq!(part(&h, "sr1"), stages);
    place(&mut h, "Random source", 4, 20);
    set_field(&mut h, "Seed", "77");
    set_field(&mut h, "Seed", "many");
    assert_eq!(part(&h, "random1"), PartKind::Random { width: 8, seed: 77 }, "a bad seed changes nothing");
}

/// The milestone 1 check: build a 4-bit counter with the mouse and
/// keyboard alone, save it, load it again and run it.
#[test]
fn build_save_reload_and_run_a_counter() {
    let mut h = harness();
    place(&mut h, "Clock", 4, 4);
    place(&mut h, "Constant", 4, 14);
    set_field(&mut h, "Value", "1");
    h.get_by_label("Width").set_value_accesskit(4.0);
    h.run();
    place(&mut h, "Adder", 16, 10);
    place(&mut h, "Register", 28, 8);
    place(&mut h, "Probe", 40, 8);
    set_field(&mut h, "Name", "count");
    h.key_press(Key::Escape);
    h.run();

    wire(&mut h, ("const1", "out"), ("adder1", "b"));
    wire(&mut h, ("adder1", "sum"), ("reg1", "d"));
    wire(&mut h, ("clock1", "out"), ("reg1", "clk"));
    wire(&mut h, ("reg1", "q"), ("count", "in"));
    wire(&mut h, ("reg1", "q"), ("adder1", "a"));
    h.state().document().file().build().expect("the counter simulates");

    let path = std::env::temp_dir().join(format!("dls-counter-{}.ron", std::process::id()));
    assert!(h.state_mut().save_to(&path));
    let mut h = harness();
    h.state_mut().open_path(&path);
    h.run();
    std::fs::remove_file(&path).ok();
    assert_eq!(h.state().document().file().parts.len(), 5);

    // The 1 MHz clock rises first at 0.5 us, then every 1 us.
    let net = h.state().document().part("count").unwrap().pins["in"].clone();
    let count = |h: &Harness<'_, EditorApp>| h.state().net_value(&net).and_then(|v| v.to_u64());
    for _ in 0..30 {
        h.key_press(Key::Period);
        h.run();
    }
    let n = count(&h).expect("count is known");
    assert!(n >= 3, "counted to {n}");
}

#[test]
fn palette_search_from_the_keyboard() {
    let mut h = harness();
    h.key_press(Key::Slash);
    h.run();
    h.get_by_label("Find a part (/)").type_text("jk");
    h.run();
    assert!(h.query_by_label("AND").is_none(), "filtered out");
    h.key_press(Key::Enter);
    h.run();
    h.key_press(Key::Enter);
    h.run();
    let doc = h.state().document();
    assert_eq!(doc.file().parts.keys().collect::<Vec<_>>(), ["jkff1"]);
}

#[test]
fn rom_contents_from_the_properties_panel() {
    let mut h = harness();
    place(&mut h, "ROM", 10, 10);
    set_field(&mut h, "Contents", "de ad 2*be");
    let rom = h.state().document().part("rom1").unwrap().clone();
    assert_eq!(
        rom.kind,
        dls_format::PartKind::Rom {
            addr_width: 4,
            data_width: 8,
            contents: Some("de ad 2*be".into()),
            image: None,
            byte_order: Default::default(),
            interface: Default::default(),
            write_time: None,
        }
    );
    // A word too wide for the data bits is refused.
    set_field(&mut h, "Contents", "1ff");
    assert_eq!(h.state().document().part("rom1").unwrap().kind, rom.kind);
}

#[test]
fn a_rom_on_the_bus_interface_becomes_an_eeprom_with_a_write_time() {
    use dls_format::{MemoryInterface, PartKind};
    let mut h = harness();
    place(&mut h, "ROM", 10, 10);
    assert!(h.query_by_label("Write time").is_none(), "only with the bus interface");
    h.get_by_label("Interface").click();
    h.run();
    h.get_by_label("Bus (as chips)").click();
    h.run();
    set_field(&mut h, "Write time", "10ms");
    let PartKind::Rom { interface, write_time, .. } = &h.state().document().part("rom1").unwrap().kind else {
        panic!("not a ROM");
    };
    assert_eq!((*interface, write_time.as_deref()), (MemoryInterface::Bus, Some("10ms")));
    // Back to basic: no longer writable.
    h.get_by_label("Interface").click();
    h.run();
    h.get_by_label("Basic").click();
    h.run();
    let PartKind::Rom { interface, write_time, .. } = &h.state().document().part("rom1").unwrap().kind else {
        panic!("not a ROM");
    };
    assert_eq!((*interface, write_time.as_deref()), (MemoryInterface::Basic, None));
}

#[test]
fn subcircuits_show_their_ports_and_simulate() {
    let examples = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples"));
    let mut h = harness();
    h.state_mut().open_path(&examples.join("adder4.ron"));
    h.run();
    let mut pins: Vec<String> =
        h.state().document().placed("fa0").unwrap().symbol.pins.iter().map(|p| p.name.clone()).collect();
    pins.sort();
    assert_eq!(pins, ["a", "b", "cin", "cout", "sum"]);
    // Inside nets simulate under their instance paths.
    assert_eq!(h.state().net_value("fa0/p").and_then(|v| v.to_u64()), Some(0));

    // Place another full adder from its file.
    h.state_mut().place_subcircuit(&examples.join("full_adder.ron").canonicalize().unwrap(), Some(examples));
    h.run();
    let at = screen(&h, 60, 10);
    click(&mut h, at);
    let doc = h.state().document();
    let entry = doc.part("full_adder1").expect("named after the file");
    assert!(matches!(&entry.kind, dls_format::PartKind::Subcircuit { path, .. } if path == "full_adder.ron"));
}

#[test]
fn run_and_record_tests() {
    let examples = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples"));
    let mut h = harness();
    h.state_mut().open_path(&examples.join("full_adder.ron"));
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::T);
    h.run();
    h.get_by_label("Run all").click();
    h.run();
    assert!(h.query_by_label("PASS  truth table").is_some());

    h.get_by_label("Record truth table").click();
    h.run();
    assert_eq!(h.state().document().file().tests.len(), 2);
    assert_eq!(h.state().document().file().tests[1].name(), "truth table 2");
    h.get_by_label("Run all").click();
    h.run();
    assert!(h.query_by_label("PASS  truth table 2").is_some());

    h.get_by_label("PASS  truth table 2").click();
    h.run();
    h.get_by_label("Delete").scroll_to_me();
    h.run();
    h.get_by_label("Delete").click();
    h.run();
    assert_eq!(h.state().document().file().tests.len(), 1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(h.state().document().file().tests.len(), 2, "deleting can be undone");
}

#[test]
fn step_clock_runs_to_each_rising_edge() {
    let examples = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples"));
    let mut h = harness();
    h.state_mut().open_path(&examples.join("counter.ron"));
    h.run();
    let count = |h: &Harness<'_, EditorApp>| h.state().net_value("count").and_then(|v| v.to_u64());
    assert_eq!(count(&h), Some(0));
    h.key_press(Key::Comma);
    h.run();
    assert_eq!(count(&h), Some(1));
    h.get_by_label("Step clock").click();
    h.run();
    assert_eq!(count(&h), Some(2));
}

#[test]
fn back_goes_to_earlier_moments_and_the_slider_forward_again() {
    let examples = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples"));
    let mut h = harness();
    h.state_mut().open_path(&examples.join("counter.ron"));
    h.run();
    let count = |h: &Harness<'_, EditorApp>| h.state().net_value("count").and_then(|v| v.to_u64());
    for _ in 0..5 {
        h.key_press(Key::Comma);
        h.run();
    }
    assert_eq!(count(&h), Some(5));
    h.key_press(Key::B);
    h.run();
    assert_eq!(count(&h), Some(4));
    h.get_by_label("Back").click();
    h.run();
    assert_eq!(count(&h), Some(3));

    // Forward again along the run, a hundredth at a time with the
    // slider's arrow keys, landing between the snapshots on the way.
    h.get_by_role(eframe::egui::accesskit::Role::Slider).focus();
    h.run();
    let mut presses = 0;
    while count(&h) == Some(3) && presses < 100 {
        h.key_press(Key::ArrowRight);
        h.run();
        presses += 1;
    }
    assert_eq!(count(&h), Some(4), "forward to a later moment");
    assert!(presses > 1, "moments between the snapshots, {presses} presses");

    // Stepping from there starts a new history: the later moment is gone.
    h.key_press(Key::Escape);
    h.key_press(Key::Comma);
    h.run();
    assert_eq!(count(&h), Some(5));
    h.key_press(Key::B);
    h.run();
    assert_eq!(count(&h), Some(4));
}

#[test]
fn breakpoint_pauses_the_run() {
    let examples = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples"));
    let mut h = harness();
    h.state_mut().open_path(&examples.join("counter.ron"));
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::B);
    h.run();
    h.get_by_label("Add breakpoint").click();
    h.run();
    h.get_by_label("Net").click();
    h.run();
    h.get_by_label("Net").type_text("count");
    h.run();
    h.get_by_label("Value").click();
    h.run();
    h.get_by_label("Value").type_text("3");
    h.run();
    assert!(h.query_by_label_contains("no net named").is_none());
    h.get_by_label("Run").click();
    // The run keeps to the clock on the wall, however fast frames are drawn.
    let start = std::time::Instant::now();
    while h.query_by_label_contains("count changed to").is_none() {
        assert!(start.elapsed().as_secs() < 30, "the breakpoint did not stop the run");
        h.step();
    }
    h.run();
    assert_eq!(h.state().net_value("count").and_then(|v| v.to_u64()), Some(3));
    assert!(h.query_by_label("Run").is_some(), "paused");

    // Many cycles stop there as well: at the next 3, a round later.
    let time = h.state().time();
    h.state_mut().set_step_clock("", 100);
    h.key_press(Key::Comma);
    h.run();
    assert_eq!(h.state().net_value("count").and_then(|v| v.to_u64()), Some(3));
    assert!(h.query_by_label("Run").is_some() && h.state().time() > time);
    h.get_by_label_contains("count changed to");
}

#[test]
fn waveforms_record_the_chosen_nets() {
    let examples = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples"));
    let mut h = harness();
    h.state_mut().open_path(&examples.join("counter.ron"));
    h.run();
    h.key_press(Key::W);
    h.run();
    h.get_by_label("Net").click();
    h.run();
    h.get_by_label("Net").type_text("count");
    h.run();
    h.get_by_label("Add").click();
    h.run();
    assert_eq!(h.state().waves().tracks().len(), 1);
    for _ in 0..4 {
        h.key_press(Key::Comma);
        h.run();
    }
    let track = &h.state().waves().tracks()[0];
    let values: Vec<_> = track.changes.iter().filter_map(|(_, v)| v.to_u64()).collect();
    assert_eq!(values, [0, 1, 2, 3, 4], "{:?}", track.changes);

    h.get_by_label("Remove").click();
    h.run();
    assert!(h.state().waves().tracks().is_empty());
}

#[test]
fn subcircuit_parameters_from_the_properties_panel() {
    let examples = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/params"));
    let mut h = harness();
    h.state_mut().open_path(&examples.join("registers.ron"));
    h.run();
    let placed = h.state().document().placed("small").unwrap();
    let center = placed.pos + GridPos::new(placed.symbol.size.x / 2, placed.symbol.size.y / 2);
    let at = screen(&h, center.x, center.y);
    click(&mut h, at);
    assert_eq!(h.state().selection().collect::<Vec<_>>(), ["small"]);
    set_field(&mut h, "width", "8");
    let doc = h.state().document();
    let dls_format::PartKind::Subcircuit { params, ports, .. } = &doc.part("small").unwrap().kind else {
        panic!()
    };
    assert_eq!(params.get("width").map(String::as_str), Some("8"));
    assert!(ports.iter().any(|p| p.name == "q" && p.width == 8));
    assert!(!doc.part("small").unwrap().pins.contains_key("q"), "the 4-bit wire no longer fits");

    // A value that is not a number is refused.
    set_field(&mut h, "width", "wide");
    let dls_format::PartKind::Subcircuit { params, .. } = &h.state().document().part("small").unwrap().kind
    else {
        panic!()
    };
    assert_eq!(params.get("width").map(String::as_str), Some("8"));
}

#[test]
fn a_click_flips_one_switch_of_a_styled_row() {
    let mut h = harness();
    let path = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/switches.ron"));
    h.state_mut().open_path(&path);
    h.run();
    h.key_press(Key::I);
    h.run();
    let panel = |h: &Harness<'_, EditorApp>| h.state().net_value("panel").and_then(|v| v.to_u64());
    assert_eq!(panel(&h), Some(0xabc));
    // A row of 12 paddles at (0, 0): the rightmost is bit 0.
    let bit0 = screen(&h, 24, 2);
    click(&mut h, bit0);
    assert_eq!(panel(&h), Some(0xabd));
    let bit2 = screen(&h, 19, 2);
    click(&mut h, bit2);
    assert_eq!(panel(&h), Some(0xab9));
}

#[test]
fn run_reopens_closed_device_windows() {
    let mut h = harness();
    let path =
        std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/serial_echo.ron"));
    h.state_mut().open_path(&path);
    h.run();
    h.get_by_label("Serial: port");
    h.get_by_label("Close window").click();
    h.run();
    assert!(h.query_by_label("Serial: port").is_none(), "the window is closed");
    h.get_by_label("Run").click();
    h.run_steps(3);
    h.get_by_label("Serial: port");
    // Closed while running, it stays closed until the next run.
    h.get_by_label("Close window").click();
    h.run_steps(3);
    assert!(h.query_by_label("Serial: port").is_none(), "the window is closed");
    h.key_press(Key::Space);
    h.run_steps(3);
    assert!(h.query_by_label("Serial: port").is_none(), "pausing leaves it closed");
    h.key_press(Key::Space);
    h.run_steps(3);
    h.get_by_label("Serial: port");
}

#[test]
fn a_serial_terminal_has_room_for_the_directory_of_a_disk() {
    let mut h = harness();
    let path =
        std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/serial_echo.ron"));
    h.state_mut().open_path(&path);
    h.run();
    let hint = h.get_by_label("Click the terminal to type to the circuit.").rect();
    click(&mut h, hint.center() - eframe::egui::vec2(0.0, 60.0));
    // As CP/M's DIR prints it.
    let line = "A: DUMP     COM : DUMP     ASM : FORMAT   COM : FORMAT   ASM";
    h.event(Event::Text(line.into()));
    h.run();
    h.state_mut().run_for(100 * dls_core::MS).unwrap();
    h.run_steps(10);
    let text = h.get_by_label(line).rect();
    assert!(text.height() < 25.0, "in one row: {text}");
}

/// A long line goes on in the next row, and does not widen the window.
#[test]
fn a_serial_terminal_wraps_long_lines() {
    let mut h = harness();
    let path =
        std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/serial_echo.ron"));
    h.state_mut().open_path(&path);
    h.run();
    let hint = h.get_by_label("Click the terminal to type to the circuit.").rect();
    click(&mut h, hint.center() - eframe::egui::vec2(0.0, 60.0));
    // Numbers in columns, as SLICE-16 prints its primes.
    let line: String = (100..160).map(|n| format!("{n:5}")).collect();
    h.event(Event::Text(line.clone()));
    h.run();
    h.state_mut().run_for(400 * dls_core::MS).unwrap();
    h.run_steps(10);
    assert_eq!(h.state().terminal_text("port").as_deref(), Some(&line[..]), "the text itself has one line");
    let text = h.get_by_label(&line).rect();
    assert!(text.width() <= 480.0, "{text}");
    assert!(text.height() > 50.0, "{text}");
}

#[test]
fn a_serial_terminal_types_to_the_circuit_and_shows_its_replies() {
    let mut h = harness();
    let path =
        std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/serial_echo.ron"));
    h.state_mut().open_path(&path);
    h.run();
    let hint = h.get_by_label("Click the terminal to type to the circuit.").rect();
    click(&mut h, hint.center() - eframe::egui::vec2(0.0, 60.0));
    h.get_by_label("Typing goes to the circuit. Click elsewhere to stop.");
    h.event(Event::Text("Echo!".into()));
    h.run();
    // Five frames of ten bits at 9600 baud: about 5.2 ms.
    h.state_mut().run_for(10 * dls_core::MS).unwrap();
    h.run();
    assert_eq!(h.state().terminal_text("port").as_deref(), Some("Echo!"));

    // A reset starts with an empty terminal, which works as before.
    h.get_by_label("Reset").click();
    h.run();
    assert_eq!(h.state().terminal_text("port").as_deref(), Some(""));
    click(&mut h, hint.center() - eframe::egui::vec2(0.0, 60.0));
    h.event(Event::Text("Again".into()));
    h.run();
    h.state_mut().run_for(10 * dls_core::MS).unwrap();
    h.run();
    assert_eq!(h.state().terminal_text("port").as_deref(), Some("Again"));

    // Pasted text goes a character at a time, as each comes back.
    click(&mut h, hint.center() - eframe::egui::vec2(0.0, 60.0));
    h.event(Event::Paste("\nAnd more".into()));
    h.run();
    h.state_mut().run_for(5 * dls_core::MS).unwrap();
    h.run();
    h.get_by_label_contains("Sending, ");
    h.state_mut().run_for(40 * dls_core::MS).unwrap();
    h.run();
    assert_eq!(h.state().terminal_text("port").as_deref(), Some("Again\nAnd more"));
    h.get_by_label("Send file…");

    // So does the color, which is the part's own until then.
    assert_eq!(h.state().terminal_color("port"), None);
    h.get_by_value("Plain").click();
    h.run();
    h.get_by_label("Amber").click();
    h.run();
    h.get_by_label("Reset").click();
    h.run();
    h.get_by_value("Amber");
    let amber = Some(eframe::egui::Color32::from_rgb(0xff, 0xb0, 0x00));
    assert_eq!(h.state().terminal_color("port"), amber);

    // The speed chosen in the window stays after a reset.
    h.get_by_value("9600").click();
    h.run();
    h.get_by_label("2400").click();
    h.run();
    h.get_by_label("Reset").click();
    h.run();
    h.get_by_value("2400");
}

#[test]
fn a_midi_keyboard_window_plays_into_the_circuit() {
    let mut h = harness();
    let path = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/midi.ron"));
    h.state_mut().open_path(&path);
    h.run();
    let hint = h.get_by_label("Click or drag on the keys; click to play from the computer keyboard.").rect();
    // The lowest C: the left of the keys, low down where the black keys
    // end.
    let at = hint.left_top() + eframe::egui::vec2(8.0, -15.0);
    press(&mut h, at, true);
    h.state_mut().run_for(2 * dls_core::MS).unwrap();
    h.run();
    press(&mut h, at, false);
    h.run();
    h.state_mut().run_for(2 * dls_core::MS).unwrap();
    h.run();
    assert_eq!(h.state().midi_log("instrument"), ["ch1 note on C4 100", "ch1 note off C4"]);
    // From the computer keyboard: with A as C, D is E.
    h.get_by_label("Keys A to ; play white notes, W E T Y U O P black ones.");
    h.key_press(Key::D);
    h.run();
    h.state_mut().run_for(3 * dls_core::MS).unwrap();
    h.run();
    let log = h.state().midi_log("instrument");
    assert_eq!(log[2..], ["ch1 note on E4 100", "ch1 note off E4"]);
}

#[test]
fn the_circuit_compiles_to_a_rust_program() {
    let mut h = harness();
    place(&mut h, "Clock", 4, 4);
    place(&mut h, "Probe", 16, 8);
    let dir = std::env::temp_dir().join(format!("dls-editor-compile-{}", std::process::id()));
    let circuit = dir.join("clock.ron");
    std::fs::create_dir_all(&dir).unwrap();
    assert!(h.state_mut().save_to(&circuit));

    // File > Compile writes the program's crate.
    h.get_by_label("File").click();
    h.run();
    h.get_by_label_contains("Compile...").click();
    h.run();
    let out = dir.join("program");
    let said = h.state_mut().compile_to(&out).expect("the circuit compiles");
    assert!(said.contains("cargo build --release"), "{said}");
    for file in ["Cargo.toml", "Cargo.lock", "src/main.rs", "src/code.rs"] {
        assert!(out.join(file).is_file(), "{file} written");
    }
    let main = std::fs::read_to_string(out.join("src/main.rs")).unwrap();
    assert!(main.contains("clock.ron"), "{main}");

    // Another version's source is refused, and the window helps to get
    // this one's.
    assert!(h.query_by_label_contains("Download version").is_none());
    let older = dir.join("older");
    std::fs::create_dir_all(older.join("crates/dls-compile")).unwrap();
    std::fs::write(older.join("Cargo.toml"), "[workspace.package]\nversion = \"0.1.0\"\n").unwrap();
    h.state_mut().set_compile_source(Some(older));
    let e = h.state_mut().compile_to(&out).unwrap_err();
    assert!(e.contains("is version 0.1.0's") && e.ends_with("under \"Digilogisim source\""), "{e}");
    h.get_by_label("Digilogisim source").click();
    h.run();
    h.get_by_label_contains("Download version");
    h.state_mut().set_compile_source(None);

    // Unsaved changes are refused: a program is compiled from the file.
    place(&mut h, "Probe", 16, 16);
    let e = h.state_mut().compile_to(&out).unwrap_err();
    assert!(e.contains("Save the circuit first"), "{e}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_screen_has_a_window_that_takes_typing_for_the_keyboard() {
    let mut h = harness();
    h.state_mut().open_text(
        "typing.ron",
        r#"Circuit(
            format_version: 3,
            name: "typing",
            nets: { "data": 8, "strobe": 1 },
            parts: {
                "keys": (kind: Chip(name: "keyboard"), pins: { "data": "data", "strobe": "strobe" }),
                "screen": (kind: Chip(name: "text_screen"), pins: {}),
            },
        )"#,
    );
    h.run();
    let on = |h: &Harness<'_, EditorApp>, net| h.state().net_value(net).and_then(|v| v.to_u64());
    assert_eq!(on(&h, "strobe"), Some(0));
    // The picture is above its hint; a click on it takes the typing.
    let hint = h.get_by_label("Click the picture to type on the circuit's keyboard.").rect();
    click(&mut h, hint.left_top() + eframe::egui::vec2(40.0, -40.0));
    h.get_by_label("Typing goes to the circuit's keyboard. Click elsewhere to stop.");
    h.event(Event::Text("h".into()));
    h.run();
    h.state_mut().run_for(dls_core::US).unwrap();
    h.run();
    assert_eq!((on(&h, "strobe"), on(&h, "data")), (Some(1), Some(b'h'.into())));
}

#[test]
fn a_joystick_window_presses_the_circuits_switches() {
    let mut h = harness();
    let path = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/controls.ron"));
    h.state_mut().open_path(&path);
    h.run();
    h.state_mut().run_for(dls_core::MS).unwrap();
    h.run();
    let on = |h: &Harness<'_, EditorApp>, net| h.state().net_value(net).and_then(|v| v.to_u64());
    assert_eq!(on(&h, "up_on"), Some(0));
    // The digital stick's window is the rightmost; its Up control sits
    // 50 px in and 25 px down its 300 x 120 area, above the hint.
    let hint = h
        .get_all_by_label("Click the controls, or click here to play from the keyboard.")
        .map(|n| n.rect())
        .max_by(|a, b| a.left().total_cmp(&b.left()))
        .unwrap();
    let up = hint.left_top() + eframe::egui::vec2(50.0, -99.0);
    press(&mut h, up, true);
    h.state_mut().run_for(dls_core::MS).unwrap();
    h.run();
    assert_eq!(on(&h, "up_on"), Some(1));
    press(&mut h, up, false);
    h.state_mut().run_for(dls_core::MS).unwrap();
    h.run();
    assert_eq!(on(&h, "up_on"), Some(0));
    // From the keyboard once the window has focus.
    h.key_down(Key::ArrowLeft);
    h.run();
    h.state_mut().run_for(dls_core::MS).unwrap();
    h.run();
    assert_eq!(on(&h, "west_on"), Some(1));
}

/// The first game pad plays the first joystick, the NES controller here,
/// until another is clicked; the next pad plays the other.
#[test]
fn game_pads_play_the_joysticks() {
    use dls_gui::gamepads::GamePads;
    use dls_parts::io::joystick::PadState;
    let mut h = harness();
    let path = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/controls.ron"));
    h.state_mut().open_path(&path);
    h.run();
    let (up, left) = (
        PadState { up: true, ..PadState::default() },
        PadState { left: true, a: true, ..PadState::default() },
    );
    let on = |h: &mut Harness<'_, EditorApp>| {
        h.run();
        h.state_mut().run_for(dls_core::MS).unwrap();
        h.run();
        ["up_on", "west_on", "fire_on"].map(|net| h.state().net_value(net).and_then(|v| v.to_u64()).unwrap())
    };
    h.state_mut().set_gamepads(GamePads::holding(vec![up]));
    assert_eq!(on(&mut h), [0, 0, 0]);
    h.state_mut().set_gamepads(GamePads::holding(vec![up, left]));
    assert_eq!(on(&mut h), [0, 1, 1]);
    // A click on the digital stick's pad, off its controls.
    let hint = h
        .get_all_by_label("Play it with the game pad, or click here for the keyboard.")
        .map(|n| n.rect())
        .max_by(|a, b| a.left().total_cmp(&b.left()))
        .unwrap();
    let middle = hint.left_top() + eframe::egui::vec2(150.0, -64.0);
    press(&mut h, middle, true);
    press(&mut h, middle, false);
    assert_eq!(on(&mut h), [1, 0, 0]);
}

#[test]
fn a_front_panel_shows_its_parts_to_play_and_arrange() {
    let mut h = harness();
    let path =
        std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/front_panel.ron"));
    h.state_mut().open_path(&path);
    h.run();
    h.key_press(Key::P);
    h.run();
    assert!(h.state().showing_panel());
    let value = |h: &Harness<'_, EditorApp>, net| h.state().net_value(net).and_then(|v| v.to_u64());

    // Play it: LOAD copies the switches into the count.
    h.get_by_label("Interact").click();
    h.run();
    let load = screen(&h, 11, 19);
    press(&mut h, load, true);
    h.state_mut().run_for(dls_core::MS).unwrap();
    press(&mut h, load, false);
    h.run();
    assert_eq!(value(&h, "count"), Some(0o1234));
    // The leftmost paddle is the top bit.
    let paddle = screen(&h, 5, 12);
    click(&mut h, paddle);
    h.state_mut().run_for(dls_core::MS).unwrap();
    h.run();
    assert_eq!(value(&h, "switches"), Some(0o5234));

    // Arrange it: a drag moves a part on the panel only.
    h.key_press(Key::E);
    h.run();
    let schematic = pos_of(&h, "carry_light");
    let (from, to) = (screen(&h, 33, 5), screen(&h, 36, 7));
    drag(&mut h, from, to);
    let at = |h: &Harness<'_, EditorApp>| {
        h.state().document().file().panel.as_ref().unwrap().parts["carry_light"].pos
    };
    assert_eq!(at(&h), (35, 6));
    assert_eq!(pos_of(&h, "carry_light"), schematic);
    // Delete takes it off the panel and keeps it in the circuit.
    h.key_press(Key::Delete);
    h.run();
    assert!(!h.state().document().on_panel("carry_light"));
    pos_of(&h, "carry_light");

    h.key_press(Key::P);
    h.run();
    assert!(!h.state().showing_panel());
}

/// A key set in the properties holds a button down while the circuit runs,
/// and does nothing else then; the editor's shortcut is back once paused.
#[test]
fn a_key_works_a_button_on_the_front_panel() {
    let mut h = harness();
    let path = std::path::PathBuf::from(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/tutorial/counter_panel.ron"
    ));
    h.state_mut().open_path(&path);
    h.run();
    h.key_press(Key::P);
    h.run();
    let name = h
        .state()
        .document()
        .file()
        .parts
        .iter()
        .find(|(_, e)| matches!(e.kind, dls_format::PartKind::Button { .. }))
        .map(|(name, _)| name.clone())
        .unwrap();
    let net = h.state().document().part(&name).unwrap().pins["out"].clone();
    let placed = h.state().document().placed_in(&name, true).unwrap();
    let at =
        h.state().screen_pos(placed.pos + GridPos::new(placed.symbol.size.x / 2, placed.symbol.size.y / 2));
    click(&mut h, at);
    h.run();
    let panel = |h: &Harness<'_, EditorApp>| h.state().document().file().panel.clone().unwrap();
    // Escape leaves it without one.
    h.get_by_label("Set...").click();
    h.run_steps(3);
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert_eq!(panel(&h).parts[&name].key, None);
    // P shows the schematic, unless it is the key being set.
    h.get_by_label("Set...").click();
    h.run_steps(3);
    h.key_press(Key::P);
    h.run_steps(3);
    assert_eq!(panel(&h).parts[&name].key.as_deref(), Some("P"));
    assert!(h.state().showing_panel());
    h.get_by_label("Keys").click();
    h.run_steps(3);
    assert!(panel(&h).show_keys);

    let value = |h: &Harness<'_, EditorApp>| h.state().net_value(&net).and_then(|v| v.to_u64());
    let rest = value(&h).unwrap();
    h.key_press(Key::Space);
    h.run_steps(3);
    h.key_down(Key::P);
    h.run_steps(3);
    assert_eq!(value(&h), Some(1 - rest));
    assert!(h.state().showing_panel(), "the key does nothing else");
    h.key_up(Key::P);
    h.run_steps(3);
    assert_eq!(value(&h), Some(rest));
    h.key_press(Key::Space);
    h.run_steps(3);
    h.key_press(Key::P);
    h.run_steps(3);
    assert!(!h.state().showing_panel());
}

/// The switches of a row and the keys of a keypad get a key each, in turn
/// from the left or one by one, and are worked by them.
#[test]
fn keys_work_a_row_of_switches_and_a_keypad() {
    let folder = std::env::temp_dir().join(format!("dls-keys-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("keys.ron");
    let text = r#"Circuit(format_version: 5, name: "keys", nets: { "s": 4, "code": 4, "down": 1 }, parts: {
                "row": (kind: Input(width: 4), style: Toggle, pins: { "out": "s" }),
                "pad": (kind: Chip(name: "keypad", params: { "wiring": "encoded" }),
                    pins: { "code": "code", "pressed": "down" }),
            }, panel: (parts: {
                "row": (pos: (0, 0), label: ""),
                "pad": (pos: (0, 10)),
            }))"#;
    std::fs::write(&path, text).unwrap();
    let mut h = harness();
    h.state_mut().open_path(&path);
    std::fs::remove_dir_all(folder).unwrap();
    h.run();
    h.key_press(Key::P);
    h.run();
    let select = |h: &mut Harness<'_, EditorApp>, name: &str| {
        let (x0, y0, x1, y1) = h.state().document().panel_box(name).unwrap();
        let at = GridPos::new(((x0 + x1) / 2.0) as i32, ((y0 + y1) / 2.0) as i32);
        let at = h.state().screen_pos(at);
        click(h, at);
        h.run();
    };
    let keys = |h: &Harness<'_, EditorApp>, name: &str| {
        h.state().document().file().panel.as_ref().unwrap().parts[name].keys.clone()
    };
    select(&mut h, "row");
    h.get_by_label("All keys").click();
    h.run_steps(3);
    // The last has none left after it: P is the editor's again.
    for key in [Key::Q, Key::W, Key::E, Key::R, Key::P, Key::P] {
        h.key_press(key);
        h.run_steps(3);
    }
    assert!(h.state().showing_panel());
    let turned = [(3, "Q"), (2, "W"), (1, "E"), (0, "R")].map(|(bit, key)| (bit, key.to_string()));
    assert_eq!(keys(&h, "row"), turned.into());
    h.get_by_label("Key for Bit 1").click();
    h.run_steps(3);
    h.key_press(Key::T);
    h.run_steps(3);
    assert_eq!(keys(&h, "row")[&1], "T");

    select(&mut h, "pad");
    // Far enough down Properties to need scrolling to, in a window this size.
    h.get_by_label("Key for 5").scroll_to_me();
    h.run_steps(3);
    h.get_by_label("Key for 5").click();
    h.run_steps(3);
    h.key_press(Key::Num5);
    h.run_steps(3);
    // The fifth key, whose code is its place counted from 0.
    assert_eq!(keys(&h, "pad"), [(4, "5".to_string())].into());

    let nets = |h: &Harness<'_, EditorApp>| {
        ["s", "code", "down"].map(|net| h.state().net_value(net).and_then(|v| v.to_u64()))
    };
    h.key_press(Key::Space);
    h.run_steps(3);
    h.key_press(Key::Q);
    h.key_press(Key::T);
    h.run_steps(3);
    h.key_down(Key::Num5);
    h.run_steps(3);
    assert_eq!(nets(&h), [Some(0b1010), Some(4), Some(1)]);
    h.key_up(Key::Num5);
    h.run_steps(3);
    assert_eq!(nets(&h), [Some(0b1010), Some(4), Some(0)]);
}

/// A part's label on the panel sits under it, until it is put on
/// another side.
#[test]
fn a_panel_label_sits_on_the_side_it_is_put_on() {
    let mut h = harness();
    let path =
        std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/front_panel.ron"));
    h.state_mut().open_path(&path);
    h.run();
    h.key_press(Key::P);
    h.run();
    let side = |h: &Harness<'_, EditorApp>| {
        h.state().document().file().panel.as_ref().unwrap().parts["carry_light"].label_at
    };
    assert_eq!(side(&h), dls_format::LabelAt::Below, "where a label goes by default");
    let placed = h.state().document().placed_in("carry_light", true).unwrap();
    let at =
        h.state().screen_pos(placed.pos + GridPos::new(placed.symbol.size.x / 2, placed.symbol.size.y / 2));
    click(&mut h, at);
    h.run();
    h.get_by_label("Label at").click();
    h.run();
    h.get_by_label("Right").click();
    h.run();
    assert_eq!(side(&h), dls_format::LabelAt::Right);
    // And it is undone with the rest.
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(side(&h), dls_format::LabelAt::Below);
}

#[test]
fn a_click_throws_a_double_throw_switch() {
    let mut h = harness();
    let path =
        std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/switches_spdt.ron"));
    h.state_mut().open_path(&path);
    h.run();
    h.state_mut().run_for(dls_core::US).unwrap();
    h.run();
    let value = |h: &Harness<'_, EditorApp>, net| h.state().net_value(net).and_then(|v| v.to_u64());
    assert_eq!(value(&h, "picked"), Some(0));
    assert_eq!(value(&h, "pulled_out"), Some(1), "the pull-up reaches through the contact");
    assert_eq!((value(&h, "x"), value(&h, "y")), (Some(1), Some(0)));
    h.key_press(Key::I);
    h.run();
    for (x, y) in [(12, 2), (12, 12), (10, 35)] {
        let at = screen(&h, x, y);
        click(&mut h, at);
    }
    h.state_mut().run_for(dls_core::US).unwrap();
    h.run();
    assert_eq!(value(&h, "picked"), Some(1));
    assert_eq!(value(&h, "pulled_out"), Some(0), "grounded");
    assert_eq!((value(&h, "x"), value(&h, "y")), (Some(0), Some(1)), "reversed");
}

#[test]
fn a_chip_with_buses_drawn_as_its_package_is_wired_a_pin_per_bit() {
    let mut h = harness();
    place(&mut h, "LED", 40, 6);
    place(&mut h, "6522", 20, 20);
    let name: String = h.state().selection().next().expect("the 6522 is selected").to_string();
    h.get_by_label("Look").click();
    h.run();
    assert!(h.state().document().part(&name).unwrap().package);
    wire(&mut h, (&name, "pa0"), ("led1", "in"));
    h.state().document().file().build().expect("the packaged VIA builds");

    h.get_by_label("Look").click();
    h.run();
    let doc = h.state().document();
    assert!(!doc.part(&name).unwrap().package);
    assert!(doc.part(&name).unwrap().pins.is_empty(), "the block has no pa0");
}

#[test]
fn a_parameter_with_choices_is_a_drop_down() {
    let mut h = harness();
    place(&mut h, "7seg", 10, 10);
    let name = h.state().selection().next().unwrap().to_string();
    h.get_by_label("common").click();
    h.run();
    h.get_by_label("anode").click();
    h.run();
    let part = h.state().document().part(&name).unwrap().clone();
    let dls_format::PartKind::Chip { params, .. } = part.kind else { panic!("{:?}", part.kind) };
    assert_eq!(params.get("common").map(String::as_str), Some("anode"));
}

#[test]
fn a_styled_switch_takes_its_color_from_a_drop_down() {
    let mut h = harness();
    place(&mut h, "Switch", 10, 10);
    let name = h.state().selection().next().unwrap().to_string();
    h.get_by_label("Style").click();
    h.run();
    h.get_by_label("Toggle").click();
    h.run();
    h.get_by_label("Color").click();
    h.run();
    h.get_by_label("red").click();
    h.run();
    let part = h.state().document().part(&name).unwrap().clone();
    assert_eq!(part.style, Some(dls_format::SwitchStyle::Toggle));
    assert_eq!(part.color.as_deref(), Some("red"));
}

#[test]
fn a_double_throw_switch_offers_poles_but_no_width() {
    let mut h = harness();
    place(&mut h, "SPDT switch", 10, 10);
    h.get_by_label("Poles");
    assert!(h.query_by_label("Width").is_none());
}

#[test]
fn a_closed_part_window_opens_again_from_its_properties() {
    let mut h = harness();
    let path =
        std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/serial_echo.ron"));
    h.state_mut().open_path(&path);
    h.run();
    let hint = "Click the terminal to type to the circuit.";
    h.get_by_label(hint);
    h.get_by_label("Close window").click();
    h.run();
    assert!(h.query_by_label(hint).is_none());
    // Inside the part, not on its corner.
    let (x, y) = pos_of(&h, "port");
    let at = screen(&h, x + 1, y + 1);
    click(&mut h, at);
    assert_eq!(h.state().selection().collect::<Vec<_>>(), vec!["port"]);
    h.get_by_label("Show window").click();
    h.run();
    h.get_by_label(hint);
}

#[test]
fn an_led_takes_its_color_from_a_drop_down() {
    let mut h = harness();
    place(&mut h, "LED", 10, 10);
    let name = h.state().selection().next().unwrap().to_string();
    h.get_by_label("Color").click();
    h.run();
    h.get_by_label("blue").click();
    h.run();
    assert_eq!(h.state().document().part(&name).unwrap().color.as_deref(), Some("blue"));
}

#[test]
fn palette_groups_fold_away() {
    let mut h = harness();
    assert!(h.query_by_label("AND").is_some());
    h.get_by_label("Gates").click();
    h.run();
    assert!(h.query_by_label("AND").is_none());
    // A search shows the folded group's matches.
    h.get_by_label("Find a part (/)").click();
    h.run();
    h.event(Event::Text("and".into()));
    h.run();
    assert!(h.query_by_label("AND").is_some());
}

#[test]
fn a_part_name_moves_below_it() {
    let mut h = harness();
    place(&mut h, "AND", 10, 10);
    let name = h.state().selection().next().unwrap().to_string();
    h.get_by_label("Name label").click();
    h.run();
    h.get_by_label("Below").click();
    h.run();
    let part = h.state().document().part(&name).unwrap();
    assert_eq!(part.label, Some(dls_format::LabelPlace::Below));
}

/// A window that goes away without closing leaves its unsaved changes for
/// the next one; the circuit's file is written only on Save.
#[test]
fn unsaved_changes_are_recovered_after_a_crash() {
    let root = std::env::temp_dir().join(format!("dls-crash-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let (kept, mine) = (root.join("recovery"), root.join("mine.ron"));
    let copies = || {
        let files = kept.read_dir().into_iter().flatten().flatten().map(|f| f.path());
        files.filter(|p| p.extension().is_some_and(|e| e == "ron")).count()
    };
    let window = || {
        let mut h = harness();
        h.state_mut().keep_changes_in(kept.clone());
        h.run();
        h
    };

    let mut h = window();
    place(&mut h, "Switch", 4, 10);
    assert_eq!(copies(), 1);
    h.state_mut().save_to(&mine);
    h.run();
    assert_eq!(copies(), 0, "saved");
    let saved = std::fs::read_to_string(&mine).unwrap();
    place(&mut h, "LED", 14, 10);
    assert_eq!(copies(), 1);
    drop(h);

    let mut h = window();
    assert!(h.query_by_label_contains("Unsaved changes were found").is_some());
    h.get_by_label("Recover").click();
    h.run();
    assert_eq!(h.state().document().file().parts.len(), 2);
    assert!(h.state().document().is_dirty());
    assert_eq!(std::fs::read_to_string(&mine).unwrap(), saved);
    assert_eq!(copies(), 1, "until it is saved");
    drop(h);

    // Left for later, and then not wanted.
    let mut h = window();
    h.get_by_label("Ask again next time").click();
    h.run();
    assert!(h.query_by_label("Recover").is_none());
    drop(h);
    let mut h = window();
    h.get_by_label("Delete").click();
    h.run();
    assert!(h.query_by_label("Recover").is_none());
    assert_eq!(copies(), 0);
    drop(h);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn recent_circuits_are_opened_from_the_file_menu() {
    let root = std::env::temp_dir().join(format!("dls-recent-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let mut h = harness();
    let (one, two) = (root.join("one.ron"), root.join("two.ron"));
    for path in [&one, &two] {
        h.state_mut().save_to(path);
    }
    assert_eq!(h.state().recent(), [two.clone(), one.clone()]);
    let pick = |h: &mut Harness<'_, EditorApp>, name: &str| {
        for label in ["File", "Recent"] {
            h.get_by_label_contains(label).click();
            h.run();
        }
        h.get_by_label(name).click();
        h.run();
    };
    pick(&mut h, "one.ron");
    assert!(h.query_by_label_contains("Opened").is_some());
    assert_eq!(h.state().recent(), [one.clone(), two.clone()]);

    std::fs::remove_file(&two).unwrap();
    pick(&mut h, "two.ron");
    assert!(h.query_by_label_contains("is gone, and taken off the list").is_some());
    assert_eq!(h.state().recent(), [one]);
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn a_probe_and_a_waveform_pick_their_number_formats() {
    let mut h = harness();
    place(&mut h, "Probe", 10, 10);
    let pick = |h: &mut Harness<'_, EditorApp>, name: &str| {
        h.get_by_label("Number format").click();
        h.run();
        h.get_by_label(name).click();
        h.run();
    };
    pick(&mut h, "Signed decimal");
    let kind = h.state().document().part("probe1").unwrap().kind.clone();
    assert!(matches!(kind, PartKind::Probe { format: dls_format::NumberFormat::Signed, .. }), "{kind:?}");

    // In the Waveforms panel, for each net.
    let counter = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/counter.ron");
    h.state_mut().open_path(std::path::Path::new(counter));
    h.run();
    h.key_press(Key::W);
    h.run();
    for net in ["count", "clk"] {
        h.get_by_label("Net").focus();
        h.run();
        h.get_by_label("Net").type_text(net);
        h.run();
        h.key_press(Key::Enter);
        h.run();
    }
    let formats = |h: &Harness<'_, EditorApp>| {
        h.state().waves().tracks().iter().map(|t| (t.name.clone(), t.format)).collect::<Vec<_>>()
    };
    use dls_format::NumberFormat::{Auto, Decimal};
    assert_eq!(formats(&h), [("count".to_string(), Auto), ("clk".to_string(), Auto)]);
    // (A net of one bit has no choice.)
    assert!(h.query_by_label("Number format of clk").is_none());
    h.get_by_label("Number format of count").click();
    h.run();
    h.get_by_label("Decimal").click();
    h.run();
    assert_eq!(formats(&h)[0].1, Decimal);
}

#[test]
fn text_can_have_a_fixed_width() {
    let mut h = harness();
    place(&mut h, "Text", 10, 10);
    h.get_by_label("Fixed width").click();
    h.run();
    let shape = h.state().document().file().drawings[0].shape.clone();
    assert!(matches!(shape, dls_format::Shape::Text { fixed_width: true, .. }), "{shape:?}");
}

#[test]
fn a_splitter_picks_its_look_and_bit_order() {
    let mut h = harness();
    place(&mut h, "Bus tap", 10, 10);
    let name = h.state().selection().next().unwrap().to_string();
    assert_eq!(h.state().document().part(&name).unwrap().fan, Some(dls_format::FanStyle::Left));
    h.get_by_label("Look").click();
    h.run();
    h.get_by_label("Centered").click();
    h.run();
    h.get_by_label("Bit order").click();
    h.run();
    h.get_by_label("High bits first").click();
    h.run();
    let part = h.state().document().part(&name).unwrap();
    assert_eq!(part.fan, Some(dls_format::FanStyle::Centered));
    assert!(part.msb_first);
}

#[test]
fn a_bus_tap_is_mirrored_to_put_its_bus_on_the_right() {
    let mut h = harness();
    place(&mut h, "Bus tap", 10, 10);
    let name = h.state().selection().next().unwrap().to_string();
    let bus_x = |h: &Harness<'_, EditorApp>| {
        let placed = dls_gui::symbol::Placed::of(h.state().document().part(&name).unwrap());
        placed.pin_pos("bus").unwrap().x - placed.pos.x
    };
    let part = h.state().document().part(&name).unwrap();
    assert_eq!(part.kind, dls_format::PartKind::Tap { fields: vec![1, 1, 1, 1] });
    assert_eq!(bus_x(&h), 0, "the bus on the left");
    assert!(h.query_by_label("Direction").is_none(), "no direction to choose");
    h.get_by_label("Mirror").click();
    h.run();
    assert!(h.state().document().part(&name).unwrap().mirror);
    assert_eq!(bus_x(&h), 2, "the bus on the right");
}

#[test]
fn text_is_placed_typed_moved_and_undone() {
    use eframe::egui::accesskit::Role;
    let mut h = harness();
    place(&mut h, "Text", 5, 5);
    let drawings = |h: &Harness<'_, EditorApp>| h.state().document().drawings(false).to_vec();
    assert_eq!(drawings(&h).len(), 1);
    assert_eq!(drawings(&h)[0].pos, (5, 5), "its top-left where it was clicked");
    assert!(h.state().document().file().panel.is_none());

    h.get_by_role(Role::MultilineTextInput).focus();
    h.run();
    for _ in 0.."Text".len() {
        h.key_press(Key::Backspace);
    }
    h.event(Event::Text("ALU".into()));
    h.run();
    let text = |h: &Harness<'_, EditorApp>| match &drawings(h)[0].shape {
        dls_format::Shape::Text { text, .. } => text.clone(),
        other => panic!("not text: {other:?}"),
    };
    assert_eq!(text(&h), "ALU");

    let on_it = screen(&h, 6, 5);
    click(&mut h, on_it);
    h.key_press(Key::ArrowRight);
    h.run();
    assert_eq!(drawings(&h)[0].pos, (6, 5));
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(drawings(&h)[0].pos, (5, 5));
    assert_eq!(text(&h), "ALU");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(text(&h), "Text", "the typing is one step");
    h.key_press(Key::Delete);
    h.run();
    assert!(drawings(&h).is_empty());
}

#[test]
fn the_front_panel_gets_drawings_of_its_own() {
    let mut h = harness();
    h.key_press(Key::P);
    h.run();
    assert!(h.state().showing_panel());
    assert!(h.query_by_label("AND").is_none(), "parts come from the schematic");
    place(&mut h, "Rectangle", 4, 4);
    let doc = h.state().document();
    assert_eq!(doc.drawings(true).len(), 1);
    assert!(doc.drawings(false).is_empty());
    let r = screen(&h, 4, 6);
    let to = screen(&h, 10, 6);
    drag(&mut h, r, to);
    assert_eq!(h.state().document().drawings(true)[0].pos, (10, 4), "dragged by its side");
}

#[test]
fn a_net_is_renamed_from_its_wire() {
    let mut h = harness();
    place(&mut h, "Switch", 4, 4);
    place(&mut h, "LED", 20, 4);
    wire(&mut h, ("switch1", "out"), ("led1", "in"));
    let old = h.state().document().net_of(&PinRef::new("led1", "in")).unwrap().to_string();
    h.key_press(Key::W);
    h.run();
    h.state_mut().run_for(dls_core::US).unwrap();
    let on_it = h.state_mut().point_on_wire(&PinRef::new("led1", "in")).unwrap();
    let at = h.state().screen_pos(on_it);
    click(&mut h, at);
    h.get_by_label("Add selected").click();
    h.run();
    set_field(&mut h, "Net name", "light");
    let doc = h.state().document();
    assert_eq!(doc.net_of(&PinRef::new("switch1", "out")), Some("light"));
    assert!(!doc.file().nets.contains_key(&old));
    let tracks: Vec<&str> = h.state().waves().tracks().iter().map(|t| t.name.as_str()).collect();
    assert_eq!(tracks, ["light"], "its waveform follows it");
}

#[test]
fn help_opens_the_user_guide() {
    let mut h = harness();
    h.get_by_label("Help").click();
    h.run();
    h.get_by_label("User guide").click();
    // The frame that sees the click asks for the page.
    h.step();
    let opened = h.output().platform_output.commands.iter().find_map(|c| match c {
        eframe::egui::OutputCommand::OpenUrl(url) => Some(url.clone()),
        _ => None,
    });
    assert!(opened.is_some_and(|u| u.url.ends_with("docs/guide/README.md")));
}

/// With the Interact tool, a keypad's key is held down while the button
/// is, on the schematic and on the front panel.
#[test]
fn interact_tool_holds_a_keypad_key() {
    let mut h = harness();
    h.state_mut().open_text(
        "keypad.ron",
        r#"Circuit(
            format_version: 5,
            name: "keypad",
            nets: { "code": 4, "pressed": 1 },
            parts: {
                "pad": (kind: Chip(name: "keypad", params: { "wiring": "encoded" }),
                    pins: { "code": "code", "pressed": "pressed" }, pos: (10, 4)),
            },
            panel: (parts: { "pad": (pos: (4, 4)) }),
        )"#,
    );
    h.run();
    h.key_press(Key::I);
    h.run();
    let value = |h: &Harness<'_, EditorApp>, net: &str| h.state().net_value(net).and_then(|v| v.to_u64());
    let PartKind::Chip { params, .. } = h.state().document().part("pad").unwrap().kind.clone() else {
        unreachable!()
    };
    let size = dls_gui::symbol::symbol_of(h.state().document().part("pad").unwrap()).size;
    let (w, ht) = (size.x as f32, size.y as f32);
    let (x0, y0, _, _) = dls_gui::symbol::keypad_keys(&params, w, ht);
    let pitch = dls_gui::symbol::keypad_pitch(&params);
    for (x, y, panel) in [(10, 4, false), (4, 4, true)] {
        // The middle of the "5" key: the second row, the middle column;
        // on the panel, with the keys moved to the middle of the body.
        let shift = if panel {
            dls_gui::symbol::face_shift(
                &PartKind::Chip { name: "keypad".into(), params: params.clone() },
                w,
                ht,
            )
        } else {
            0.0
        };
        let (kx, ky) = (x as f32 + x0 + 1.5 * pitch + shift, y as f32 + y0 + 1.5 * pitch);
        let origin = h.state().screen_pos(GridPos::new(0, 0));
        let unit = h.state().screen_pos(GridPos::new(1, 0)).x - origin.x;
        let five = origin + eframe::egui::vec2(kx, ky) * unit;
        press(&mut h, five, true);
        h.run();
        assert_eq!((value(&h, "pressed"), value(&h, "code")), (Some(1), Some(4)), "held, at ({x}, {y})");
        press(&mut h, five, false);
        h.run();
        assert_eq!((value(&h, "pressed"), value(&h, "code")), (Some(0), Some(4)), "let go, at ({x}, {y})");
        h.key_press(Key::P);
        h.run();
    }
}

/// A RAM set to be kept starts with what it held when the circuit was
/// closed, until it is told to forget it.
#[test]
fn a_kept_memory_outlives_the_circuit() {
    let folder = std::env::temp_dir().join(format!("dls-kept-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("diary.ron");
    let circuit = r#"Circuit(format_version: 5, name: "diary",
        nets: { "clk": 1, "a": 1, "d": 8, "we": 1, "q": 8 },
        parts: {
            "clock": (kind: Clock(period: "2us"), pins: { "out": "clk" }, pos: (0, 0)),
            "a": (kind: Constant(width: 1, value: "0"), pins: { "out": "a" }, pos: (0, 6)),
            "d": (kind: Constant(width: 8, value: "0x5a"), pins: { "out": "d" }, pos: (0, 12)),
            "we": (kind: Input(initial: "1"), pins: { "out": "we" }, pos: (0, 18)),
            "ram": (kind: Ram(addr_width: 1, data_width: 8), pos: (12, 4),
                pins: { "clk": "clk", "addr": "a", "d": "d", "we": "we", "q": "q" }),
        })"#;
    std::fs::write(&path, circuit).unwrap();
    let mut h = harness();
    let q = |h: &Harness<'_, EditorApp>| h.state().net_value("q").and_then(|v| v.to_u64());
    h.state_mut().open_path(&path);
    h.run();
    let ram = screen(&h, 14, 6);
    click(&mut h, ram);
    assert_eq!(h.state().selection().collect::<Vec<_>>(), ["ram"]);
    assert!(h.query_by_label("Writing").is_none(), "only an EEPROM can be");
    h.get_by_label("When off").click();
    h.run();
    assert!(h.state().document().part("ram").unwrap().saved);
    assert_eq!(q(&h), None, "nothing was written yet");
    h.state_mut().run_for(5 * dls_core::US).unwrap();
    assert_eq!(q(&h), Some(0x5a));
    assert!(h.state_mut().save_to(&path));

    // Closed, as when the program ends, and opened again.
    drop(h);
    let save = folder.join("diary.ram.save.bin");
    assert_eq!(std::fs::read(&save).unwrap(), [0x5a, 0]);
    let mut h = harness();
    h.state_mut().open_path(&path);
    h.run();
    assert_eq!(q(&h), Some(0x5a), "at time 0, before anything is written");

    h.get_by_label("Simulation").click();
    h.run();
    h.get_by_label_contains("Forget kept memory").click();
    h.run();
    h.get_by_role_and_label(eframe::egui::accesskit::Role::Button, "ram").click();
    h.run();
    assert_eq!(q(&h), None);
    drop(h);
    assert!(!save.exists());
    assert_eq!(std::fs::read(folder.join("diary.ram.save.old.bin")).unwrap(), [0x5a, 0]);
    std::fs::remove_dir_all(folder).unwrap();
}

/// The status bar says that a memory could not be kept, until it is.
#[test]
fn a_save_error_goes_once_saving_works() {
    let folder = std::env::temp_dir().join(format!("dls-full-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("diary.ron");
    let circuit = r#"Circuit(format_version: 5, name: "diary",
        nets: { "clk": 1, "a": 1, "d": 8, "we": 1, "q": 8 },
        parts: {
            "clock": (kind: Clock(period: "2us"), pins: { "out": "clk" }),
            "a": (kind: Constant(width: 1, value: "0"), pins: { "out": "a" }),
            "d": (kind: Constant(width: 8, value: "0x5a"), pins: { "out": "d" }),
            "we": (kind: Input(initial: "1"), pins: { "out": "we" }),
            "ram": (kind: Ram(addr_width: 1, data_width: 8), saved: true,
                pins: { "clk": "clk", "addr": "a", "d": "d", "we": "we", "q": "q" }),
        })"#;
    std::fs::write(&path, circuit).unwrap();
    let mut h = harness();
    h.state_mut().open_path(&path);
    h.run();
    // It is written under another name first. A folder of that name is in
    // the way, so it can be read but not written.
    let save = folder.join("diary.ram.save.bin");
    let in_the_way = folder.join("diary.ram.save.bin.new");
    std::fs::create_dir(&in_the_way).unwrap();
    h.state_mut().run_for(5 * dls_core::US).unwrap();
    // Memories are kept every two seconds.
    let wait = std::time::Duration::from_millis(2100);
    std::thread::sleep(wait);
    h.run();
    assert!(h.query_by_label_contains("cannot write").is_some());

    std::fs::remove_dir(&in_the_way).unwrap();
    std::thread::sleep(wait);
    h.run();
    assert_eq!(std::fs::read(&save).unwrap(), [0x5a, 0]);
    assert!(h.query_by_label_contains("cannot write").is_none());
    assert!(h.query_by_label("Ready").is_some());
    drop(h);
    std::fs::remove_dir_all(folder).unwrap();
}

/// A cassette deck has a window with its buttons, and its tape in the
/// Simulation menu.
#[test]
fn a_cassette_deck_is_worked_from_its_window() {
    let path = std::env::temp_dir().join(format!("dls-deck-{}.ron", std::process::id()));
    let circuit = r#"Circuit(format_version: 5, name: "deck", nets: { "in": 1, "out": 1 }, parts: {
        "clock": (kind: Clock(period: "1ms"), pins: { "out": "in" }, pos: (0, 0)),
        "deck": (kind: Chip(name: "cassette"), pins: { "in": "in", "out": "out" }, pos: (12, 0)),
    })"#;
    std::fs::write(&path, circuit).unwrap();
    let mut h = harness();
    h.state_mut().open_path(&path);
    h.run();
    assert!(h.query_by_label("Insert tape…").is_some());
    h.get_by_label("Eject").click();
    h.run();
    assert!(h.query_by_label("Record").is_none(), "no tape");
    h.get_by_label("Insert blank tape").click();
    h.run();
    assert!(h.query_by_label_contains("Nothing is recorded yet").is_some());
    h.get_by_label("Record").click();
    h.run();
    h.state_mut().run_for(50 * dls_core::MS).unwrap();
    h.run();
    assert!(h.query_by_label("Recording").is_some());
    assert!(h.query_by_label("Save tape as…").is_some());
    h.get_by_label("Rewind").click();
    h.run();
    h.get_by_label("Play").click();
    h.run();
    let out = |h: &Harness<'_, EditorApp>| h.state().net_value("out").and_then(|v| v.to_u64());
    let mut changes = 0;
    for _ in 0..100 {
        let before = out(&h);
        h.state_mut().run_for(dls_core::MS / 10).unwrap();
        changes += u32::from(out(&h) != before);
    }
    assert!((19..=21).contains(&changes), "{changes} changes of 1 kHz in 10 ms");
    assert!(h.query_by_label("Save tape as…").is_some());

    // Taken out and put in again, it goes by the name of its file.
    h.get_by_label("Eject").click();
    h.run();
    assert!(h.query_by_label("Save tape as…").is_none(), "no tape");
    let save = path.with_extension("deck.save.wav");
    let file = save.file_name().unwrap().to_str().unwrap();
    h.get_by_label(&format!("Insert {file}")).click();
    h.run();
    assert!(h.query_by_label(&format!("What you record is kept in {file}, beside the circuit")).is_some());
    h.get_by_label("Simulation").click();
    h.run();
    assert!(h.query_by_label_contains(&format!("deck: {file}")).is_some());
    h.get_by_label("Simulation").click();
    h.run();

    // A blank tape leaves the recording in a file with a number.
    h.get_by_label("Insert blank tape").click();
    h.run();
    assert!(h.query_by_label_contains("Nothing is recorded yet").is_some());
    assert!(h.query_by_label("Insert blank tape").is_none(), "it is one");
    drop(h);
    assert!(!save.exists());
    std::fs::remove_file(path.with_extension("deck.1.save.wav")).unwrap();
    let _ = std::fs::remove_file(path);
}

/// On the front panel a cassette deck is worked by its keys, and has no
/// window until it is asked for.
#[test]
fn a_cassette_deck_is_worked_on_the_front_panel() {
    let path = std::env::temp_dir().join(format!("dls-panel-deck-{}.ron", std::process::id()));
    let circuit = r#"Circuit(format_version: 5, name: "deck", nets: { "in": 1, "out": 1 }, parts: {
        "clock": (kind: Clock(period: "1ms"), pins: { "out": "in" }, pos: (0, 0)),
        "deck": (kind: Chip(name: "cassette"), pins: { "in": "in", "out": "out" }, pos: (12, 0)),
    }, panel: (parts: { "deck": (pos: (0, 0)) }))"#;
    std::fs::write(&path, circuit).unwrap();
    let mut h = harness();
    h.state_mut().open_path(&path);
    h.state_mut().toggle_panel();
    h.state_mut().fit_on_next_frame();
    h.run();
    h.get_by_label("Interact").click();
    h.run();
    let press = |h: &mut Harness<'_, EditorApp>, key: dls_gui::deck::Key| {
        let i = dls_gui::deck::Key::ALL.iter().position(|&k| k == key).unwrap();
        let (x0, y0, x1, y1) = dls_gui::deck::Key::place(i);
        let corner = |x, y| h.state().screen_pos(dls_gui::symbol::GridPos::new(x, y));
        let (origin, unit) = (corner(0, 0), corner(1, 0).x - corner(0, 0).x);
        let (x, y) = ((x0 + x1) / 2.0 * unit, (y0 + y1) / 2.0 * unit);
        click(h, Pos2::new(origin.x + x, origin.y + y));
    };
    let face = |h: &Harness<'_, EditorApp>| match h.state().part_face("deck") {
        Some(dls_gui::canvas::Face::Deck { status, tape }) => (status, tape),
        other => panic!("{other:?}"),
    };
    use dls_gui::deck::Key as DeckKey;
    use dls_parts::io::cassette::Button;
    assert!(h.query_by_label("Insert tape…").is_none(), "no window");
    assert_eq!(face(&h).1, "blank tape");
    press(&mut h, DeckKey::Record);
    h.state_mut().run_for(50 * dls_core::MS).unwrap();
    assert!(face(&h).0.turns && face(&h).0.button == Button::Record);
    press(&mut h, DeckKey::Stop);
    press(&mut h, DeckKey::Rewind);
    h.state_mut().run_for(dls_core::MS).unwrap();
    assert_eq!((face(&h).0.button, face(&h).0.position), (Button::Stop, 0));
    press(&mut h, DeckKey::Play);
    h.state_mut().run_for(dls_core::MS).unwrap();
    assert_eq!(face(&h).0.button, Button::Play);
    press(&mut h, DeckKey::Eject);
    assert_eq!(face(&h).0.length, None, "the tape is out");
    let _ = std::fs::remove_file(path);
}

/// A ROM, an SD card and a floppy disk on the front panel are changed in the windows a
/// click on them opens. The circuit's file stays as it is.
#[test]
fn a_rom_a_card_and_a_disk_are_changed_on_the_front_panel() {
    use dls_format::ImageFile;
    let path = std::env::temp_dir().join(format!("dls-panel-sockets-{}.ron", std::process::id()));
    let circuit = r#"Circuit(format_version: 5, name: "sockets", nets: { "a": 1, "d": 8, "s": 1, "o": 1 }, parts: {
        "address": (kind: Constant(value: "1", width: 1), pins: { "out": "a" }, pos: (0, 0)),
        "rom": (kind: Rom(addr_width: 1, data_width: 8, contents: "11 22"), pins: { "addr": "a", "data": "d" }, pos: (8, 0)),
        "probe": (kind: Probe(width: 8), pins: { "in": "d" }, pos: (24, 0)),
        "card": (kind: Chip(name: "sd_card"), pins: {}, pos: (8, 12)),
        "drive": (kind: Chip(name: "FD-400"), pins: {}, pos: (8, 24)),
    }, panel: (parts: { "rom": (pos: (0, 0)), "card": (pos: (14, 0)), "drive": (pos: (28, 0)) }))"#;
    std::fs::write(&path, circuit).unwrap();
    let mut h = harness();
    h.state_mut().open_path(&path);
    h.state_mut().toggle_panel();
    h.state_mut().fit_on_next_frame();
    h.run();
    h.get_by_label("Interact").click();
    h.run();
    let holds = |h: &Harness<'_, EditorApp>, name: &str| match h.state().part_face(name) {
        Some(dls_gui::canvas::Face::Socket { holds }) => holds,
        other => panic!("{other:?}"),
    };
    let shown = |h: &Harness<'_, EditorApp>| h.state().part_value("probe").and_then(|v| v.to_u64());
    assert_eq!(holds(&h, "rom").as_deref(), Some("its own words"));
    assert_eq!(shown(&h), Some(0x22));
    assert!(h.query_by_label("Load image…").is_none(), "no window yet");

    let at = h.state().screen_pos(dls_gui::symbol::GridPos::new(6, 3));
    click(&mut h, at);
    h.run();
    h.get_by_label("Load image…");
    h.state_mut().insert_image("rom", ImageFile::new("other.bin", [0x33, 0x44]));
    h.run();
    assert_eq!((holds(&h, "rom").as_deref(), shown(&h)), (Some("other.bin"), Some(0x44)));
    // One that does not fit changes nothing.
    h.state_mut().insert_image("rom", ImageFile::new("big.bin", [0; 3]));
    h.run();
    assert_eq!((holds(&h, "rom").as_deref(), shown(&h)), (Some("other.bin"), Some(0x44)));
    h.get_by_label("Back to its own words").click();
    h.run();
    h.run();
    assert_eq!((holds(&h, "rom").as_deref(), shown(&h)), (Some("its own words"), Some(0x22)));
    assert_eq!(h.state().document().file().images.len(), 0);

    assert_eq!(holds(&h, "card").as_deref(), Some("empty card"));
    let at = h.state().screen_pos(dls_gui::symbol::GridPos::new(24, 6));
    click(&mut h, at);
    h.run();
    h.get_by_label("Insert card…");
    h.get_by_label("Eject").click();
    h.run();
    h.run();
    assert_eq!(holds(&h, "card"), None);
    h.state_mut().insert_image("card", ImageFile::new("games.img", [1; 512]));
    h.run();
    assert_eq!(holds(&h, "card").as_deref(), Some("games.img"));

    assert_eq!(holds(&h, "drive").as_deref(), Some("blank disk"));
    h.state_mut().insert_image("drive", ImageFile::new("cpm.dsk", [0x80; 137]));
    h.run();
    assert_eq!(holds(&h, "drive").as_deref(), Some("cpm.dsk"));
    let at = h.state().screen_pos(dls_gui::symbol::GridPos::new(38, 6));
    click(&mut h, at);
    h.run();
    h.get_by_label("Insert disk…");
    h.get_by_label("Insert blank disk").click();
    h.run();
    h.run();
    assert_eq!(holds(&h, "drive").as_deref(), Some("blank disk"));
    let _ = std::fs::remove_file(path);
}

/// A Logisim project: `main` uses `inner`, and a part that there is none
/// for here.
const PROJECT: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<project source="3.8.0" version="1.0">
  <lib desc="#Wiring" name="0"/><lib desc="#Gates" name="1"/>
  <main name="main"/>
  <circuit name="main">
    <comp lib="0" loc="(100,100)" name="Pin"><a name="label" val="a"/></comp>
    <comp loc="(200,100)" name="inner"/>
    <comp lib="0" loc="(300,300)" name="Transistor"><a name="width" val="8"/></comp>
  </circuit>
  <circuit name="inner">
    <comp lib="0" loc="(100,100)" name="Pin"><a name="label" val="x"/></comp>
    <wire from="(100,100)" to="(130,100)"/>
    <comp lib="1" loc="(160,100)" name="NOT Gate"/>
    <comp lib="0" loc="(160,100)" name="Pin"><a name="label" val="y"/><a name="output" val="true"/><a name="facing" val="west"/></comp>
  </circuit>
</project>"##;

fn button(h: &mut Harness<'_, EditorApp>, label: &str) {
    h.get_by_role_and_label(eframe::egui::accesskit::Role::Button, label).click();
    h.run();
}

#[test]
fn a_logisim_project_is_imported() {
    let dir = std::env::temp_dir().join(format!("dls-editor-import-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("cpu.circ");
    std::fs::write(&source, PROJECT).unwrap();

    let mut h = harness();
    h.get_by_label("File").click();
    h.run();
    h.get_by_label_contains("Import...");
    h.key_press(Key::Escape);
    h.run();

    // The window says what would come of it, and nothing is written yet.
    h.state_mut().open_path(&source);
    h.run();
    h.get_by_label_contains("1 problem");
    h.get_by_label_contains("Transistor");
    let out = dir.join("cpu");
    assert!(!out.exists());

    // Then it is written and opened, and the list stays.
    button(&mut h, "Import");
    assert_eq!(h.state().document().file().name, "main");
    assert!(!h.state().document().is_dirty());
    assert!(out.join("main.ron").exists() && out.join("inner.ron").exists());
    h.get_by_label_contains("Written: ");
    h.get_by_label_contains("Transistor");

    // Another time, what is there is not written over unasked.
    button(&mut h, "Close window");
    let middle = h.state().canvas_middle();
    place(&mut h, "AND", middle.x, middle.y);
    assert!(h.state().document().is_dirty());
    std::fs::write(out.join("inner.ron"), "mine").unwrap();
    h.state_mut().open_path(&source);
    h.run();
    let there = "files are there already: write over them";
    h.get_by_label_contains(there);
    button(&mut h, "Import");
    assert_eq!(std::fs::read_to_string(out.join("inner.ron")).unwrap(), "mine");
    // Nor is the circuit that is open and has changes.
    h.get_by_label_contains(there).click();
    h.run();
    button(&mut h, "Import");
    h.get_by_label_contains("is open and has changes");
    assert_eq!(std::fs::read_to_string(out.join("inner.ron")).unwrap(), "mine");

    // A file that cannot be read says so.
    std::fs::write(&source, "not a project").unwrap();
    h.state_mut().open_path(&source);
    h.run();
    h.get_by_label_contains("is not a circuit that can be read");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_whole_net_is_highlighted_across_its_tunnels() {
    let mut h = harness();
    place(&mut h, "Switch", 4, 4);
    place(&mut h, "Tunnel", 12, 4);
    place(&mut h, "Tunnel", 20, 14);
    place(&mut h, "LED", 30, 14);
    place(&mut h, "LED", 30, 20);
    let lit = |h: &Harness<'_, EditorApp>| h.state().highlighted_nets().len();
    wire(&mut h, ("switch1", "out"), ("tunnel1", "p"));
    wire(&mut h, ("tunnel2", "p"), ("led1", "in"));
    h.key_press(Key::Escape);
    h.run();
    assert_eq!(lit(&h), 0);

    // A click on a wire highlights the net on both sides of the tunnels.
    let on_it = h.state_mut().point_on_wire(&PinRef::new("tunnel1", "p")).unwrap();
    let at = h.state().screen_pos(on_it);
    click(&mut h, at);
    assert_eq!(lit(&h), 2);
    h.get_by_label("Tunnel bus");
    h.get_by_label("led1: in");
    // To the part at the other end, with the net still highlighted.
    h.get_by_label("switch1: out").click();
    h.run();
    assert_eq!(h.state().selection().collect::<Vec<_>>(), ["switch1"]);
    assert_eq!(lit(&h), 2);
    h.key_press(Key::Escape);
    h.run();
    assert_eq!(lit(&h), 0);

    // From the keyboard; and a part without wires has none.
    h.state_mut().select_only("led1");
    h.key_press(Key::N);
    h.run();
    assert_eq!(lit(&h), 2);
    h.state_mut().select_only("led2");
    h.key_press(Key::Escape);
    h.run();
    h.state_mut().select_only("led2");
    h.key_press(Key::N);
    h.run();
    assert_eq!(lit(&h), 0);

    // While the circuit runs, by a pin.
    h.key_press(Key::I);
    h.run();
    let (x, y) = pos_of(&h, "led1");
    let pin = screen(&h, x, y + 1);
    click(&mut h, pin);
    assert_eq!(lit(&h), 2);
    let empty = screen(&h, 24, 25);
    click(&mut h, empty);
    assert_eq!(lit(&h), 0);
}

#[test]
fn about_tells_the_version_and_copies_it() {
    let mut h = harness();
    h.get_by_label("Help").click();
    h.run();
    h.get_by_label("About").click();
    h.run();
    h.get_by_label(env!("CARGO_PKG_VERSION"));
    h.get_by_label("Commit");
    h.get_by_label("Copy").click();
    h.step();
    let text = h.output().platform_output.commands.iter().find_map(|c| match c {
        eframe::egui::OutputCommand::CopyText(text) => Some(text.clone()),
        _ => None,
    });
    let text = text.expect("copied");
    assert!(text.contains(concat!("Version: ", env!("CARGO_PKG_VERSION"))), "{text}");
    assert!(text.contains(std::env::consts::ARCH), "{text}");
}

#[test]
fn parts_nets_and_texts_are_found_by_name() {
    let examples = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples"));
    let mut h = harness();
    h.state_mut().open_path(&examples.join("sap1/sap1.ron"));
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::F);
    h.run();
    let enter = |h: &mut Harness<'_, EditorApp>, modifiers| {
        h.key_press_modifiers(modifiers, Key::Enter);
        h.run();
    };
    // The cursor is in the field already. The part of that very name comes
    // first.
    h.event(Event::Text("IR".into()));
    h.run();
    enter(&mut h, Modifiers::NONE);
    assert_eq!(h.state().selection().collect::<Vec<_>>(), ["ir"]);
    let (x, y) = pos_of(&h, "ir");
    let canvas = h.get_by_role(eframe::egui::accesskit::Role::Canvas).rect();
    assert!(canvas.contains(screen(&h, x, y)), "the view goes there");
    enter(&mut h, Modifiers::NONE);
    assert_ne!(h.state().selection().collect::<Vec<_>>(), ["ir"], "the next one");
    enter(&mut h, Modifiers::SHIFT);
    assert_eq!(h.state().selection().collect::<Vec<_>>(), ["ir"], "and back");

    // A tunnel's label finds the net it joins.
    let find = |h: &mut Harness<'_, EditorApp>, text: &str| {
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.event(Event::Text(text.into()));
        h.run();
    };
    find(&mut h, "bus");
    h.get_by_label_contains("BUS (").click();
    h.run();
    assert!(h.state().highlighted_nets().len() > 5);
    assert_eq!(h.state().selection().count(), 0);

    h.get_by_label("Name").click();
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::F);
    h.run();
    find(&mut h, "no such thing");
    h.get_by_label("Nothing has that name.");
}

#[test]
fn a_subcircuit_is_looked_into_while_it_runs() {
    let examples = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples"));
    let inside = |h: &Harness<'_, EditorApp>| h.state().inside().map(str::to_string).collect::<Vec<_>>();
    // Small steps, for the double click.
    let mut h = harness_stepping(0.01);
    h.state_mut().open_path(&examples.join("tutorial/full_adder.ron"));
    h.run();
    let doc = h.state().document();
    let parts = doc.file().parts.iter();
    let name = parts.clone().find(|(_, e)| matches!(e.kind, PartKind::Subcircuit { .. })).unwrap().0.clone();
    let count = parts.count();
    h.state_mut().run_for(dls_core::US).unwrap();
    assert_eq!(name, "half1");
    h.state_mut().select_only("a");
    h.key_press(Key::T);
    h.run();

    let (x0, y0) = pos_of(&h, &name);
    let at = screen(&h, x0 + 2, y0 + 1);
    for _ in 0..2 {
        press(&mut h, at, true);
        press(&mut h, at, false);
    }
    h.run();
    assert_eq!(inside(&h), [name.as_str()]);
    h.get_by_label("Back outside");

    // Its parts have the values of this instance, whose a is 1 now.
    for (part, shows) in [("a", "Shows 1"), ("b", "Shows 0"), ("sum", "Shows 1"), ("carry", "Shows 0")] {
        h.state_mut().select_only(part);
        h.run();
        h.get_by_label(shows);
    }

    // They are found.
    h.key_press_modifiers(Modifiers::COMMAND, Key::F);
    h.run();
    h.event(Event::Text("XOR gate".into()));
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(h.state().selection().count(), 1);
    h.get_by_label_contains("Type: XOR gate");
    h.key_press_modifiers(Modifiers::NONE, Key::Escape);
    h.run();

    // Nothing in it can be changed.
    let revision = h.state().document().revision();
    for key in [Key::Delete, Key::R, Key::ArrowRight, Key::T] {
        h.key_press(key);
        h.run();
    }
    assert_eq!(h.state().document().revision(), revision);
    assert_eq!(h.state().document().file().parts.len(), count);

    // Out again, where the subcircuit is selected, and in by the keyboard.
    h.key_press(Key::Backspace);
    h.run();
    assert!(inside(&h).is_empty());
    assert_eq!(h.state().selection().collect::<Vec<_>>(), [name.as_str()]);
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(inside(&h), [name.as_str()]);
    h.get_by_label("full_adder").click();
    h.run();
    assert!(inside(&h).is_empty());

    // Also while the circuit runs, when it cannot be edited.
    h.key_press(Key::Space);
    h.step();
    h.get_by_label("Look inside").click();
    h.step();
    h.step();
    assert_eq!(inside(&h), [name.as_str()]);
}

#[test]
fn a_net_gets_a_color_that_stays_with_it() {
    let mut h = harness();
    place(&mut h, "Switch", 4, 4);
    place(&mut h, "LED", 20, 4);
    wire(&mut h, ("switch1", "out"), ("led1", "in"));
    let on_it = h.state_mut().point_on_wire(&PinRef::new("led1", "in")).unwrap();
    let at = h.state().screen_pos(on_it);
    click(&mut h, at);
    h.get_by_label("Wire color").click();
    h.run();
    h.get_by_label("orange").click();
    h.run();
    let colors = |h: &Harness<'_, EditorApp>| h.state().document().file().wire_colors.clone();
    assert_eq!(colors(&h).values().collect::<Vec<_>>(), ["orange"]);

    // It follows a new name, is in the file, and goes with an undo.
    set_field(&mut h, "Net name", "light");
    assert_eq!(colors(&h).get("light").map(String::as_str), Some("orange"));
    let text = h.state().document().file().to_ron();
    let read = dls_format::CircuitFile::from_ron(&text).unwrap();
    assert_eq!(read.wire_colors, colors(&h));

    // A copy of both parts has it too.
    h.key_press(Key::Escape);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run();
    h.event(Event::Copy);
    h.run();
    h.event(Event::Paste(String::new()));
    h.run();
    assert_eq!(colors(&h).len(), 2);
    for _ in 0..3 {
        h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        h.run();
    }
    assert!(colors(&h).is_empty());
}

/// A memory's window opens with a double click, goes to an address and marks
/// it, and shows what the circuit writes as it runs.
#[test]
fn a_memory_is_looked_into_while_the_circuit_runs() {
    let mut h = harness_stepping(0.05);
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/micro6502/micro6502.ron");
    h.state_mut().open_path(std::path::Path::new(path));
    h.run_steps(3);
    // The circuit's screen is in front of it.
    h.get_by_label("Close window").click();
    h.run_steps(3);
    let rom = h.state().document().part("rom").unwrap().pos.unwrap();
    let at = screen(&h, rom.0 + 4, rom.1 + 3);
    for _ in 0..2 {
        press(&mut h, at, true);
        press(&mut h, at, false);
    }
    h.run_steps(3);
    h.get_by_label("Memory: rom");
    h.get_by_label_contains("8192 bytes");
    assert!(h.query_by_label_contains("1FF0 ").is_none(), "the list starts at its start");

    // The reset vector, in the last row; then an address there is not.
    let go = h.get_by_role_and_label(eframe::egui::accesskit::Role::TextInput, "Go to");
    go.focus();
    h.run_steps(2);
    h.event(Event::Text("1ffc".into()));
    h.run_steps(3);
    let rom =
        std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/micro6502/rom.bin")).unwrap();
    let last: Vec<String> = rom[0x1ff8..0x2000].iter().map(|b| format!("{b:02X}")).collect();
    h.get_by_label_contains("1FF0 ");
    h.get_by_label_contains(&last.join(" "));
    h.event(Event::Text("0".into()));
    h.run_steps(3);
    h.get_by_label("The last address is 1FFF");

    // The RAM starts unknown, and is known where the program wrote.
    h.get_by_label("Close window").click();
    h.run_steps(3);
    h.get_by_label("View").click();
    h.run_steps(3);
    h.get_by_label("Memories").click();
    h.run_steps(3);
    h.get_by_label("ram").click();
    h.run_steps(3);
    let row =
        |h: &Harness<'_, EditorApp>| h.query_by_label_contains("0000  XX XX XX XX XX XX XX XX  XX").is_some();
    assert!(row(&h), "nothing is written yet");
    h.state_mut().run_for(20 * dls_core::MS).unwrap();
    h.run_steps(3);
    assert!(!row(&h), "the program uses its zero page");
}

/// Parts selected become a subcircuit in a file of its own, and undo puts
/// them back.
#[test]
fn selected_parts_become_a_subcircuit() {
    let folder = std::env::temp_dir().join(format!("dls-make-sub-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("full.ron");
    std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/full_adder.ron"), &path).unwrap();
    let mut h = harness_stepping(0.05);
    h.state_mut().open_path(&path);
    h.run();
    let before = h.state().document().file().clone();
    let gates: Vec<String> = before
        .parts
        .iter()
        .filter(|(_, e)| matches!(e.kind, PartKind::Xor { .. } | PartKind::And { .. } | PartKind::Or { .. }))
        .map(|(n, _)| n.clone())
        .collect();
    assert!(gates.len() > 3);

    let make = |h: &mut Harness<'_, EditorApp>, name: &str| {
        h.state_mut().select_these(gates.iter().cloned());
        h.run();
        h.get_by_label("Make subcircuit...").click();
        h.run_steps(3);
        h.event(Event::Text(name.into()));
        h.run_steps(3);
        h.get_by_label(&format!("{} parts go to {name}.ron, beside this circuit.", gates.len()));
        h.get_by_label("Make subcircuit").click();
        h.run_steps(3);
    };
    make(&mut h, "adder");
    let after = h.state().document().file().clone();
    assert_eq!(after.parts.len(), before.parts.len() - gates.len() + 1);
    let PartKind::Subcircuit { ports, .. } = &after.parts["adder1"].kind else { panic!() };
    assert_eq!(ports.len(), 5);
    let inner = dls_format::CircuitFile::load(folder.join("adder.ron")).unwrap();
    assert_eq!(inner.parts.len(), gates.len() + 5);
    assert_eq!(h.state().selection().collect::<Vec<_>>(), ["adder1"]);

    // It runs, and one undo puts everything back.
    h.state_mut().run_for(dls_core::US).unwrap();
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(h.state().document().file().parts, before.parts);

    // The file stays, and is not written over.
    make(&mut h, "adder");
    h.get_by_label_contains("already: pick another name");
    assert_eq!(h.state().document().file().parts, before.parts);
    std::fs::remove_dir_all(&folder).unwrap();
}

/// Without a folder of its own, a circuit has no place for the new file.
#[test]
fn a_subcircuit_needs_a_saved_circuit() {
    let mut h = harness_stepping(0.05);
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/full_adder.ron");
    h.state_mut().open_text("full.ron", &std::fs::read_to_string(path).unwrap());
    h.run();
    let all: Vec<String> = h.state().document().file().parts.keys().cloned().collect();
    h.state_mut().select_these(all);
    h.run();
    h.get_by_label("Make subcircuit...").click();
    h.run_steps(3);
    h.get_by_label_contains("Save the circuit first");
}

/// The truth table marks the row the circuit is at, and is kept as a test;
/// that of a selection has its ports for inputs.
#[test]
fn a_truth_table_of_the_circuit_or_some_of_it() {
    let mut h = harness_stepping(0.05);
    h.state_mut().open_path(std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/full_adder.ron"
    )));
    h.run();
    let tests = h.state().document().file().tests.len();
    let menu = |h: &mut Harness<'_, EditorApp>, item: &str| {
        h.get_by_label("Simulation").click();
        h.run_steps(3);
        h.get_by_label(item).click();
        h.run_steps(3);
    };
    menu(&mut h, "Truth table...");
    h.get_by_label("a  b  cin  |  cout  sum");
    h.get_by_label("1  1    0  |     1    0");
    h.get_by_label("Keep as a test").click();
    h.run_steps(3);
    let file = h.state().document().file().clone();
    assert_eq!(file.tests.len(), tests + 1);
    assert!(file.run_test(&file.tests[tests]).passed());

    h.state_mut().select_these(["x1".to_string(), "a1".to_string()]);
    menu(&mut h, "Truth table of the selection...");
    h.get_by_label("Truth table of the selection");
    h.get_by_label_contains("4 rows");

    h.state_mut().select_these(["o1".to_string()]);
    menu(&mut h, "Truth table of the selection...");
    h.get_by_label_contains("4 rows");
    // A switch alone.
    h.state_mut().select_these(["a".to_string()]);
    menu(&mut h, "Truth table of the selection...");
    h.get_by_label("No truth table: nothing comes out of the selected parts.");
}

/// Step clock runs as many cycles as are set, of the clock that is chosen.
#[test]
fn step_clock_runs_cycles_of_a_chosen_clock() {
    let mut h = harness_stepping(0.05);
    let text = r#"Circuit(format_version: 5, name: "t", nets: { "fast": 1, "slow": 1, "half": 1, "inv": 1, "f": 16, "s": 8 }, parts: {
        "c1": (kind: Clock(period: "1us"), pins: { "out": "fast" }),
        "c2": (kind: Clock(period: "10us"), pins: { "out": "slow" }),
        "n1": (kind: Counter(width: 16, initial: "0"), pins: { "clk": "fast", "q": "f" }),
        "n2": (kind: Counter(width: 8, initial: "0"), pins: { "clk": "slow", "q": "s" }),
        "t": (kind: TFlipFlop(initial: "0"), pins: { "t": "one", "clk": "fast", "q": "half" }),
        "v": (kind: Vcc, pins: { "out": "one" }),
        "i": (kind: Led, pins: { "in": "half" }) })"#
        .replace(r#""inv": 1"#, r#""one": 1"#);
    h.state_mut().open_text("t.ron", &text);
    h.run();
    let at = |h: &Harness<'_, EditorApp>, net: &str| h.state().net_value(net).unwrap().to_u64().unwrap();
    let set = |h: &mut Harness<'_, EditorApp>, net: &str, cycles: u64| {
        h.state_mut().set_step_clock(net, cycles);
        h.key_press(Key::Comma);
        h.step();
        // A long run takes more frames the busier the computer is.
        let start = std::time::Instant::now();
        while h.query_by_label("Pause").is_some() {
            assert!(start.elapsed().as_secs() < 30, "the cycles did not end");
            h.step();
        }
        h.run();
    };
    set(&mut h, "fast", 7);
    assert_eq!(at(&h, "f"), 7);
    h.get_by_label_contains("Ran 7 clock cycles");
    set(&mut h, "slow", 2);
    // It rose at 5 us already, so this is to 25 us.
    assert_eq!((at(&h, "s"), at(&h, "f")), (3, 25));
    // A net that is no clock part's, over more than a frame.
    let before = at(&h, "f");
    set(&mut h, "half", 20_000);
    let after = at(&h, "f");
    assert!((39_999..=40_000).contains(&((after + 65536 - before) % 65536)), "{before} {after}");
    set(&mut h, "nothing", 1);
    h.get_by_label_contains("No net is named");
    set(&mut h, "f", 1);
    h.get_by_label_contains("is a bus");

    // The menu beside it.
    h.get_by_label("Cycles and clock").click();
    h.run_steps(3);
    h.get_by_label("slow").click();
    h.run_steps(3);
    let s = at(&h, "s");
    h.get_by_label("Step now").click();
    h.run();
    assert_eq!(at(&h, "s"), (s + 1) % 256);
}

/// A long run of cycles can be paused, and a circuit without a clock says
/// so.
#[test]
fn a_long_run_of_cycles_can_be_paused() {
    let mut h = harness_stepping(0.05);
    h.state_mut()
        .open_path(std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/counter.ron")));
    h.run();
    h.state_mut().set_step_clock("", 1_000_000_000);
    h.key_press(Key::Comma);
    h.run_steps(5);
    h.get_by_label("Pause");
    // Not while it goes.
    h.key_press(Key::Comma);
    h.run_steps(2);
    h.get_by_label("Pause").click();
    h.run();
    h.get_by_label("Run");
    let time = h.state().time();
    h.run_steps(3);
    assert!(time > 0 && h.state().time() == time);
    // One cycle from there is one cycle.
    h.state_mut().set_step_clock("", 1);
    h.key_press(Key::Comma);
    h.run();
    h.get_by_label("Run");
    assert!(h.state().time() > time);

    h.state_mut().open_text(
        "t.ron",
        r#"Circuit(format_version: 5, name: "t", nets: { "a": 1 }, parts: {
        "v": (kind: Vcc, pins: { "out": "a" }) })"#,
    );
    h.run();
    h.key_press(Key::Comma);
    h.run();
    h.get_by_label_contains("No clock edge to step to");
}

/// A circuit of three LEDs of one size, at these places.
fn three_leds(h: &mut Harness<'_, EditorApp>, at: [(i32, i32); 3]) {
    let parts: String = (at.iter().enumerate())
        .map(|(i, p)| format!(r#""l{i}": (kind: Led, pos: ({}, {}), pins: {{}}),"#, p.0, p.1))
        .collect();
    let drawings = r#"drawings: [(pos: (-10, -10), shape: Rect(size: (60, 60)))]"#;
    h.state_mut().open_text(
        "t.ron",
        &format!(r#"Circuit(format_version: 5, name: "t", nets: {{}}, parts: {{ {parts} }}, {drawings})"#),
    );
    h.run();
}

fn places(h: &Harness<'_, EditorApp>) -> Vec<(i32, i32)> {
    h.state().document().file().parts.values().map(|e| e.pos.unwrap()).collect()
}

#[test]
fn a_box_dragged_to_the_left_takes_what_it_touches() {
    let mut h = harness();
    three_leds(&mut h, [(4, 4), (14, 4), (14, 14)]);
    // Around the first, over the edge of the second.
    let (a, b) = (screen(&h, 2, 1), screen(&h, 15, 10));
    drag(&mut h, a, b);
    assert_eq!(h.state().selection().collect::<Vec<_>>(), ["l0"]);
    let (a, b) = (screen(&h, 15, 10), screen(&h, 2, 1));
    drag(&mut h, a, b);
    assert_eq!(h.state().selection().collect::<Vec<_>>(), ["l0", "l1"]);
    // Not the frame it was drawn within.
    h.key_press(Key::ArrowDown);
    h.run();
    assert_eq!(places(&h), [(4, 5), (14, 5), (14, 14)]);
    assert_eq!(h.state().document().drawings(false)[0].pos, (-10, -10));
}

#[test]
fn selected_parts_are_lined_up_and_spaced() {
    let mut h = harness();
    three_leds(&mut h, [(4, 4), (7, 6), (24, 9)]);
    h.state_mut().select_these(["l0", "l1", "l2"].map(String::from));
    h.run();
    // From Properties; the Edit menu has the same.
    h.get_by_label_contains("Align and space").click();
    h.run();
    h.get_by_label("Align top").click();
    h.run();
    assert_eq!(places(&h), [(4, 4), (7, 4), (24, 4)]);
    h.key_press(Key::Escape);
    h.run();
    h.state_mut().select_these(["l0", "l1", "l2"].map(String::from));
    h.run();
    h.get_by_label_contains("Align and space").click();
    h.run();
    h.get_by_label("Space evenly across").click();
    h.run();
    assert_eq!(places(&h), [(4, 4), (14, 4), (24, 4)]);
    // Each is one change.
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(places(&h), [(4, 4), (7, 6), (24, 9)]);
}

#[test]
fn tunnels_are_renamed_together() {
    let mut h = harness();
    let text = r#"Circuit(format_version: 5, name: "t", nets: { "a": 1, "b": 1, "c": 1 }, parts: {
        "sw": (kind: Input(width: 1), pos: (2, 2), pins: { "out": "a" }),
        "t1": (kind: Tunnel(label: "x"), pos: (10, 2), pins: { "p": "a" }),
        "t2": (kind: Tunnel(label: "x"), pos: (10, 8), pins: { "p": "b" }),
        "t3": (kind: Tunnel(label: "z"), pos: (10, 14), pins: { "p": "c" }) })"#;
    h.state_mut().open_text("t.ron", text);
    h.run();
    let label = |h: &mut Harness<'_, EditorApp>, text: &str| {
        h.get_by_label("Label").click();
        h.run();
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.run();
        h.get_by_label("Label").type_text(text);
        h.run();
        h.key_press(Key::Enter);
        h.run();
    };
    h.state_mut().select_only("t1");
    h.run();
    h.get_by_label("Rename all 2").click();
    h.run();
    label(&mut h, "y");
    h.get_by_label_contains("Renamed all 2 tunnels x to y");
    let doc = h.state().document();
    assert_eq!((doc.tunnels("x"), doc.tunnels("y")), (0, 2));
    // Onto a label in use, which connects them.
    label(&mut h, "z");
    h.get_by_label_contains("now connected to the 1 named z before");
    assert_eq!(h.state().document().tunnels("z"), 3);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(h.state().document().tunnels("y"), 2);
    // Just the one.
    h.get_by_label("Rename all 2").click();
    h.run();
    label(&mut h, "q");
    h.get_by_label_contains("1 still named y");
    assert_eq!(h.state().document().tunnels("y"), 1);
}
