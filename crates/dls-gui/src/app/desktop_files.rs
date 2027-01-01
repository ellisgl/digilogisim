//! Asking the desktop for a file without stopping the window.
//!
//! A native file dialog is modal and blocks the thread that waits on it,
//! so waiting on the UI thread stops the window drawing: it stands there
//! frozen, still showing the menu the user opened the dialog from. Each
//! dialog is instead started on the UI thread, which is where the
//! platforms want it started, and waited for on another, so the window
//! carries on drawing; what the user picks arrives here for a later
//! frame, as it does in [`super::browser_files`], which the browser
//! leaves no choice about.
//!
//! Because the window stays live, the circuit can change while a dialog
//! is up, so whatever the answer is for travels with it: the action to
//! take once the circuit is saved, the picture as it was when the user
//! asked to export it, or which folder of the compile window was being
//! chosen.

use std::cell::RefCell;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::thread::LocalKey;

use eframe::egui;

use super::Pending;

/// A dialog in flight: what it will answer with, which is nothing if the
/// user cancels it, and what its answer is for.
type Slot<T> = Option<(Receiver<Option<PathBuf>>, T)>;

/// Which folder of the compile window is being chosen.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Folder {
    /// Where to write the program's crate.
    Out,
    /// The Digilogisim source to build it against.
    Source,
}

thread_local! {
    static OPENED: RefCell<Slot<()>> = const { RefCell::new(None) };
    static SUBCIRCUIT: RefCell<Slot<()>> = const { RefCell::new(None) };
    static PLUGIN: RefCell<Slot<()>> = const { RefCell::new(None) };
    static SAVING: RefCell<Slot<Option<Pending>>> = const { RefCell::new(None) };
    static PICTURE: RefCell<Slot<Vec<u8>>> = const { RefCell::new(None) };
    static WAVES: RefCell<Slot<Vec<u8>>> = const { RefCell::new(None) };
    static FOLDER: RefCell<Slot<Folder>> = const { RefCell::new(None) };
    static IMPORT: RefCell<Slot<()>> = const { RefCell::new(None) };
    static IMPORT_OUT: RefCell<Slot<()>> = const { RefCell::new(None) };
    static IMPORT_LIBRARY: RefCell<Slot<()>> = const { RefCell::new(None) };
}

/// A dialog for circuit files.
fn circuits() -> rfd::AsyncFileDialog {
    rfd::AsyncFileDialog::new().add_filter("Digilogisim circuit", &["ron"])
}

/// Asks the user for a circuit file to open; it arrives through
/// [`take_opened`].
pub fn open(ctx: egui::Context) {
    pick(&OPENED, circuits().pick_file(), (), ctx);
}

/// Asks the user for a circuit file to use as a subcircuit; it arrives
/// through [`take_subcircuit`].
pub fn pick_subcircuit(ctx: egui::Context) {
    pick(&SUBCIRCUIT, circuits().pick_file(), (), ctx);
}

/// Asks the user for a plugin's module; it arrives through
/// [`take_plugin`].
pub fn pick_plugin(ctx: egui::Context) {
    let dialog = rfd::AsyncFileDialog::new().add_filter("Plugin (WASM module)", &["wasm"]);
    pick(&PLUGIN, dialog.pick_file(), (), ctx);
}

/// Asks the user where to save the circuit, which is called `name` for
/// now, and what to do once it is saved; both arrive through
/// [`take_save_path`]. An example gets a copy of the user's own, which
/// the dialog suggests to put in the folder `own`.
pub fn save_as(name: &str, own: Option<PathBuf>, then: Option<Pending>, ctx: egui::Context) {
    let mut dialog = circuits().set_file_name(format!("{name}.ron"));
    if let Some(folder) = own {
        dialog = dialog.set_title("Save the example as a circuit of your own").set_directory(folder);
    }
    pick(&SAVING, dialog.save_file(), then, ctx);
}

/// Asks the user where to save a picture of the circuit, called `name`
/// and of the type `extension`. It and `data` arrive through
/// [`take_picture`].
pub fn export_picture(name: &str, extension: &str, data: Vec<u8>, ctx: egui::Context) {
    let dialog =
        rfd::AsyncFileDialog::new().add_filter(extension.to_uppercase(), &[extension]).set_file_name(name);
    pick(&PICTURE, dialog.save_file(), data, ctx);
}

/// Asks the user where to save waveforms as the VCD file `name`. It and
/// `data` arrive through [`take_waves`].
pub fn save_waves(name: &str, data: Vec<u8>, ctx: egui::Context) {
    let dialog = rfd::AsyncFileDialog::new().add_filter("Waveforms (VCD)", &["vcd"]).set_file_name(name);
    pick(&WAVES, dialog.save_file(), data, ctx);
}

/// Where the user said to save waveforms since the last call, and the
/// file's contents.
pub fn take_waves() -> Option<(PathBuf, Vec<u8>)> {
    take(&WAVES)
}

/// Asks the user for `which` folder of the compile window, with `title`;
/// it arrives through [`take_folder`].
pub fn pick_folder(title: &str, which: Folder, ctx: egui::Context) {
    let dialog = rfd::AsyncFileDialog::new().set_title(title);
    pick(&FOLDER, dialog.pick_folder(), which, ctx);
}

/// Asks the user for a circuit of another simulator; it arrives through
/// [`take_import`].
pub fn pick_import(ctx: egui::Context) {
    let dialog = rfd::AsyncFileDialog::new().add_filter("Digital or Logisim circuit", &["dig", "circ"]);
    pick(&IMPORT, dialog.pick_file(), (), ctx);
}

/// Asks the user where to write what was imported; it arrives through
/// [`take_import_out`].
pub fn pick_import_out(ctx: egui::Context) {
    let dialog = rfd::AsyncFileDialog::new().set_title("Where to write the circuits");
    pick(&IMPORT_OUT, dialog.pick_folder(), (), ctx);
}

/// Asks the user for a folder with circuits that the imported one uses; it
/// arrives through [`take_import_library`].
pub fn pick_import_library(ctx: egui::Context) {
    let dialog = rfd::AsyncFileDialog::new().set_title("Where the circuits it uses are");
    pick(&IMPORT_LIBRARY, dialog.pick_folder(), (), ctx);
}

/// The file the user picked to import since the last call, if any.
pub fn take_import() -> Option<PathBuf> {
    take(&IMPORT).map(|(path, ())| path)
}

/// Where the user said to write what is imported since the last call.
pub fn take_import_out() -> Option<PathBuf> {
    take(&IMPORT_OUT).map(|(path, ())| path)
}

/// The folder the user picked to look in since the last call, if any.
pub fn take_import_library() -> Option<PathBuf> {
    take(&IMPORT_LIBRARY).map(|(path, ())| path)
}

/// The file the user picked to open since the last call, if any.
pub fn take_opened() -> Option<PathBuf> {
    take(&OPENED).map(|(path, ())| path)
}

/// The file the user picked as a subcircuit since the last call, if any.
pub fn take_subcircuit() -> Option<PathBuf> {
    take(&SUBCIRCUIT).map(|(path, ())| path)
}

/// The module the user picked as a plugin since the last call, if any.
pub fn take_plugin() -> Option<PathBuf> {
    take(&PLUGIN).map(|(path, ())| path)
}

/// Where the user said to save the circuit since the last call, and what
/// to do once it is saved.
pub fn take_save_path() -> Option<(PathBuf, Option<Pending>)> {
    take(&SAVING)
}

/// Where the user said to save a picture since the last call, and the
/// picture to write there.
pub fn take_picture() -> Option<(PathBuf, Vec<u8>)> {
    take(&PICTURE)
}

/// The folder the user picked since the last call, and which it is for.
pub fn take_folder() -> Option<(PathBuf, Folder)> {
    take(&FOLDER)
}

/// Puts `dialog` up and has `slot` answered, along with `with`, when the
/// user is done with it. Nothing while that slot's dialog is already up,
/// a platform's dialog being one at a time.
fn pick<T: 'static>(
    slot: &'static LocalKey<RefCell<Slot<T>>>,
    dialog: impl Future<Output = Option<rfd::FileHandle>> + Send + 'static,
    with: T,
    ctx: egui::Context,
) {
    if slot.with(|s| s.borrow().is_some()) {
        return;
    }
    let (answer, waiting) = channel();
    // `dialog` was built on the UI thread, where the platforms want
    // dialogs started, and is waited for here: see the module's note.
    std::thread::spawn(move || {
        let picked = pollster::block_on(dialog);
        let _ = answer.send(picked.map(|f| f.path().to_path_buf()));
        // The frame that reads it is drawn whenever the window next
        // would be, which may be never while nothing else moves.
        ctx.request_repaint();
    });
    slot.with(|s| *s.borrow_mut() = Some((waiting, with)));
}

/// What `slot`'s dialog answered with, and what it was for, taking them.
/// `None` while it is still up, for a dialog the user cancelled, and for
/// one that went away without answering.
fn take<T: 'static>(slot: &'static LocalKey<RefCell<Slot<T>>>) -> Option<(PathBuf, T)> {
    slot.with(|s| {
        let mut slot = s.borrow_mut();
        let answer = match slot.as_ref()?.0.try_recv() {
            Ok(picked) => picked,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => None,
        };
        let (_, with) = slot.take().expect("the slot was there a moment ago");
        Some((answer?, with))
    })
}

/// Saves a picture the user has said where to put.
pub fn write_picture(path: &Path, data: &[u8]) -> Result<String, String> {
    match std::fs::write(path, data) {
        Ok(()) => Ok(path.display().to_string()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each test runs on its own thread, so each has its own slots.
    fn waiting_on<T: 'static>(
        slot: &'static LocalKey<RefCell<Slot<T>>>,
        with: T,
    ) -> std::sync::mpsc::Sender<Option<PathBuf>> {
        let (answer, waiting) = channel();
        slot.with(|s| *s.borrow_mut() = Some((waiting, with)));
        answer
    }

    #[test]
    fn a_file_picked_is_taken_once() {
        let answer = waiting_on(&OPENED, ());
        assert_eq!(take_opened(), None, "nothing while the dialog is still up");
        answer.send(Some(PathBuf::from("counter.ron"))).unwrap();
        assert_eq!(take_opened(), Some(PathBuf::from("counter.ron")));
        assert_eq!(take_opened(), None, "the file is opened once, not every frame after");
    }

    #[test]
    fn a_cancelled_dialog_opens_nothing_and_is_no_longer_up() {
        let answer = waiting_on(&OPENED, ());
        answer.send(None).unwrap();
        assert_eq!(take_opened(), None);
        assert!(OPENED.with(|s| s.borrow().is_none()), "another dialog can be put up");
    }

    #[test]
    fn a_dialog_that_goes_away_without_answering_is_forgotten() {
        drop(waiting_on(&SUBCIRCUIT, ()));
        assert_eq!(take_subcircuit(), None);
        assert!(SUBCIRCUIT.with(|s| s.borrow().is_none()), "another dialog can be put up");
    }

    #[test]
    fn what_a_save_is_for_comes_back_with_where_to_save() {
        let answer = waiting_on(&SAVING, Some(Pending::Quit));
        answer.send(Some(PathBuf::from("a.ron"))).unwrap();
        let (path, then) = take_save_path().expect("the dialog answered");
        assert_eq!(path, PathBuf::from("a.ron"));
        assert!(matches!(then, Some(Pending::Quit)), "the circuit is saved, and then it quits");
    }

    #[test]
    fn a_cancelled_save_drops_what_it_was_for() {
        let answer = waiting_on(&SAVING, Some(Pending::Quit));
        answer.send(None).unwrap();
        assert!(take_save_path().is_none(), "cancelling the dialog cancels the quit with it");
        assert!(SAVING.with(|s| s.borrow().is_none()));
    }

    #[test]
    fn a_picture_waits_as_it_was_when_it_was_asked_for() {
        let answer = waiting_on(&PICTURE, vec![1, 2, 3]);
        answer.send(Some(PathBuf::from("a.png"))).unwrap();
        assert_eq!(take_picture(), Some((PathBuf::from("a.png"), vec![1, 2, 3])));
    }

    #[test]
    fn a_folder_comes_back_knowing_which_it_is() {
        let answer = waiting_on(&FOLDER, Folder::Source);
        answer.send(Some(PathBuf::from("/src"))).unwrap();
        assert_eq!(take_folder(), Some((PathBuf::from("/src"), Folder::Source)));
    }
}
