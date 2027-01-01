//! Help > About: which version this is, and what it was built from.

use eframe::egui;

use super::EditorApp;

const REPOSITORY: &str = "https://github.com/ellisgl/digilogisim";

/// The commit and its date, which `scripts/build-pgo.sh` and
/// `scripts/build-web.sh` pass on. A plain `cargo build` does not know.
const COMMIT: Option<&str> = option_env!("DLS_COMMIT");

/// What there is to know of this build, as name and value.
fn facts() -> Vec<(&'static str, String)> {
    let system = match std::env::consts::OS {
        "" | "unknown" => "the browser",
        "linux" => "Linux",
        "macos" => "macOS",
        "windows" => "Windows",
        other => other,
    };
    let kind = if cfg!(debug_assertions) { "debug build" } else { "release build" };
    vec![
        ("Version", env!("CARGO_PKG_VERSION").to_string()),
        ("Commit", COMMIT.filter(|c| !c.is_empty()).unwrap_or("not known: built from source").to_string()),
        ("Built for", format!("{system}, {} ({kind})", std::env::consts::ARCH)),
        ("Circuit files", format!("format {}", dls_format::FORMAT_VERSION)),
    ]
}

/// The same as text, for a report of a problem.
fn report() -> String {
    let lines: Vec<String> = facts().into_iter().map(|(what, is)| format!("{what}: {is}")).collect();
    format!("Digilogisim\n{}\n", lines.join("\n"))
}

impl EditorApp {
    pub(super) fn about_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_about;
        egui::Window::new("About Digilogisim")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .show(ctx, |ui| {
                ui.heading(concat!("Digilogisim ", env!("CARGO_PKG_VERSION")));
                ui.label("A digital logic simulator and schematic editor, built in Rust.");
                ui.add_space(6.0);
                egui::Grid::new("about").num_columns(2).spacing([16.0, 4.0]).show(ui, |ui| {
                    for (what, is) in facts() {
                        ui.label(what);
                        ui.label(is);
                        ui.end_row();
                    }
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    for (name, page) in [
                        ("Source code", ""),
                        ("This version's notes", concat!("/releases/tag/v", env!("CARGO_PKG_VERSION"))),
                        ("Report a problem", "/issues/new"),
                    ] {
                        ui.hyperlink_to(name, format!("{REPOSITORY}{page}")).on_hover_text("On GitHub");
                    }
                });
                ui.add_space(6.0);
                ui.weak("Copyright (c) 2026, ellisgl. Free software, under the BSD 3-Clause license.");
                ui.add_space(6.0);
                if ui
                    .button("Copy")
                    .on_hover_text("Copy the version and build, to paste into a report")
                    .clicked()
                {
                    ui.ctx().copy_text(report());
                    self.set_status("Copied the version and build");
                }
            });
        self.show_about = open;
    }
}
