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
pub mod demo;

use std::collections::BTreeSet;
use std::fmt;

use chrono::{DateTime, Utc};
use ftpcraft_core::{Entry, Site, VPath};
use ftpcraft_i18n::{tr, trf};
use ftpcraft_vfs::{LocalFs, MemNode, Vfs};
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
    pub time: DateTime<Utc>,
    pub kind: LogKind,
    pub text: String,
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

#[derive(Clone, Debug)]
pub struct Settings {
    pub parallel: usize,
    pub show_hidden: bool,
    pub confirm_delete: bool,
    /// `None` = ask.
    pub conflict_default: Option<ConflictChoice>,
}

pub struct Session {
    pub local_fs: Box<dyn Vfs>,
    pub remote_fs: Option<Box<dyn Vfs>>,
    pub local: Pane,
    pub remote: Pane,
    pub focus: Side,
    pub sites: Vec<Site>,
    pub selected_site: Option<u32>,
    pub conn: Conn,
    pub transfers: Vec<Transfer>,
    pub next_id: u64,
    pub log: Vec<LogLine>,
    pub settings: Settings,
    pub queue_paused: bool,
    /// Seconds since start, advanced by [`Session::tick`].
    pub now: f64,
    /// Demo mode: fake servers and simulated transfers.
    pub demo: bool,
}

/// Longest log we keep in memory.
const MAX_LOG: usize = 5_000;

impl Session {
    /// Real session: local disk, no saved servers yet.
    pub fn new() -> Self {
        let fs = LocalFs::new();
        let home = fs.home();
        let mut s = Self::with(Box::new(fs), home, Vec::new(), false);
        s.log(LogKind::Info, tr("FTPCraft started").to_string());
        s
    }

    pub fn with(local_fs: Box<dyn Vfs>, start: VPath, sites: Vec<Site>, demo: bool) -> Self {
        let mut s = Self {
            local_fs,
            remote_fs: None,
            local: Pane::new(start),
            remote: Pane::new(VPath::root()),
            focus: Side::Local,
            sites,
            selected_site: None,
            conn: Conn::Off,
            transfers: Vec::new(),
            next_id: 1,
            log: Vec::new(),
            settings: Settings {
                parallel: 2,
                show_hidden: false,
                confirm_delete: true,
                conflict_default: None,
            },
            queue_paused: false,
            now: 0.0,
            demo,
        };
        if let Err(e) = s.reload(Side::Local) {
            s.log(LogKind::Error, e.0);
            s.local.path = s.local_fs.home();
            let _ = s.reload(Side::Local);
        }
        s
    }

    /// Run a registered command. This is the only way panels, CLI and MCP change state.
    pub fn execute(&mut self, id: &str, params: &Json) -> Result<Json> {
        let Some(spec) = cmd::find(id) else {
            return err(trf("Unknown command: {id}", &[("id", id)]));
        };
        if let Err(reason) = (spec.enabled)(self) {
            return err(reason);
        }
        (spec.run)(self, params)
    }

    pub fn pane(&self, side: Side) -> &Pane {
        match side {
            Side::Local => &self.local,
            Side::Remote => &self.remote,
        }
    }

    pub fn pane_mut(&mut self, side: Side) -> &mut Pane {
        match side {
            Side::Local => &mut self.local,
            Side::Remote => &mut self.remote,
        }
    }

    pub fn fs_mut(&mut self, side: Side) -> Result<&mut Box<dyn Vfs>> {
        match side {
            Side::Local => Ok(&mut self.local_fs),
            Side::Remote => self
                .remote_fs
                .as_mut()
                .ok_or_else(|| EngineError(tr("Not connected").into())),
        }
    }

    pub fn is_online(&self) -> bool {
        matches!(self.conn, Conn::Online { .. })
    }

    pub fn online_site(&self) -> Option<&Site> {
        match &self.conn {
            Conn::Online { site } => Some(site),
            _ => None,
        }
    }

    pub fn site(&self, id: u32) -> Option<&Site> {
        self.sites.iter().find(|s| s.id == id)
    }

    pub fn log(&mut self, kind: LogKind, text: String) {
        self.log.push(LogLine {
            time: Utc::now(),
            kind,
            text,
        });
        if self.log.len() > MAX_LOG {
            let cut = self.log.len() - MAX_LOG;
            self.log.drain(..cut);
        }
    }

    /// Re-read a pane's folder.
    pub fn reload(&mut self, side: Side) -> Result<()> {
        let path = self.pane(side).path.clone();
        let listing = self.fs_mut(side)?.list(&path)?;
        let pane = self.pane_mut(side);
        pane.listing = listing.entries;
        pane.truncated = listing.truncated;
        let names: BTreeSet<&String> = pane.listing.iter().map(|e| &e.name).collect();
        pane.selected.retain(|n| names.contains(n));
        Ok(())
    }

    /// Go to a folder; keeps the old one if it can't be read.
    pub fn navigate(&mut self, side: Side, path: VPath) -> Result<()> {
        let old = self.pane(side).path.clone();
        if old == path {
            return self.reload(side);
        }
        self.pane_mut(side).path = path;
        if let Err(e) = self.reload(side) {
            self.pane_mut(side).path = old;
            return Err(e);
        }
        let pane = self.pane_mut(side);
        pane.back.push(old);
        pane.fwd.clear();
        pane.selected.clear();
        pane.anchor = None;
        pane.filter.clear();
        if side == Side::Remote {
            let p = self.remote.path.to_string();
            self.log(LogKind::Command, format!("LIST {p}"));
        }
        Ok(())
    }

    /// Visible entries of a pane: hidden files and filter applied, folders first, sorted.
    pub fn visible(&self, side: Side) -> Vec<Entry> {
        let pane = self.pane(side);
        let filter = pane.filter.to_lowercase();
        let mut v: Vec<Entry> = pane
            .listing
            .iter()
            .filter(|e| self.settings.show_hidden || !e.is_hidden())
            .filter(|e| filter.is_empty() || e.name.to_lowercase().contains(&filter))
            .cloned()
            .collect();
        v.sort_by(|a, b| {
            let ord = match pane.sort {
                SortCol::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                SortCol::Size => a.size.cmp(&b.size),
                SortCol::Modified => a.modified.cmp(&b.modified),
                SortCol::Mode => a.mode.cmp(&b.mode),
            };
            let ord = if pane.asc { ord } else { ord.reverse() };
            b.is_dir().cmp(&a.is_dir()).then(ord)
        });
        v
    }

    // ---- simulation (demo) ---------------------------------------------------------------

    /// Advance time: finishes demo connections and moves demo transfers.
    /// Returns true while something is in progress (the UI keeps repainting).
    pub fn tick(&mut self, dt: f64) -> bool {
        self.now += dt;
        let mut busy = false;
        if let Conn::Connecting { site, since } = &self.conn {
            busy = true;
            if self.now - since > 0.9 {
                let site = site.clone();
                demo::finish_connect(self, site);
            }
        }
        if self.is_online() && !self.queue_paused {
            busy |= demo::advance_transfers(self, dt);
        }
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
