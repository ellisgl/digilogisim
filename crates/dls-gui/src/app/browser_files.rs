//! Opening and saving circuits in the browser, which has no files of its
//! own: a circuit opens from a file the user picks, and saves as a
//! download. The browser's file picker answers later, so what is opened
//! waits here for the next frame.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use eframe::egui;

/// A file opened: its name and text, or why it could not be read.
type Opened = Result<(String, String), String>;

thread_local! {
    static OPENED: RefCell<Option<Opened>> = const { RefCell::new(None) };
    static IMPORTS: RefCell<Option<Vec<PathBuf>>> = const { RefCell::new(None) };
    static SUBCIRCUIT: RefCell<Option<(String, Vec<u8>)>> = const { RefCell::new(None) };
}

/// The folder a circuit made in the browser is in, with the files the
/// user picks for it.
pub const FOLDER: &str = "/files";

/// Asks the user for a circuit file; it arrives through [`take_opened`].
pub fn open(ctx: egui::Context) {
    wasm_bindgen_futures::spawn_local(async move {
        let picked =
            rfd::AsyncFileDialog::new().add_filter("Digilogisim circuit", &["ron"]).pick_file().await;
        let Some(file) = picked else { return };
        let name = file.file_name();
        let text = String::from_utf8(file.read().await).map_err(|_| format!("{name} is not a text file"));
        OPENED.with(|o| *o.borrow_mut() = Some(text.map(|t| (name, t))));
        ctx.request_repaint();
    });
}

/// Asks the user for a circuit file to use as a subcircuit; it arrives
/// through [`take_subcircuit`].
pub fn pick_subcircuit(ctx: egui::Context) {
    wasm_bindgen_futures::spawn_local(async move {
        let picked =
            rfd::AsyncFileDialog::new().add_filter("Digilogisim circuit", &["ron"]).pick_file().await;
        let Some(file) = picked else { return };
        let picked = (file.file_name(), file.read().await);
        SUBCIRCUIT.with(|s| *s.borrow_mut() = Some(picked));
        ctx.request_repaint();
    });
}

/// Asks the user for a circuit of another simulator and those it uses,
/// and keeps them; where arrives through [`take_imports`].
pub fn pick_imports(ctx: egui::Context) {
    wasm_bindgen_futures::spawn_local(async move {
        let dialog = rfd::AsyncFileDialog::new().add_filter("Digital or Logisim circuits", &["dig", "circ"]);
        let Some(files) = dialog.pick_files().await else { return };
        let mut paths = Vec::new();
        for file in files {
            let path = Path::new(super::import::PICKED).join(file.file_name());
            dls_format::files::add(&path, file.read().await);
            paths.push(path);
        }
        IMPORTS.with(|i| *i.borrow_mut() = Some(paths));
        ctx.request_repaint();
    });
}

/// The files the user picked to import since the last call, if any.
pub fn take_imports() -> Option<Vec<PathBuf>> {
    IMPORTS.with(|i| i.borrow_mut().take())
}

/// The subcircuit file the user picked since the last call: its name and
/// contents.
pub fn take_subcircuit() -> Option<(String, Vec<u8>)> {
    SUBCIRCUIT.with(|s| s.borrow_mut().take())
}

/// The file the user picked since the last call, if any.
pub fn take_opened() -> Option<Opened> {
    OPENED.with(|o| o.borrow_mut().take())
}

/// Downloads `data` (of MIME type `mime`) as the file `file_name`, as a
/// link with `download` set does when clicked. The browser saves it or
/// asks where, as the user has set it to.
pub fn save(file_name: &str, data: &[u8], mime: &str) -> Result<(), String> {
    use wasm_bindgen::JsCast;
    let why = |e: wasm_bindgen::JsValue| format!("Could not download {file_name}: {e:?}");
    let window = web_sys::window().ok_or("no window")?;
    let document = window.document().ok_or("no document")?;
    let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(data));
    let options = web_sys::BlobPropertyBag::new();
    options.set_type(mime);
    let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &options).map_err(why)?;
    let url = web_sys::Url::create_object_url_with_blob(&blob).map_err(why)?;
    let link: web_sys::HtmlAnchorElement =
        document.create_element("a").map_err(why)?.dyn_into().map_err(|_| "no link")?;
    link.set_href(&url);
    link.set_download(file_name);
    link.click();
    // The browser reads the file after this returns; free it a while later.
    let free = wasm_bindgen::closure::Closure::once_into_js(move || {
        let _ = web_sys::Url::revoke_object_url(&url);
    });
    window
        .set_timeout_with_callback_and_timeout_and_arguments_0(free.unchecked_ref(), 60_000)
        .map_err(why)?;
    Ok(())
}
