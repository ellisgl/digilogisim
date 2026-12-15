//! File > Plugins: plugins compiled to WASM modules, loaded while the
//! editor runs. Their chips join the palette. On desktop the editor loads
//! them again when it next starts; a browser cannot open a file by
//! itself, so there a plugin is loaded again by hand.

#[cfg(not(target_arch = "wasm32"))]
use std::path::{Path, PathBuf};

use eframe::egui;

use dls_format::library::{self, Plugin};

use super::EditorApp;

/// What loading a plugin's module said: the plugin, or why not.
type Loaded = Result<&'static Plugin, String>;

#[cfg(target_arch = "wasm32")]
thread_local! {
    static LOADED: std::cell::RefCell<Option<Loaded>> = const { std::cell::RefCell::new(None) };
}

/// Says what `plugin` brought: its name, version and chips.
fn summary(plugin: &Plugin) -> String {
    let chips: Vec<&str> = plugin.chips.iter().map(|c| c.name).collect();
    format!("{} {}, with {}", plugin.package, plugin.version, chips.join(", "))
}

impl EditorApp {
    /// Loads the plugins the last session had. One that cannot be loaded
    /// is forgotten, and the status says why.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn load_remembered_plugins(&mut self, paths: Vec<PathBuf>) {
        let mut failed = Vec::new();
        for path in paths {
            match dls_plugin_host::load_file(&path) {
                Ok(_) => self.plugins.push(path),
                Err(e) => failed.push(e),
            }
        }
        if !failed.is_empty() {
            self.set_error(format!(
                "Could not load a plugin again, so it is forgotten: {}",
                failed.join("; ")
            ));
        }
    }

    /// Loads the plugin in the module `path`, and remembers it for the
    /// next start.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn load_plugin_path(&mut self, path: &Path) {
        let loaded = dls_plugin_host::load_file(path);
        if loaded.is_ok() && !self.plugins.iter().any(|p| p == path) {
            self.plugins.push(path.to_path_buf());
        }
        self.plugin_loaded(loaded);
    }

    /// Says what a part of a loaded plugin said went wrong (it panicked,
    /// or never returned and was stopped), and pauses: the plugin's parts
    /// drive `X` until the circuit is built again.
    pub(super) fn report_plugin_errors(&mut self) {
        let Some(first) = dls_plugin_host::take_errors().into_iter().next() else { return };
        self.session.running = false;
        self.set_error(format!("A plugin's part failed: {first}. Reset starts the plugin again."));
    }

    fn plugin_loaded(&mut self, loaded: Loaded) {
        match loaded {
            Ok(plugin) => self.set_status(format!("Loaded the plugin {}", summary(plugin))),
            Err(e) => self.set_error(format!("Could not load the plugin: {e}")),
        }
    }

    /// Asks for a module and loads it; the dialog answers later, in
    /// [`EditorApp::take_loaded_plugin`].
    fn pick_plugin(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(ctx) = self.ctx.clone() {
            super::desktop_files::pick_plugin(ctx);
        }
        #[cfg(target_arch = "wasm32")]
        if let Some(ctx) = self.ctx.clone() {
            wasm_bindgen_futures::spawn_local(async move {
                let picked = rfd::AsyncFileDialog::new()
                    .add_filter("Plugin (WASM module)", &["wasm"])
                    .pick_file()
                    .await;
                let Some(file) = picked else { return };
                let loaded = dls_plugin_host::load(&file.read().await, &file.file_name()).await;
                LOADED.with_borrow_mut(|l| *l = Some(loaded));
                ctx.request_repaint();
            });
        }
    }

    /// Loads the plugin whose module the user picked, once the dialog
    /// has answered.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn take_loaded_plugin(&mut self) {
        let Some(path) = super::desktop_files::take_plugin() else { return };
        self.load_plugin_path(&path);
    }

    /// Reports a plugin the browser has loaded since the last frame.
    #[cfg(target_arch = "wasm32")]
    pub(super) fn take_loaded_plugin(&mut self) {
        if let Some(loaded) = LOADED.with_borrow_mut(Option::take) {
            self.plugin_loaded(loaded);
        }
    }

    pub(super) fn plugins_menu(&mut self, ui: &mut egui::Ui) {
        if ui
            .button("Load plugin...")
            .on_hover_text("A plugin compiled to a WASM module: its chips join the palette")
            .clicked()
        {
            self.pick_plugin();
            ui.close();
        }
        let installed = library::installed();
        if !installed.is_empty() {
            ui.separator();
        }
        for plugin in installed {
            let how = if plugin.loaded { "loaded" } else { "built in" };
            ui.label(format!("{} {} ({how})", plugin.package, plugin.version)).on_hover_text(summary(plugin));
        }
        #[cfg(not(target_arch = "wasm32"))]
        if !self.plugins.is_empty() {
            ui.separator();
            if ui
                .button("Don't load at start")
                .on_hover_text(
                    "The plugins loaded stay until the editor closes, but are not loaded when it next starts",
                )
                .clicked()
            {
                self.plugins.clear();
                self.set_status("The plugins will not be loaded at the next start");
                ui.close();
            }
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    /// The LFSR example plugin, built as a WASM module.
    fn lfsr_module() -> PathBuf {
        // Under the workspace's target folder, so `cargo clean` clears it.
        let target = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp/plugin-modules");
        let status = std::process::Command::new(env!("CARGO"))
            .args([
                "build",
                "-q",
                "-p",
                "lfsr-noise",
                "--target",
                "wasm32-unknown-unknown",
                "--features",
                "wasm",
            ])
            .arg("--target-dir")
            .arg(&target)
            .status()
            .expect("cargo runs");
        assert!(
            status.success(),
            "the LFSR plugin builds as a module (rustup target add wasm32-unknown-unknown)"
        );
        target.join("wasm32-unknown-unknown/debug/lfsr_noise.wasm")
    }

    #[test]
    fn a_loaded_plugin_joins_the_palette_and_is_remembered() {
        let module = lfsr_module();
        let mut app = EditorApp::for_tests();
        app.load_plugin_path(&module);
        let (status, error) = app.status.clone().unwrap();
        assert!(!error, "{status}");
        assert_eq!(status, "Loaded the plugin lfsr-noise 0.1.0, with lfsr");
        assert_eq!(app.plugins, std::slice::from_ref(&module));
        let sound = super::super::edit::palette().iter().find(|(g, _)| g == "Sound").unwrap();
        assert!(sound.1.iter().any(|e| e.label == "lfsr"));

        // Loading it again changes nothing.
        app.load_plugin_path(&module);
        assert_eq!(app.plugins.len(), 1);

        // A plugin that has gone is forgotten.
        let mut app = EditorApp::for_tests();
        app.load_remembered_plugins(vec![module.clone(), module.with_file_name("gone.wasm")]);
        assert_eq!(app.plugins, [module]);
        assert!(app.status.clone().unwrap().0.contains("gone.wasm"));
    }
}
