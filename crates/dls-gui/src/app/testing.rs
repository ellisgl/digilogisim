//! The Tests window: run, record and edit the tests stored in the circuit.

use dls_format::{Step, TestCase, TestReport};
use eframe::egui::{self, KeyboardShortcut, Modifiers};

use super::EditorApp;

pub(super) const SHORTCUT_TESTS: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, egui::Key::T);

#[derive(Default)]
pub(super) struct TestsState {
    pub open: bool,
    /// The tests the edit buffers were filled from.
    synced: Vec<TestCase>,
    /// RON text of each test, as being edited.
    texts: Vec<String>,
    /// Why the edited text of a test could not be applied.
    errors: Vec<Option<String>>,
    /// Results of the last run, for the document revision `reports_rev`.
    reports: Vec<Option<TestReport>>,
    reports_rev: u64,
}

impl EditorApp {
    pub(super) fn toggle_tests(&mut self) {
        self.tests.open = !self.tests.open;
    }

    /// Runs every test and keeps the results.
    pub fn run_tests(&mut self) {
        let reports = self.doc.file().run_tests();
        let failed = reports.iter().filter(|r| !r.passed()).count();
        if reports.is_empty() {
            self.set_status("This circuit has no tests");
        } else if failed == 0 {
            self.set_status(format!("All {} tests passed", reports.len()));
        } else {
            self.set_error(format!("{failed} of {} tests failed", reports.len()));
        }
        self.tests.reports = reports.into_iter().map(Some).collect();
        self.tests.reports_rev = self.doc.revision();
    }

    fn sync_tests(&mut self) {
        let tests = &self.doc.file().tests;
        if *tests != self.tests.synced {
            self.tests.synced = tests.clone();
            self.tests.texts = tests.iter().map(TestCase::to_ron).collect();
            self.tests.errors = vec![None; tests.len()];
        }
        if self.tests.reports_rev != self.doc.revision() || self.tests.reports.len() != tests.len() {
            self.tests.reports = vec![None; tests.len()];
            self.tests.reports_rev = self.doc.revision();
        }
    }

    pub(super) fn unused_test_name(&self, base: &str) -> String {
        let taken = |n: &str| self.doc.file().tests.iter().any(|t| t.name() == n);
        if !taken(base) {
            return base.to_string();
        }
        (2..).map(|i| format!("{base} {i}")).find(|n| !taken(n)).unwrap()
    }

    pub(super) fn add_test(&mut self, test: TestCase) {
        let mut tests = self.doc.file().tests.clone();
        tests.push(test);
        self.doc.set_tests(tests);
    }

    pub(super) fn tests_window(&mut self, ctx: &egui::Context) {
        if !self.tests.open {
            return;
        }
        self.sync_tests();
        let palette = self.theme.palette();
        // A running circuit cannot be edited, its tests included.
        let editable = self.is_editable();
        let mut open = true;
        let mut action = None;
        let at = self.canvas_rect.left_top() + egui::vec2(16.0, 16.0);
        egui::Window::new("Tests").open(&mut open).default_pos(at).default_width(520.0).vscroll(true).show(
            ctx,
            |ui| {
                ui.horizontal(|ui| {
                    if ui.button("Run all").clicked() {
                        action = Some(Action::RunAll);
                    }
                    if ui
                        .add_enabled(editable, egui::Button::new("Record truth table"))
                        .on_hover_text("A table of what the circuit does now")
                        .clicked()
                    {
                        action = Some(Action::Record);
                    }
                    if ui.add_enabled(editable, egui::Button::new("New script")).clicked() {
                        action = Some(Action::NewScript);
                    }
                });
                if self.tests.texts.is_empty() {
                    ui.label("No tests yet. Record a truth table, or write a script of steps.");
                }
                for i in 0..self.tests.texts.len() {
                    let name = self.tests.synced[i].name().to_string();
                    let (status, color) = match &self.tests.reports[i] {
                        Some(r) if r.passed() => ("PASS", ui.visuals().strong_text_color()),
                        Some(_) => ("FAIL", palette.error),
                        None => ("    ", ui.visuals().text_color()),
                    };
                    let title = egui::RichText::new(format!("{status}  {name}")).monospace().color(color);
                    egui::CollapsingHeader::new(title).id_salt(("test", i)).show(ui, |ui| {
                        if let Some(report) = &self.tests.reports[i] {
                            if report.passed() {
                                ui.label(format!("{} checks passed", report.checks));
                            }
                            for m in &report.messages {
                                ui.colored_label(palette.error, m);
                            }
                            if report.failures > report.messages.len() {
                                ui.label(format!("... and {} more", report.failures - report.messages.len()));
                            }
                        }
                        let label = ui.label(format!("Definition of {name}:"));
                        ui.add(
                            egui::TextEdit::multiline(&mut self.tests.texts[i])
                                .code_editor()
                                .desired_width(f32::INFINITY)
                                .desired_rows(4),
                        )
                        .labelled_by(label.id);
                        if let Some(e) = &self.tests.errors[i] {
                            ui.colored_label(palette.error, e);
                        }
                        ui.horizontal(|ui| {
                            if ui.button("Run").clicked() {
                                action = Some(Action::Run(i));
                            }
                            let edited = self.tests.texts[i] != self.tests.synced[i].to_ron();
                            if ui.add_enabled(editable && edited, egui::Button::new("Apply")).clicked() {
                                action = Some(Action::Apply(i));
                            }
                            if ui.add_enabled(editable, egui::Button::new("Delete")).clicked() {
                                action = Some(Action::Delete(i));
                            }
                        });
                    });
                }
            },
        );
        self.tests.open = open;
        let edits =
            matches!(action, Some(Action::Record | Action::NewScript | Action::Apply(_) | Action::Delete(_)));
        if edits && !self.can_edit() {
            return;
        }
        match action {
            None => {}
            Some(Action::RunAll) => self.run_tests(),
            Some(Action::Run(i)) => {
                let report = self.doc.file().run_test(&self.tests.synced[i]);
                self.tests.reports[i] = Some(report);
            }
            Some(Action::Record) => {
                let name = self.unused_test_name("truth table");
                match self.doc.file().record_truth_table(&name) {
                    Ok(test) => {
                        self.add_test(test);
                        self.set_status("Recorded a truth table: check its outputs are what you intend");
                    }
                    Err(e) => self.set_error(format!("Cannot record a truth table: {e}")),
                }
            }
            Some(Action::NewScript) => {
                let name = self.unused_test_name("script");
                self.add_test(TestCase::Script { name, steps: vec![Step::Run("1us".into())] });
            }
            Some(Action::Apply(i)) => match TestCase::from_ron(&self.tests.texts[i]) {
                Ok(test) => {
                    let mut tests = self.doc.file().tests.clone();
                    tests[i] = test;
                    self.doc.set_tests(tests);
                }
                Err(e) => self.tests.errors[i] = Some(e),
            },
            Some(Action::Delete(i)) => {
                let mut tests = self.doc.file().tests.clone();
                tests.remove(i);
                self.doc.set_tests(tests);
            }
        }
    }
}

enum Action {
    RunAll,
    Run(usize),
    Record,
    NewScript,
    Apply(usize),
    Delete(usize),
}
