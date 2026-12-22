//! File > Examples with more examples than fit in the window. A file of its
//! own: the examples built in stay for the whole test program.

use dls_gui::app::EditorApp;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

#[test]
fn a_long_examples_menu_scrolls_to_its_last_entry() {
    let files: Vec<(&'static str, &'static [u8])> = (0..40)
        .map(|i| {
            let path: &'static str = Box::leak(format!("/examples/example{i:02}.ron").into_boxed_str());
            (path, &b""[..])
        })
        .collect();
    dls_format::files::build_in(Box::leak(files.into_boxed_slice()), &[]);

    let height = 400.0;
    let mut h = Harness::builder()
        .with_size([800.0, height])
        .build_ui_state(|ui, app: &mut EditorApp| app.frame(ui), EditorApp::for_tests());
    h.run();
    h.get_by_label("File").click();
    h.run();
    h.get_by_label("Examples").click();
    h.run();
    let last = h.get_by_label("example39.ron");
    last.scroll_to_me();
    h.run();
    let bottom = h.get_by_label("example39.ron").rect().bottom();
    assert!(bottom <= height, "the last example is at y = {bottom}, below the window ({height})");
}
