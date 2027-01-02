//! Renders the editor offscreen to PNG files for visual review.
//!
//! Needs a GPU (or a software Vulkan/GL driver), so it is ignored by
//! default. Run with:
//!
//!     DLS_SCREENSHOT_DIR=/some/dir cargo test -p dls-gui --test screenshots -- --ignored

use std::path::PathBuf;

use dls_gui::app::EditorApp;
use eframe::egui::{
    Event, Key, Modifiers, MouseWheelSource, MouseWheelUnit, PointerButton, Pos2, TouchPhase, vec2,
};
use egui_kittest::Harness;

/// The name of an example's pictures: its path without `.ron`, folders
/// joined with `_`, but just the folder for a machine named after its
/// folder (`sap1/sap1.ron` is `sap1`).
fn shot_name(example: &str) -> String {
    let path = example.trim_end_matches(".ron");
    match path.rsplit_once('/') {
        Some((dir, file)) if dir.rsplit('/').next() == Some(file) => dir.replace('/', "_"),
        _ => path.replace('/', "_"),
    }
}

/// An example's path as the pictures' status bars show it. The test runs in
/// the repository's folder.
fn example(name: &str) -> PathBuf {
    PathBuf::from("examples").join(name)
}

/// Clicks at `at`.
fn click(h: &mut Harness<'_, EditorApp>, at: Pos2) {
    h.event(Event::PointerMoved(at));
    for pressed in [true, false] {
        h.event(Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        h.step();
    }
}

/// Moves to `at`, and presses the button there or lets it go.
fn press(h: &mut Harness<'_, EditorApp>, at: Pos2, pressed: bool) {
    h.event(Event::PointerMoved(at));
    h.step();
    h.event(Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    });
    h.step();
}

/// Types `text` in the screen window, running the circuit for `each` after
/// every character.
fn type_on_screen(h: &mut Harness<'_, EditorApp>, text: &str, each: u64) {
    use egui_kittest::kittest::Queryable;
    // The picture is above its hint; a click on it takes the typing.
    let hint = h.get_by_label("Click the picture to type on the circuit's keyboard.").rect();
    click(h, hint.left_top() + vec2(40.0, -40.0));
    h.run();
    for c in text.chars() {
        match c {
            '\n' => h.key_press(Key::Enter),
            c => h.event(Event::Text(c.to_string())),
        }
        h.run();
        h.state_mut().run_for(each).unwrap();
    }
    // The pointer out of the picture.
    h.event(Event::PointerGone);
}

fn shoot(name: &str, mut app: EditorApp, setup: impl FnOnce(&mut Harness<'_, EditorApp>)) {
    let mut harness = Harness::builder().with_size([1100.0, 700.0]).wgpu().build_ui_state(
        |ui, app: &mut EditorApp| app.frame(ui),
        {
            app.fit_on_next_frame();
            app
        },
    );
    harness.run();
    setup(&mut harness);
    harness.run();
    let image = harness.render().expect("render");
    let dir = std::env::var_os("DLS_SCREENSHOT_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let path = dir.join(format!("{name}.png"));
    image.save(&path).expect("save png");
    eprintln!("wrote {}", path.display());
}

#[test]
#[ignore = "needs a GPU; run explicitly for visual review"]
fn screenshots() {
    std::env::set_current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).unwrap();
    for ex in [
        "counter.ron",
        "two_clocks.ron",
        "tristate_bus.ron",
        "half_adder.ron",
        "ripple_counter.ron",
        "alu.ron",
        "adder4.ron",
        "tunnel_bus.ron",
        "drawn_wires.ron",
        "sap1/sap1.ron",
        "tutorial/half_adder.ron",
        "tutorial/full_adder.ron",
    ] {
        let mut app = EditorApp::for_tests();
        app.open_path(&example(ex));
        shoot(&shot_name(ex), app, |_| {});
    }
    // The EPROMINT replica, after its program has drawn on the display.
    let mut app = EditorApp::for_tests();
    app.open_path(&example("eprommint/eprommint.ron"));
    app.run_for(700 * dls_core::MS).unwrap();
    shoot("eprommint", app, |h| {
        use egui_kittest::kittest::Queryable;
        h.get_by_label("Front panel").click();
        h.run();
        h.state_mut().fit_on_next_frame();
    });

    // A front panel, with its title (a text drawing).
    let mut app = EditorApp::for_tests();
    app.open_path(&example("front_panel.ron"));
    shoot("front_panel", app, |h| {
        use egui_kittest::kittest::Queryable;
        h.get_by_label("Front panel").click();
        h.run();
        h.state_mut().fit_on_next_frame();
    });
    // The front panel's title picked, with its properties.
    let mut app = EditorApp::for_tests();
    app.open_path(&example("front_panel.ron"));
    shoot("front_panel_title_selected", app, |h| {
        use egui_kittest::kittest::Queryable;
        h.get_by_label("Front panel").click();
        h.run();
        h.state_mut().fit_on_next_frame();
        h.run();
        let at = h.state().screen_pos(dls_gui::symbol::GridPos::new(6, 1));
        h.event(eframe::egui::Event::PointerMoved(at));
        for pressed in [true, false] {
            h.event(eframe::egui::Event::PointerButton {
                pos: at,
                button: eframe::egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            });
            h.step();
        }
        h.run();
    });
    // Tutorial 2's counter, stepped, with its waveforms.
    let mut app = EditorApp::for_tests();
    app.open_path(&example("tutorial/counter.ron"));
    shoot("tutorial_counter", app, |h| {
        use eframe::egui::Key;
        use egui_kittest::kittest::Queryable;
        h.key_press(Key::W);
        h.run();
        for net in ["count", "clk"] {
            h.get_by_label("Net").click();
            h.run();
            h.get_by_label("Net").type_text(net);
            h.key_press(Key::Enter);
            h.run();
        }
        for _ in 0..6 {
            h.key_press(Key::Comma);
            h.run();
        }
        h.state_mut().fit_on_next_frame();
    });
    // Tutorial 4's front panel, counting.
    let mut app = EditorApp::for_tests();
    app.open_path(&example("tutorial/counter_panel.ron"));
    shoot("tutorial_counter_panel", app, |h| {
        use egui_kittest::kittest::Queryable;
        h.get_by_label("Front panel").click();
        h.run();
        h.state_mut().run_for(5500 * dls_core::MS).unwrap();
        h.state_mut().fit_on_next_frame();
    });
    // Heaviest lines and labels.
    let mut app = EditorApp::for_tests();
    app.open_path(&example("half_adder.ron"));
    shoot("heaviest", app, |h| {
        use egui_kittest::kittest::Queryable;
        h.get_by_label("View").click();
        h.run();
        h.get_by_label("Heaviest").click();
        h.run();
        h.key_press(eframe::egui::Key::Escape);
    });
    // A wire drawn by hand, selected: its corners to drag, its properties.
    let mut app = EditorApp::for_tests();
    app.open_path(&example("drawn_wires.ron"));
    shoot("drawn_wire_selected", app, |h| {
        let at = h.state().screen_pos(dls_gui::symbol::GridPos::new(7, 7)) + eframe::egui::vec2(5.0, 5.0);
        h.event(eframe::egui::Event::PointerMoved(at));
        for pressed in [true, false] {
            h.event(eframe::egui::Event::PointerButton {
                pos: at,
                button: eframe::egui::PointerButton::Primary,
                pressed,
                modifiers: eframe::egui::Modifiers::NONE,
            });
            h.step();
        }
    });
    // Exported pictures, in print colors: large print PNG and PDF.
    let dir = std::env::var_os("DLS_SCREENSHOT_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    for ex in ["drawn_wires.ron", "sap1/sap1.ron"] {
        let mut app = EditorApp::for_tests();
        app.open_path(&example(ex));
        let (name, svg) = app.picture().expect("picture");
        let base = shot_name(ex);
        let svg = String::from_utf8(svg).unwrap();
        std::fs::write(dir.join(format!("{base}_export.svg")), &svg).unwrap();
        std::fs::write(dir.join(format!("{base}_export.png")), dls_gui::export::png(&svg).unwrap()).unwrap();
        std::fs::write(dir.join(format!("{base}_export.pdf")), dls_gui::export::pdf(&svg).unwrap()).unwrap();
        eprintln!("exported {name} as SVG, PNG and PDF");
    }
    // The Tests window with a failing test open.
    let mut app = EditorApp::for_tests();
    app.open_path(&example("ripple_counter.ron"));
    shoot("tests_window", app, |h| {
        use egui_kittest::kittest::Queryable;
        h.key_press_modifiers(eframe::egui::Modifiers::COMMAND, eframe::egui::Key::T);
        h.run();
        h.get_by_label("Record truth table").click();
        h.run();
        h.get_by_label("New script").click();
        h.run();
        h.get_by_label("Run all").click();
        h.run();
        h.get_by_label("PASS  counts to 8").click();
        h.run();
    });
    // A breakpoint that stopped the 8-bit computer.
    let mut app = EditorApp::for_tests();
    app.open_path(&example("sap1/sap1.ron"));
    shoot("breakpoints_window", app, |h| {
        use egui_kittest::kittest::Queryable;
        h.key_press_modifiers(eframe::egui::Modifiers::COMMAND, eframe::egui::Key::B);
        h.run();
        h.get_by_label("Add breakpoint").click();
        h.run();
        h.get_by_label("Net").click();
        h.run();
        h.get_by_label("Net").type_text("out");
        h.get_by_label("Value").click();
        h.run();
        h.get_by_label("Value").type_text("1");
        h.run();
        h.get_by_label("Add breakpoint").click();
        h.run();
        // The program takes about 0.7 ms to put its first number out: too
        // long to wait for at the speed the editor starts with.
        h.get_by_label("Speed").click();
        h.run();
        h.get_by_label("1 ms/s").click();
        h.run();
        h.get_by_label("Run").click();
        let start = std::time::Instant::now();
        while h.query_by_label_contains("out changed to").is_none() {
            assert!(start.elapsed().as_secs() < 30, "the breakpoint did not stop the run");
            h.step();
        }
    });
    // Waveforms of the 8-bit computer.
    let mut app = EditorApp::for_tests();
    app.open_path(&example("sap1/sap1.ron"));
    shoot("waveforms", app, |h| {
        use egui_kittest::kittest::Queryable;
        h.key_press(eframe::egui::Key::W);
        h.run();
        for net in ["clk", "step", "BUS", "a", "out", "HLT"] {
            h.get_by_label("Net").click();
            h.run();
            h.get_by_label("Net").type_text(net);
            h.run();
            h.get_by_label("Add").click();
            h.run();
        }
        for _ in 0..12 {
            h.key_press(eframe::egui::Key::Comma);
            h.run();
        }
        h.get_by_label("Show all").click();
        h.run();
    });
    // The 6502 computer, booted and typed on, with its text screen.
    let mut app = EditorApp::for_tests();
    app.open_path(&example("micro6502/micro6502.ron"));
    app.run_for(100 * dls_core::MS).unwrap();
    shoot("micro6502", app, |h| {
        type_on_screen(h, "HELLO, WORLD!", 5 * dls_core::MS);
        // Time for the last letters.
        h.state_mut().run_for(20 * dls_core::MS).unwrap();
        h.run();
    });
    // The EGL80, running a program typed into its BASIC.
    let mut app = EditorApp::for_tests();
    app.open_path(&example("egl80/egl80.ron"));
    app.run_for(500 * dls_core::MS).unwrap();
    shoot("egl80", app, |h| {
        let program = "10 FOR N=1 TO 5\n20 PRINT N;\" SQUARED IS \";N*N\n30 NEXT N\nRUN\n";
        type_on_screen(h, program, 100 * dls_core::MS);
        h.state_mut().run_for(500 * dls_core::MS).unwrap();
        h.run();
    });
    // The Altair 8800's front panel, started with its RUN switch.
    let mut app = EditorApp::for_tests();
    app.open_path(&example("altair8800/altair8800.ron"));
    shoot("altair8800", app, |h| {
        use egui_kittest::kittest::Queryable;
        // Its terminal would cover the lamps.
        h.get_by_label("Close window").click();
        h.run();
        h.get_by_label("Front panel").click();
        h.run();
        h.state_mut().fit_on_next_frame();
        h.key_press(Key::I);
        h.run();
        let run_key = h.state().screen_pos(dls_gui::symbol::GridPos::new(8, 33));
        h.event(Event::PointerMoved(run_key));
        for pressed in [true, false] {
            h.event(Event::PointerButton {
                pos: run_key,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            });
            h.step();
            h.state_mut().run_for(80 * dls_core::MS).unwrap();
        }
        h.event(Event::PointerGone);
        h.run();
    });
    // A monitor showing a test pattern.
    let mut app = EditorApp::for_tests();
    app.open_path(&example("video/test_pattern.ron"));
    app.run_for(45 * dls_core::MS).unwrap();
    shoot("monitor", app, |_| {});
    // The counter after running for a while.
    let mut app = EditorApp::for_tests();
    app.open_path(&example("counter.ron"));
    shoot("counter_running", app, |h| {
        for _ in 0..5 {
            h.key_press(eframe::egui::Key::Period);
            h.run();
        }
    });
    // High contrast at a larger UI scale.
    for (name, theme) in
        [("high_contrast_dark", "High contrast dark"), ("high_contrast_light", "High contrast light")]
    {
        let mut app = EditorApp::for_tests();
        app.open_path(&example("counter.ron"));
        shoot(name, app, |h| {
            use egui_kittest::kittest::Queryable;
            h.get_by_label("View").click();
            h.run();
            h.get_by_label(theme).click();
            h.run();
            h.ctx.set_zoom_factor(1.5);
            h.key_press(eframe::egui::Key::Escape);
            h.key_press(eframe::egui::Key::F);
            for _ in 0..3 {
                h.key_press(eframe::egui::Key::Period);
                h.run();
            }
        });
    }
    // A selected part, with the properties panel filled in.
    let mut app = EditorApp::for_tests();
    app.open_path(&example("counter.ron"));
    shoot("counter_selected", app, |h| {
        h.key_press(eframe::egui::Key::CloseBracket);
        h.key_press(eframe::egui::Key::CloseBracket);
    });
}

/// Starts the Altair's boot ROM from its front panel, and clicks the
/// terminal once CP/M is there.
fn boot_cpm(h: &mut Harness<'_, EditorApp>) {
    use egui_kittest::kittest::Queryable;
    h.get_by_label("Front panel").click();
    h.run();
    h.state_mut().fit_on_next_frame();
    h.key_press(Key::I);
    h.run();
    for x in [26, 8] {
        let key = h.state().screen_pos(dls_gui::symbol::GridPos::new(x, 33));
        for pressed in [true, false] {
            press(h, key, pressed);
            h.state_mut().run_for(20 * dls_core::US).unwrap();
        }
    }
    h.state_mut().run_for(2500 * dls_core::MS).unwrap();
    h.run();
    let hint = h.get_by_label("Click the terminal to type to the circuit.").rect();
    click(h, hint.left_top() + vec2(40.0, -40.0));
}

/// Types `command` and Enter on the terminal, and lets CP/M answer.
fn type_to_cpm(h: &mut Harness<'_, EditorApp>, command: &str) {
    for c in command.chars() {
        h.event(Event::Text(c.to_string()));
        h.run();
        h.state_mut().run_for(5 * dls_core::MS).unwrap();
    }
    h.key_press(Key::Enter);
    h.run();
    h.state_mut().run_for(900 * dls_core::MS).unwrap();
}

/// The Altair with floppy disks, its boot ROM started with EXAMINE and RUN,
/// and the files on the disk listed in the terminal.
#[test]
#[ignore = "needs a GPU; run explicitly for visual review"]
fn the_altair_running_cpm() {
    std::env::set_current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).unwrap();
    let mut app = EditorApp::for_tests();
    app.open_path(&example("altair_cpm/altair_cpm.ron"));
    shoot("altair_cpm", app, |h| {
        boot_cpm(h);
        type_to_cpm(h, "DIR");
        h.event(Event::PointerGone);
        h.run();
    });
}

/// CP/M on the Altair's terminal in green and in amber, enlarged, for
/// docs/images/social-preview.svg.
#[test]
#[ignore = "needs a GPU; run explicitly for visual review"]
fn the_altairs_terminal_in_two_colors() {
    use egui_kittest::kittest::Queryable;
    std::env::set_current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).unwrap();
    let mut app = EditorApp::for_tests();
    app.open_path(&example("altair_cpm/altair_cpm.ron"));
    let mut harness = Harness::builder()
        .with_size([1100.0, 700.0])
        .with_pixels_per_point(2.0)
        .wgpu()
        .build_ui_state(|ui, app: &mut EditorApp| app.frame(ui), {
            app.fit_on_next_frame();
            app
        });
    let h = &mut harness;
    h.run();
    boot_cpm(h);
    // Room for whole lines of the directory: the window's corner is dragged
    // out.
    let right = h.get_by_label("Close window").rect().right();
    let bottom = h.get_by_label("Typing goes to the circuit. Click elsewhere to stop.").rect().bottom();
    let corner = eframe::egui::pos2(right + 8.0, bottom + 4.0);
    press(h, corner, true);
    h.event(Event::PointerMoved(corner + vec2(24.0, 50.0)));
    h.step();
    press(h, corner + vec2(24.0, 50.0), false);
    h.run();
    let hint = h.get_by_label_contains(" to the circuit").rect();
    click(h, hint.left_top() + vec2(40.0, -40.0));
    for command in ["DIR", "STAT"] {
        type_to_cpm(h, command);
    }
    // STAT is a program, which takes longer to load.
    h.state_mut().run_for(2000 * dls_core::MS).unwrap();
    h.event(Event::PointerGone);
    h.run();
    let dir = std::env::var_os("DLS_SCREENSHOT_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    for (before, color) in [("Plain", "Green"), ("Green", "Amber")] {
        h.get_by_value(before).click();
        h.run();
        h.get_by_label(color).click();
        h.run();
        h.event(Event::PointerGone);
        h.run();
        let path = dir.join(format!("altair_cpm_{}.png", color.to_lowercase()));
        h.render().expect("render").save(&path).expect("save png");
        eprintln!("wrote {}", path.display());
    }
}

/// The front panel of the computer made of bit slices, a while after its
/// RUN key.
#[test]
#[ignore = "needs a GPU; run explicitly for visual review"]
fn the_bit_slice_computer() {
    std::env::set_current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).unwrap();
    let mut app = EditorApp::for_tests();
    app.open_path(&example("slice16/slice16.ron"));
    shoot("slice16", app, |h| {
        use egui_kittest::kittest::Queryable;
        // Its terminal would cover the lamps.
        h.get_by_label("Close window").click();
        h.run();
        h.get_by_label("Front panel").click();
        h.run();
        h.state_mut().fit_on_next_frame();
        h.key_press(Key::I);
        h.run();
        let run_key = h.state().screen_pos(dls_gui::symbol::GridPos::new(9, 41));
        for pressed in [true, false] {
            press(h, run_key, pressed);
            h.state_mut().run_for(100 * dls_core::MS).unwrap();
        }
        h.event(Event::PointerGone);
        h.run();
    });
}

/// SLICE-16's slices and their look-ahead carries. The picture on the guide's
/// page on the Am2900 chips is this one, cut down to their frame.
#[test]
#[ignore = "needs a GPU; run explicitly for visual review"]
fn slices_screenshot() {
    std::env::set_current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).unwrap();
    let mut app = EditorApp::for_tests();
    app.open_path(&example("slice16/slice16.ron"));
    app.fit_on_next_frame();
    let mut h = Harness::builder()
        .with_size([2100.0, 1000.0])
        .wgpu()
        .build_ui_state(|ui, app: &mut EditorApp| app.frame(ui), app);
    h.run();
    {
        use egui_kittest::kittest::Queryable;
        h.get_by_label("Close window").click();
        h.run();
    }
    let slices = |h: &Harness<'_, EditorApp>| h.state().screen_pos(dls_gui::symbol::GridPos::new(69, 78));
    let middle = h.state().screen_pos(h.state().canvas_middle());
    for _ in 0..6 {
        let at = slices(&h);
        h.event(Event::PointerMoved(at));
        h.step();
        h.event(Event::Zoom(1.2));
        h.event(Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: middle - at,
            phase: TouchPhase::Move,
            source: MouseWheelSource::Unknown,
            modifiers: Modifiers::NONE,
        });
        h.run();
    }
    h.event(Event::PointerGone);
    h.run();
    let dir = std::env::var_os("DLS_SCREENSHOT_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    h.render().expect("render").save(dir.join("slices.png")).expect("save png");
}

/// The circuit `DLS_SCREENSHOT_CIRCUIT`, a path below `examples`, after
/// `DLS_SCREENSHOT_MS` milliseconds, to look at while drawing one; its
/// front panel if `DLS_SCREENSHOT_PANEL` is set. `DLS_SCREENSHOT_SCALE`
/// makes the window that many times as large, to read a big schematic.
#[test]
#[ignore = "needs a GPU; run explicitly for visual review"]
fn one_circuit() {
    std::env::set_current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).unwrap();
    let Ok(circuit) = std::env::var("DLS_SCREENSHOT_CIRCUIT") else { return };
    let ms = std::env::var("DLS_SCREENSHOT_MS").map_or(0, |ms| ms.parse().expect("a number"));
    let mut app = EditorApp::for_tests();
    app.open_path(&example(&circuit));
    app.run_for(ms * dls_core::MS).unwrap();
    let scale = std::env::var("DLS_SCREENSHOT_SCALE").map_or(1.0, |s| s.parse().expect("a number"));
    shoot(&shot_name(&circuit), app, |h| {
        use egui_kittest::kittest::Queryable;
        h.set_size(vec2(1100.0, 700.0) * scale);
        h.run();
        h.state_mut().fit_on_next_frame();
        if std::env::var_os("DLS_SCREENSHOT_PANEL").is_some() {
            h.get_by_label("Front panel").click();
            h.run();
            h.state_mut().fit_on_next_frame();
        }
    });
}
