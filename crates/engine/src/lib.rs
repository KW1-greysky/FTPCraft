//! The FTPCraft engine: session state and the command registry.
//!
//! GUI, CLI and (later) MCP change state only through [`Session::execute`], so everything a
//! panel can do is also scriptable. The engine has no UI dependency.
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

pub mod browse;
pub mod cmd;
pub mod compare;
pub mod delete;
pub mod demo;
pub mod desktop;
pub mod edit;
pub mod filezilla;
pub mod pairs;
pub mod preview;
pub mod reconnect;
pub mod remote;
pub mod store;
pub mod sync;
pub mod transfer;
mod update;
pub mod vault;

mod background;
mod passwords;
mod scheduler;
mod tabs;

use std::collections::{BTreeSet, HashMap};
use std::fmt;

use ftpcraft_core::{Entry, Site, VPath};
use ftpcraft_i18n::{tr, trf};
use ftpcraft_protocol::{ConnectError, ConnectSpec, KnownHosts};
use ftpcraft_vfs::{Listing, LocalFs, MemNode, Vfs};
use remote::{Msg, Op, OpOut, Worker};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};

pub use cmd::{COMMANDS, CommandInfo, CommandSpec};
pub use ftpcraft_update::DOWNLOAD_PAGE;
pub use ftpcraft_update::install as selfupdate;
pub use update::{InstallStatus, UpdatePrefs, UpdateStatus, Updater};
pub(crate) use tabs::pool_key;
pub use tabs::{MAX_TABS, Tab, TabInfo};

/// Error shown to the user; the text is already translated.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EngineError(pub String);

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for EngineError {}

impl From<ftpcraft_vfs::VfsError> for EngineError {
    fn from(e: ftpcraft_vfs::VfsError) -> Self {
        use ftpcraft_vfs::VfsError as V;
        Self(match e {
            V::NotFound(p) => trf("Not found: {path}", &[("path", &p)]),
            V::AlreadyExists(p) => trf("Already exists: {path}", &[("path", &p)]),
            V::PermissionDenied(p) => trf("Permission denied: {path}", &[("path", &p)]),
            V::NotADirectory(p) => trf("Not a folder: {path}", &[("path", &p)]),
            V::Invalid(m) => trf("Invalid input: {detail}", &[("detail", &m)]),
            V::Unsupported(w) => trf("Not supported here: {what}", &[("what", w)]),
            V::Aborted => tr("Stopped").to_string(),
            V::Io(m) => m,
        })
    }
}

impl From<ftpcraft_core::CoreError> for EngineError {
    fn from(e: ftpcraft_core::CoreError) -> Self {
        Self(trf("Invalid input: {detail}", &[("detail", &e.to_string())]))
    }
}

pub type Result<T> = std::result::Result<T, EngineError>;

pub fn err<T>(msg: impl Into<String>) -> Result<T> {
    Err(EngineError(msg.into()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Local,
    Remote,
}

impl Side {
    pub fn other(self) -> Self {
        match self {
            Self::Local => Self::Remote,
            Self::Remote => Self::Local,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SortCol {
    Name,
    Size,
    Modified,
    Mode,
}

#[derive(Clone, Debug)]
pub struct Pane {
    pub path: VPath,
    pub back: Vec<VPath>,
    pub fwd: Vec<VPath>,
    pub selected: BTreeSet<String>,
    pub anchor: Option<String>,
    pub filter: String,
    pub sort: SortCol,
    pub asc: bool,
    pub listing: Vec<Entry>,
    pub truncated: bool,
    /// Times in `listing` have no zone (FTP `LIST`); see [`ftpcraft_vfs::Listing`].
    pub zoneless_times: bool,
    /// A listing is on its way from the server.
    pub loading: bool,
    /// Bumped whenever `listing` changes (keys the view cache).
    generation: u64,
    /// Filtered and sorted rows, rebuilt only when something they depend on changed:
    /// the UI asks every frame, and sorting 100 000 names each time took ~40 ms.
    view: std::cell::RefCell<ViewCache>,
}

#[derive(Clone, Debug, Default)]
struct ViewCache {
    /// (generation, filter, sort, ascending, hidden shown, other pane's generation when only
    /// differences are shown).
    key: Option<(u64, String, SortCol, bool, bool, Option<u64>)>,
    rows: std::sync::Arc<Vec<Entry>>,
}

impl Pane {
    fn new(path: VPath) -> Self {
        Self {
            path,
            back: Vec::new(),
            fwd: Vec::new(),
            selected: BTreeSet::new(),
            anchor: None,
            filter: String::new(),
            sort: SortCol::Name,
            asc: true,
            listing: Vec::new(),
            truncated: false,
            zoneless_times: false,
            loading: false,
            generation: 0,
            view: std::cell::RefCell::new(ViewCache::default()),
        }
    }
}

#[derive(Clone, Debug)]
pub enum Conn {
    Off,
    Connecting { site: Site, since: f64 },
    Online { site: Site },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Upload,
    Download,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", tag = "state", content = "error")]
pub enum TState {
    Queued,
    Running,
    Paused,
    Done,
    Failed(String),
}

/// Which waiting transfers start first. Running ones are never interrupted for it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Priority {
    High,
    #[default]
    Normal,
    Low,
}

impl Priority {
    /// In the order they start.
    pub const ALL: [Self; 3] = [Self::High, Self::Normal, Self::Low];

    /// Visits `len` queue positions once per priority, highest first.
    pub(crate) fn passes(len: usize) -> impl Iterator<Item = (Self, usize)> {
        Self::ALL.into_iter().flat_map(move |p| (0..len).map(move |i| (p, i)))
    }
}

#[derive(Clone, Debug)]
pub struct Transfer {
    pub id: u64,
    pub direction: Direction,
    pub name: String,
    pub is_dir: bool,
    pub from: String,
    pub to: String,
    pub to_dir: VPath,
    pub size: u64,
    pub done: f64,
    pub speed: f64,
    pub state: TState,
    /// Demo only: the content to place at the target when done.
    pub payload: Option<MemNode>,
    /// Real transfers: local file or folder and remote path.
    pub local_path: Option<std::path::PathBuf>,
    pub remote_path: Option<VPath>,
    /// Continue a partial target instead of overwriting it.
    pub resume: bool,
    /// Pause/cancel switch shared with the worker thread.
    pub ctl: Option<std::sync::Arc<std::sync::atomic::AtomicU8>>,
    pub priority: Priority,
    /// Tab the transfer was started from (demo transfers land in its file system).
    pub tab: u32,
    /// Real transfers: which server connection pool runs it (see [`pool_key`]).
    pub pool_key: Option<String>,
    /// Set for a recursive permission job instead of a copy.
    pub chmod: Option<ChmodJob>,
    /// Download or upload of a file being edited (see [`edit`]).
    pub edit: Option<edit::EditLink>,
    /// Set for a recursive comparison before syncing (see [`sync`]) instead of a copy.
    pub sync: Option<sync::SyncJob>,
    /// Set for a deletion (see [`delete`]) instead of a copy.
    pub delete: Option<delete::DeleteJob>,
}

/// A recursive permission change running in the queue.
#[derive(Clone, Debug)]
pub struct ChmodJob {
    pub side: Side,
    /// The folder whose contents are changed.
    pub path: VPath,
    pub mode: u32,
    pub scope: remote::ChmodScope,
    /// Result, once done.
    pub changed: usize,
    pub failed: usize,
    pub skipped: usize,
}

impl Transfer {
    pub fn fraction(&self) -> f32 {
        if self.size == 0 {
            1.0
        } else {
            (self.done / self.size as f64).clamp(0.0, 1.0) as f32
        }
    }

    pub fn to_json(&self) -> Json {
        let mut v = json!({
            "id": self.id, "direction": self.direction, "name": self.name, "from": self.from,
            "to": self.to, "size": self.size, "done": self.done as u64, "state": self.state,
            "priority": self.priority,
        });
        if let Some(d) = &self.delete {
            v["delete"] = delete::to_json(d);
        }
        v
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogKind {
    Info,
    Command,
    Reply,
    Error,
}

#[derive(Clone, Debug, Serialize)]
pub struct LogLine {
    pub time: jiff::Timestamp,
    pub kind: LogKind,
    pub text: String,
    /// Server name of the tab the line came from (empty when not connected).
    pub source: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ConflictChoice {
    Overwrite,
    OverwriteIfNewer,
    Rename,
    Skip,
}

impl ConflictChoice {
    pub const ALL: [ConflictChoice; 4] = [
        ConflictChoice::Overwrite,
        ConflictChoice::OverwriteIfNewer,
        ConflictChoice::Rename,
        ConflictChoice::Skip,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Overwrite => tr("Overwrite"),
            Self::OverwriteIfNewer => tr("Overwrite if source is newer"),
            Self::Rename => tr("Rename (keep both)"),
            Self::Skip => tr("Skip"),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub parallel: usize,
    pub show_hidden: bool,
    pub confirm_delete: bool,
    /// `None` = ask.
    pub conflict_default: Option<ConflictChoice>,
    /// Preferences of the GUI (theme, language, panels); the engine only stores them.
    pub ui: Json,
    /// Where saved passwords go: `keychain` (system) or `vault` (FTPCraft, master password).
    pub password_store: String,
    /// Program for editing server files, e.g. `code` or `"C:\Program Files\Notepad++\notepad++.exe"`;
    /// the file path is added at the end. Empty = the system's default program for the file type.
    pub editor: String,
    /// Largest server file that can be opened for editing, in MB.
    pub edit_max_mb: u64,
    /// Names skipped when syncing (with `*` and `?`).
    pub sync_exclude: Vec<String>,
    /// AI agents (MCP) may run syncs, not only preview them. Never deletions.
    pub mcp_sync_run: bool,
    /// Connect again on our own when the server drops the connection.
    pub auto_reconnect: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            parallel: 2,
            show_hidden: false,
            confirm_delete: true,
            conflict_default: None,
            ui: Json::Null,
            password_store: "keychain".into(),
            editor: String::new(),
            edit_max_mb: 50,
            sync_exclude: sync::default_excludes(),
            mcp_sync_run: false,
            auto_reconnect: true,
        }
    }
}

pub struct Session {
    pub local_fs: Box<dyn Vfs>,
    /// The tab commands work on: the active tab, except briefly while a command or a
    /// background message for another tab is handled (see [`Session::execute`]).
    pub tab: Tab,
    /// All other tabs.
    pub(crate) others: Vec<Tab>,
    /// Tab ids in display order.
    pub tab_order: Vec<u32>,
    /// The tab the user sees.
    pub active_tab: u32,
    next_tab: u32,
    pub sites: Vec<Site>,
    pub selected_site: Option<u32>,
    pub transfers: Vec<Transfer>,
    pub next_id: u64,
    pub log: Vec<LogLine>,
    pub settings: Settings,
    pub queue_paused: bool,
    /// Seconds since start, advanced by [`Session::tick`].
    pub now: f64,
    /// Demo mode: fake servers and simulated transfers.
    pub demo: bool,
    /// Things the user should see: dialogs to open, errors, notices. See [`Session::take_events`].
    pub events: Vec<Event>,
    /// Passwords typed this session, by `user@host:port`. Memory only, never logged.
    pub(crate) secrets: HashMap<String, String>,
    pub known_hosts: KnownHosts,
    /// Where servers and settings are saved (`None` in demo mode and tests).
    pub store: Option<store::Store>,
    /// Use the system keychain for passwords (off in tests).
    pub use_keychain: bool,
    /// Transfer pools by [`pool_key`]. A pool lives while a tab is connected to its server
    /// or transfers for it are still queued or running (so closing a tab does not stop them).
    pub(crate) pools: HashMap<String, transfer::Pool>,
    /// FTPCraft's own password vault (if a config folder exists).
    pub vault: Option<vault::Vault>,
    /// Passwords waiting to be saved until the vault is unlocked: (account, password).
    pub(crate) vault_queue: Vec<(String, String)>,
    /// Server files open in a local editor.
    pub edits: Vec<edit::Edit>,
    /// Temporary folder for edited files (created on first use, only for this user).
    pub(crate) edit_root: Option<std::path::PathBuf>,
    /// Start programs: editor for edited files, default program, file manager (off in tests
    /// and the demo).
    pub launch_editor: bool,
    /// Last time ([`Session::now`]) the edited files were looked at.
    pub(crate) edit_polled: f64,
    /// Idle time after which server connections are checked (and kept alive).
    pub keepalive: std::time::Duration,
    /// Mark how the two folders differ (see [`compare`]).
    pub compare: bool,
    /// While comparing, list only entries that differ.
    pub compare_only_diff: bool,
    /// Finished sync comparisons, newest last (a few are kept).
    pub sync_plans: Vec<sync::SyncPlan>,
    /// Failed transfers whose server connection was gone; they continue after a reconnect.
    pub(crate) lost_transfers: BTreeSet<u64>,
    /// The file shown in the quick preview (see [`preview`]).
    pub preview: Option<preview::Preview>,
    pub(crate) preview_seq: u64,
    /// Looking for new releases (see [`Updater`]).
    pub update: Updater,
}

/// Something the UI (or CLI) should react to.
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "event", rename_all = "camelCase")]
pub enum Event {
    /// A newer release was found; its notes are in [`Updater::status`].
    UpdateAvailable,
    /// The new version is downloaded and checked.
    UpdateReady,
    /// Ask whether to trust this server key; on yes, run `command` again with
    /// `trust` (`once`/`remember`) and `fingerprint` added to `params`.
    #[serde(rename_all = "camelCase")]
    HostKeyUnknown {
        command: String,
        params: Json,
        host: String,
        port: u16,
        key_type: String,
        fingerprint: String,
    },
    /// Ask for a password (or key passphrase); then run `command` again with `password` added.
    #[serde(rename_all = "camelCase")]
    PasswordRequired {
        command: String,
        params: Json,
        host: String,
        user: String,
        failed: bool,
        passphrase: bool,
    },
    /// The password vault must be unlocked; then run `command` again (if any).
    #[serde(rename_all = "camelCase")]
    VaultLocked {
        command: Option<String>,
        params: Json,
    },
    /// An edited file changed on the server since it was opened; nothing was uploaded. Answer
    /// with `edit.resolve {id, choice: "overwrite"|"reload"}` (or leave it for later).
    #[serde(rename_all = "camelCase")]
    EditConflict {
        id: u64,
        name: String,
        server: String,
        /// The file is gone from the server.
        deleted: bool,
    },
    /// A sync comparison finished: show the plan (`sync.show {id}`), then `sync.run`.
    SyncPlanned {
        id: u64,
    },
    /// The target folder of a transfer with `to` was read in the background. `result` is what
    /// `transfer.upload` or `transfer.download` returns when it can answer at once.
    TransferPrepared {
        tab: u32,
        result: Json,
    },
    Error {
        message: String,
    },
    Notice {
        message: String,
    },
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Hist {
    /// Not recorded (first listing after connect).
    None,
    Push,
    Back,
    Forward,
}

#[derive(Debug, Default)]
pub(crate) struct After {
    pub logs: Vec<String>,
    pub select: Option<String>,
    /// Command to run once the folder was reloaded (e.g. open the file just created).
    pub then: Option<Then>,
}

/// A command run after an operation and the reload of its folder.
#[derive(Debug)]
pub(crate) struct Then {
    pub command: &'static str,
    pub params: Json,
}

/// Files and folders to copy to the other side.
#[derive(Debug)]
pub(crate) struct Copy {
    pub from: Side,
    /// Folder the entries are in.
    pub source: VPath,
    pub entries: Vec<Entry>,
    pub to: VPath,
    /// What to do with names that exist in `to`; `None` = report them.
    pub choice: Option<ConflictChoice>,
}

#[derive(Debug)]
pub(crate) enum Pending {
    Navigate {
        side: Side,
        target: VPath,
        hist: Hist,
        select: Option<String>,
        fallback: Option<VPath>,
        /// Following the other side (synchronized browsing): does not lead back.
        mirror: bool,
    },
    Reload {
        side: Side,
        select: Option<String>,
        then: Option<Then>,
    },
    Op {
        side: Side,
        after: After,
    },
    /// Data for the quick preview with this id.
    Preview {
        id: u64,
    },
    /// The target folder of a copy, to see which names already exist there.
    Copy(Copy),
}

#[derive(Debug)]
pub(crate) struct ConnectCtx {
    pub site: Site,
    pub command: String,
    pub params: Json,
    pub secret_key: String,
    pub remember: bool,
    pub save_password: bool,
    pub spec: ConnectSpec,
    /// Set when this connects again after a lost connection: open that folder, and on a
    /// network error plan the next attempt.
    pub reconnect: Option<reconnect::Reconnect>,
}

/// A listing generation no other pane ever had: caches keyed by generations (the comparison
/// uses both panes) cannot mistake a new server's folder for an old one.
fn next_generation() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Hidden files and filter applied, folders first, then by the sort column. Lower-case names
/// are computed once per entry, not twice per comparison.
fn sorted_view(pane: &Pane, show_hidden: bool) -> Vec<Entry> {
    let filter = pane.filter.to_lowercase();
    let mut rows: Vec<(String, &Entry)> = pane
        .listing
        .iter()
        .filter(|e| show_hidden || !e.is_hidden())
        .map(|e| (e.name.to_lowercase(), e))
        .filter(|(lower, _)| filter.is_empty() || lower.contains(&filter))
        .collect();
    rows.sort_by(|(la, a), (lb, b)| {
        let ord = match pane.sort {
            SortCol::Name => la.cmp(lb),
            SortCol::Size => a.size.cmp(&b.size),
            SortCol::Modified => a.modified.cmp(&b.modified),
            SortCol::Mode => a.mode.cmp(&b.mode),
        };
        let ord = if pane.asc { ord } else { ord.reverse() };
        b.is_dir().cmp(&a.is_dir()).then(ord)
    });
    rows.into_iter().map(|(_, e)| e.clone()).collect()
}

/// Longest log we keep in memory.
const MAX_LOG: usize = 5_000;

impl Session {
    /// Real session: local disk, no saved servers yet.
    pub fn new() -> Self {
        let fs = LocalFs::new();
        let home = fs.home();
        let mut s = Self::with(Box::new(fs), home, Vec::new(), false);
        s.use_keychain = true;
        s.launch_editor = true;
        if let Some(dir) = ftpcraft_protocol::config_dir() {
            let mut st = store::Store::new(dir);
            s.known_hosts = KnownHosts::load(&st.known_hosts_path());
            if s.known_hosts.damaged() {
                let message = trf(
                    "{file} is damaged. It is left untouched and new server keys are not saved: check fingerprints carefully until it is repaired.",
                    &[("file", &st.known_hosts_path().display().to_string())],
                );
                s.log(LogKind::Error, message.clone());
                s.events.push(Event::Notice { message });
            }
            match st.load_sites() {
                Ok(sites) => s.sites = sites,
                Err(problem) => s.report_unreadable(&problem),
            }
            match st.load_settings() {
                Ok(Some(settings)) => s.settings = settings,
                Ok(None) => {}
                Err(problem) => s.report_unreadable(&problem),
            }
            match st.load_update_prefs() {
                Ok(Some(prefs)) => s.update.prefs = prefs,
                Ok(None) => {}
                Err(problem) => s.report_unreadable(&problem),
            }
            match vault::Vault::load(&st.vault_path()) {
                Ok(v) => s.vault = Some(v),
                Err(e) => s.log(LogKind::Error, e.to_string()),
            }
            s.store = Some(st);
        }
        s.log(LogKind::Info, tr("FTPCraft started").to_string());
        s
    }

    /// Tell the user that a config file was not loaded and where its content is.
    fn report_unreadable(&mut self, problem: &store::Unreadable) {
        let file = problem.file.display().to_string();
        let message = match &problem.kept_as {
            Some(kept) => trf(
                "{file} could not be read. It was kept as {kept}; FTPCraft starts without its content.",
                &[("file", &file), ("kept", &kept.display().to_string())],
            ),
            None => trf(
                "{file} could not be read and is left untouched; changes to it are not saved.",
                &[("file", &file)],
            ),
        };
        self.log(LogKind::Error, message.clone());
        self.events.push(Event::Notice { message });
    }

    pub fn with(local_fs: Box<dyn Vfs>, start: VPath, sites: Vec<Site>, demo: bool) -> Self {
        let mut s = Self {
            local_fs,
            tab: Tab::new(1, Pane::new(start)),
            others: Vec::new(),
            tab_order: vec![1],
            active_tab: 1,
            next_tab: 2,
            sites,
            selected_site: None,
            transfers: Vec::new(),
            next_id: 1,
            log: Vec::new(),
            settings: Settings::default(),
            queue_paused: false,
            now: 0.0,
            demo,
            events: Vec::new(),
            secrets: HashMap::new(),
            known_hosts: KnownHosts::in_memory(),
            store: None,
            use_keychain: false,
            pools: HashMap::new(),
            vault: None,
            vault_queue: Vec::new(),
            edits: Vec::new(),
            edit_root: None,
            launch_editor: false,
            edit_polled: 0.0,
            keepalive: remote::KEEPALIVE,
            compare: false,
            compare_only_diff: false,
            sync_plans: Vec::new(),
            lost_transfers: BTreeSet::new(),
            preview: None,
            preview_seq: 0,
            update: Updater::default(),
        };
        if let Err(e) = s.reload(Side::Local) {
            s.log(LogKind::Error, e.0);
            s.tab.local.path = s.local_fs.home();
            let _ = s.reload(Side::Local);
        }
        s
    }

    /// Run a registered command. This is the only way panels, CLI and MCP change state.
    /// `params.tab` (a tab id) runs it in that tab instead of the active one.
    pub fn execute(&mut self, id: &str, params: &Json) -> Result<Json> {
        let Some(spec) = cmd::find(id) else {
            return err(trf("Unknown command: {id}", &[("id", id)]));
        };
        let target = match params.get("tab") {
            None | Some(Json::Null) => self.active_tab,
            Some(v) => match v.as_u64().and_then(|n| u32::try_from(n).ok()) {
                Some(n) => n,
                None => return err(tr("tab must be a tab id")),
            },
        };
        if !self.enter_tab(target) {
            return err(trf("Unknown tab: {id}", &[("id", &target.to_string())]));
        }
        let first_event = self.events.len();
        let r = match (spec.enabled)(self) {
            Err(reason) => err(reason),
            Ok(()) => (spec.run)(self, params),
        };
        self.tag_events(first_event);
        self.enter_tab(self.active_tab);
        r
    }

    /// Connection, folders and transfer counts, without changing anything.
    pub fn execute_readonly_state(&self) -> Json {
        let conn = match &self.tab.conn {
            Conn::Off => json!({"state": "off"}),
            Conn::Connecting { site, .. } => json!({"state": "connecting", "host": site.host}),
            Conn::Online { site } => {
                json!({"state": "online", "host": site.host, "protocol": site.protocol, "user": site.user})
            }
        };
        json!({
            "demo": self.demo,
            "tab": self.tab.id,
            "tabs": self.tabs(),
            "connection": conn,
            "local": self.tab.local.path.to_string(),
            "remote": if self.is_online() { Json::String(self.tab.remote.path.to_string()) } else { Json::Null },
            "localSelected": self.tab.local.selected,
            "remoteSelected": self.tab.remote.selected,
            "syncBrowse": self.tab.sync_browse.as_ref().map(browse::Linked::to_json),
            "transfers": self.transfers.iter().map(Transfer::to_json).collect::<Vec<_>>(),
        })
    }

    pub fn pane(&self, side: Side) -> &Pane {
        match side {
            Side::Local => &self.tab.local,
            Side::Remote => &self.tab.remote,
        }
    }

    pub fn pane_mut(&mut self, side: Side) -> &mut Pane {
        match side {
            Side::Local => &mut self.tab.local,
            Side::Remote => &mut self.tab.remote,
        }
    }

    pub fn fs_mut(&mut self, side: Side) -> Result<&mut Box<dyn Vfs>> {
        match side {
            Side::Local => Ok(&mut self.local_fs),
            Side::Remote => self
                .tab
                .remote_fs
                .as_mut()
                .ok_or_else(|| EngineError(tr("Not connected").into())),
        }
    }

    /// The current tab is connected.
    pub fn is_online(&self) -> bool {
        matches!(self.tab.conn, Conn::Online { .. })
    }

    pub fn online_site(&self) -> Option<&Site> {
        match &self.tab.conn {
            Conn::Online { site } => Some(site),
            _ => None,
        }
    }

    pub fn site(&self, id: u32) -> Option<&Site> {
        self.sites.iter().find(|s| s.id == id)
    }

    /// Log a line for the current tab's server.
    pub fn log(&mut self, kind: LogKind, text: String) {
        let source = match &self.tab.conn {
            Conn::Off => String::new(),
            Conn::Connecting { site, .. } | Conn::Online { site } => site.name.clone(),
        };
        self.log_from(kind, text, source);
    }

    /// Log a line with an explicit server name.
    pub fn log_from(&mut self, kind: LogKind, text: String, source: String) {
        self.log.push(LogLine {
            time: jiff::Timestamp::now(),
            kind,
            text,
            source,
        });
        if self.log.len() > MAX_LOG {
            let cut = self.log.len() - MAX_LOG;
            self.log.drain(..cut);
        }
    }

    /// Re-read a pane's folder. With a server connection this only starts the listing.
    pub fn reload(&mut self, side: Side) -> Result<()> {
        self.reload_select(side, None)
    }

    pub(crate) fn reload_select(&mut self, side: Side, select: Option<String>) -> Result<()> {
        self.reload_then(side, select, None)
    }

    /// Reload the folder of `side`, select `select`, then run `then`.
    pub(crate) fn reload_then(&mut self, side: Side, select: Option<String>, then: Option<Then>) -> Result<()> {
        let path = self.pane(side).path.clone();
        if side == Side::Remote && self.tab.worker.is_some() {
            return self.send(Op::List(path), Pending::Reload { side, select, then });
        }
        let listing = self.fs_mut(side)?.list(&path)?;
        self.set_listing(side, listing, select);
        self.run_then(then);
        Ok(())
    }

    /// Run a follow-up command; its failure is reported like any other error.
    pub(crate) fn run_then(&mut self, then: Option<Then>) {
        let Some(t) = then else { return };
        if let Err(e) = self.execute(t.command, &t.params) {
            self.log(LogKind::Error, e.0.clone());
            self.events.push(Event::Error { message: e.0 });
        }
    }

    fn set_listing(&mut self, side: Side, listing: Listing, select: Option<String>) {
        let pane = self.pane_mut(side);
        pane.listing = listing.entries;
        pane.generation = next_generation();
        pane.truncated = listing.truncated;
        pane.zoneless_times = listing.zoneless_times;
        pane.loading = false;
        let names: BTreeSet<&String> = pane.listing.iter().map(|e| &e.name).collect();
        pane.selected.retain(|n| names.contains(n));
        if let Some(sel) = select
            && names.contains(&sel)
        {
            pane.selected = [sel.clone()].into();
            pane.anchor = Some(sel);
        }
    }

    /// Go to a folder; keeps the old one if it can't be read.
    pub fn navigate(&mut self, side: Side, path: VPath) -> Result<()> {
        self.navigate_with(side, path, Hist::Push, None)
    }

    pub(crate) fn navigate_with(
        &mut self,
        side: Side,
        target: VPath,
        hist: Hist,
        select: Option<String>,
    ) -> Result<()> {
        self.navigate_inner(side, target, hist, select, false)
    }

    /// `mirror`: the other side's folder change is being followed (synchronized browsing).
    pub(crate) fn navigate_inner(
        &mut self,
        side: Side,
        target: VPath,
        hist: Hist,
        select: Option<String>,
        mirror: bool,
    ) -> Result<()> {
        if side == Side::Remote {
            let p = target.to_string();
            self.log(LogKind::Command, format!("LIST {p}"));
            if self.tab.worker.is_some() {
                return self.send(
                    Op::List(target.clone()),
                    Pending::Navigate {
                        side,
                        target,
                        hist,
                        select,
                        fallback: None,
                        mirror,
                    },
                );
            }
        }
        let listing = self.fs_mut(side)?.list(&target)?;
        self.arrive(side, target, hist, listing, select, mirror);
        Ok(())
    }

    /// A listing for `target` arrived: switch the pane there and update history. With
    /// synchronized browsing on, a folder the user opened is followed on the other side.
    fn arrive(
        &mut self,
        side: Side,
        target: VPath,
        hist: Hist,
        listing: Listing,
        select: Option<String>,
        mirror: bool,
    ) {
        let follow = !mirror && !matches!(hist, Hist::None) && self.pane(side).path != target;
        let follow_select = follow.then(|| select.clone()).flatten();
        let pane = self.pane_mut(side);
        let old = std::mem::replace(&mut pane.path, target);
        if old != pane.path {
            match hist {
                Hist::None => {}
                Hist::Push => {
                    pane.back.push(old);
                    pane.fwd.clear();
                }
                Hist::Back => pane.fwd.push(old),
                Hist::Forward => pane.back.push(old),
            }
            pane.selected.clear();
            pane.anchor = None;
            pane.filter.clear();
        }
        self.set_listing(side, listing, select);
        if follow {
            self.follow(side, follow_select);
        }
    }

    /// Run a file operation. Local and demo work immediately; a server connection runs it
    /// in the background and reports through [`Session::events`].
    pub(crate) fn fs_op(&mut self, side: Side, op: Op, mut after: After) -> Result<Json> {
        if side == Side::Remote && self.tab.worker.is_some() {
            self.send(op, Pending::Op { side, after })?;
            return Ok(json!({"status": "pending"}));
        }
        let out = remote::run_op(self.fs_mut(side)?.as_mut(), op).map_err(EngineError::from)?;
        let then = after.then.take();
        let result = self.finish_op(side, out, after);
        self.reload_then(side, result.1, then)?;
        Ok(result.0)
    }

    /// Logs and notices after a finished operation; returns (result JSON, name to select).
    fn finish_op(&mut self, side: Side, out: OpOut, after: After) -> (Json, Option<String>) {
        if side == Side::Remote {
            for l in after.logs {
                self.log(LogKind::Command, l);
            }
        }
        match out {
            OpOut::Removed { deleted, errors } => {
                for e in &errors {
                    self.log(LogKind::Error, e.clone());
                }
                let n = deleted.to_string();
                self.events.push(Event::Notice {
                    message: trf("{count} deleted", &[("count", &n)]),
                });
                if let Some(e) = errors.first() {
                    self.events.push(Event::Error { message: e.clone() });
                }
                (json!({"deleted": deleted, "failed": errors.len()}), None)
            }
            OpOut::Changed {
                changed,
                failed,
                skipped,
                errors,
            } => {
                self.report_changed(changed, failed, skipped, &errors);
                (
                    json!({"changed": changed, "failed": failed, "skipped": skipped}),
                    after.select,
                )
            }
            _ => (json!({}), after.select),
        }
    }

    /// Log and tell the user how a permission change went.
    fn report_changed(&mut self, changed: usize, failed: usize, skipped: usize, errors: &[String]) {
        for e in errors {
            self.log(LogKind::Error, e.clone());
        }
        let mut message = trf("{count} changed", &[("count", &changed.to_string())]);
        if skipped > 0 {
            message.push_str(" · ");
            message.push_str(&trf("{count} links skipped", &[("count", &skipped.to_string())]));
        }
        self.events.push(Event::Notice { message });
        if failed > 0 {
            let first = errors.first().cloned().unwrap_or_default();
            self.events.push(Event::Error {
                message: trf(
                    "{count} could not be changed, e.g. {error}",
                    &[("count", &failed.to_string()), ("error", &first)],
                ),
            });
        }
    }

    fn send(&mut self, op: Op, pending: Pending) -> Result<()> {
        let loading_side = match &pending {
            Pending::Navigate { side, .. } | Pending::Reload { side, .. } => Some(*side),
            Pending::Op { .. } | Pending::Preview { .. } | Pending::Copy(_) => None,
        };
        let Some(id) = self.tab.worker.as_mut().and_then(|w| w.send(op)) else {
            return err(tr("The connection was lost"));
        };
        if let Some(side) = loading_side {
            self.pane_mut(side).loading = true;
        }
        self.tab.pending.insert(id, pending);
        Ok(())
    }

    /// Take everything the user should be told about since the last call.
    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }

    /// Something is still running (connecting, server operations, demo transfers).
    /// Something is still running in any tab, or a transfer is waiting that can start.
    pub fn busy(&self) -> bool {
        self.all_tabs().any(Tab::busy)
            || self.update_running()
            || self.transfers.iter().any(|t| t.state == TState::Running)
            || self
                .transfers
                .iter()
                .any(|t| t.delete.is_some() && t.state == TState::Queued && self.can_run(t))
            || (!self.queue_paused
                && self
                    .transfers
                    .iter()
                    .any(|t| t.state == TState::Queued && self.can_run(t)))
    }

    /// Block until nothing is running or `timeout` passed (CLI, tests).
    pub fn wait_idle(&mut self, timeout: std::time::Duration) {
        let start = std::time::Instant::now();
        while self.busy() && start.elapsed() < timeout {
            self.tick(0.05);
            if self.busy() {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
    }

    /// Visible entries of a pane: hidden files and filter applied, folders first, sorted.
    /// Cached: rebuilt only after the listing, filter, sort order or hidden-files setting changed.
    pub fn visible(&self, side: Side) -> std::sync::Arc<Vec<Entry>> {
        let pane = self.pane(side);
        // "Only differences": rows also depend on the other folder.
        let only_diff = if self.compare_only_diff {
            self.comparison()
        } else {
            None
        };
        let key = (
            pane.generation,
            pane.filter.clone(),
            pane.sort,
            pane.asc,
            self.settings.show_hidden,
            only_diff.as_ref().map(|_| self.pane(side.other()).generation),
        );
        if let Ok(cache) = pane.view.try_borrow()
            && cache.key.as_ref() == Some(&key)
        {
            return cache.rows.clone();
        }
        let mut rows = sorted_view(pane, self.settings.show_hidden);
        if let Some(c) = &only_diff {
            rows.retain(|e| c.get(side, &e.name) != Some(compare::Cmp::Same));
        }
        let rows = std::sync::Arc::new(rows);
        if let Ok(mut cache) = pane.view.try_borrow_mut() {
            *cache = ViewCache {
                key: Some(key),
                rows: rows.clone(),
            };
        }
        rows
    }

    // ---- simulation (demo) ---------------------------------------------------------------

    /// Advance time: finishes demo connections and moves demo transfers.
    /// Returns true while something is in progress (the UI keeps repainting).
    pub fn tick(&mut self, dt: f64) -> bool {
        self.now += dt;
        // Every tab, also those in the background: connections finish, listings arrive.
        self.for_each_tab(|s| {
            let first_event = s.events.len();
            s.poll_worker();
            s.poll_reconnect();
            if let Conn::Connecting { site, since } = &s.tab.conn
                && s.tab.worker.is_none()
                && s.now - since > 0.9
            {
                let site = site.clone();
                demo::finish_connect(s, site);
            }
            s.tag_events(first_event);
        });
        self.poll_update();
        self.poll_download();
        let mut busy = self.all_tabs().any(Tab::busy) || self.update_running() || self.update_downloading();
        if !self.queue_paused {
            busy |= demo::advance_transfers(self, dt);
        }
        if !self.pools.is_empty() {
            self.run_transfers(dt);
            busy |= self.transfers.iter().any(|t| t.state == TState::Running);
        }
        if !self.edits.is_empty() {
            self.poll_edits();
        }
        self.gc_pools();
        busy
    }
}

impl Default for Session {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
