//! Terminal windows for the circuit's serial ports, and their telnet
//! bridges.
//!
//! What a serial port receives from the circuit shows in its window and
//! goes to a telnet client, if one is connected; what is typed in either
//! goes to the circuit. A bridge listens on this computer only
//! (127.0.0.1), on the port the part's `tcp` parameter gives; the editor
//! in a browser has none, since a page cannot listen on a port.

use std::collections::BTreeMap;
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

use dls_format::PartKind;
use dls_parts::io::SerialPort;
use eframe::egui;

use super::EditorApp;

/// Lines kept in a terminal window.
const MAX_LINES: usize = 2000;

/// Terminal windows and bridges, by part name.
#[derive(Default)]
pub(super) struct Terminals {
    by_name: BTreeMap<String, Terminal>,
}

#[derive(Default)]
struct Terminal {
    screen: Screen,
    open: bool,
    bridge: Option<Bridge>,
}

/// The text a terminal shows: a glass teletype, with carriage return,
/// line feed, backspace and tab.
#[derive(Default)]
pub(super) struct Screen {
    lines: Vec<String>,
    /// The last byte was a carriage return (so a line feed after it adds
    /// no second line).
    after_cr: bool,
}

impl Screen {
    pub(super) fn feed(&mut self, bytes: &[u8]) {
        if self.lines.is_empty() {
            self.lines.push(String::new());
        }
        for &b in bytes {
            // Some machines set bit 7 on every character.
            let b = b & 0x7f;
            let after_cr = std::mem::take(&mut self.after_cr);
            match b {
                b'\r' => {
                    self.lines.push(String::new());
                    self.after_cr = true;
                }
                b'\n' if after_cr => {}
                b'\n' => self.lines.push(String::new()),
                0x08 | 0x7f => {
                    self.lines.last_mut().unwrap().pop();
                }
                b'\t' => {
                    let line = self.lines.last_mut().unwrap();
                    let n = 8 - line.chars().count() % 8;
                    line.extend(std::iter::repeat_n(' ', n));
                }
                0x20..=0x7e => self.lines.last_mut().unwrap().push(b as char),
                _ => {}
            }
        }
        if self.lines.len() > MAX_LINES {
            self.lines.drain(..self.lines.len() - MAX_LINES);
        }
    }

    pub(super) fn text(&self) -> String {
        self.lines.join("\n")
    }
}

/// A TCP listener and its client, speaking just enough telnet.
struct Bridge {
    port: u16,
    listener: Result<TcpListener, String>,
    client: Option<TcpStream>,
    telnet: Telnet,
}

impl Bridge {
    fn new(port: u16) -> Bridge {
        // A page cannot listen on a TCP port.
        let listener = if cfg!(target_arch = "wasm32") {
            Err("only in the desktop editor".to_string())
        } else {
            TcpListener::bind(("127.0.0.1", port))
                .and_then(|l| l.set_nonblocking(true).map(|_| l))
                .map_err(|e| e.to_string())
        };
        Bridge { port, listener, client: None, telnet: Telnet::default() }
    }

    /// Takes a waiting client, and the bytes it sent.
    fn poll(&mut self) -> Vec<u8> {
        if self.client.is_none()
            && let Ok(listener) = &self.listener
            && let Ok((mut stream, _)) = listener.accept()
        {
            // The terminal echoes and sends each key as typed: the server
            // will echo, and suppress go-ahead.
            let ok = stream.set_nonblocking(true).is_ok()
                && stream.set_nodelay(true).is_ok()
                && stream.write_all(&[255, 251, 1, 255, 251, 3]).is_ok();
            if ok {
                self.client = Some(stream);
                self.telnet = Telnet::default();
            }
        }
        let mut got = Vec::new();
        let Some(stream) = &mut self.client else { return got };
        let mut buf = [0u8; 4096];
        loop {
            match stream.read(&mut buf) {
                Ok(0) => {
                    self.client = None;
                    break;
                }
                Ok(n) => got.extend(self.telnet.strip(&buf[..n])),
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(_) => {
                    self.client = None;
                    break;
                }
            }
        }
        got
    }

    fn send(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let Some(stream) = &mut self.client else { return };
        // A literal 255 is doubled in telnet.
        let mut out = Vec::with_capacity(bytes.len());
        for &b in bytes {
            out.push(b);
            if b == 255 {
                out.push(255);
            }
        }
        if stream.write_all(&out).is_err() {
            self.client = None;
        }
    }

    fn status(&self) -> String {
        match (&self.listener, &self.client) {
            (Err(e), _) => format!("telnet port {}: {e}", self.port),
            (Ok(_), Some(_)) => format!("telnet localhost {}: connected", self.port),
            (Ok(_), None) => format!("telnet localhost {}: waiting", self.port),
        }
    }
}

/// Removes telnet commands from what a client sends.
#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Telnet {
    #[default]
    Data,
    /// After a carriage return: the line feed or NUL a client adds is
    /// dropped.
    Cr,
    /// After IAC.
    Command,
    /// After IAC and a WILL, WONT, DO or DONT: its option is next.
    Option,
    /// Inside a subnegotiation, until IAC SE.
    Sub,
    SubCommand,
}

impl Telnet {
    pub(super) fn strip(&mut self, bytes: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        for &b in bytes {
            *self = match (*self, b) {
                (Telnet::Data | Telnet::Cr, 255) => Telnet::Command,
                (Telnet::Cr, b'\n' | 0) => Telnet::Data,
                (Telnet::Data | Telnet::Cr, b) => {
                    out.push(b);
                    if b == b'\r' { Telnet::Cr } else { Telnet::Data }
                }
                (Telnet::Command, 255) => {
                    out.push(255);
                    Telnet::Data
                }
                (Telnet::Command, 250) => Telnet::Sub,
                (Telnet::Command, 251..=254) => Telnet::Option,
                (Telnet::Command | Telnet::Option, _) => Telnet::Data,
                (Telnet::Sub, 255) => Telnet::SubCommand,
                (Telnet::Sub, _) => Telnet::Sub,
                (Telnet::SubCommand, 240) => Telnet::Data,
                (Telnet::SubCommand, _) => Telnet::Sub,
            };
        }
        out
    }
}

impl EditorApp {
    /// Moves bytes between the circuit's serial ports, their windows and
    /// their telnet clients, and draws the windows.
    pub(super) fn serial_windows(&mut self, ctx: &egui::Context) {
        let Some(sim) = self.session.sim() else { return };
        let ports: Vec<(String, dls_core::PartId)> =
            sim.parts_of_type("serial").into_iter().map(|id| (sim.part_name(id).to_string(), id)).collect();
        self.terminals.by_name.retain(|name, _| ports.iter().any(|(n, _)| n == name));
        for (i, (name, id)) in ports.into_iter().enumerate() {
            let tcp = match self.doc.part(&name).map(|e| &e.kind) {
                Some(PartKind::Chip { params, .. }) => {
                    params.get("tcp").and_then(|t| t.trim().parse::<u16>().ok())
                }
                _ => None,
            };
            let term = self
                .terminals
                .by_name
                .entry(name.clone())
                .or_insert_with(|| Terminal { open: true, ..Default::default() });
            if term.bridge.as_ref().map(|b| b.port) != tcp {
                term.bridge = tcp.map(Bridge::new);
            }
            let mut to_circuit = term.bridge.as_mut().map(Bridge::poll).unwrap_or_default();
            let Some(sim) = self.session.sim_mut() else { return };
            let Some(port) = sim.component_mut(id).and_then(|c| c.downcast_mut::<SerialPort>()) else {
                continue;
            };
            let received = port.take_received();
            let (config, errors) = (port.config(), port.errors());
            term.screen.feed(&received);
            if let Some(bridge) = &mut term.bridge {
                bridge.send(&received);
                // Keep listening while the circuit is idle.
                ctx.request_repaint_after(Duration::from_millis(50));
            }
            if term.open {
                let at = self.canvas_rect.right_top()
                    + egui::vec2(-500.0 - 24.0 * i as f32, 16.0 + 24.0 * i as f32);
                let parity = match config.parity {
                    dls_parts::io::serial::Parity::None => 'N',
                    dls_parts::io::serial::Parity::Even => 'E',
                    dls_parts::io::serial::Parity::Odd => 'O',
                    dls_parts::io::serial::Parity::Mark => 'M',
                    dls_parts::io::serial::Parity::Space => 'S',
                };
                let mut status =
                    format!("{} baud {}{}{}", config.baud, config.data_bits, parity, config.stop_bits);
                if errors > 0 {
                    status.push_str(&format!(", {errors} bad frames"));
                }
                if let Some(bridge) = &term.bridge {
                    status.push_str(&format!(" · {}", bridge.status()));
                }
                let mut open = true;
                egui::Window::new(format!("Serial: {name}"))
                    .id(egui::Id::unique(("serial", &name)))
                    .open(&mut open)
                    .default_pos(at)
                    .default_size([480.0, 300.0])
                    .resizable(true)
                    .show(ctx, |ui| {
                        ui.weak(&status);
                        let frame = egui::Frame::canvas(ui.style()).inner_margin(6.0);
                        let rect = frame
                            .show(ui, |ui| {
                                egui::ScrollArea::vertical()
                                    .stick_to_bottom(true)
                                    .auto_shrink([false, false])
                                    .max_height(ui.available_height() - 24.0)
                                    .show(ui, |ui| {
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(term.screen.text()).monospace(),
                                            )
                                            .extend(),
                                        );
                                    });
                            })
                            .response
                            .rect;
                        // A stable id, so the focus stays from frame to frame.
                        let response =
                            ui.interact(rect, egui::Id::unique(("terminal", &name)), egui::Sense::click());
                        if response.clicked() {
                            response.request_focus();
                        }
                        if response.has_focus() {
                            let filter = egui::EventFilter {
                                tab: true,
                                horizontal_arrows: true,
                                vertical_arrows: true,
                                escape: true,
                            };
                            ui.memory_mut(|m| m.set_focus_lock_filter(response.id, filter));
                            to_circuit.extend(ui.input(|i| crate::devices::keys_typed(&i.events)));
                            ui.painter().rect_stroke(
                                response.rect,
                                0.0,
                                ui.visuals().selection.stroke,
                                egui::StrokeKind::Outside,
                            );
                            ui.weak("Typing goes to the circuit. Click elsewhere to stop.");
                        } else {
                            ui.weak("Click the terminal to type to the circuit.");
                        }
                    });
                term.open = open;
            }
            if !to_circuit.is_empty() {
                self.session.operate(id, move |port: &mut SerialPort| port.send(&to_circuit));
            }
        }
    }

    /// What a serial port's terminal window shows.
    pub fn terminal_text(&self, name: &str) -> Option<String> {
        self.terminals.by_name.get(name).map(|t| t.screen.text())
    }

    /// Opens the terminal window of `name` if it was closed.
    pub(super) fn show_terminal(&mut self, name: &str) {
        if let Some(t) = self.terminals.by_name.get_mut(name) {
            t.open = true;
        }
    }

    /// Opens the terminal windows that were closed.
    pub(super) fn show_terminals(&mut self) {
        for t in self.terminals.by_name.values_mut() {
            t.open = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_screen_handles_line_endings_and_backspace() {
        let mut s = Screen::default();
        s.feed(b"\\\r\nHELLX\x08O\rA\n\nB\tC");
        assert_eq!(s.text(), "\\\nHELLO\nA\n\nB       C");
        s.feed(&[0xc1, 0xc2]);
        assert!(s.text().ends_with("CAB"), "bit 7 is dropped");
    }

    #[test]
    fn telnet_commands_are_stripped() {
        let mut t = Telnet::default();
        let got =
            t.strip(&[b'a', 255, 253, 1, b'b', 255, 255, 255, 250, 31, 0, 80, 255, 240, b'c', b'\r', 0]);
        assert_eq!(got, [b'a', b'b', 255, b'c', b'\r']);
        assert_eq!(t.strip(b"\r\nx"), b"\rx");
    }

    #[test]
    fn a_bridge_carries_bytes_both_ways() {
        // Port 0: the system picks a free one.
        let mut bridge = Bridge::new(0);
        let port = bridge.listener.as_ref().unwrap().local_addr().unwrap().port();
        let mut client = TcpStream::connect(("127.0.0.1", port)).unwrap();
        client.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        // The listener may need a moment to see the client.
        let mut got = Vec::new();
        for _ in 0..100 {
            got.extend(bridge.poll());
            if bridge.client.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(bridge.client.is_some());
        let mut hello = [0u8; 6];
        client.read_exact(&mut hello).unwrap();
        assert_eq!(hello, [255, 251, 1, 255, 251, 3], "will echo, will suppress go-ahead");
        client.write_all(b"hi\r\n").unwrap();
        for _ in 0..100 {
            got.extend(bridge.poll());
            if got.len() >= 3 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(got, b"hi\r");
        bridge.send(b"ok");
        let mut reply = [0u8; 2];
        client.read_exact(&mut reply).unwrap();
        assert_eq!(&reply, b"ok");
    }
}
