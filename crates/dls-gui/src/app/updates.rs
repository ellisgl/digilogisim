//! Help > Check for updates: looks on GitHub for a newer release, once a
//! day if the user agreed to that, shows what is new in it, and installs it
//! if they want that (see [`install`]).
//!
//! The request says nothing of the user, their version or their circuits.

use std::io::Read;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use eframe::egui;

use super::install::{self, Archive, Installed, Installer, Progress};
use super::{EditorApp, Pending, UpdateSettings};

const REPOSITORY: &str = "https://github.com/ellisgl/digilogisim";
const LATEST: &str = "https://api.github.com/repos/ellisgl/digilogisim/releases/latest";

/// How long to wait after a check, in seconds, and after one that failed.
const DAY: u64 = 24 * 60 * 60;
const HOUR: u64 = 60 * 60;

/// A version number, as in `0.28.0`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version([u32; 3]);

impl Version {
    /// This program's.
    fn own() -> Version {
        Version::parse(env!("CARGO_PKG_VERSION")).expect("the workspace's version has three numbers")
    }

    /// Reads `0.28.0`, or a tag such as `v0.28.0`.
    pub fn parse(text: &str) -> Option<Version> {
        let mut numbers = text.strip_prefix('v').unwrap_or(text).split('.').map(str::parse);
        let mut next = || numbers.next()?.ok();
        let version = Version([next()?, next()?, next()?]);
        numbers.next().is_none().then_some(version)
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let [major, minor, patch] = self.0;
        write!(f, "{major}.{minor}.{patch}")
    }
}

/// A release of Digilogisim.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    /// Its release notes, in Markdown.
    pub notes: String,
    /// The download for this system, if it has one with a checksum.
    pub archive: Option<Archive>,
}

impl Release {
    /// Reads GitHub's description of a release.
    fn parse(json: &str) -> Result<Release, String> {
        #[derive(serde::Deserialize)]
        struct Described {
            tag_name: String,
            #[serde(default)]
            body: Option<String>,
            #[serde(default)]
            assets: Vec<Asset>,
        }
        #[derive(serde::Deserialize)]
        struct Asset {
            name: String,
            size: u64,
            #[serde(default)]
            digest: Option<String>,
            browser_download_url: String,
        }
        let release: Described =
            serde_json::from_str(json).map_err(|e| format!("GitHub's answer makes no sense: {e}"))?;
        let version = Version::parse(&release.tag_name)
            .ok_or_else(|| format!("the latest release is called {:?}", release.tag_name))?;
        let name = install::TARGET.map(|target| install::archive_name(&version.to_string(), target));
        let archive = release.assets.into_iter().find(|asset| Some(&asset.name) == name.as_ref());
        let archive = archive.and_then(|asset| {
            let sha256 = asset.digest?.strip_prefix("sha256:")?.to_ascii_lowercase();
            let url = asset.browser_download_url;
            let ours = url.starts_with(&format!("{REPOSITORY}/releases/download/"));
            ours.then_some(Archive { url, size: asset.size, sha256 })
        });
        Ok(Release { version, notes: release.body.unwrap_or_default(), archive })
    }

    /// Its page on GitHub.
    fn page(&self) -> String {
        format!("{REPOSITORY}/releases/tag/v{}", self.version)
    }
}

/// What goes online, and waits `whole` at most for all of an answer.
fn agent(whole: Option<Duration>) -> ureq::Agent {
    use ureq::tls::TlsConfig;
    // Deprecated for its lack of post-quantum algorithms, which this public
    // page does not need. The other one takes more than a C compiler to build.
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    let tls = TlsConfig::builder().unversioned_rustls_crypto_provider(Arc::new(provider)).build();
    ureq::Agent::config_builder()
        .https_only(true)
        .timeout_global(whole)
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(20)))
        // GitHub wants a name. This one is the same for everyone.
        .user_agent("digilogisim")
        .tls_config(tls)
        .build()
        .into()
}

/// Asks GitHub for the latest release.
fn ask_github() -> Result<Release, String> {
    let agent = agent(Some(Duration::from_secs(20)));
    let answer = agent.get(LATEST).header("Accept", "application/vnd.github+json").call();
    let mut answer = answer.map_err(|e| e.to_string())?;
    let text = answer.body_mut().with_config().limit(1 << 20).read_to_string();
    Release::parse(&text.map_err(|e| e.to_string())?)
}

/// Starts the download of `archive`.
fn open_on_github(archive: &Archive) -> Result<Box<dyn Read>, String> {
    let answer = agent(None).get(&archive.url).call().map_err(|e| e.to_string())?;
    Ok(Box::new(answer.into_body().into_reader()))
}

/// The editor to start when this one has ended, for a restart.
static RESTART: Mutex<Option<Command>> = Mutex::new(None);

/// Starts the new version, if the user asked to restart. To be called when
/// the window is closed and the settings are saved.
pub fn restart_if_asked() -> Result<(), String> {
    let Some(mut command) = RESTART.lock().unwrap().take() else { return Ok(()) };
    command.spawn().map(drop).map_err(|e| format!("could not start the new version: {e}"))
}

/// Gets the latest release; not called on the UI thread.
type Source = Arc<dyn Fn() -> Result<Release, String> + Send + Sync>;

/// What comes of an installation.
type Outcome = Result<Installed, String>;

/// The state of checking for updates.
#[derive(Default)]
pub(super) struct Updates {
    /// Where to ask. Without one, as in tests, nothing is ever checked.
    source: Option<Source>,
    pub settings: UpdateSettings,
    /// No check by itself before this time, in seconds since 1970.
    not_before: u64,
    /// The check under way, and whether the user asked for it.
    checking: Option<(Receiver<Result<Release, String>>, bool)>,
    /// The newer release to show.
    found: Option<Release>,
    /// What can install it, or why nothing can. Found out when there is
    /// something to install.
    installer: Option<Result<Installer, String>>,
    /// The installation under way.
    installing: Option<(Arc<Progress>, Receiver<Outcome>)>,
    /// The version that was installed, to be started.
    installed: Option<(Version, Installed)>,
    /// The user was told of that, and will restart later.
    hidden: bool,
    /// Why the last installation failed.
    failed: Option<String>,
}

impl Updates {
    pub fn on_github(settings: UpdateSettings) -> Updates {
        Updates { source: Some(Arc::new(ask_github)), settings, ..Updates::default() }
    }

    /// Starts a check, which the user asked for or not.
    fn check(&mut self, asked: bool, ctx: &egui::Context) {
        let Some(source) = self.source.clone() else { return };
        if let Some((_, by_user)) = &mut self.checking {
            *by_user |= asked;
            return;
        }
        let (send, receive) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = send.send(source());
            ctx.request_repaint();
        });
        self.checking = Some((receive, asked));
    }

    /// Starts the day's check if it is time at `now`.
    fn check_daily(&mut self, now: u64, ctx: &egui::Context) {
        // (A check in the future is one from before the clock was set.)
        let checked = Some(self.settings.checked).filter(|&t| t <= now).unwrap_or(0);
        if self.settings.daily == Some(true) && now >= self.not_before && now - checked >= DAY {
            self.not_before = now + HOUR;
            self.check(false, ctx);
        }
    }

    /// Starts to install `release`.
    fn install(&mut self, release: &Release, ctx: &egui::Context) {
        let (Some(Ok(installer)), Some(archive)) = (self.installer.clone(), release.archive.clone()) else {
            return;
        };
        self.failed = None;
        let progress = Arc::new(Progress::default());
        let (send, receive) = channel();
        let (version, shared, ctx) = (release.version.to_string(), progress.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = send.send(installer.install(&version, &archive, &shared));
            ctx.request_repaint();
        });
        self.installing = Some((progress, receive));
    }

    /// Takes what came of the installation, if it has ended.
    fn take_installed(&mut self) {
        let Some((_, result)) = &self.installing else { return };
        let result = match result.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("it stopped".into()),
        };
        self.installing = None;
        match (result, self.found.take()) {
            (Ok(installed), Some(release)) => self.installed = Some((release.version, installed)),
            (Err(e), release) => {
                self.failed = Some(e);
                self.found = release;
            }
            (Ok(_), None) => unreachable!("what is being installed is shown until it is"),
        }
    }

    /// Stops an installation, or waits for the end of it if files are being
    /// replaced: the program is about to end.
    pub fn finish(&mut self) {
        if let Some((progress, result)) = self.installing.take()
            && !progress.cancel()
        {
            let _ = result.recv();
        }
    }

    /// Has the version that was installed started with the circuit at
    /// `path`, when this one has ended.
    pub fn restart(&self, path: Option<&Path>) {
        let Some((_, installed)) = &self.installed else { return };
        let mut command = Command::new(&installed.program);
        if let Some(path) = path {
            command.arg("--").arg(path);
        }
        *RESTART.lock().unwrap() = Some(command);
    }

    /// Takes the answer to a check, if there is one. Gives what to tell
    /// the user, and whether that is an error.
    fn take_answer(&mut self, now: u64) -> Option<(String, bool)> {
        let (answer, asked) = self.checking.as_ref()?;
        let asked = *asked;
        let answer = match answer.try_recv() {
            Ok(answer) => answer,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err("it stopped".into()),
        };
        self.checking = None;
        let release = match answer {
            Ok(release) => release,
            // One the user did not ask for is no news if it fails.
            Err(e) => return asked.then(|| (format!("Could not check for updates: {e}"), true)),
        };
        self.settings.checked = now;
        if release.version <= Version::own() {
            return asked.then(|| (format!("Digilogisim {} is the latest version", Version::own()), false));
        }
        // (While one is being installed, that is the one to show.)
        if self.installing.is_some() {
            return asked.then(|| ("A new version is being installed".into(), false));
        }
        if let Some((version, _)) = self.installed.as_ref().filter(|(v, _)| *v >= release.version) {
            return asked.then(|| (format!("Version {version} is installed, for the next start"), false));
        }
        let told = asked.then(|| (format!("Found version {}", release.version), false));
        if asked || self.settings.skipped.as_deref() != Some(&release.version.to_string()) {
            self.found = Some(release);
        }
        told
    }
}

/// Seconds since 1970.
fn now() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// `line` of Markdown as plain text: without the marks for bold and code,
/// and with only the text of its links.
fn plain(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(start) = rest.find('[') {
        let link = rest[start..].find("](").and_then(|middle| {
            let end = rest[start + middle..].find(')')?;
            Some((&rest[start + 1..start + middle], &rest[start + middle + end + 1..]))
        });
        let Some((text, after)) = link else { break };
        out.push_str(&rest[..start]);
        out.push_str(text);
        rest = after;
    }
    out.push_str(rest);
    out.replace("**", "").replace('`', "")
}

/// Shows release notes: headings, lists and text.
fn show_notes(ui: &mut egui::Ui, notes: &str) {
    for line in notes.lines().map(str::trim_end).filter(|l| !l.is_empty()) {
        if line.starts_with('#') {
            ui.add_space(4.0);
            ui.strong(plain(line.trim_start_matches('#').trim_start()));
        } else if let Some(item) = line.trim_start().strip_prefix("- ") {
            ui.label(format!("•  {}", plain(item)));
        } else {
            ui.label(plain(line));
        }
    }
}

impl EditorApp {
    /// Checks for updates in `source`, rather than nowhere (for tests).
    pub fn set_update_source(
        &mut self,
        source: impl Fn() -> Result<(String, String), String> + Send + Sync + 'static,
    ) {
        let source = move || {
            let (version, notes) = source()?;
            Ok(Release { version: Version::parse(&version).ok_or("no version")?, notes, archive: None })
        };
        self.updates.source = Some(Arc::new(source));
    }

    /// The Help menu's entries for updates.
    pub(super) fn updates_menu(&mut self, ui: &mut egui::Ui) {
        if ui
            .button("Check for updates")
            .on_hover_text("Ask GitHub whether there is a newer version")
            .clicked()
        {
            self.set_status("Checking for updates...");
            self.updates.check(true, ui.ctx());
        }
        let mut daily = self.updates.settings.daily == Some(true);
        if ui.checkbox(&mut daily, "Check once a day").changed() {
            self.updates.settings.daily = Some(daily);
        }
    }

    /// Checks for updates when it is time, and shows what comes of it.
    pub(super) fn updates_windows(&mut self, ctx: &egui::Context) {
        if self.updates.source.is_none() {
            return;
        }
        self.updates.check_daily(now(), ctx);
        match self.updates.take_answer(now()) {
            Some((text, true)) => self.set_error(text),
            Some((text, false)) => self.set_status(text),
            None => {}
        }
        if self.updates.settings.daily.is_none() {
            self.ask_about_updates(ctx);
        }
        self.show_update(ctx);
    }

    /// Asks, the first time, whether to check every day.
    fn ask_about_updates(&mut self, ctx: &egui::Context) {
        egui::Window::new("Check for updates?")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::RIGHT_BOTTOM, [-16.0, -40.0])
            .show(ctx, |ui| {
                ui.set_max_width(320.0);
                ui.label(
                    "Digilogisim can look for a new version once a day. It asks GitHub for the latest \
                     release, and sends nothing about you or your circuits.",
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Check once a day").clicked() {
                        self.updates.settings.daily = Some(true);
                    }
                    if ui.button("Don't check").clicked() {
                        self.updates.settings.daily = Some(false);
                    }
                });
                ui.weak("You can change this in the Help menu.");
            });
    }

    /// Shows the newer release that was found, or that it was installed.
    fn show_update(&mut self, ctx: &egui::Context) {
        self.updates.take_installed();
        if self.updates.installed.is_some() {
            return self.show_installed(ctx);
        }
        let Some(release) = self.updates.found.clone() else { return };
        let installer = self
            .updates
            .installer
            .get_or_insert_with(|| Installer::here(env!("CARGO_PKG_VERSION"), Arc::new(open_on_github)));
        let can_install = match (installer, &release.archive) {
            (Ok(_), Some(archive)) => Ok(archive.size),
            (Ok(_), None) => Err("it has no download for this system with a checksum".to_string()),
            (Err(e), _) => Err(e.clone()),
        };
        let mut done = false;
        let mut open = true;
        let window = egui::Window::new(format!("Digilogisim {} is out", release.version));
        let window = if self.updates.installing.is_some() { window } else { window.open(&mut open) };
        window
            .collapsible(false)
            .default_width(460.0)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .show(ctx, |ui| {
                ui.label(format!("You have {}.", Version::own()));
                ui.separator();
                egui::ScrollArea::vertical().max_height(320.0).auto_shrink([false, true]).show(ui, |ui| {
                    show_notes(ui, &release.notes);
                });
                ui.separator();
                if let Some((progress, _)) = &self.updates.installing {
                    show_progress(ui, progress, release.archive.as_ref().map_or(0, |a| a.size));
                    return;
                }
                if let Some(e) = &self.updates.failed {
                    ui.colored_label(ui.visuals().error_fg_color, format!("It was not installed: {e}."));
                }
                if let Err(why) = &can_install {
                    ui.weak(format!("It cannot be installed from here: {why}."));
                }
                ui.horizontal(|ui| {
                    if let Ok(size) = can_install {
                        let install = ui.button("Install");
                        let what = format!(
                            "Download {} and put it in the place of this version, which is kept in the \
                             folder \"previous\"",
                            megabytes(size)
                        );
                        if install.on_hover_text(what).clicked() {
                            self.updates.install(&release, ui.ctx());
                        }
                    }
                    if ui.button("Download...").on_hover_text("Open its page on GitHub").clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(release.page()));
                        done = true;
                    }
                    if ui.button("Later").clicked() {
                        done = true;
                    }
                    let skip = ui.button("Skip this version");
                    if skip.on_hover_text("Say nothing until there is a newer one").clicked() {
                        self.updates.settings.skipped = Some(release.version.to_string());
                        done = true;
                    }
                });
            });
        if done || !open {
            self.updates.found = None;
            self.updates.failed = None;
        }
    }

    /// Offers to start the version that was installed.
    fn show_installed(&mut self, ctx: &egui::Context) {
        let Some((version, installed)) = self.updates.installed.clone().filter(|_| !self.updates.hidden)
        else {
            return;
        };
        let mut restart = false;
        egui::Window::new(format!("Digilogisim {version} is installed"))
            .collapsible(false)
            .resizable(false)
            .default_width(460.0)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .show(ctx, |ui| {
                ui.label("It is used from the next start of Digilogisim.");
                ui.label(format!("The version before it is kept in {}.", shown(&installed.previous)));
                if !installed.changed.is_empty() {
                    ui.add_space(4.0);
                    ui.label("These files, which you had changed, are there too:");
                    egui::ScrollArea::vertical().max_height(120.0).show(ui, |ui| {
                        for name in &installed.changed {
                            ui.label(format!("•  {name}"));
                        }
                    });
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    restart = ui.button("Restart now").clicked();
                    self.updates.hidden = ui.button("Later").clicked();
                });
            });
        if restart {
            self.request(Pending::Restart);
        }
    }
}

/// `path` as people write it: Windows has a longer way too.
fn shown(path: &Path) -> String {
    let text = path.display().to_string();
    text.strip_prefix(r"\\?\").map_or(text.clone(), str::to_string)
}

fn megabytes(bytes: u64) -> String {
    format!("{:.0} MB", (bytes as f64 / 1e6).max(1.0))
}

/// Shows how far an installation is, with a button to stop it.
fn show_progress(ui: &mut egui::Ui, progress: &Progress, size: u64) {
    let done = progress.done.load(Ordering::Relaxed);
    let text = if done < size {
        format!("Downloading: {:.0} of {}", done as f64 / 1e6, megabytes(size))
    } else {
        "Installing...".into()
    };
    ui.label(text);
    ui.add(egui::ProgressBar::new(done as f32 / size.max(1) as f32).desired_height(8.0));
    if ui.button("Cancel").clicked() {
        progress.cancel();
    }
    ui.ctx().request_repaint_after(Duration::from_millis(100));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    #[test]
    fn versions_are_compared_as_numbers() {
        assert!(version("v0.28.0") > version("0.27.2"));
        assert!(version("0.9.9") < version("0.10.0"));
        assert_eq!(version("v1.2.3").to_string(), "1.2.3");
        for bad in ["", "v1.2", "1.2.3.4", "1.2.x", "1.2.3-beta"] {
            assert_eq!(Version::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn githubs_answer_is_read() {
        let json = r#"{ "tag_name": "v0.28.0", "name": "Digilogisim v0.28.0", "body": "New", "assets": [] }"#;
        let release = Release::parse(json).unwrap();
        assert_eq!(release, Release { version: version("0.28.0"), notes: "New".into(), archive: None });
        assert_eq!(release.page(), "https://github.com/ellisgl/digilogisim/releases/tag/v0.28.0");
        assert!(Release::parse(r#"{ "tag_name": "v1.0.0", "body": null }"#).is_ok());
        assert!(Release::parse(r#"{ "tag_name": "nightly" }"#).is_err());
        assert!(Release::parse("<html>").is_err());
    }

    #[test]
    fn a_release_has_a_download_for_this_system() {
        let Some(target) = install::TARGET else { return };
        let name = install::archive_name("9.0.0", target);
        let read = |url: &str, digest: &str| {
            let json = format!(
                r#"{{ "tag_name": "v9.0.0", "assets": [
                    {{ "name": "digilogisim_9.0.0_amd64.deb", "size": 1, "browser_download_url": "" }},
                    {{ "name": "{name}", "size": 5, "digest": {digest}, "browser_download_url": "{url}" }}
                ] }}"#
            );
            Release::parse(&json).unwrap().archive
        };
        let url = format!("{REPOSITORY}/releases/download/v9.0.0/{name}");
        let archive = Archive { url: url.clone(), size: 5, sha256: "ab12".into() };
        assert_eq!(read(&url, r#""sha256:AB12""#), Some(archive));
        // Without a checksum, or from elsewhere, it is not installed.
        assert_eq!(read(&url, "null"), None);
        assert_eq!(read("https://example.com/x", r#""sha256:AB12""#), None);
    }

    /// From the notice to the offer to restart.
    #[test]
    fn a_release_is_installed_from_its_window() {
        use egui_kittest::kittest::Queryable;
        let dir = install::tests::Scratch::new("window");
        let (installer, archive) =
            install::tests::installer(&dir.0, "x86_64-unknown-linux-gnu", install::tests::second());
        std::fs::write(dir.0.join("examples/a.ron"), "changed").unwrap();
        let mut app = EditorApp::for_tests();
        app.updates.source = Some(Arc::new(|| Err("not asked".into())));
        app.updates.settings.daily = Some(false);
        app.updates.installer = Some(Ok(installer));
        app.updates.found =
            Some(Release { version: version("2.0.0"), notes: "## New".into(), archive: Some(archive) });
        let mut h = egui_kittest::Harness::builder()
            .with_size(egui::vec2(1200.0, 800.0))
            .build_ui_state(|ui, app: &mut EditorApp| app.frame(ui), app);
        h.step();
        h.get_by_label("Install").click();
        for _ in 0..1000 {
            h.step();
            if h.query_by_label("Digilogisim 2.0.0 is installed").is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(h.state().updates.failed, None);
        h.get_by_label("•  examples/a.ron");
        h.get_by_label("Restart now").click();
        h.step();
        h.step();
        assert!(h.state().allow_close);
        let command = RESTART.lock().unwrap().take().expect("it is to be restarted");
        assert!(Path::new(command.get_program()).starts_with(&dir.0));
    }

    /// GitHub as it is today.
    #[test]
    #[ignore = "goes online"]
    fn github_has_a_latest_release() {
        let release = ask_github().unwrap();
        assert!(release.version >= version("0.27.2") && !release.notes.is_empty(), "{release:?}");
        // Its download is there, and begins as its kind of archive does.
        let Some(target) = install::TARGET else { return };
        let mut start = [0; 2];
        open_on_github(&release.archive.unwrap()).unwrap().read_exact(&mut start).unwrap();
        assert_eq!(&start, if target.contains("windows") { b"PK" } else { b"\x1f\x8b" });
    }

    #[test]
    fn notes_are_shown_without_their_marks() {
        assert_eq!(
            plain("**LEDs** are `#000000` ([#192](https://x/192)), see [a](b)."),
            "LEDs are #000000 (#192), see a."
        );
        assert_eq!(plain("bits [0] and [1"), "bits [0] and [1");
    }

    /// Waits for the check under way.
    fn answer(updates: &mut Updates, now: u64) -> Option<(String, bool)> {
        for _ in 0..1000 {
            let told = updates.take_answer(now);
            if updates.checking.is_none() {
                return told;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("no answer");
    }

    fn offering(answer: Result<&str, &str>) -> Updates {
        let answer = answer
            .map(|v| Release { version: version(v), notes: String::new(), archive: None })
            .map_err(str::to_string);
        Updates { source: Some(Arc::new(move || answer.clone())), ..Updates::default() }
    }

    #[test]
    fn it_checks_once_a_day_if_the_user_agreed() {
        let ctx = egui::Context::default();
        let now = 1_800_000_000;
        let mut updates = offering(Ok("999.0.0"));
        for daily in [None, Some(false)] {
            updates.settings.daily = daily;
            updates.check_daily(now, &ctx);
            assert!(updates.checking.is_none(), "{daily:?}");
        }
        updates.settings.daily = Some(true);
        updates.check_daily(now, &ctx);
        assert_eq!(answer(&mut updates, now), None);
        assert!(updates.found.take().is_some());
        for (later, checks) in [(HOUR, false), (DAY - 1, false), (DAY, true)] {
            updates.check_daily(now + later, &ctx);
            assert_eq!(updates.checking.is_some(), checks, "{later} s later");
        }
        // A clock that was set back does not stop it for good.
        answer(&mut updates, now + DAY);
        updates.not_before = 0;
        updates.check_daily(now, &ctx);
        assert!(updates.checking.is_some());
    }

    #[test]
    fn a_check_that_fails_is_only_reported_if_asked_for() {
        let ctx = egui::Context::default();
        let now = 1_800_000_000;
        let mut updates = offering(Err("offline"));
        updates.settings.daily = Some(true);
        updates.check_daily(now, &ctx);
        assert_eq!(answer(&mut updates, now), None);
        // It tries again, but not at once.
        updates.check_daily(now + 1, &ctx);
        assert!(updates.checking.is_none());
        updates.check_daily(now + HOUR, &ctx);
        assert!(updates.checking.is_some());
        // The user asks while that one is under way.
        updates.check(true, &ctx);
        let (text, error) = answer(&mut updates, now).unwrap();
        assert!(error && text.contains("offline"), "{text}");
    }

    #[test]
    fn a_skipped_version_is_shown_only_if_asked_for() {
        let ctx = egui::Context::default();
        let mut updates = offering(Ok("999.0.0"));
        updates.settings.skipped = Some("999.0.0".into());
        updates.check(false, &ctx);
        assert_eq!((answer(&mut updates, 1), updates.found.is_some()), (None, false));
        updates.check(true, &ctx);
        let told = Some(("Found version 999.0.0".into(), false));
        assert_eq!((answer(&mut updates, 1), updates.found.take().is_some()), (told, true));
        updates.settings.skipped = Some("998.0.0".into());
        updates.check(false, &ctx);
        assert_eq!((answer(&mut updates, 1), updates.found.is_some()), (None, true));

        let mut updates = offering(Ok(env!("CARGO_PKG_VERSION")));
        updates.check(true, &ctx);
        let (text, error) = answer(&mut updates, 1).unwrap();
        assert!(!error && text.contains("is the latest"), "{text}");
        assert!(updates.found.is_none());
    }

    /// The status bar says that it checks until there is an answer, not
    /// after.
    #[test]
    fn the_status_bar_tells_the_answer() {
        use egui_kittest::kittest::Queryable;
        let mut app = EditorApp::for_tests();
        app.updates = offering(Ok("999.0.0"));
        app.updates.settings.daily = Some(false);
        let mut h = egui_kittest::Harness::builder()
            .with_size(egui::vec2(1200.0, 800.0))
            .build_ui_state(|ui, app: &mut EditorApp| app.frame(ui), app);
        h.run();
        h.get_by_label("Help").click();
        h.run();
        h.get_by_label("Check for updates").click();
        for _ in 0..1000 {
            h.step();
            if h.query_by_label("Digilogisim 999.0.0 is out").is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        h.step();
        h.get_by_label("Found version 999.0.0");
        assert!(h.query_by_label("Checking for updates...").is_none());
    }
}
