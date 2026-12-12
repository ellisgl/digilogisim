//! Digilogisim in the browser: the editor, built for WebAssembly. Build it
//! with `scripts/build-web.sh`, which writes `web/pkg`; `web/index.html`
//! loads it and runs the editor on its canvas. The example circuits are
//! built in, under File > Examples.

#[cfg(target_arch = "wasm32")]
include!(concat!(env!("OUT_DIR"), "/examples.rs"));

#[cfg(target_arch = "wasm32")]
mod web {
    use wasm_bindgen::JsCast;
    use wasm_bindgen::prelude::*;

    /// The page's canvas the editor runs on.
    const CANVAS: &str = "digilogisim";

    /// Runs the editor on the page's canvas, once the module loads.
    #[wasm_bindgen(start)]
    pub async fn start() -> Result<(), JsValue> {
        dls_format::files::build_in(super::EXAMPLES, &[]);
        let document = web_sys::window().and_then(|w| w.document()).ok_or("no document")?;
        let canvas = document
            .get_element_by_id(CANVAS)
            .ok_or("the page has no canvas called digilogisim")?
            .dyn_into::<web_sys::HtmlCanvasElement>()?;
        let started = eframe::WebRunner::new()
            .start(
                canvas,
                eframe::WebOptions::default(),
                Box::new(|cc| Ok(Box::new(dls_gui::app::EditorApp::new(cc, None)))),
            )
            .await;
        if let Some(loading) = document.get_element_by_id("loading") {
            match &started {
                Ok(()) => loading.remove(),
                Err(e) => loading.set_text_content(Some(&format!("Digilogisim could not start: {e:?}"))),
            }
        }
        started
    }
}
