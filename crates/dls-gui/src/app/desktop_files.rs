//! Asking the desktop for a file without stopping the window.
//!
//! A native file dialog is modal and blocks the thread that waits on it,
//! so waiting on the UI thread stops the window drawing: it stands there
//! frozen, still showing the menu the user opened the dialog from. The
//! dialog is instead started on the UI thread, which is where the
//! platforms want it started, and waited for on another, so the window
//! carries on drawing; what the user picks arrives here for the next
//! frame, as it does in [`super::browser_files`], which the browser
//! leaves no choice about.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::thread::LocalKey;

use eframe::egui;

/// A dialog in flight, waiting to answer with the file picked, or with
/// nothing if the user cancelled it.
type Slot = Option<Receiver<Option<PathBuf>>>;

thread_local! {
    static OPENED: RefCell<Slot> = const { RefCell::new(None) };
    static SUBCIRCUIT: RefCell<Slot> = const { RefCell::new(None) };
}

/// Asks the user for a circuit file to open; it arrives through
/// [`take_opened`].
pub fn open(ctx: egui::Context) {
    pick(&OPENED, ctx);
}

/// Asks the user for a circuit file to use as a subcircuit; it arrives
/// through [`take_subcircuit`].
pub fn pick_subcircuit(ctx: egui::Context) {
    pick(&SUBCIRCUIT, ctx);
}

/// The file the user picked to open since the last call, if any.
pub fn take_opened() -> Option<PathBuf> {
    take(&OPENED)
}

/// The file the user picked as a subcircuit since the last call, if any.
pub fn take_subcircuit() -> Option<PathBuf> {
    take(&SUBCIRCUIT)
}

/// Puts a dialog up and has `slot` answered when the user is done with
/// it. Nothing while that slot's dialog is already up.
fn pick(slot: &'static LocalKey<RefCell<Slot>>, ctx: egui::Context) {
    if slot.with(|s| s.borrow().is_some()) {
        return;
    }
    // Started here, on the UI thread, and waited for on another: see the
    // module's note.
    let dialog = rfd::AsyncFileDialog::new().add_filter("Digilogisim circuit", &["ron"]).pick_file();
    let (answer, rx) = channel();
    std::thread::spawn(move || {
        let picked = pollster::block_on(dialog);
        let _ = answer.send(picked.map(|f| f.path().to_path_buf()));
        // The frame that reads it is drawn whenever the window next
        // would be, which may be never while nothing else moves.
        ctx.request_repaint();
    });
    slot.with(|s| *s.borrow_mut() = Some(rx));
}

/// What `slot`'s dialog answered with, taking it. `None` while it is
/// still up, for a dialog the user cancelled, and for one that went away
/// without answering.
fn take(slot: &'static LocalKey<RefCell<Slot>>) -> Option<PathBuf> {
    slot.with(|s| {
        let mut slot = s.borrow_mut();
        let answer = match slot.as_ref()?.try_recv() {
            Ok(picked) => picked,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => None,
        };
        *slot = None;
        answer
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each test runs on its own thread, so each has its own slots.
    fn waiting_on(slot: &'static LocalKey<RefCell<Slot>>) -> std::sync::mpsc::Sender<Option<PathBuf>> {
        let (answer, rx) = channel();
        slot.with(|s| *s.borrow_mut() = Some(rx));
        answer
    }

    #[test]
    fn a_file_picked_is_taken_once() {
        let answer = waiting_on(&OPENED);
        assert_eq!(take_opened(), None, "nothing while the dialog is still up");
        answer.send(Some(PathBuf::from("counter.ron"))).unwrap();
        assert_eq!(take_opened(), Some(PathBuf::from("counter.ron")));
        assert_eq!(take_opened(), None, "the file is opened once, not every frame after");
    }

    #[test]
    fn a_cancelled_dialog_opens_nothing_and_is_no_longer_up() {
        let answer = waiting_on(&OPENED);
        answer.send(None).unwrap();
        assert_eq!(take_opened(), None);
        assert!(OPENED.with(|s| s.borrow().is_none()), "another dialog can be put up");
    }

    #[test]
    fn a_dialog_that_goes_away_without_answering_is_forgotten() {
        drop(waiting_on(&SUBCIRCUIT));
        assert_eq!(take_subcircuit(), None);
        assert!(SUBCIRCUIT.with(|s| s.borrow().is_none()), "another dialog can be put up");
    }
}
