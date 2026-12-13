//! Documents made from the program, kept as they are in `docs/`.

/// `docs/guide/parts.md` lists the palette's parts as they are. With
/// `DLS_UPDATE_DOCS` set, it is written anew.
#[test]
fn the_parts_reference_is_up_to_date() {
    let path = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/guide/parts.md"));
    let made = dls_gui::app::parts_reference();
    if std::env::var_os("DLS_UPDATE_DOCS").is_some() {
        std::fs::write(path, &made).unwrap();
    }
    // (Lines end in CR LF where git checks files out so, as on Windows.)
    let kept = std::fs::read_to_string(path).unwrap_or_default().replace("\r\n", "\n");
    assert!(
        kept == made,
        "docs/guide/parts.md is out of date: run DLS_UPDATE_DOCS=1 cargo test -p dls-gui --test docs"
    );
}
