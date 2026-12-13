//! Editing server files in a local program (milestone M8).
//!
//! `file.edit` downloads a server file into a private temporary folder and opens it. Every
//! tick the local copies are looked at; once a file was saved and then left alone for a
//! moment ([`SETTLE_SECS`]), it is uploaded again. Before each upload the worker compares the
//! server file with what we last saw (see [`crate::transfer::Job::expect`]), so a change
//! someone else made in the meantime is never overwritten: the user decides
//! (`edit.resolve`).

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use ftpcraft_core::{VPath, validate_local_name};
use ftpcraft_i18n::{fmt_size, tr, trf};
use serde::Serialize;
use serde_json::{Value as Json, json};
use sha2::{Digest, Sha256};

use crate::cmd::{req_str, req_u64};
use crate::transfer::{Stamp, XMsg};
use crate::{Direction, EngineError, Event, LogKind, Result, Session, TState, Transfer, err};

/// A saved file is uploaded once it has not changed for this long: editors often write a
/// file in several steps (or replace it with a new one).
pub const SETTLE_SECS: f64 = 1.0;
/// How often the local copies are looked at.
const POLL_SECS: f64 = 0.25;
/// Most files open for editing at the same time.
pub const MAX_EDITS: usize = 100;
/// Longest editor setting we accept.
pub const MAX_EDITOR_LEN: usize = 1_000;

type Hash = [u8; 32];
/// Size and modification time of the local copy.
type LocalStamp = (u64, Option<SystemTime>);

/// Marks a transfer as the download or upload of an edited file.
#[derive(Clone, Debug)]
pub struct EditLink {
    pub id: u64,
    /// Upload only if the server file still looks like this.
    pub expect: Option<Stamp>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum EditState {
    Downloading,
    /// Open in the editor; saved changes are uploaded.
    Watching,
    Uploading,
    /// The server file changed (or was deleted) since we last saw it; nothing was uploaded.
    Conflict {
        deleted: bool,
    },
    Failed {
        error: String,
    },
}

#[derive(Clone, Debug)]
pub struct Edit {
    pub id: u64,
    pub name: String,
    pub remote: VPath,
    /// Server name, for display.
    pub server: String,
    /// The local copy the editor works on.
    pub local: PathBuf,
    pub state: EditState,
    /// The local copy has changes the server does not have.
    pub dirty: bool,
    /// Uploads so far.
    pub uploads: u32,
    /// Folder of this edit inside the temporary root.
    pub(crate) dir: PathBuf,
    pub(crate) pool_key: Option<String>,
    pub(crate) tab: u32,
    /// The server file as we last saw it (after downloading or our own upload).
    pub(crate) base: Option<Stamp>,
    /// Content that is on the server (`None` until the first download finished).
    pub(crate) synced: Option<Hash>,
    /// Content the running upload sends.
    pub(crate) sending: Option<Hash>,
    /// Local copy as last looked at, and when it last changed.
    pub(crate) seen: Option<LocalStamp>,
    pub(crate) changed_at: Option<f64>,
    /// The running (or failed) download or upload.
    pub(crate) transfer: Option<u64>,
    /// The editor was started once.
    pub(crate) opened: bool,
}

impl Edit {
    pub fn to_json(&self) -> Json {
        json!({
            "id": self.id, "name": self.name, "remote": self.remote.to_string(), "server": self.server,
            "local": self.local.display().to_string(), "state": self.state, "dirty": self.dirty,
            "uploads": self.uploads,
        })
    }

    /// Stopping now would lose changes.
    pub fn unsaved(&self) -> bool {
        self.dirty || self.state == EditState::Uploading
    }
}

fn local_stamp(p: &Path) -> Option<LocalStamp> {
    let m = std::fs::metadata(p).ok()?;
    m.is_file().then(|| (m.len(), m.modified().ok()))
}

fn hash_file(p: &Path) -> Option<Hash> {
    let mut f = std::fs::File::open(p).ok()?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        h.update(buf.get(..n)?);
    }
    Some(h.finalize().into())
}

/// A new temporary folder that only this user can read.
fn make_root() -> std::io::Result<PathBuf> {
    let mut b = [0u8; 8];
    getrandom::fill(&mut b).map_err(|e| std::io::Error::other(e.to_string()))?;
    let tag: String = b.iter().map(|x| format!("{x:02x}")).collect();
    let root = std::env::temp_dir().join(format!("ftpcraft-edit-{tag}"));
    let builder = std::fs::DirBuilder::new();
    // Unix: only for this user. (On Windows the temp folder already is per user.)
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut b = builder;
        b.mode(0o700);
        b
    };
    builder.create(&root)?;
    Ok(root)
}

/// Split an editor setting into program and arguments. Double quotes group words (for paths
/// with spaces); backslashes are kept as they are (Windows paths).
pub fn split_command(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut word = false;
    for c in s.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                word = true;
            }
            c if c.is_whitespace() && !quoted => {
                if word {
                    out.push(std::mem::take(&mut cur));
                    word = false;
                }
            }
            c => {
                cur.push(c);
                word = true;
            }
        }
    }
    if word {
        out.push(cur);
    }
    out
}

/// Open `path` in the configured editor, or in the system's default program for it.
pub fn launch(path: &Path, editor: &str) -> std::result::Result<(), String> {
    let mut parts = split_command(editor).into_iter();
    let Some(program) = parts.next() else {
        // Under WSL, Linux often has no program for a file type at all; Windows has.
        return open::that_detached(path).or_else(|e| open_with_windows(path).map_err(|_| e.to_string()));
    };
    // A Windows editor (`…\notepad++.exe`) set up while running under WSL: it needs Windows
    // paths, and its own path must be turned into one WSL can start.
    let (program, file) = if in_wsl() && program.to_ascii_lowercase().ends_with(".exe") {
        let program = if program.contains(":\\") {
            wslpath("-u", program.as_ref()).ok_or_else(|| tr("Could not find the editor program").to_string())?
        } else {
            program
        };
        let file =
            wslpath("-w", path.as_os_str()).ok_or_else(|| tr("Could not find the editor program").to_string())?;
        (program, std::ffi::OsString::from(file))
    } else {
        (program, path.as_os_str().to_owned())
    };
    spawn_quiet(std::process::Command::new(program).args(parts).arg(file))
}

fn spawn_quiet(cmd: &mut std::process::Command) -> std::result::Result<(), String> {
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Running inside WSL (Linux on Windows).
fn in_wsl() -> bool {
    cfg!(target_os = "linux") && std::env::var_os("WSL_DISTRO_NAME").is_some()
}

/// Convert a path between WSL and Windows (`-w`: to Windows, `-u`: to WSL).
fn wslpath(flag: &str, path: &std::ffi::OsStr) -> Option<String> {
    let out = std::process::Command::new("wslpath")
        .arg(flag)
        .arg(path)
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !text.is_empty()).then_some(text)
}

/// WSL: let Windows Explorer open the file with the Windows default program. Found through
/// `wslpath`, so it also works when Windows programs are not in `PATH`
/// (`appendWindowsPath = false` in `/etc/wsl.conf`). Explorer's exit code means nothing, so
/// starting it counts as success.
fn open_with_windows(path: &Path) -> std::result::Result<(), String> {
    if !in_wsl() {
        return Err(String::new());
    }
    let explorer = wslpath("-u", r"C:\Windows\explorer.exe".as_ref()).ok_or_else(String::new)?;
    let file = wslpath("-w", path.as_os_str()).ok_or_else(String::new)?;
    spawn_quiet(std::process::Command::new(explorer).arg(file))
}

impl Session {
    /// Edited files with changes the server does not have (ask before quitting).
    pub fn unsaved_edits(&self) -> usize {
        self.edits.iter().filter(|e| e.unsaved()).count()
    }

    fn edit_index(&self, id: u64) -> Result<usize> {
        self.edits
            .iter()
            .position(|e| e.id == id)
            .ok_or_else(|| EngineError(tr("Unknown edited file").into()))
    }

    /// Queue the download or upload of edit `idx`.
    fn queue_edit(&mut self, idx: usize, direction: Direction, expect: Option<Stamp>) {
        let id = self.next_id;
        self.next_id += 1;
        let Some(e) = self.edits.get_mut(idx) else { return };
        let (from, to, size) = match direction {
            Direction::Upload => (
                e.local.display().to_string(),
                e.remote.to_string(),
                local_stamp(&e.local).map(|s| s.0),
            ),
            Direction::Download => (
                e.remote.to_string(),
                e.local.display().to_string(),
                e.base.map(|b| b.size),
            ),
        };
        // A failed earlier attempt is replaced, not left behind.
        if let Some(old) = e.transfer.take() {
            self.transfers.retain(|t| t.id != old);
        }
        self.transfers.push(Transfer {
            id,
            direction,
            name: e.name.clone(),
            is_dir: false,
            from,
            to,
            to_dir: e.remote.parent().unwrap_or_default(),
            size: size.unwrap_or(0).max(1),
            done: 0.0,
            speed: 0.0,
            state: TState::Queued,
            payload: None,
            local_path: Some(e.local.clone()),
            remote_path: Some(e.remote.clone()),
            resume: false,
            ctl: None,
            tab: e.tab,
            pool_key: e.pool_key.clone(),
            chmod: None,
            edit: Some(EditLink { id: e.id, expect }),
            sync: None,
        });
        e.transfer = Some(id);
        e.state = match direction {
            Direction::Upload => EditState::Uploading,
            Direction::Download => EditState::Downloading,
        };
    }

    /// A transfer of an edited file reported something.
    pub(crate) fn on_edit_transfer(&mut self, edit_id: u64, tid: u64, dir: Direction, m: XMsg) {
        let launch_editor = self.launch_editor;
        let editor = self.settings.editor.clone();
        let Some(e) = self.edits.iter_mut().find(|e| e.id == edit_id) else {
            return;
        };
        if e.transfer != Some(tid) {
            return; // an older attempt
        }
        let (name, server) = (e.name.clone(), e.server.clone());
        let source = server.clone();
        let mut logs: Vec<(LogKind, String)> = Vec::new();
        let mut events = Vec::new();
        match m {
            XMsg::Stat { stamp, .. } => e.base = Some(stamp),
            XMsg::Conflict { now, .. } => {
                e.transfer = None;
                e.sending = None;
                e.dirty = true;
                let deleted = now.is_none();
                e.state = EditState::Conflict { deleted };
                let text = if deleted {
                    trf(
                        "{name} was deleted on the server; your changes were not uploaded",
                        &[("name", &name)],
                    )
                } else {
                    trf(
                        "{name} was changed on the server by someone else; your changes were not uploaded",
                        &[("name", &name)],
                    )
                };
                logs.push((LogKind::Error, text));
                events.push(Event::EditConflict {
                    id: edit_id,
                    name: name.clone(),
                    server,
                    deleted,
                });
            }
            XMsg::Failed { error, .. } => e.state = EditState::Failed { error },
            XMsg::Done { .. } => match dir {
                Direction::Download => {
                    e.transfer = None;
                    e.synced = hash_file(&e.local);
                    e.seen = local_stamp(&e.local);
                    e.changed_at = None;
                    e.dirty = false;
                    e.state = EditState::Watching;
                    if !e.opened {
                        e.opened = true;
                        logs.push((LogKind::Info, trf("Opened for editing: {name}", &[("name", &name)])));
                        if launch_editor && let Err(detail) = launch(&e.local, &editor) {
                            let msg = trf(
                                "Could not open {name} ({detail}). Set an editor in the settings, or open the copy yourself: {path}",
                                &[
                                    ("name", &name),
                                    ("detail", &detail),
                                    ("path", &e.local.display().to_string()),
                                ],
                            );
                            logs.push((LogKind::Error, msg.clone()));
                            events.push(Event::Error { message: msg });
                        }
                    }
                }
                Direction::Upload => {
                    e.transfer = None;
                    e.synced = e.sending.take();
                    e.uploads += 1;
                    e.state = EditState::Watching;
                    // Saved again while uploading: the next look sends the newer content.
                    e.dirty = hash_file(&e.local) != e.synced;
                    events.push(Event::Notice {
                        message: trf("Uploaded: {name}", &[("name", &name)]),
                    });
                }
            },
            _ => {}
        }
        for (kind, text) in logs {
            self.log_from(kind, text, source.clone());
        }
        self.events.extend(events);
    }

    /// Look at the local copies; upload what was saved and then left alone.
    pub(crate) fn poll_edits(&mut self) {
        if self.now - self.edit_polled < POLL_SECS {
            return;
        }
        self.edit_polled = self.now;
        let now = self.now;
        let mut uploads = Vec::new();
        for (i, e) in self.edits.iter_mut().enumerate() {
            if let Some(tid) = e.transfer {
                match self.transfers.iter().find(|t| t.id == tid) {
                    Some(t) if matches!(t.state, TState::Queued | TState::Running | TState::Paused) => {
                        // Retried from "Failed": show it as running again.
                        e.state = match t.direction {
                            Direction::Upload => EditState::Uploading,
                            Direction::Download => EditState::Downloading,
                        };
                        continue;
                    }
                    Some(_) => {}
                    None => {
                        // Cancelled in the queue. Changes stay unsaved until the next save.
                        e.transfer = None;
                        e.sending = None;
                        if e.synced.is_none() {
                            e.state = EditState::Failed {
                                error: tr("Cancelled").into(),
                            };
                        } else if !matches!(e.state, EditState::Conflict { .. }) {
                            e.state = EditState::Watching;
                        }
                    }
                }
            }
            if e.synced.is_none() {
                continue; // never downloaded
            }
            // Missing for a moment while an editor replaces the file: look again later.
            let Some(st) = local_stamp(&e.local) else { continue };
            if e.seen != Some(st) {
                e.seen = Some(st);
                e.changed_at = Some(now);
                continue;
            }
            let Some(since) = e.changed_at else { continue };
            if now - since < SETTLE_SECS {
                continue;
            }
            e.changed_at = None;
            let h = hash_file(&e.local);
            if h.is_none() {
                continue;
            }
            if h == e.synced {
                e.dirty = false; // saved without changes (or changed back)
                continue;
            }
            e.dirty = true;
            if matches!(e.state, EditState::Conflict { .. }) {
                continue; // waits for the user's decision
            }
            uploads.push((i, h, e.base));
        }
        for (i, h, expect) in uploads {
            if let Some(e) = self.edits.get_mut(i) {
                e.sending = h;
            }
            self.queue_edit(i, Direction::Upload, expect);
        }
    }

    /// Remove the temporary copies that hold nothing unsaved.
    fn cleanup_edits(&mut self) {
        for e in &self.edits {
            if !e.unsaved() {
                let _ = std::fs::remove_dir_all(&e.dir);
            }
        }
        if let Some(root) = &self.edit_root {
            let _ = std::fs::remove_dir(root); // only if empty: unsaved copies stay
        }
    }
}

/// Edited files for the demo scenes `edits` and `editconflict` (screenshots only: there are no
/// local copies, and nothing is watched or uploaded).
pub fn demo_edits(s: &mut Session) {
    let server = s.online_site().map(|x| x.name.clone()).unwrap_or_default();
    let base = s.tab.remote.path.clone();
    let rows = [
        ("index.html", EditState::Watching, false, 3),
        ("style.css", EditState::Uploading, true, 1),
        (".htaccess", EditState::Conflict { deleted: false }, true, 0),
        ("config.php", EditState::Downloading, false, 0),
    ];
    for (name, state, dirty, uploads) in rows {
        let id = s.next_id;
        s.next_id += 1;
        s.edits.push(Edit {
            id,
            name: name.into(),
            remote: base.join(name).unwrap_or_default(),
            server: server.clone(),
            local: PathBuf::from(name),
            state,
            dirty,
            uploads,
            // No folder: nothing to clean up.
            dir: PathBuf::new(),
            pool_key: None,
            tab: s.tab.id,
            base: None,
            synced: None,
            sending: None,
            seen: None,
            changed_at: None,
            transfer: None,
            opened: true,
        });
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.cleanup_edits();
    }
}

// ---- commands ----------------------------------------------------------------------------

pub(crate) fn file_edit(s: &mut Session, p: &Json) -> Result<Json> {
    if s.demo {
        return err(tr(
            "Editing server files works with real servers only, not in demo mode.",
        ));
    }
    let name = match p.get("name").and_then(Json::as_str) {
        Some(n) => n.to_string(),
        None => {
            let sel = &s.tab.remote.selected;
            match (sel.len(), sel.iter().next()) {
                (1, Some(n)) => n.clone(),
                _ => return err(tr("Select one file on the server")),
            }
        }
    };
    let Some(entry) = s.tab.remote.listing.iter().find(|e| e.name == name).cloned() else {
        return err(trf("Not found: {path}", &[("path", &name)]));
    };
    if entry.is_dir() {
        return err(tr("Only files can be edited"));
    }
    let limit = s.settings.edit_max_mb.saturating_mul(1024 * 1024);
    if entry.size > limit {
        return err(trf(
            "{name} is larger than {size}; change the limit in the settings to edit it",
            &[("name", &name), ("size", &fmt_size(limit))],
        ));
    }
    // The name becomes a local file name.
    validate_local_name(&name)?;
    let Some(pool_key) = s.tab.pool_key.clone() else {
        return err(tr("Not connected"));
    };
    let remote = s.tab.remote.path.join(&name)?;

    // Already open: show it again instead of downloading a second copy.
    if let Some(e) = s
        .edits
        .iter()
        .find(|e| e.remote == remote && e.pool_key.as_ref() == Some(&pool_key))
    {
        let id = e.id;
        if e.synced.is_some() {
            open_edit(s, id)?;
        }
        return Ok(json!({"id": id, "status": "open"}));
    }
    if s.edits.len() >= MAX_EDITS {
        return err(trf(
            "At most {count} files can be edited at once",
            &[("count", &MAX_EDITS.to_string())],
        ));
    }
    let root = match &s.edit_root {
        Some(r) => r.clone(),
        None => {
            let r = make_root().map_err(|e| {
                EngineError(trf(
                    "Could not create a temporary folder: {detail}",
                    &[("detail", &e.to_string())],
                ))
            })?;
            s.edit_root = Some(r.clone());
            r
        }
    };
    let id = s.next_id;
    s.next_id += 1;
    let dir = root.join(id.to_string());
    std::fs::create_dir(&dir).map_err(|e| {
        EngineError(trf(
            "Could not create a temporary folder: {detail}",
            &[("detail", &e.to_string())],
        ))
    })?;
    let server = s.online_site().map(|x| x.name.clone()).unwrap_or_default();
    s.edits.push(Edit {
        id,
        name: name.clone(),
        remote,
        server,
        local: dir.join(&name),
        state: EditState::Downloading,
        dirty: false,
        uploads: 0,
        dir,
        pool_key: Some(pool_key),
        tab: s.tab.id,
        base: Some(Stamp {
            size: entry.size,
            modified: entry.modified,
        }),
        synced: None,
        sending: None,
        seen: None,
        changed_at: None,
        transfer: None,
        opened: false,
    });
    let idx = s.edits.len() - 1;
    s.queue_edit(idx, Direction::Download, None);
    s.log(
        LogKind::Command,
        trf("Downloading for editing: {name}", &[("name", &name)]),
    );
    Ok(json!({"id": id, "status": "downloading"}))
}

fn open_edit(s: &mut Session, id: u64) -> Result<()> {
    let i = s.edit_index(id)?;
    let Some(e) = s.edits.get(i) else {
        return err(tr("Unknown edited file"));
    };
    if e.synced.is_none() {
        return err(tr("The file is still being downloaded"));
    }
    if !s.launch_editor {
        return Ok(());
    }
    launch(&e.local, &s.settings.editor).map_err(|detail| {
        EngineError(trf(
            "Could not open {name} ({detail}). Set an editor in the settings, or open the copy yourself: {path}",
            &[
                ("name", &e.name),
                ("detail", &detail),
                ("path", &e.local.display().to_string()),
            ],
        ))
    })
}

pub(crate) fn edit_open(s: &mut Session, p: &Json) -> Result<Json> {
    open_edit(s, req_u64(p, "id")?)?;
    Ok(json!({}))
}

pub(crate) fn edit_list(s: &mut Session, _: &Json) -> Result<Json> {
    Ok(Json::Array(s.edits.iter().map(Edit::to_json).collect()))
}

/// Upload the local copy now (checked against the server like an automatic upload).
pub(crate) fn edit_upload(s: &mut Session, p: &Json) -> Result<Json> {
    let i = s.edit_index(req_u64(p, "id")?)?;
    let Some(e) = s.edits.get_mut(i) else {
        return err(tr("Unknown edited file"));
    };
    if matches!(e.state, EditState::Uploading | EditState::Downloading) {
        return err(tr("A transfer of this file is already running"));
    }
    if e.synced.is_none() {
        return err(tr("The file is still being downloaded"));
    }
    e.sending = hash_file(&e.local);
    e.dirty = e.sending != e.synced;
    let expect = e.base;
    s.queue_edit(i, Direction::Upload, expect);
    Ok(json!({"status": "queued"}))
}

/// After a conflict: `overwrite` uploads our copy anyway, `reload` replaces it with the server
/// version (our copy is kept next to it).
pub(crate) fn edit_resolve(s: &mut Session, p: &Json) -> Result<Json> {
    let i = s.edit_index(req_u64(p, "id")?)?;
    let choice = req_str(p, "choice")?;
    let Some(e) = s.edits.get_mut(i) else {
        return err(tr("Unknown edited file"));
    };
    if matches!(e.state, EditState::Uploading | EditState::Downloading) {
        return err(tr("A transfer of this file is already running"));
    }
    match choice {
        "overwrite" => {
            e.sending = hash_file(&e.local);
            e.dirty = true;
            s.queue_edit(i, Direction::Upload, None);
            Ok(json!({"status": "queued"}))
        }
        "reload" => {
            let backup = e.dir.join("backup");
            let kept = backup.join(&e.name);
            let copy = std::fs::create_dir_all(&backup).and_then(|()| std::fs::copy(&e.local, &kept));
            let msg = match copy {
                Ok(_) => trf(
                    "Your version of {name} was kept as {path}",
                    &[("name", &e.name), ("path", &kept.display().to_string())],
                ),
                Err(x) => {
                    return err(trf(
                        "Could not keep a copy of your version: {detail}",
                        &[("detail", &x.to_string())],
                    ));
                }
            };
            e.dirty = false;
            e.base = None; // whatever the server has now
            s.queue_edit(i, Direction::Download, None);
            s.log(LogKind::Info, msg);
            Ok(json!({"status": "queued"}))
        }
        _ => err(tr("choice must be overwrite or reload")),
    }
}

/// Stop editing. With unsaved changes this only answers `{"status": "unsaved"}` unless `force`
/// is set.
pub(crate) fn edit_stop(s: &mut Session, p: &Json) -> Result<Json> {
    let id = req_u64(p, "id")?;
    let i = s.edit_index(id)?;
    let force = p.get("force").and_then(Json::as_bool) == Some(true);
    if !force && s.edits.get(i).is_some_and(Edit::unsaved) {
        return Ok(json!({"status": "unsaved", "id": id}));
    }
    let e = s.edits.remove(i);
    if let Some(tid) = e.transfer {
        if let Some(c) = s.transfers.iter().find(|t| t.id == tid).and_then(|t| t.ctl.as_ref()) {
            c.store(crate::transfer::CANCEL, std::sync::atomic::Ordering::Relaxed);
        }
        s.transfers.retain(|t| t.id != tid);
    }
    let _ = std::fs::remove_dir_all(&e.dir);
    s.log(LogKind::Info, trf("Stopped editing: {name}", &[("name", &e.name)]));
    Ok(json!({"status": "stopped"}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_settings_split_like_a_shell() {
        assert_eq!(split_command(""), Vec::<String>::new());
        assert_eq!(split_command("code"), vec!["code"]);
        assert_eq!(split_command("  code   --wait "), vec!["code", "--wait"]);
        assert_eq!(
            split_command(r#""C:\Program Files\Notepad++\notepad++.exe" -multiInst"#),
            vec![r"C:\Program Files\Notepad++\notepad++.exe", "-multiInst"]
        );
        assert_eq!(split_command(r#"a "" b"#), vec!["a", "", "b"]);
    }

    #[test]
    fn stamps_compare_by_time_only_when_both_have_one() {
        let t = jiff::Timestamp::UNIX_EPOCH;
        let a = Stamp {
            size: 3,
            modified: Some(t),
        };
        assert!(!a.differs(&a));
        assert!(a.differs(&Stamp { size: 4, ..a }));
        assert!(a.differs(&Stamp {
            modified: t.checked_add(jiff::SignedDuration::from_secs(1)).ok(),
            ..a
        }));
        assert!(
            !a.differs(&Stamp { modified: None, ..a }),
            "no time: only the size counts"
        );
    }
}
