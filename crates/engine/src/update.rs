//! Looking for a new release: what the user decided, what was found, and when to look.
//!
//! Nothing is asked from GitHub until the user answered the question. Answering is deliberately
//! not a command (see AGENTS.md), so scripts and agents cannot do it.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use ftpcraft_update::install::{self, InstallError, Staged};
use ftpcraft_update::{Error, Release, Version};
use serde::{Deserialize, Serialize};

use super::*;

/// How often the automatic check runs.
const INTERVAL: i64 = 24 * 60 * 60;

/// Saved as `updates.json`, apart from the settings so another window does not undo it.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct UpdatePrefs {
    /// Look on its own? `None` = not asked yet.
    pub consent: Option<bool>,
    pub skipped: Option<String>,
    /// Unix seconds.
    pub last_check: Option<i64>,
    /// Newest signed release ever seen: an older "latest" one is suspicious.
    pub highest_seen: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum UpdateStatus {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available {
        version: String,
        date: String,
        notes: String,
    },
    Failed {
        message: String,
    },
}

/// Downloading and checking the new version (window only, never a command).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum InstallStatus {
    #[default]
    None,
    Downloading {
        done: u64,
        total: u64,
    },
    /// Checked; the app has to close to finish.
    Ready,
    Failed {
        message: String,
    },
}

struct Download {
    result: Receiver<std::result::Result<Staged, InstallError>>,
    done: Arc<AtomicU64>,
    cancel: Arc<AtomicBool>,
}

type Answer = std::result::Result<Release, Error>;

#[derive(Default)]
pub struct Updater {
    pub prefs: UpdatePrefs,
    pub status: UpdateStatus,
    /// The running check, and whether the user asked for it.
    running: Option<(Receiver<Answer>, bool)>,
    /// The newer release that was found.
    release: Option<Release>,
    /// The app bundle this build may replace; set by the window at start.
    pub app: Option<PathBuf>,
    pub install: InstallStatus,
    download: Option<Download>,
    staged: Option<Staged>,
}

fn now() -> i64 {
    jiff::Timestamp::now().as_second()
}

fn due(last: Option<i64>, now: i64) -> bool {
    // A time in the future (clock was wrong) must not stop the checks.
    last.is_none_or(|t| t > now || now - t >= INTERVAL)
}

fn describe_install(error: &InstallError) -> String {
    match error {
        InstallError::Io(detail) => trf("The update could not be written: {detail}", &[("detail", detail)]),
        InstallError::Network(detail) => trf("The download failed: {detail}", &[("detail", detail)]),
        InstallError::Cancelled => tr("The download was cancelled").into(),
        InstallError::Mismatch => tr("The downloaded file does not match the signed information").into(),
        InstallError::Archive => tr("The downloaded archive is not a clean FTPCraft app").into(),
        InstallError::Broken => tr("The new version does not pass the check on this computer").into(),
        InstallError::Busy => tr("Another FTPCraft window is installing an update").into(),
        InstallError::AlreadyThere => tr("This or a newer version is already installed").into(),
    }
}

fn describe(error: &Error) -> String {
    match error {
        Error::Network(detail) => trf("GitHub could not be reached: {detail}", &[("detail", detail)]),
        Error::NotPublished => tr("The latest release has no update information").into(),
        Error::Signature => tr("The update information is not signed correctly").into(),
        Error::Manifest => tr("The update information is damaged").into(),
        Error::NewerFormat => tr("This version is too old to read the update information").into(),
    }
}

impl Session {
    /// Version of this program.
    pub const VERSION: &str = env!("CARGO_PKG_VERSION");

    pub fn update_needs_consent(&self) -> bool {
        !self.demo && self.store.is_some() && self.update.prefs.consent.is_none()
    }

    /// The user's answer, from the window only.
    pub fn update_consent(&mut self, automatic: bool) {
        self.update.prefs.consent = Some(automatic);
        self.save_update_prefs();
        self.update_autocheck();
    }

    /// Look now if the user allowed it and it is time. Call when the app starts.
    pub fn update_autocheck(&mut self) {
        if !self.demo && self.update.prefs.consent == Some(true) && due(self.update.prefs.last_check, now()) {
            self.update_start(false);
        }
    }

    pub(crate) fn update_running(&self) -> bool {
        self.update.running.is_some()
    }

    pub(crate) fn update_start(&mut self, manual: bool) {
        // A new answer must not take away the progress or the restart of an installation.
        if self.update_running() || self.update_installing() {
            return;
        }
        let (tx, rx) = channel();
        let spawned = std::thread::Builder::new()
            .name("update-check".into())
            .spawn(move || {
                // Nobody listens if the app quit meanwhile.
                let _ = tx.send(ftpcraft_update::latest());
            });
        match spawned {
            Ok(_) => {
                self.update.status = UpdateStatus::Checking;
                self.update.running = Some((rx, manual));
            }
            Err(e) => {
                self.update.status = UpdateStatus::Failed { message: e.to_string() };
            }
        }
    }

    pub(crate) fn poll_update(&mut self) {
        let Some((rx, manual)) = &self.update.running else {
            return;
        };
        let manual = *manual;
        let answer = match rx.try_recv() {
            Ok(a) => a,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(Error::Network(tr("The check stopped").into())),
        };
        self.update.running = None;
        self.update_finished(answer, manual, Self::VERSION);
    }

    /// Take over the answer of a check.
    pub(crate) fn update_finished(&mut self, answer: Answer, manual: bool, current: &str) {
        self.update.prefs.last_check = Some(now());
        let checked = answer.map_err(|e| describe(&e)).and_then(|release| {
            let seen = self.update.prefs.highest_seen.as_deref().and_then(Version::parse);
            if seen.is_some_and(|seen| release.version < seen) {
                Err(tr("GitHub offers an older release than seen before").into())
            } else {
                Ok(release)
            }
        });
        match checked {
            Ok(release) => {
                let version = release.version.to_string();
                self.update.prefs.highest_seen = Some(version.clone());
                if Version::parse(current).is_some_and(|c| release.version > c) {
                    // A skipped version is only shown when the user asks.
                    if manual || self.update.prefs.skipped.as_ref() != Some(&version) {
                        self.events.push(Event::UpdateAvailable);
                    }
                    self.log(
                        LogKind::Info,
                        trf("FTPCraft {version} is available", &[("version", &version)]),
                    );
                    self.update.release = Some(release.clone());
                    self.update.status = UpdateStatus::Available {
                        version,
                        date: release.date,
                        notes: release.notes,
                    };
                } else {
                    self.update.status = UpdateStatus::UpToDate;
                }
            }
            Err(message) => {
                self.log(
                    LogKind::Error,
                    trf("Looking for updates failed: {detail}", &[("detail", &message)]),
                );
                self.update.status = UpdateStatus::Failed { message };
            }
        }
        self.save_update_prefs();
    }

    /// The found release can be installed by this very app.
    pub fn update_can_install(&self) -> bool {
        self.update.app.is_some()
            && self.store.is_some()
            && self.update.release.as_ref().is_some_and(|r| r.mac.is_some())
    }

    /// What a restart would lose: queue entries (also paused ones) and edits not uploaded.
    pub fn update_at_risk(&self) -> (usize, usize) {
        let queued = self
            .transfers
            .iter()
            .filter(|t| matches!(t.state, TState::Queued | TState::Running | TState::Paused))
            .count();
        (queued, self.unsaved_edits())
    }

    /// Something is being done on a server right now (listing, connecting, renaming …).
    pub fn update_server_work(&self) -> bool {
        self.all_tabs().any(Tab::busy)
    }

    /// A download is running or a checked version waits for the restart.
    pub fn update_installing(&self) -> bool {
        self.update.download.is_some() || self.update.staged.is_some()
    }

    /// Download and check the found release. The window only: deliberately not a command.
    pub fn update_install(&mut self) {
        if self.update_installing() || !self.update_can_install() {
            return;
        }
        let (Some(app), Some(config), Some(release)) = (
            self.update.app.clone(),
            self.store.as_ref().map(|s| s.dir().to_path_buf()),
            self.update.release.clone(),
        ) else {
            return;
        };
        let Some(asset) = release.mac else { return };
        let (tx, result) = channel();
        let done = Arc::new(AtomicU64::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let (thread_done, thread_cancel, version, total) = (done.clone(), cancel.clone(), release.version, asset.size);
        let spawned = std::thread::Builder::new()
            .name("update-download".into())
            .spawn(move || {
                let staged = ftpcraft_update::download(version, &asset)
                    .map_err(|e| InstallError::Network(format!("{e:?}")))
                    .and_then(|mut body| install::receive(&asset, &mut body, &thread_done, &thread_cancel))
                    .and_then(|bytes| {
                        install::stage(&app, &config, version, &asset, &bytes, &thread_cancel, |new| {
                            install::check_bundle(new, version)
                        })
                    });
                // If nobody listens any more, dropping the result removes the files.
                let _ = tx.send(staged);
            });
        match spawned {
            Ok(_) => {
                self.update.install = InstallStatus::Downloading { done: 0, total };
                self.update.download = Some(Download { result, done, cancel });
            }
            Err(e) => self.update_install_failed(&InstallError::Io(e.to_string())),
        }
    }

    /// Takes effect at once, even if the connection hangs: the thread is left to notice on
    /// its own, and whatever it still produces is thrown away (and so removed).
    pub fn update_cancel(&mut self) {
        if let Some(d) = self.update.download.take() {
            d.cancel.store(true, Ordering::Relaxed);
            self.update.install = InstallStatus::None;
        }
    }

    /// Give up a downloaded version (its files are removed).
    pub fn update_discard(&mut self) {
        self.update.staged = None;
        self.update.install = InstallStatus::None;
    }

    /// Hand the checked version to whoever exchanges the apps after the window closed.
    pub fn update_take_staged(&mut self) -> Option<Staged> {
        self.update.staged.take()
    }

    pub(crate) fn update_downloading(&self) -> bool {
        self.update.download.is_some()
    }

    fn update_install_failed(&mut self, error: &InstallError) {
        let message = describe_install(error);
        self.log(LogKind::Error, message.clone());
        self.update.install = InstallStatus::Failed { message };
    }

    pub(crate) fn poll_download(&mut self) {
        let Some(d) = &self.update.download else { return };
        let answer = match d.result.try_recv() {
            Ok(a) => a,
            Err(TryRecvError::Empty) => {
                if let InstallStatus::Downloading { done, .. } = &mut self.update.install {
                    *done = d.done.load(Ordering::Relaxed);
                }
                return;
            }
            Err(TryRecvError::Disconnected) => Err(InstallError::Network(tr("The check stopped").into())),
        };
        self.update.download = None;
        match answer {
            Ok(staged) => {
                self.update.staged = Some(staged);
                self.update.install = InstallStatus::Ready;
                self.events.push(Event::UpdateReady);
            }
            Err(InstallError::Cancelled) => self.update.install = InstallStatus::None,
            Err(e) => self.update_install_failed(&e),
        }
    }

    pub(crate) fn save_update_prefs(&mut self) {
        if let Some(st) = &self.store
            && !self.demo
            && let Err(e) = st.save_update_prefs(&self.update.prefs)
        {
            self.log(
                LogKind::Error,
                trf("Could not save the settings: {detail}", &[("detail", &e.to_string())]),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(version: &str) -> Answer {
        Ok(Release {
            version: Version::parse(version).unwrap_or(Version([0; 3])),
            date: String::new(),
            notes: "notes".into(),
            mac: None,
        })
    }

    fn found(s: &mut Session) -> bool {
        s.take_events().iter().any(|e| matches!(e, Event::UpdateAvailable))
    }

    #[test]
    fn only_newer_versions_are_offered() {
        let mut s = crate::demo::session();
        for same_or_older in ["0.9.0", "0.8.9"] {
            s.update.prefs.highest_seen = None;
            s.update_finished(release(same_or_older), true, "0.9.0");
            assert_eq!(s.update.status, UpdateStatus::UpToDate);
            assert!(!found(&mut s));
        }
        s.update_finished(release("0.10.0"), false, "0.9.0");
        assert!(matches!(&s.update.status, UpdateStatus::Available { version, .. } if version == "0.10.0"));
        assert!(found(&mut s));
    }

    #[test]
    fn a_skipped_version_is_shown_only_on_request() {
        let mut s = crate::demo::session();
        s.update.prefs.skipped = Some("0.10.0".into());
        s.update_finished(release("0.10.0"), false, "0.9.0");
        assert!(!found(&mut s));
        s.update_finished(release("0.10.0"), true, "0.9.0");
        assert!(found(&mut s));
        s.update_finished(release("0.10.1"), false, "0.9.0");
        assert!(found(&mut s));
    }

    #[test]
    fn an_older_latest_release_and_errors_are_never_up_to_date() {
        let mut s = crate::demo::session();
        s.update_finished(release("0.10.0"), true, "0.9.0");
        s.update_finished(release("0.9.0"), true, "0.9.0");
        assert!(matches!(s.update.status, UpdateStatus::Failed { .. }));
        assert_eq!(s.update.prefs.highest_seen.as_deref(), Some("0.10.0"));
        s.update_finished(Err(Error::NotPublished), true, "0.9.0");
        assert!(matches!(s.update.status, UpdateStatus::Failed { .. }));
    }

    #[test]
    fn once_a_day_and_never_without_consent() {
        assert!(due(None, 1000));
        assert!(!due(Some(1000), 1000 + INTERVAL - 1));
        assert!(due(Some(1000), 1000 + INTERVAL));
        assert!(due(Some(5000), 1000));
        let mut s = crate::demo::session();
        s.demo = false;
        for consent in [None, Some(false)] {
            s.update.prefs.consent = consent;
            s.update_autocheck();
            assert!(!s.update_running());
        }
        s.update.prefs.consent = None;
        assert!(s.execute("update.check", &json!({})).is_err());
        assert!(!s.update_running());
    }

    #[test]
    fn a_restart_counts_paused_entries_too() {
        let mut s = crate::demo::session();
        crate::demo::scene(&mut s, "main");
        let (queued, _) = s.update_at_risk();
        assert!(queued > 0, "the demo queue is paused");
    }

    #[test]
    fn nothing_is_installed_without_a_place_for_it() {
        let mut s = crate::demo::session();
        s.update_finished(release("9.0.0"), true, "0.9.0");
        assert!(!s.update_can_install());
        s.update_install();
        assert_eq!(s.update.install, InstallStatus::None);
    }
}
