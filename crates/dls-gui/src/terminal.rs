//! What the terminal of a serial port has besides its text, in the editor
//! and in a compiled program's window: the choice of its speed and color,
//! sending a text file to the circuit, and keeping what the circuit sends
//! in one.

use std::sync::mpsc::{Receiver, Sender, channel};

use dls_parts::io::SerialPort;
use dls_parts::io::serial::{BAUDS, Parity, UartConfig, phosphor};
use eframe::egui;

/// Runs `work`, which may wait for the user or a file, without stopping
/// the window.
#[cfg(not(target_arch = "wasm32"))]
pub fn aside(work: impl Future<Output = ()> + Send + 'static) {
    std::thread::spawn(move || pollster::block_on(work));
}

#[cfg(target_arch = "wasm32")]
pub fn aside(work: impl Future<Output = ()> + 'static) {
    wasm_bindgen_futures::spawn_local(work);
}

/// A serial port as its terminal shows it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PortStatus {
    pub config: UartConfig,
    pub auto: bool,
    pub searching: bool,
    pub errors: u64,
    pub text_left: usize,
    /// The circuit's choice of [`SerialPort::color`].
    pub color: Option<u32>,
}

impl PortStatus {
    pub fn of(port: &SerialPort) -> PortStatus {
        PortStatus {
            config: port.config(),
            auto: port.is_auto(),
            searching: port.is_searching(),
            errors: port.errors(),
            text_left: port.text_left(),
            color: port.color(),
        }
    }

    /// The speed, as the drop-down shows it.
    fn speed(&self) -> String {
        match (self.auto, self.searching) {
            (true, true) => "Auto".into(),
            (true, false) => format!("Auto: {}", self.config.baud),
            (false, _) => self.config.baud.to_string(),
        }
    }

    /// The frame format, such as `8N1`, and the frames that did not
    /// arrive.
    fn notes(&self) -> String {
        let parity = match self.config.parity {
            Parity::None => 'N',
            Parity::Even => 'E',
            Parity::Odd => 'O',
            Parity::Mark => 'M',
            Parity::Space => 'S',
        };
        let format = format!("baud {}{parity}{}", self.config.data_bits, self.config.stop_bits);
        match (self.errors, self.auto) {
            (0, _) => format,
            (n, true) => format!("{format}, {n} bad frames"),
            (n, false) => format!("{format}, {n} bad frames: is the speed right?"),
        }
    }
}

/// The colors to choose from, as the drop-down shows them, and their names
/// in the part's `color`.
const COLORS: [(&str, &str); 4] =
    [("Plain", "plain"), ("Green", "green"), ("Amber", "amber"), ("White", "white")];

/// Something to do to a serial port.
#[derive(Clone, Debug, PartialEq)]
pub enum PortAction {
    /// Set the speed, or with `None` go by what arrives.
    Baud(Option<u32>),
    /// Send text as fast as the circuit takes it.
    Text(Vec<u8>),
    /// Drop the rest of the text.
    StopText,
}

impl PortAction {
    pub fn apply(&self, port: &mut SerialPort) {
        match self {
            PortAction::Baud(baud) => port.set_baud(*baud),
            PortAction::Text(text) => port.send_text(text),
            PortAction::StopText => port.stop_text(),
        }
    }
}

/// A message from a file dialog: text to send, or what went wrong.
type Message = Result<Vec<u8>, String>;

/// The controls of one terminal.
pub struct Controls {
    /// The speed chosen here in place of the circuit's.
    baud: Option<Option<u32>>,
    /// The color chosen here in place of the circuit's.
    color: Option<Option<u32>>,
    /// What the circuit has sent since Capture was pressed.
    captured: Option<Vec<u8>>,
    messages: Receiver<Message>,
    to_messages: Sender<Message>,
    error: Option<String>,
}

impl Default for Controls {
    fn default() -> Controls {
        let (to_messages, messages) = channel();
        Controls { baud: None, color: None, captured: None, messages, to_messages, error: None }
    }
}

impl Controls {
    /// What to do to a port that has just started: it has the circuit's
    /// speed again.
    pub fn started(&self) -> Option<PortAction> {
        self.baud.map(PortAction::Baud)
    }

    /// The color to show the text in, on black, or `None` for the window's
    /// own colors.
    pub fn color(&self, status: &PortStatus) -> Option<egui::Color32> {
        self.color.unwrap_or(status.color).map(|rgb| {
            let [_, r, g, b] = rgb.to_be_bytes();
            egui::Color32::from_rgb(r, g, b)
        })
    }

    /// The circuit sent `bytes`.
    pub fn received(&mut self, bytes: &[u8]) {
        if let Some(captured) = &mut self.captured {
            captured.extend(bytes);
        }
    }

    /// Draws the controls of terminal `name` in a row.
    pub fn show(&mut self, ui: &mut egui::Ui, name: &str, status: &PortStatus) -> Vec<PortAction> {
        let mut actions = Vec::new();
        match self.messages.try_recv() {
            Ok(Ok(text)) => {
                self.error = None;
                actions.push(PortAction::Text(text));
            }
            Ok(Err(e)) => self.error = Some(e),
            Err(_) => {}
        }
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt(("baud", name))
                .selected_text(status.speed())
                .show_ui(ui, |ui| {
                    let now = (!status.auto).then_some(status.config.baud);
                    for choice in std::iter::once(None).chain(BAUDS.map(Some)) {
                        let label = choice.map_or("Auto".to_string(), |b| b.to_string());
                        if ui.selectable_label(choice == now, label).clicked() {
                            self.baud = Some(choice);
                            actions.push(PortAction::Baud(choice));
                        }
                    }
                })
                .response
                .on_hover_text("The terminal's speed. Auto goes by what the circuit sends.");
            ui.weak(status.notes());
            ui.separator();
            let now = self.color.unwrap_or(status.color);
            let shown = COLORS.iter().find(|(_, name)| phosphor(name) == now).map_or("", |(label, _)| label);
            egui::ComboBox::from_id_salt(("color", name))
                .width(70.0)
                .selected_text(shown)
                .show_ui(ui, |ui| {
                    for (label, name) in COLORS {
                        if ui.selectable_label(phosphor(name) == now, label).clicked() {
                            self.color = Some(phosphor(name));
                        }
                    }
                })
                .response
                .on_hover_text("The screen's color. The part's color parameter keeps it with the circuit.");
            if status.text_left > 0 {
                ui.label(format!("Sending, {} left", status.text_left));
                if ui.button("Stop").clicked() {
                    actions.push(PortAction::StopText);
                }
            } else if ui
                .button("Send file…")
                .on_hover_text("Types a text file to the circuit, as fast as the circuit takes it")
                .clicked()
            {
                pick_text(self.to_messages.clone(), ui.ctx().clone());
            }
            match &self.captured {
                None => {
                    let capture = ui.button("Capture");
                    if capture.on_hover_text("Keeps what the circuit sends, to save in a file").clicked() {
                        self.captured = Some(Vec::new());
                    }
                }
                Some(bytes) => {
                    ui.label(format!("Captured {}", bytes.len()));
                    if ui.button("Save…").clicked() {
                        let text = captured_text(&self.captured.take().unwrap_or_default());
                        save_text(name, text, self.to_messages.clone(), ui.ctx().clone());
                    }
                }
            }
            if let Some(e) = &self.error {
                ui.colored_label(ui.visuals().error_fg_color, e);
            }
        });
        actions
    }
}

/// `text` as it is typed: only ASCII, and each line ended by Enter.
pub fn typed_text(text: &str) -> Vec<u8> {
    text.replace("\r\n", "\r").replace('\n', "\r").bytes().filter(u8::is_ascii).collect()
}

/// The text to send for a file that holds `bytes`. Its last line is ended
/// too.
fn file_text(bytes: &[u8]) -> Vec<u8> {
    let mut text = typed_text(&String::from_utf8_lossy(bytes));
    if text.last().is_some_and(|&b| b != b'\r') {
        text.push(b'\r');
    }
    text
}

/// What to put in a file for `bytes` that the circuit sent: some machines
/// set bit 7, and lines end in different ways.
fn captured_text(bytes: &[u8]) -> String {
    let text: String = bytes.iter().map(|b| (b & 0x7f) as char).filter(|&c| c != '\0').collect();
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// Asks the user for a text file, and sends what to type for it to `to`.
fn pick_text(to: Sender<Message>, ctx: egui::Context) {
    // Started here, on the thread the platforms want dialogs started on.
    let dialog = rfd::AsyncFileDialog::new().set_title("Text to send").pick_file();
    aside(async move {
        let Some(file) = dialog.await else { return };
        #[cfg(not(target_arch = "wasm32"))]
        let bytes = std::fs::read(file.path()).map_err(|e| format!("{}: {e}", file.file_name()));
        #[cfg(target_arch = "wasm32")]
        let bytes = Ok(file.read().await);
        let _ = to.send(bytes.map(|b| file_text(&b)));
        ctx.request_repaint();
    });
}

/// Asks the user where to save `text`, which terminal `name` captured.
fn save_text(name: &str, text: String, to: Sender<Message>, ctx: egui::Context) {
    let dialog = rfd::AsyncFileDialog::new().set_file_name(format!("{name}.txt")).save_file();
    aside(async move {
        let Some(file) = dialog.await else { return };
        if let Err(e) = file.write(text.as_bytes()).await {
            let _ = to.send(Err(format!("{}: {e}", file.file_name())));
        }
        ctx.request_repaint();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_typed_with_enter_and_saved_with_line_feeds() {
        assert_eq!(file_text(b"10 PRINT\r\n20 END"), b"10 PRINT\r20 END\r");
        assert_eq!(file_text("\u{feff}1\n2\n".as_bytes()), b"1\r2\r");
        assert_eq!(file_text(b""), b"");
        assert_eq!(typed_text("LIST"), b"LIST");
        assert_eq!(captured_text(b"LIST\r\n\r\nA\rB\xc3\0"), "LIST\n\nA\nBC");
    }
}
