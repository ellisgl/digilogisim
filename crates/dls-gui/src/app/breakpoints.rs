//! The Breakpoints window: pause a run when a net changes.

use eframe::egui::{self, KeyboardShortcut, Modifiers};

use super::EditorApp;
use super::session::Breakpoint;

pub(super) const SHORTCUT_BREAKPOINTS: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND, egui::Key::B);

impl EditorApp {
    pub(super) fn toggle_breakpoints(&mut self) {
        self.show_breakpoints = !self.show_breakpoints;
    }

    /// The net a new breakpoint starts on: that of the selected part, if
    /// it has one connected pin (a probe, LED or switch).
    fn selected_net(&self) -> String {
        let mut sel = self.edit.selection.iter();
        match (sel.next(), sel.next()) {
            (Some(name), None) => self
                .shown()
                .part(name)
                .filter(|e| e.pins.len() == 1)
                .and_then(|e| Some(self.full_name(e.pins.values().next()?)))
                .unwrap_or_default(),
            _ => String::new(),
        }
    }

    pub(super) fn breakpoints_window(&mut self, ctx: &egui::Context) {
        if !self.show_breakpoints {
            return;
        }
        let palette = self.theme.palette();
        let mut open = true;
        let mut remove = None;
        let at = self.canvas_rect.right_top() + egui::vec2(-16.0, 16.0);
        egui::Window::new("Breakpoints").open(&mut open).default_pos(at).pivot(egui::Align2::RIGHT_TOP).show(
            ctx,
            |ui| {
                ui.label(
                    "A run pauses when a net changes to the value, or changes at all if no value is given.",
                );
                if ui.button("Add breakpoint").clicked() {
                    let net = self.selected_net();
                    self.session.breakpoints.push(Breakpoint { net, value: String::new(), enabled: true });
                }
                for (i, bp) in self.session.breakpoints.iter_mut().enumerate() {
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut bp.enabled, "On");
                        let label = ui.label("Net");
                        ui.add(
                            egui::TextEdit::singleline(&mut bp.net)
                                .desired_width(110.0)
                                .id_salt(("bp net", i)),
                        )
                        .labelled_by(label.id);
                        let label = ui.label("Value");
                        ui.add(
                            egui::TextEdit::singleline(&mut bp.value)
                                .hint_text("any change")
                                .desired_width(80.0)
                                .id_salt(("bp value", i)),
                        )
                        .labelled_by(label.id);
                        if ui.button("Delete").clicked() {
                            remove = Some(i);
                        }
                    });
                }
                for bp in self.session.breakpoints.iter().filter(|bp| !bp.net.trim().is_empty()) {
                    if let Some(problem) = self.session.breakpoint_problem(bp) {
                        ui.colored_label(palette.error, format!("{}: {problem}", bp.net.trim()));
                    }
                }
            },
        );
        if let Some(i) = remove {
            self.session.breakpoints.remove(i);
        }
        self.show_breakpoints = open;
    }
}
