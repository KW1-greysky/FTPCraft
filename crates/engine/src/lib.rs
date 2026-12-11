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

pub mod cmd;
pub mod compare;
pub mod demo;
pub mod edit;
pub mod remote;
pub mod store;
pub mod sync;
pub mod transfer;
pub mod vault;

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
        json!({
            "id": self.id, "direction": self.direction, "name": self.name, "from": self.from,
            "to": self.to, "size": self.size, "done": self.done as u64, "state": self.state,
        })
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
        }
    }
}

/// Most tabs open at the same time.
pub const MAX_TABS: usize = 16;

/// One tab: its own two panes and its own server connection.
pub struct Tab {
    pub id: u32,
    pub local: Pane,
    pub remote: Pane,
    pub focus: Side,
    pub conn: Conn,
    /// Demo server file system (real servers live in the worker thread).
    pub remote_fs: Option<Box<dyn Vfs>>,
    /// Background connection (real servers).
    pub(crate) worker: Option<Worker>,
    pub(crate) pending: HashMap<u64, Pending>,
    pub(crate) connect_ctx: Option<ConnectCtx>,
    /// Transfer pool of the current connection (set while online with a real server).
    pub(crate) pool_key: Option<String>,
    /// Last folder comparison, keyed by the generations of both panes.
    pub(crate) compare_cache: std::cell::RefCell<Option<compare::Cached>>,
}

impl Tab {
    fn new(id: u32, local: Pane) -> Self {
        Self {
            id,
            local,
            remote: Pane::new(VPath::root()),
            focus: Side::Local,
            conn: Conn::Off,
            remote_fs: None,
            worker: None,
            pending: HashMap::new(),
            connect_ctx: None,
            pool_key: None,
            compare_cache: std::cell::RefCell::new(None),
        }
    }

    /// Server name, or "Not connected".
    pub fn title(&self) -> String {
        match &self.conn {
            Conn::Off => tr("Not connected").to_string(),
            Conn::Connecting { site, .. } | Conn::Online { site } => site.name.clone(),
        }
    }

    pub fn state(&self) -> &'static str {
        match self.conn {
            Conn::Off => "off",
            Conn::Connecting { .. } => "connecting",
            Conn::Online { .. } => "online",
        }
    }

    fn busy(&self) -> bool {
        matches!(self.conn, Conn::Connecting { .. }) || !self.pending.is_empty()
    }
}

/// A tab as shown in the tab bar.
#[derive(Clone, Debug, Serialize)]
pub struct TabInfo {
    pub id: u32,
    pub title: String,
    /// `off`, `connecting` or `online`.
    pub state: &'static str,
    pub active: bool,
}

/// Transfers to the same server share one pool, whichever tab started them.
pub(crate) fn pool_key(site: &Site) -> String {
    format!(
        "{}://{}@{}:{}",
        site.protocol.label().to_ascii_lowercase(),
        site.user,
        site.host.to_ascii_lowercase(),
        site.port
    )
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
    /// Open edited files in a program (off in tests and the demo).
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
}

/// Something the UI (or CLI) should react to.
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "event", rename_all = "camelCase")]
pub enum Event {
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

#[derive(Debug)]
pub(crate) struct After {
    pub logs: Vec<String>,
    pub select: Option<String>,
}

#[derive(Debug)]
pub(crate) enum Pending {
    Navigate {
        side: Side,
        target: VPath,
        hist: Hist,
        select: Option<String>,
        fallback: Option<VPath>,
    },
    Reload {
        side: Side,
        select: Option<String>,
    },
    Op {
        side: Side,
        after: After,
    },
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
            let st = store::Store::new(dir);
            s.known_hosts = KnownHosts::load(&st.known_hosts_path());
            s.sites = st.load_sites();
            if let Some(settings) = st.load_settings() {
                s.settings = settings;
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

    // ---- tabs ----------------------------------------------------------------------------------

    /// Make tab `id` the one commands work on. False if there is no such tab.
    pub(crate) fn enter_tab(&mut self, id: u32) -> bool {
        if self.tab.id == id {
            return true;
        }
        match self.others.iter_mut().find(|t| t.id == id) {
            Some(t) => {
                std::mem::swap(&mut self.tab, t);
                true
            }
            None => false,
        }
    }

    /// Questions that rerun a command (password, host key, vault) get the tab they belong to,
    /// so answering them works even after the user switched tabs.
    fn tag_events(&mut self, from: usize) {
        let id = self.tab.id;
        for e in self.events.iter_mut().skip(from) {
            let params = match e {
                Event::HostKeyUnknown { params, .. } | Event::PasswordRequired { params, .. } => params,
                Event::VaultLocked {
                    command: Some(_),
                    params,
                } => params,
                _ => continue,
            };
            if params.is_null() {
                *params = json!({});
            }
            if let Some(o) = params.as_object_mut() {
                o.insert("tab".into(), json!(id));
            }
        }
    }

    /// Run `f` once in the context of every tab (in display order).
    pub(crate) fn for_each_tab(&mut self, mut f: impl FnMut(&mut Session)) {
        let back = self.tab.id;
        for id in self.tab_order.clone() {
            if self.enter_tab(id) {
                f(self);
            }
        }
        self.enter_tab(back);
    }

    fn all_tabs(&self) -> impl Iterator<Item = &Tab> {
        std::iter::once(&self.tab).chain(self.others.iter())
    }

    /// Tabs in display order, for the tab bar.
    pub fn tabs(&self) -> Vec<TabInfo> {
        self.tab_order
            .iter()
            .filter_map(|id| self.all_tabs().find(|t| t.id == *id))
            .map(|t| TabInfo {
                id: t.id,
                title: t.title(),
                state: t.state(),
                active: t.id == self.active_tab,
            })
            .collect()
    }

    /// Saved servers some tab is connected to: (site id, online; false = still connecting).
    pub fn connected_sites(&self) -> Vec<(u32, bool)> {
        self.all_tabs()
            .filter_map(|t| match &t.conn {
                Conn::Online { site } => Some((site.id, true)),
                Conn::Connecting { site, .. } => Some((site.id, false)),
                Conn::Off => None,
            })
            .filter(|(id, _)| *id != 0)
            .collect()
    }

    /// Open a new tab next to the current one (same local folder) and make it the current
    /// and active tab. Returns its id.
    pub(crate) fn open_tab(&mut self) -> Result<u32> {
        if self.tab_order.len() >= MAX_TABS {
            return err(trf("At most {count} tabs", &[("count", &MAX_TABS.to_string())]));
        }
        let id = self.next_tab;
        self.next_tab += 1;
        let mut local = self.tab.local.clone();
        local.back.clear();
        local.fwd.clear();
        let pos = self
            .tab_order
            .iter()
            .position(|t| *t == self.tab.id)
            .map_or(self.tab_order.len(), |p| p + 1);
        self.tab_order.insert(pos, id);
        self.others.push(Tab::new(id, local));
        self.active_tab = id;
        self.enter_tab(id);
        Ok(id)
    }

    /// Close the current tab. Its transfers keep running. The last tab is not closed but
    /// disconnected.
    pub(crate) fn close_tab(&mut self) {
        let id = self.tab.id;
        if self.tab_order.len() <= 1 || self.others.is_empty() {
            self.disconnect_tab();
            return;
        }
        // Demo transfers land in this tab's file system, which goes away with it.
        for t in &mut self.transfers {
            if t.tab == id
                && t.payload.is_some()
                && matches!(t.state, TState::Queued | TState::Running | TState::Paused)
            {
                t.state = TState::Failed(tr("The tab was closed").into());
                t.speed = 0.0;
            }
        }
        if let Conn::Online { site } | Conn::Connecting { site, .. } = &self.tab.conn {
            let host = site.host.clone();
            self.log(LogKind::Info, trf("Disconnected from {host}", &[("host", &host)]));
        }
        let pos = self.tab_order.iter().position(|t| *t == id).unwrap_or(0);
        self.tab_order.retain(|t| *t != id);
        let next = self
            .tab_order
            .get(pos.min(self.tab_order.len().saturating_sub(1)))
            .copied()
            .unwrap_or(self.active_tab);
        if self.active_tab == id {
            self.active_tab = next;
        }
        // Take the next tab out of `others` and drop the closed one (and with it the browsing
        // connection). Transfer pools stay; see `gc_pools`.
        if let Some(p) = self.others.iter().position(|t| t.id == next) {
            let closed = std::mem::replace(&mut self.tab, self.others.swap_remove(p));
            drop(closed);
        }
        self.gc_pools();
    }

    /// Disconnect the current tab (log line, connection dropped, demo transfers back to queued).
    pub(crate) fn disconnect_tab(&mut self) {
        if let Conn::Online { site } | Conn::Connecting { site, .. } = &self.tab.conn {
            let host = site.host.clone();
            self.log(LogKind::Info, trf("Disconnected from {host}", &[("host", &host)]));
        }
        self.drop_connection();
        let id = self.tab.id;
        for t in &mut self.transfers {
            if t.tab == id && t.payload.is_some() && t.state == TState::Running {
                t.state = TState::Queued;
            }
        }
    }

    /// Drop pools no tab is connected with and no transfer still needs.
    fn gc_pools(&mut self) {
        let used: std::collections::HashSet<String> = self
            .all_tabs()
            .filter_map(|t| t.pool_key.clone())
            .chain(
                self.transfers
                    .iter()
                    .filter(|t| matches!(t.state, TState::Queued | TState::Running))
                    .filter_map(|t| t.pool_key.clone()),
            )
            .collect();
        self.pools.retain(|k, _| used.contains(k));
    }

    /// Whether a transfer can start now (its server pool or, in the demo, its tab is there).
    fn can_run(&self, t: &Transfer) -> bool {
        match &t.pool_key {
            Some(k) => self.pools.contains_key(k),
            None => {
                t.payload.is_some()
                    && self
                        .all_tabs()
                        .any(|x| x.id == t.tab && matches!(x.conn, Conn::Online { .. }))
            }
        }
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
        let path = self.pane(side).path.clone();
        if side == Side::Remote && self.tab.worker.is_some() {
            return self.send(Op::List(path), Pending::Reload { side, select });
        }
        let listing = self.fs_mut(side)?.list(&path)?;
        self.set_listing(side, listing, select);
        Ok(())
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
                    },
                );
            }
        }
        let listing = self.fs_mut(side)?.list(&target)?;
        self.arrive(side, target, hist, listing, select);
        Ok(())
    }

    /// A listing for `target` arrived: switch the pane there and update history.
    fn arrive(&mut self, side: Side, target: VPath, hist: Hist, listing: Listing, select: Option<String>) {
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
    }

    /// Run a file operation. Local and demo work immediately; a server connection runs it
    /// in the background and reports through [`Session::events`].
    pub(crate) fn fs_op(&mut self, side: Side, op: Op, after: After) -> Result<Json> {
        if side == Side::Remote && self.tab.worker.is_some() {
            self.send(op, Pending::Op { side, after })?;
            return Ok(json!({"status": "pending"}));
        }
        let out = remote::run_op(self.fs_mut(side)?.as_mut(), op).map_err(EngineError::from)?;
        let result = self.finish_op(side, out, after);
        self.reload_select(side, result.1)?;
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
            Pending::Op { .. } => None,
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
            || self.transfers.iter().any(|t| t.state == TState::Running)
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

    // ---- background messages ---------------------------------------------------------------

    fn poll_worker(&mut self) {
        let Some(w) = &self.tab.worker else { return };
        for m in w.poll() {
            match m {
                Msg::Connected {
                    home,
                    key_type,
                    fingerprint,
                } => self.on_connected(home, key_type, fingerprint),
                Msg::Failed(e) => self.on_connect_failed(e),
                Msg::Done { id, result } => self.on_done(id, result),
                Msg::Closed | Msg::Lost(_) => {
                    if self.tab.worker.is_some() {
                        let was_online = self.is_online();
                        // Log first, while the line can still name the server.
                        if was_online {
                            let msg = match &m {
                                Msg::Lost(detail) => trf(
                                    "The server closed the connection ({detail}). Reconnect with Ctrl+R.",
                                    &[("detail", detail)],
                                ),
                                _ => tr("The connection was closed").to_string(),
                            };
                            self.log(LogKind::Error, msg.clone());
                            self.events.push(Event::Error { message: msg });
                        }
                        self.drop_connection();
                    }
                    return;
                }
            }
        }
    }

    /// Drop the current tab's connection. If no other tab is connected to the same server,
    /// its running transfers stop and continue from where they are after reconnecting.
    pub(crate) fn drop_connection(&mut self) {
        if let Some(key) = self.tab.pool_key.take()
            && !self.others.iter().any(|t| t.pool_key.as_ref() == Some(&key))
        {
            for t in &mut self.transfers {
                if t.state == TState::Running && t.pool_key.as_ref() == Some(&key) {
                    if let Some(c) = &t.ctl {
                        c.store(transfer::PAUSE, std::sync::atomic::Ordering::Relaxed);
                    }
                    t.state = TState::Queued;
                    t.resume = true;
                    t.speed = 0.0;
                    t.ctl = None;
                }
            }
            self.pools.remove(&key);
        }
        self.tab.worker = None;
        self.tab.pending.clear();
        self.tab.remote_fs = None;
        self.tab.remote = Pane::new(VPath::root());
        self.tab.conn = Conn::Off;
        self.tab.connect_ctx = None;
    }

    fn on_connected(&mut self, home: VPath, key_type: String, fingerprint: String) {
        let Some(ctx) = self.tab.connect_ctx.take() else { return };
        if ctx.remember {
            match self
                .known_hosts
                .trust(&ctx.site.host, ctx.site.port, &key_type, &fingerprint)
            {
                Ok(()) => self.log(
                    LogKind::Info,
                    trf("Host key for {host} saved", &[("host", &ctx.site.host)]),
                ),
                Err(e) => self.log(
                    LogKind::Error,
                    trf("Could not save the host key: {detail}", &[("detail", &e.to_string())]),
                ),
            }
        }
        if let Some(x) = self.sites.iter_mut().find(|x| x.id == ctx.site.id) {
            x.host_key_known = true;
        }
        if ctx.save_password
            && let Some(pw) = self.secrets.get(&ctx.secret_key).cloned()
        {
            self.save_password(&ctx.secret_key, &pw);
        }
        let detail = if key_type.is_empty() {
            ctx.site.protocol.label().to_string()
        } else {
            format!("{}, {key_type}", ctx.site.protocol.label())
        };
        self.log(LogKind::Reply, trf("Connected ({detail})", &[("detail", &detail)]));
        if ctx.site.protocol == ftpcraft_core::Protocol::Ftp {
            self.log(
                LogKind::Error,
                tr("Warning: FTP sends password and data in plain text").to_string(),
            );
        }
        // Transfer workers open their own connections with the verified identity.
        let mut spec = ctx.spec.clone();
        if !fingerprint.is_empty() {
            spec.known_fingerprint = Some(fingerprint.clone());
        }
        spec.accept_fingerprint = None;
        // Up to 8 workers; each connects only when it gets its first job. A second tab on the
        // same server reuses the pool that is already there.
        let key = pool_key(&ctx.site);
        self.pools
            .entry(key.clone())
            .or_insert_with(|| transfer::Pool::new(spec, 8));
        self.tab.pool_key = Some(key);
        self.log(LogKind::Reply, trf("Logged in as {user}", &[("user", &ctx.site.user)]));
        let target = match VPath::parse(&ctx.site.remote_dir) {
            Ok(p) if !ctx.site.remote_dir.trim().is_empty() => p,
            _ => home.clone(),
        };
        self.tab.remote = Pane::new(target.clone());
        self.tab.conn = Conn::Online { site: ctx.site };
        let p = target.to_string();
        self.log(LogKind::Command, format!("LIST {p}"));
        let fallback = (target != home).then_some(home);
        let _ = self.send(
            Op::List(target.clone()),
            Pending::Navigate {
                side: Side::Remote,
                target,
                hist: Hist::None,
                select: None,
                fallback,
            },
        );
    }

    fn on_connect_failed(&mut self, e: ConnectError) {
        let ctx = self.tab.connect_ctx.take();
        self.drop_connection();
        let Some(ctx) = ctx else { return };
        let site = &ctx.site;
        match e {
            ConnectError::HostKeyUnknown { key_type, fingerprint } => {
                self.log(
                    LogKind::Info,
                    trf("Unknown host key for {host}", &[("host", &site.host)]),
                );
                self.events.push(Event::HostKeyUnknown {
                    command: ctx.command,
                    params: ctx.params,
                    host: site.host.clone(),
                    port: site.port,
                    key_type,
                    fingerprint,
                });
            }
            ConnectError::HostKeyChanged { expected, got, .. } => {
                let msg = trf(
                    "Warning: the server key of {host} has changed (stored {expected}, now {got}). This can mean an attack. Not connected.",
                    &[("host", &site.host), ("expected", &expected), ("got", &got)],
                );
                self.log(LogKind::Error, msg.clone());
                self.events.push(Event::Error { message: msg });
            }
            ConnectError::AuthFailed { .. } | ConnectError::KeyFile(_) => {
                self.secrets.remove(&ctx.secret_key);
                let passphrase = matches!(e, ConnectError::KeyFile(_));
                let msg = if passphrase {
                    trf("Could not read the key file: {detail}", &[("detail", &e.to_string())])
                } else {
                    tr("Login failed: user or password wrong").to_string()
                };
                self.log(LogKind::Error, msg);
                self.events.push(Event::PasswordRequired {
                    command: ctx.command,
                    params: ctx.params,
                    host: site.host.clone(),
                    user: site.user.clone(),
                    failed: true,
                    passphrase,
                });
            }
            ConnectError::Agent(d) => {
                let msg = trf("SSH agent: {detail}", &[("detail", &d)]);
                self.log(LogKind::Error, msg.clone());
                self.events.push(Event::Error { message: msg });
            }
            ConnectError::Timeout => {
                let msg = trf("Connection to {host} timed out", &[("host", &site.host)]);
                self.log(LogKind::Error, msg.clone());
                self.events.push(Event::Error { message: msg });
            }
            ConnectError::Network(d) | ConnectError::Protocol(d) => {
                let msg = trf(
                    "Could not connect to {host}: {detail}",
                    &[("host", &site.host), ("detail", &d)],
                );
                self.log(LogKind::Error, msg.clone());
                self.events.push(Event::Error { message: msg });
            }
        }
    }

    fn on_done(&mut self, id: u64, result: std::result::Result<OpOut, ftpcraft_vfs::VfsError>) {
        let Some(pending) = self.tab.pending.remove(&id) else {
            return;
        };
        match (pending, result) {
            (
                Pending::Navigate {
                    side,
                    target,
                    hist,
                    select,
                    ..
                },
                Ok(OpOut::Listing(l)),
            ) => {
                self.arrive(side, target, hist, l, select);
                if side == Side::Remote {
                    let n = self.tab.remote.listing.len().to_string();
                    self.log(
                        LogKind::Reply,
                        trf("Directory listing received: {count} entries", &[("count", &n)]),
                    );
                }
            }
            (
                Pending::Navigate {
                    side,
                    fallback: Some(home),
                    ..
                },
                Err(e),
            ) => {
                self.log(LogKind::Error, EngineError::from(e).0);
                let _ = self.send(
                    Op::List(home.clone()),
                    Pending::Navigate {
                        side,
                        target: home,
                        hist: Hist::None,
                        select: None,
                        fallback: None,
                    },
                );
            }
            (Pending::Reload { side, select }, Ok(OpOut::Listing(l))) => self.set_listing(side, l, select),
            (Pending::Op { side, after }, Ok(out)) => {
                let (_, select) = self.finish_op(side, out, after);
                let _ = self.reload_select(side, select);
            }
            (Pending::Navigate { side, .. } | Pending::Reload { side, .. }, Err(e)) => {
                self.pane_mut(side).loading = false;
                let msg = EngineError::from(e).0;
                self.log(LogKind::Error, msg.clone());
                self.events.push(Event::Error { message: msg });
            }
            (Pending::Op { .. }, Err(e)) => {
                let msg = EngineError::from(e).0;
                self.log(LogKind::Error, msg.clone());
                self.events.push(Event::Error { message: msg });
            }
            (p, Ok(_)) => self.log(LogKind::Error, format!("unexpected reply for {p:?}")),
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
            if let Conn::Connecting { site, since } = &s.tab.conn
                && s.tab.worker.is_none()
                && s.now - since > 0.9
            {
                let site = site.clone();
                demo::finish_connect(s, site);
            }
            s.tag_events(first_event);
        });
        let mut busy = self.all_tabs().any(Tab::busy);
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

impl Session {
    /// Start queued real transfers (up to the parallel limit) and apply worker reports.
    fn run_transfers(&mut self, dt: f64) {
        use std::sync::atomic::AtomicU8;
        if !self.queue_paused {
            let mut free = self
                .settings
                .parallel
                .saturating_sub(self.transfers.iter().filter(|t| t.state == TState::Running).count());
            for t in &mut self.transfers {
                if free == 0 {
                    break;
                }
                if t.state != TState::Queued {
                    continue;
                }
                // A copy needs both ends; a permission job only its folder.
                let (local, remote, chmod) = match (&t.chmod, &t.sync, &t.local_path, &t.remote_path) {
                    (Some(c), ..) => (std::path::PathBuf::new(), c.path.clone(), Some((c.mode, c.scope))),
                    (None, Some(j), ..) => (std::path::PathBuf::new(), j.remote_root.clone(), None),
                    (None, None, Some(l), Some(r)) => (l.clone(), r.clone(), None),
                    _ => continue,
                };
                // Waits until a tab connects to its server again.
                let Some(pool) = t.pool_key.as_ref().and_then(|k| self.pools.get(k)) else {
                    continue;
                };
                let ctl = std::sync::Arc::new(AtomicU8::new(transfer::RUN));
                // Edited files always go whole (an editor rewrites them) and uploads are checked
                // against what the server had when we last looked.
                let job = transfer::Job {
                    id: t.id,
                    direction: t.direction,
                    local,
                    remote,
                    is_dir: t.is_dir,
                    resume: t.resume && t.edit.is_none(),
                    ctl: ctl.clone(),
                    chmod,
                    expect: t.edit.as_ref().and_then(|e| e.expect),
                    report: t.edit.is_some(),
                    sync: t.sync.clone(),
                };
                if pool.send(job) {
                    t.ctl = Some(ctl);
                    t.state = TState::Running;
                    t.speed = 0.0;
                    free -= 1;
                }
            }
        }
        let msgs: Vec<transfer::XMsg> = self.pools.values().flat_map(transfer::Pool::poll).collect();
        let mut finished = Vec::new();
        let mut failed = Vec::new();
        let mut changed = Vec::new();
        let mut edit_msgs = Vec::new();
        let mut planned = Vec::new();
        for m in msgs {
            let id = m.id();
            let Some(t) = self.transfers.iter_mut().find(|t| t.id == id) else {
                continue;
            };
            if let Some(link) = &t.edit {
                match &m {
                    transfer::XMsg::Done { .. }
                    | transfer::XMsg::Failed { .. }
                    | transfer::XMsg::Conflict { .. }
                    | transfer::XMsg::Stat { .. } => edit_msgs.push((link.id, id, t.direction, m.clone())),
                    _ => {}
                }
            }
            match m {
                transfer::XMsg::Conflict { .. } => {
                    // Nothing was sent; the edit reports it. The row leaves the queue.
                    t.state = TState::Done;
                    t.ctl = None;
                    t.speed = 0.0;
                }
                transfer::XMsg::Stat { .. } => {}
                transfer::XMsg::Planned { body, .. } => {
                    t.done = body.seen as f64;
                    t.speed = 0.0;
                    t.ctl = None;
                    t.state = TState::Done;
                    planned.push((id, *body));
                }
                transfer::XMsg::Changed {
                    changed: n,
                    failed: f,
                    skipped,
                    errors,
                    ..
                } => {
                    t.done = n as f64;
                    t.speed = 0.0;
                    t.ctl = None;
                    t.state = TState::Done;
                    if let Some(c) = &mut t.chmod {
                        c.changed = n;
                        c.failed = f;
                        c.skipped = skipped;
                        changed.push((c.clone(), t.pool_key.clone(), errors));
                    }
                }
                transfer::XMsg::Total { total, .. } => t.size = total.max(1),
                transfer::XMsg::Progress { done, .. } => {
                    let delta = (done as f64 - t.done).max(0.0);
                    // Smoothed speed from reports ~10× per second.
                    let inst = if dt > 0.0 { delta / dt.max(0.05) } else { 0.0 };
                    t.speed = if t.speed == 0.0 {
                        inst
                    } else {
                        t.speed * 0.8 + inst * 0.2
                    };
                    t.done = done as f64;
                }
                transfer::XMsg::Done { .. } => {
                    t.done = t.size as f64;
                    t.speed = 0.0;
                    t.state = TState::Done;
                    t.ctl = None;
                    finished.push((
                        t.direction,
                        t.name.clone(),
                        t.size,
                        t.to_dir.clone(),
                        t.pool_key.clone(),
                        t.edit.is_some(),
                    ));
                }
                transfer::XMsg::Stopped { done, .. } => {
                    t.done = done as f64;
                    t.speed = 0.0;
                    t.ctl = None;
                    t.resume = true;
                    if t.state == TState::Running {
                        t.state = TState::Queued;
                    }
                }
                transfer::XMsg::Failed { error, .. } => {
                    t.speed = 0.0;
                    t.ctl = None;
                    t.resume = true;
                    t.state = TState::Failed(error.clone());
                    failed.push(format!("{}: {error}", t.name));
                }
            }
        }
        for line in failed {
            self.log(LogKind::Error, line);
        }
        for (job, pool, errors) in changed {
            self.report_changed(job.changed, job.failed, job.skipped, &errors);
            self.reload_inside(job.side, &job.path, pool.as_deref());
        }
        for (dir, name, size, to_dir, pool, edited) in finished {
            let text = if dir == Direction::Upload {
                "Uploaded: {name} ({size})"
            } else {
                "Downloaded: {name} ({size})"
            };
            let sz = ftpcraft_i18n::fmt_size(size);
            self.log(LogKind::Reply, trf(text, &[("name", &name), ("size", &sz)]));
            // An edited file is downloaded into a temporary folder, not into a pane.
            if !(edited && dir == Direction::Download) {
                self.reload_where(dir, &to_dir, pool.as_deref());
            }
        }
        // Conflicts leave no row behind.
        let gone: Vec<u64> = edit_msgs
            .iter()
            .filter(|(.., m)| matches!(m, transfer::XMsg::Conflict { .. }))
            .map(|(_, tid, ..)| *tid)
            .collect();
        self.transfers.retain(|t| !gone.contains(&t.id));
        for (edit_id, tid, dir, m) in edit_msgs {
            self.on_edit_transfer(edit_id, tid, dir, m);
        }
        for (tid, body) in planned {
            self.on_sync_planned(tid, body);
        }
    }

    /// After a permission job on `folder`: reload every tab showing it, its parent or anything
    /// inside it (on the server: only tabs connected to the same server).
    pub(crate) fn reload_inside(&mut self, side: Side, folder: &VPath, pool: Option<&str>) {
        let parent = folder.parent();
        self.for_each_tab(|s| {
            let same_server = side == Side::Local || s.tab.pool_key.as_deref() == pool;
            let path = &s.pane(side).path;
            let shows = path.segments().starts_with(folder.segments()) || parent.as_ref() == Some(path);
            if same_server && shows && (side == Side::Local || s.is_online()) {
                let _ = s.reload(side);
            }
        });
    }

    /// After a finished transfer: reload every tab that shows the target folder (for uploads
    /// only tabs connected to the same server).
    pub(crate) fn reload_where(&mut self, dir: Direction, to_dir: &VPath, pool: Option<&str>) {
        let side = if dir == Direction::Upload {
            Side::Remote
        } else {
            Side::Local
        };
        self.for_each_tab(|s| {
            let same_server = side == Side::Local || pool.is_none() || s.tab.pool_key.as_deref() == pool;
            if same_server && s.pane(side).path == *to_dir && (side == Side::Local || s.is_online()) {
                let _ = s.reload(side);
            }
        });
    }
}

impl Session {
    /// Store a password where the settings say (system keychain or FTPCraft vault).
    /// Reports problems as events; never fails the calling command.
    pub(crate) fn save_password(&mut self, account: &str, password: &str) {
        if self.settings.password_store == "vault" {
            match self.vault.as_mut() {
                Some(v) if v.unlocked() => match v.set(account, password) {
                    Ok(()) => self.log(LogKind::Info, tr("Password saved in the FTPCraft vault").to_string()),
                    Err(e) => self.events.push(Event::Error { message: e.to_string() }),
                },
                Some(v) if v.exists() => {
                    // Save after the user unlocked the vault.
                    self.vault_queue.retain(|(a, _)| a != account);
                    self.vault_queue.push((account.to_string(), password.to_string()));
                    self.events.push(Event::VaultLocked {
                        command: None,
                        params: Json::Null,
                    });
                }
                _ => self.events.push(Event::Notice {
                    message: tr(
                        "Create the password vault in the settings first; the password is kept for this session only.",
                    )
                    .into(),
                }),
            }
            return;
        }
        if !self.use_keychain {
            return;
        }
        match store::keychain::set(account, password) {
            Ok(()) => self.log(LogKind::Info, tr("Password saved in the system keychain").to_string()),
            Err(e) => {
                let msg = trf(
                    "Keychain not available ({detail}); the password is kept for this session only.",
                    &[("detail", &e)],
                );
                self.log(LogKind::Error, msg.clone());
                self.events.push(Event::Notice { message: msg });
            }
        }
    }

    /// Saved password for `account`. `Err(())` = the vault holds passwords but is locked.
    pub(crate) fn saved_password(&mut self, account: &str) -> std::result::Result<Option<String>, ()> {
        if self.settings.password_store == "vault" {
            return match &self.vault {
                Some(v) if v.unlocked() => Ok(v.get(account).ok().flatten()),
                Some(v) if v.exists() => Err(()),
                _ => Ok(None),
            };
        }
        Ok(if self.use_keychain {
            store::keychain::get(account)
        } else {
            None
        })
    }

    pub(crate) fn forget_password(&mut self, account: &str) {
        if let Some(v) = self.vault.as_mut() {
            let _ = v.remove(account);
        }
        if self.use_keychain {
            store::keychain::delete(account);
        }
    }

    /// After unlocking: save what was waiting.
    pub(crate) fn flush_vault_queue(&mut self) {
        let queue = std::mem::take(&mut self.vault_queue);
        for (a, p) in queue {
            self.save_password(&a, &p);
        }
    }
}

impl Default for Session {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
