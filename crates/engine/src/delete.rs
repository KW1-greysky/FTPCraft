//! Deleting as a job in the queue (issue #8). A job starts at once on a connection of its own,
//! also while the queue is paused: something the user confirmed must not be deleted hours later.
//! It can be cancelled but neither paused nor repeated, because by then the names could stand
//! for something new. Nothing is deleted while an unfinished transfer uses it, and transfers
//! wait for deletions they overlap with (see [`Paths`]).

use std::collections::HashSet;
use std::rc::Rc;

use ftpcraft_core::{EntryKind, VPath};
use ftpcraft_i18n::{tr, trf};
use ftpcraft_vfs::{Vfs, VfsError};
use serde_json::{Value as Json, json};

use crate::{Direction, Event, LogKind, Result, Session, Side, TState, Transfer, err};

/// Most entries one job looks at (a hostile server could invent folders forever).
const MAX_ENTRIES: usize = 1_000_000;
/// Error messages kept per job (the rest are only counted).
const MAX_ERRORS: usize = 20;

/// Names to delete, by folder.
pub type Items = Vec<(VPath, Vec<String>)>;

/// A deletion in the queue.
#[derive(Clone, Debug)]
pub struct DeleteJob {
    pub side: Side,
    pub items: Items,
    /// Result, once done.
    pub deleted: usize,
    pub failed: usize,
}

/// How a deletion ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum End {
    Finished,
    Cancelled,
    /// The server no longer answers.
    Lost,
}

#[derive(Clone, Debug)]
pub struct Outcome {
    /// Files and folders removed.
    pub deleted: usize,
    pub failed: usize,
    pub errors: Vec<String>,
    pub end: End,
}

enum Step {
    Visit {
        dir: Rc<VPath>,
        name: String,
        is_dir: bool,
    },
    /// All that was seen in the folder is done: remove it, unless something in it failed.
    Leave {
        dir: Rc<VPath>,
        name: String,
        failed: usize,
    },
    /// The listing was cut short: look again, if the last round got anywhere.
    Again {
        dir: Rc<VPath>,
        name: String,
        failed: usize,
        deleted: usize,
    },
}

/// Delete `items`. `progress` gets the number of entries deleted so far and returns false to
/// stop. On a server every entry is removed on its own: what appears in a folder meanwhile is
/// not removed unseen, and symbolic links are removed, never followed.
pub(crate) fn run(fs: &mut dyn Vfs, side: Side, items: &Items, progress: &mut dyn FnMut(usize) -> bool) -> Outcome {
    let mut out = Outcome {
        deleted: 0,
        failed: 0,
        errors: Vec::new(),
        end: End::Finished,
    };
    for (dir, names) in items {
        let r = match side {
            Side::Local => local(fs, dir, names, &mut out, progress),
            Side::Remote => remote(fs, dir, names, &mut out, progress),
        };
        if let Err(end) = r {
            out.end = end;
            break;
        }
    }
    out
}

/// Count a failure. After an I/O error, find out whether the server is still there: every
/// further entry could otherwise take a full timeout.
fn failed(fs: &mut dyn Vfs, out: &mut Outcome, what: &str, e: &VfsError) -> std::result::Result<(), End> {
    note(out, format!("{what}: {e}"));
    if matches!(e, VfsError::Io(_)) && fs.keepalive().is_err() {
        return Err(End::Lost);
    }
    Ok(())
}

fn note(out: &mut Outcome, error: String) {
    out.failed += 1;
    if out.errors.len() < MAX_ERRORS {
        out.errors.push(error);
    }
}

/// The standard library removes local folders safely even if a folder is swapped for a link
/// meanwhile; walking them here would be worse. Cancelling therefore works between names.
fn local(
    fs: &mut dyn Vfs,
    dir: &VPath,
    names: &[String],
    out: &mut Outcome,
    progress: &mut dyn FnMut(usize) -> bool,
) -> std::result::Result<(), End> {
    for n in names {
        if !progress(out.deleted) {
            return Err(End::Cancelled);
        }
        match fs.remove(dir, n) {
            Ok(()) => out.deleted += 1,
            Err(e) => note(out, format!("{n}: {e}")),
        }
    }
    Ok(())
}

fn remote(
    fs: &mut dyn Vfs,
    dir: &VPath,
    names: &[String],
    out: &mut Outcome,
    progress: &mut dyn FnMut(usize) -> bool,
) -> std::result::Result<(), End> {
    if !progress(out.deleted) {
        return Err(End::Cancelled);
    }
    let top = match fs.list(dir) {
        Ok(l) => l,
        Err(e) => return failed(fs, out, &dir.to_string(), &e),
    };
    let kinds: std::collections::HashMap<&str, EntryKind> =
        top.entries.iter().map(|e| (e.name.as_str(), e.kind)).collect();
    let mut stack = Vec::new();
    let top_dir = Rc::new(dir.clone());
    let mut seen = 0usize;
    for n in names.iter().rev() {
        let kind = match kinds.get(n.as_str()) {
            Some(k) => Some(*k),
            // Not among the entries we were shown: ask for this one.
            None if top.truncated => dir.join(n).ok().and_then(|p| fs.stat(&p).ok()).map(|e| e.kind),
            None => None,
        };
        match kind {
            Some(k) => stack.push(Step::Visit {
                dir: top_dir.clone(),
                name: n.clone(),
                is_dir: k == EntryKind::Dir,
            }),
            None => note(out, trf("Not found: {path}", &[("path", n)])),
        }
    }
    while let Some(step) = stack.pop() {
        if !progress(out.deleted) {
            return Err(End::Cancelled);
        }
        seen += 1;
        if seen + stack.len() > 2 * MAX_ENTRIES {
            note(out, tr("Too many entries, stopped").to_string());
            return Ok(());
        }
        let (dir, name, is_dir) = match step {
            Step::Visit { dir, name, is_dir } => (dir, name, is_dir),
            // What failed inside was reported; the folder just stays.
            Step::Leave { failed, .. } | Step::Again { failed, .. } if out.failed > failed => continue,
            Step::Leave { dir, name, .. } => {
                remove_one(fs, &dir, &name, true, out)?;
                continue;
            }
            Step::Again { dir, name, deleted, .. } => {
                if out.deleted == deleted {
                    note(
                        out,
                        format!("{dir}/{name}: {}", tr("the folder could not be read completely")),
                    );
                    continue;
                }
                (dir, name, true)
            }
        };
        if !is_dir {
            remove_one(fs, &dir, &name, false, out)?;
            continue;
        }
        let path = match dir.join(&name) {
            Ok(p) => Rc::new(p),
            Err(e) => {
                note(out, format!("{name}: {e}"));
                continue;
            }
        };
        // Swapped for a link since it was listed? Then only the link goes.
        match fs.is_link(&path) {
            Ok(false) => {}
            Ok(true) => {
                remove_one(fs, &dir, &name, false, out)?;
                continue;
            }
            Err(e) => {
                failed(fs, out, &path.to_string(), &e)?;
                continue;
            }
        }
        let listing = match fs.list(&path) {
            Ok(l) => l,
            Err(e) => {
                failed(fs, out, &path.to_string(), &e)?;
                continue;
            }
        };
        stack.push(if listing.truncated {
            Step::Again {
                dir,
                name,
                failed: out.failed,
                deleted: out.deleted,
            }
        } else {
            Step::Leave {
                dir,
                name,
                failed: out.failed,
            }
        });
        for e in listing.entries {
            if e.name != "." && e.name != ".." {
                stack.push(Step::Visit {
                    dir: path.clone(),
                    is_dir: e.kind == EntryKind::Dir,
                    name: e.name,
                });
            }
        }
    }
    Ok(())
}

fn remove_one(
    fs: &mut dyn Vfs,
    dir: &VPath,
    name: &str,
    is_dir: bool,
    out: &mut Outcome,
) -> std::result::Result<(), End> {
    match fs.remove_one(dir, name, is_dir) {
        Ok(()) => {
            out.deleted += 1;
            Ok(())
        }
        Err(e) => {
            let what = dir
                .join(name)
                .map(|p| p.to_string())
                .unwrap_or_else(|_| name.to_string());
            failed(fs, out, &what, &e)
        }
    }
}

/// Paths being deleted, to find what overlaps with them. Case is ignored: `Readme` and
/// `README` are the same file on many systems.
#[derive(Default)]
pub(crate) struct Paths {
    exact: HashSet<String>,
    /// Every folder above them.
    above: HashSet<String>,
}

/// `place` tells servers and the local disk apart.
fn key(place: &str, path: &VPath) -> String {
    format!("{place}|{}", path.to_string().to_lowercase())
}

/// Pool key of a server, or the local disk.
fn place(side: Side, pool: Option<&str>) -> &str {
    match side {
        Side::Local => crate::transfer::LOCAL_POOL,
        Side::Remote => pool.unwrap_or_default(),
    }
}

impl Paths {
    fn add(&mut self, side: Side, pool: Option<&str>, items: &Items) {
        let place = place(side, pool);
        for (dir, names) in items {
            self.exact
                .extend(names.iter().filter_map(|n| dir.join(n).ok()).map(|p| key(place, &p)));
            let mut up = Some(dir.clone());
            while let Some(d) = up {
                if !self.above.insert(key(place, &d)) {
                    break; // the folders above it are in already
                }
                up = d.parent();
            }
        }
    }

    /// `path` is one of them, lies in one of them, or contains one.
    fn hit(&self, side: Side, pool: Option<&str>, path: &VPath) -> bool {
        let place = place(side, pool);
        if self.above.contains(&key(place, path)) {
            return true;
        }
        let mut up = Some(path.clone());
        while let Some(p) = up {
            if self.exact.contains(&key(place, &p)) {
                return true;
            }
            up = p.parent();
        }
        false
    }

    /// Does the transfer read, write or change anything here?
    pub(crate) fn overlaps(&self, t: &Transfer) -> bool {
        if self.exact.is_empty() {
            return false;
        }
        let pool = t.pool_key.as_deref();
        if let Some(d) = &t.delete {
            let paths = |(dir, names): &(VPath, Vec<String>)| -> Vec<VPath> {
                names.iter().filter_map(|n| dir.join(n).ok()).collect()
            };
            return d.items.iter().flat_map(paths).any(|p| self.hit(d.side, pool, &p));
        }
        if let Some(c) = &t.chmod {
            return self.hit(c.side, pool, &c.path);
        }
        if let Some(s) = &t.sync {
            return self.hit(Side::Local, pool, &s.local_root) || self.hit(Side::Remote, pool, &s.remote_root);
        }
        let (from, to) = match t.direction {
            Direction::Upload => (Side::Local, Side::Remote),
            Direction::Download => (Side::Remote, Side::Local),
        };
        [(from, &t.from), (to, &t.to)]
            .into_iter()
            .any(|(side, p)| VPath::parse(p).is_ok_and(|p| self.hit(side, pool, &p)))
    }
}

impl Session {
    /// Everything being deleted right now.
    pub(crate) fn deleting(&self) -> Paths {
        let mut paths = Paths::default();
        for t in &self.transfers {
            if let Some(d) = &t.delete
                && matches!(t.state, TState::Queued | TState::Running)
            {
                paths.add(d.side, t.pool_key.as_deref(), &d.items);
            }
        }
        paths
    }

    /// Refuse to change `path` while it is being deleted.
    pub(crate) fn not_deleting(&self, side: Side, path: &VPath) -> Result<()> {
        if self.deleting().hit(side, self.tab.pool_key.as_deref(), path) {
            return err(trf(
                "{path} is being deleted. Please wait until that is done.",
                &[("path", &path.to_string())],
            ));
        }
        Ok(())
    }

    /// Queue a deletion on the current tab's server or the local disk. Returns its id.
    pub(crate) fn queue_delete(&mut self, side: Side, items: Items) -> Result<u64> {
        let pool_key = match side {
            Side::Remote => self.tab.pool_key.clone(),
            Side::Local => {
                self.pools
                    .entry(crate::transfer::LOCAL_POOL.to_string())
                    .or_insert_with(crate::transfer::Pool::local);
                Some(crate::transfer::LOCAL_POOL.to_string())
            }
        };
        if pool_key.is_none() {
            return err(tr("Not connected"));
        }
        let mut paths = Paths::default();
        paths.add(side, pool_key.as_deref(), &items);
        // A comparison only reads.
        let used = self.transfers.iter().find(|t| {
            matches!(t.state, TState::Queued | TState::Running | TState::Paused)
                && t.sync.is_none()
                && paths.overlaps(t)
        });
        if let Some(t) = used {
            return err(trf(
                "Not deleted: “{name}” in the queue still uses it. Wait until it is done, or cancel it.",
                &[("name", &t.name)],
            ));
        }
        let (name, from) = match items.as_slice() {
            [(dir, names)] => match names.as_slice() {
                [one] => (one.clone(), dir.join(one)?.to_string()),
                many => (
                    trf("{count} items", &[("count", &many.len().to_string())]),
                    dir.to_string(),
                ),
            },
            _ => {
                let n: usize = items.iter().map(|(_, n)| n.len()).sum();
                let first = items.first().map(|(d, _)| d.to_string()).unwrap_or_default();
                (
                    trf("{count} items", &[("count", &n.to_string())]),
                    format!("{first}, …"),
                )
            }
        };
        if side == Side::Remote {
            for (dir, names) in &items {
                let mut line = format!(
                    "DELETE {dir}: {}",
                    names.iter().take(20).cloned().collect::<Vec<_>>().join(", ")
                );
                if names.len() > 20 {
                    line += &format!(", … (+{})", names.len() - 20);
                }
                self.log(LogKind::Command, line);
            }
        }
        let id = self.next_id;
        self.next_id += 1;
        self.transfers.push(Transfer {
            id,
            direction: match side {
                Side::Remote => Direction::Upload,
                Side::Local => Direction::Download,
            },
            name,
            is_dir: false,
            from,
            to: String::new(),
            to_dir: items.first().map(|(d, _)| d.clone()).unwrap_or_default(),
            size: 0,
            done: 0.0,
            speed: 0.0,
            state: TState::Queued,
            payload: None,
            local_path: None,
            remote_path: None,
            resume: false,
            ctl: None,
            priority: crate::Priority::Normal,
            tab: self.tab.id,
            pool_key,
            chmod: None,
            edit: None,
            sync: None,
            delete: Some(DeleteJob {
                side,
                items,
                deleted: 0,
                failed: 0,
            }),
        });
        Ok(id)
    }

    /// Deletions run apart from the transfers: no parallel limit, and not held by a pause.
    pub(crate) fn start_deletes(&mut self) {
        for t in &mut self.transfers {
            let Some(d) = &t.delete else { continue };
            if t.state != TState::Queued {
                continue;
            }
            let Some(pool) = t.pool_key.as_ref().and_then(|k| self.pools.get(k)) else {
                continue;
            };
            let ctl = std::sync::Arc::new(std::sync::atomic::AtomicU8::new(crate::transfer::RUN));
            if pool.send_delete(crate::transfer::Job::delete(t.id, d.clone(), ctl.clone())) {
                t.ctl = Some(ctl);
                t.state = TState::Running;
            }
        }
    }

    /// Tell the user how a deletion went and show the folders as they are now.
    pub(crate) fn report_deleted(&mut self, job: &DeleteJob, pool: Option<&str>, state: &TState, errors: &[String]) {
        for e in errors {
            self.log(LogKind::Error, e.clone());
        }
        match state {
            TState::Failed(message) => {
                self.log(LogKind::Error, message.clone());
                self.events.push(Event::Error {
                    message: message.clone(),
                });
            }
            _ => {
                let n: usize = job.items.iter().map(|(_, n)| n.len()).sum();
                let message = trf("{count} deleted", &[("count", &n.to_string())]);
                if job.side == Side::Remote {
                    self.log(LogKind::Reply, message.clone());
                }
                self.events.push(Event::Notice { message });
            }
        }
        let dirs: HashSet<&VPath> = job.items.iter().map(|(d, _)| d).collect();
        self.for_each_tab(|s| {
            let same = job.side == Side::Local || s.is_online() && s.tab.pool_key.as_deref() == pool;
            if same && dirs.contains(&s.pane(job.side).path) {
                let _ = s.reload(job.side);
            }
        });
    }
}

/// State of a deletion in the queue after it ended.
pub(crate) fn state_after(out: &Outcome) -> TState {
    let n = out.deleted.to_string();
    match out.end {
        End::Cancelled => TState::Failed(trf("Cancelled, {count} already deleted", &[("count", &n)])),
        End::Lost => lost(out.deleted),
        End::Finished if out.failed > 0 => TState::Failed(trf(
            "{count} deleted, {failed} failed: {error}",
            &[
                ("count", &n),
                ("failed", &out.failed.to_string()),
                ("error", out.errors.first().map(String::as_str).unwrap_or_default()),
            ],
        )),
        End::Finished => TState::Done,
    }
}

/// The connection went away: more may be gone than the server could still tell us.
pub(crate) fn lost(deleted: usize) -> TState {
    TState::Failed(trf(
        "Connection lost, at least {count} already deleted",
        &[("count", &deleted.to_string())],
    ))
}

/// `queue.list` and `state`: how far a deletion got.
pub(crate) fn to_json(d: &DeleteJob) -> Json {
    json!({"side": d.side, "deleted": d.deleted, "failed": d.failed})
}
