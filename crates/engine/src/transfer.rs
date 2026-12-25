//! Real transfers: a small pool of worker threads, each with its own server connection
//! (like FileZilla), so browsing stays responsive while files move.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ftpcraft_core::{EntryKind, VPath, validate_local_name, validate_name};
use ftpcraft_protocol::ConnectSpec;
use ftpcraft_vfs::{Vfs, VfsError};

use crate::Direction;
use crate::remote::{ChmodScope, OpOut, chmod_tree_with};

/// Control flag values for a running job.
pub const RUN: u8 = 0;
pub const PAUSE: u8 = 1;
pub const CANCEL: u8 = 2;

/// Most files one folder transfer may contain.
const MAX_FILES: usize = 1_000_000;
/// Progress messages at most this often per job.
const REPORT_EVERY: Duration = Duration::from_millis(100);

pub struct Job {
    pub id: u64,
    pub direction: Direction,
    /// Local file or folder.
    pub local: PathBuf,
    /// Remote file or folder.
    pub remote: VPath,
    pub is_dir: bool,
    /// Continue partial files instead of overwriting them.
    pub resume: bool,
    pub ctl: Arc<AtomicU8>,
    /// Not a copy but a recursive permission change of `remote` (a folder on the pool's
    /// file system: the server, or the local disk for [`Pool::local`]).
    pub chmod: Option<(u32, ChmodScope)>,
    /// Upload only if the server file still looks like this (edited files): otherwise report
    /// [`XMsg::Conflict`] and change nothing.
    pub expect: Option<Stamp>,
    /// After success, look at the server file again and report it as [`XMsg::Stat`].
    pub report: bool,
    /// Not a copy but a recursive comparison for syncing (see [`crate::sync`]); the result
    /// comes as [`XMsg::Planned`].
    pub sync: Option<crate::sync::SyncJob>,
    /// Not a copy but a deletion; the result comes as [`XMsg::Deleted`].
    pub delete: Option<crate::delete::DeleteJob>,
}

impl Job {
    pub(crate) fn delete(id: u64, job: crate::delete::DeleteJob, ctl: Arc<AtomicU8>) -> Self {
        Self {
            id,
            direction: Direction::Upload,
            local: PathBuf::new(),
            remote: VPath::root(),
            is_dir: false,
            resume: false,
            ctl,
            chmod: None,
            expect: None,
            report: false,
            sync: None,
            delete: Some(job),
        }
    }
}

/// What a server file looked like: enough to notice that someone else changed it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub size: u64,
    pub modified: Option<jiff::Timestamp>,
}

impl Stamp {
    /// Someone else changed the file. Without a modification time (some FTP servers) only the
    /// size can tell.
    pub fn differs(&self, now: &Stamp) -> bool {
        self.size != now.size || matches!((self.modified, now.modified), (Some(a), Some(b)) if a != b)
    }
}

/// The file as the server sees it right now. Lists the folder instead of `stat`, because a
/// cached answer could hide a change made by someone else. `None` = no such file.
pub(crate) fn fresh_stamp(fs: &mut dyn Vfs, path: &VPath) -> Result<Option<Stamp>, VfsError> {
    let (Some(parent), Some(name)) = (path.parent(), path.name()) else {
        return Err(VfsError::Invalid(path.to_string()));
    };
    Ok(fs
        .list(&parent)?
        .entries
        .into_iter()
        .find(|e| e.name == name && !e.is_dir())
        .map(|e| Stamp {
            size: e.size,
            modified: e.modified,
        }))
}

/// What the workers of a pool connect to.
#[derive(Clone)]
pub enum Target {
    Server(ConnectSpec),
    /// The local disk (for permission jobs on local folders).
    Local,
}

#[derive(Clone, Debug)]
pub enum XMsg {
    Total {
        id: u64,
        total: u64,
    },
    Progress {
        id: u64,
        done: u64,
    },
    Done {
        id: u64,
    },
    /// Paused or cancelled; `done` bytes are on the target.
    Stopped {
        id: u64,
        done: u64,
    },
    Failed {
        id: u64,
        error: String,
        /// The connection to the server is gone (not a problem with this file). Such
        /// transfers continue by themselves once the tab has reconnected.
        lost: bool,
    },
    /// A permission job finished (possibly with some entries that could not be changed).
    Changed {
        id: u64,
        changed: usize,
        failed: usize,
        skipped: usize,
        errors: Vec<String>,
    },
    /// A deletion ended: finished (possibly with failures), cancelled or cut off.
    Deleted {
        id: u64,
        outcome: crate::delete::Outcome,
    },
    /// The server file is not what [`Job::expect`] says (`now: None` = it was deleted).
    /// Nothing was uploaded.
    Conflict {
        id: u64,
        now: Option<Stamp>,
    },
    /// The server file after a job with [`Job::report`]; sent before `Done`.
    Stat {
        id: u64,
        stamp: Stamp,
    },
    /// A sync comparison finished.
    Planned {
        id: u64,
        body: Box<crate::sync::PlanBody>,
    },
}

impl XMsg {
    pub fn id(&self) -> u64 {
        match self {
            Self::Total { id, .. }
            | Self::Progress { id, .. }
            | Self::Done { id }
            | Self::Stopped { id, .. }
            | Self::Failed { id, .. }
            | Self::Changed { id, .. }
            | Self::Deleted { id, .. }
            | Self::Conflict { id, .. }
            | Self::Stat { id, .. }
            | Self::Planned { id, .. } => *id,
        }
    }
}

pub struct Pool {
    jobs: Sender<Job>,
    /// A worker of their own, so deletions never wait behind long transfers.
    deletes: Sender<Job>,
    msgs: Receiver<XMsg>,
}

/// Pool key of [`Pool::local`].
pub const LOCAL_POOL: &str = "local";

impl Pool {
    pub fn new(spec: ConnectSpec, threads: usize) -> Self {
        Self::spawn(Target::Server(spec), threads)
    }

    /// One worker on the local disk, so long permission jobs never block the window.
    pub fn local() -> Self {
        Self::spawn(Target::Local, 1)
    }

    fn spawn(target: Target, threads: usize) -> Self {
        let (jobs_tx, jobs_rx) = channel::<Job>();
        let jobs_rx = Arc::new(Mutex::new(jobs_rx));
        let (msg_tx, msg_rx) = channel::<XMsg>();
        for i in 0..threads.clamp(1, 8) {
            let rx = jobs_rx.clone();
            let tx = msg_tx.clone();
            let target = target.clone();
            let _ = std::thread::Builder::new()
                .name(format!("ftpcraft-transfer-{i}"))
                .spawn(move || worker(target, rx, tx));
        }
        let (del_tx, del_rx) = channel::<Job>();
        let del_rx = Arc::new(Mutex::new(del_rx));
        let _ = std::thread::Builder::new()
            .name("ftpcraft-delete".into())
            .spawn(move || worker(target, del_rx, msg_tx));
        Self {
            jobs: jobs_tx,
            deletes: del_tx,
            msgs: msg_rx,
        }
    }

    pub fn send(&self, job: Job) -> bool {
        self.jobs.send(job).is_ok()
    }

    pub fn send_delete(&self, job: Job) -> bool {
        self.deletes.send(job).is_ok()
    }

    pub fn poll(&self) -> Vec<XMsg> {
        let mut out = Vec::new();
        while let Ok(m) = self.msgs.try_recv() {
            out.push(m);
        }
        out
    }
}

/// Open a connection. On failure: the error, and whether the server could not be reached at
/// all (network, timeout) rather than refusing us (login, host key).
fn open(target: &Target) -> Result<Box<dyn Vfs>, (String, bool)> {
    match target {
        Target::Server(spec) => ftpcraft_protocol::connect(spec).map(|c| c.fs).map_err(|e| {
            let unreachable = matches!(
                e,
                ftpcraft_protocol::ConnectError::Network(_)
                    | ftpcraft_protocol::ConnectError::Timeout
                    | ftpcraft_protocol::ConnectError::Protocol(_)
            );
            (e.to_string(), unreachable)
        }),
        Target::Local => Ok(Box::new(ftpcraft_vfs::LocalFs::new())),
    }
}

/// After a failed job: is the connection still alive? If not, drop it (the next job opens a
/// fresh one) and mark the failure as `lost`, so the transfer continues after a reconnect.
fn check_lost(msg: XMsg, conn: &mut Option<Box<dyn Vfs>>) -> XMsg {
    match msg {
        XMsg::Failed { id, error, lost: false } => {
            let dead = conn.as_mut().is_none_or(|fs| fs.keepalive().is_err());
            if dead {
                *conn = None;
            }
            XMsg::Failed { id, error, lost: dead }
        }
        XMsg::Deleted { id, outcome } => {
            if outcome.end == crate::delete::End::Lost {
                *conn = None;
            }
            XMsg::Deleted { id, outcome }
        }
        m => m,
    }
}

/// Run a permission job; reports progress (entries looked at) like a transfer.
fn run_chmod(fs: &mut dyn Vfs, job: &Job, mode: u32, scope: ChmodScope, out: &Sender<XMsg>) -> XMsg {
    let id = job.id;
    let (Some(parent), Some(name)) = (job.remote.parent(), job.remote.name()) else {
        return XMsg::Failed {
            id,
            error: format!("{}: not a folder", job.remote),
            lost: false,
        };
    };
    let mut last = Instant::now();
    let mut progress = |seen: usize| {
        if last.elapsed() >= REPORT_EVERY {
            last = Instant::now();
            let _ = out.send(XMsg::Progress { id, done: seen as u64 });
        }
        job.ctl.load(Ordering::Relaxed) == RUN
    };
    match chmod_tree_with(fs, &parent, name, mode, scope, &mut progress) {
        Ok(OpOut::Changed {
            changed,
            failed,
            skipped,
            errors,
        }) => XMsg::Changed {
            id,
            changed,
            failed,
            skipped,
            errors,
        },
        Ok(_) => XMsg::Done { id },
        Err(VfsError::Aborted) => XMsg::Stopped { id, done: 0 },
        Err(e) => XMsg::Failed {
            id,
            error: e.to_string(),
            lost: false,
        },
    }
}

/// Walk the local folder (this computer) and the server folder; progress = entries seen.
fn run_sync(remote: &mut dyn Vfs, job: &Job, sj: &crate::sync::SyncJob, out: &Sender<XMsg>) -> XMsg {
    let id = job.id;
    let mut local = ftpcraft_vfs::LocalFs::new();
    let mut last = Instant::now();
    let mut progress = |seen: usize| {
        if last.elapsed() >= REPORT_EVERY {
            last = Instant::now();
            let _ = out.send(XMsg::Progress { id, done: seen as u64 });
        }
        job.ctl.load(Ordering::Relaxed) == RUN
    };
    match crate::sync::build_plan(
        &mut local,
        remote,
        &sj.local_root,
        &sj.remote_root,
        &sj.options,
        &mut progress,
    ) {
        Ok(body) => XMsg::Planned {
            id,
            body: Box::new(body),
        },
        Err(VfsError::Aborted) => XMsg::Stopped { id, done: 0 },
        Err(e) => XMsg::Failed {
            id,
            error: e.to_string(),
            lost: false,
        },
    }
}

fn worker(target: Target, jobs: Arc<Mutex<Receiver<Job>>>, out: Sender<XMsg>) {
    let mut conn: Option<Box<dyn Vfs>> = None;
    let mut last_used = Instant::now();
    loop {
        let job = {
            let Ok(rx) = jobs.lock() else { return };
            match rx.recv() {
                Ok(j) => j,
                Err(_) => return, // pool dropped: disconnect
            }
        };
        // An idle connection may have been closed by the server in the meantime: check it
        // and open a fresh one instead of letting the job fail.
        if last_used.elapsed() >= crate::remote::KEEPALIVE
            && let Some(fs) = conn.as_mut()
            && fs.keepalive().is_err()
        {
            conn = None;
        }
        last_used = Instant::now();
        if job.ctl.load(Ordering::Relaxed) == CANCEL {
            let _ = out.send(XMsg::Stopped { id: job.id, done: 0 });
            continue;
        }
        if conn.is_none() {
            match open(&target) {
                Ok(fs) => conn = Some(fs),
                Err((error, lost)) => {
                    let _ = out.send(XMsg::Failed {
                        id: job.id,
                        error,
                        lost,
                    });
                    continue;
                }
            }
        }
        let msg = run_job(&mut conn, &job, &out);
        // A failure may mean the connection is gone: then the next job opens a fresh one.
        if out.send(check_lost(msg, &mut conn)).is_err() {
            return;
        }
    }
}

/// One job on an open connection: permissions, sync comparison or a transfer.
fn run_job(conn: &mut Option<Box<dyn Vfs>>, job: &Job, out: &Sender<XMsg>) -> XMsg {
    let id = job.id;
    let Some(fs) = conn.as_mut() else {
        return XMsg::Failed {
            id,
            error: "not connected".into(),
            lost: true,
        };
    };
    if let Some(d) = &job.delete {
        let mut last = Instant::now();
        let mut progress = |deleted: usize| {
            if last.elapsed() >= REPORT_EVERY {
                last = Instant::now();
                let _ = out.send(XMsg::Progress {
                    id,
                    done: deleted as u64,
                });
            }
            job.ctl.load(Ordering::Relaxed) == RUN
        };
        let outcome = crate::delete::run(fs.as_mut(), d.side, &d.items, &mut progress);
        return XMsg::Deleted { id, outcome };
    }
    if let Some((mode, scope)) = job.chmod {
        return run_chmod(fs.as_mut(), job, mode, scope, out);
    }
    if let Some(sj) = &job.sync {
        return run_sync(fs.as_mut(), job, sj, out);
    }
    // Edited files: never overwrite a change someone else made in the meantime.
    if let Some(expected) = &job.expect {
        match fresh_stamp(fs.as_mut(), &job.remote) {
            Ok(Some(now)) if !expected.differs(&now) => {}
            Ok(now) => return XMsg::Conflict { id, now },
            Err(e) => {
                return XMsg::Failed {
                    id,
                    error: e.to_string(),
                    lost: false,
                };
            }
        }
    }
    match run(fs.as_mut(), job, out) {
        Ok(()) => {
            if job.report
                && let Ok(Some(stamp)) = fresh_stamp(fs.as_mut(), &job.remote)
            {
                let _ = out.send(XMsg::Stat { id, stamp });
            }
            XMsg::Done { id }
        }
        Err((VfsError::Aborted, done)) => XMsg::Stopped { id, done },
        Err((e, _)) => XMsg::Failed {
            id,
            error: e.to_string(),
            lost: false,
        },
    }
}

struct FileTask {
    local: PathBuf,
    remote: VPath,
    size: u64,
}

/// Files to copy, folders (local, remote) to create, and server names that cannot be written
/// here (skipped, reported at the end).
type Plan = (Vec<FileTask>, Vec<(PathBuf, VPath)>, Vec<String>);

/// Most skipped names listed in the message (the rest are only counted).
const MAX_SKIPPED_SHOWN: usize = 5;

fn plan(fs: &mut dyn Vfs, job: &Job) -> Result<Plan, VfsError> {
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    let mut skipped = Vec::new();
    if !job.is_dir {
        let size = match job.direction {
            Direction::Upload => fs::metadata(&job.local).map_err(|e| VfsError::Io(e.to_string()))?.len(),
            Direction::Download => fs.stat(&job.remote)?.size,
        };
        files.push(FileTask {
            local: job.local.clone(),
            remote: job.remote.clone(),
            size,
        });
        return Ok((files, dirs, skipped));
    }
    let mut stack = vec![(job.local.clone(), job.remote.clone())];
    while let Some((local, remote)) = stack.pop() {
        dirs.push((local.clone(), remote.clone()));
        if files.len() + dirs.len() > MAX_FILES {
            return Err(VfsError::Io("too many files".into()));
        }
        match job.direction {
            Direction::Upload => {
                for e in fs::read_dir(&local).map_err(|e| VfsError::Io(e.to_string()))?.flatten() {
                    let name = e.file_name().to_string_lossy().to_string();
                    if validate_name(&name).is_err() {
                        continue;
                    }
                    let Ok(meta) = fs::symlink_metadata(e.path()) else {
                        continue;
                    };
                    let r = remote.join(&name)?;
                    if meta.is_dir() {
                        stack.push((e.path(), r));
                    } else if meta.is_file() {
                        files.push(FileTask {
                            local: e.path(),
                            remote: r,
                            size: meta.len(),
                        });
                    }
                }
            }
            Direction::Download => {
                for e in fs.list(&remote)?.entries {
                    // Names come from the server: never let one become path syntax here
                    // (`..\x` on Windows) or abort the whole folder.
                    let Ok(r) = remote.join(&e.name) else { continue };
                    if validate_local_name(&e.name).is_err() {
                        skipped.push(format!("{r}"));
                        continue;
                    }
                    let l = local.join(&e.name);
                    match e.kind {
                        EntryKind::Dir => stack.push((l, r)),
                        EntryKind::File => files.push(FileTask {
                            local: l,
                            remote: r,
                            size: e.size,
                        }),
                        // Links are skipped: following them could loop.
                        EntryKind::Symlink => {}
                    }
                }
            }
        }
    }
    Ok((files, dirs, skipped))
}

fn local_size(p: &Path) -> Option<u64> {
    fs::metadata(p).ok().map(|m| m.len())
}

fn run(fs: &mut dyn Vfs, job: &Job, out: &Sender<XMsg>) -> Result<(), (VfsError, u64)> {
    let (files, dirs, skipped) = plan(fs, job).map_err(|e| (e, 0))?;
    let total: u64 = files.iter().map(|f| f.size).sum();
    let _ = out.send(XMsg::Total { id: job.id, total });

    for (local, remote) in &dirs {
        match job.direction {
            Direction::Upload => {
                if let (Some(parent), Some(name)) = (remote.parent(), remote.name()) {
                    match fs.mkdir(&parent, name) {
                        Ok(()) | Err(VfsError::AlreadyExists(_)) => {}
                        // Some servers report "exists" as a plain failure; check before giving up.
                        Err(e) if fs.stat(remote).map(|s| s.is_dir()).unwrap_or(false) => drop(e),
                        Err(e) => return Err((e, 0)),
                    }
                }
            }
            Direction::Download => fs::create_dir_all(local).map_err(|e| (VfsError::Io(e.to_string()), 0))?,
        }
    }

    let mut base = 0u64;
    let mut last = Instant::now();
    for f in &files {
        // Resume: continue after what is already on the target.
        let existing = if job.resume {
            match job.direction {
                Direction::Upload => fs.stat(&f.remote).ok().map(|e| e.size),
                Direction::Download => local_size(&f.local),
            }
        } else {
            None
        };
        let offset = existing.filter(|s| *s <= f.size).unwrap_or(0);
        if job.resume && existing == Some(f.size) {
            base += f.size;
            continue;
        }
        let ctl = job.ctl.clone();
        let id = job.id;
        let start = base + offset;
        let mut progress = |n: u64| {
            if last.elapsed() >= REPORT_EVERY {
                last = Instant::now();
                let _ = out.send(XMsg::Progress { id, done: start + n });
            }
            ctl.load(Ordering::Relaxed) == RUN
        };
        let io = |e: std::io::Error| (VfsError::Io(format!("{}: {e}", f.local.display())), base);
        let r = match job.direction {
            Direction::Upload => {
                let mut file = fs::File::open(&f.local).map_err(io)?;
                if offset > 0 {
                    std::io::Seek::seek(&mut file, std::io::SeekFrom::Start(offset)).map_err(io)?;
                }
                fs.upload(&f.remote, offset, &mut file, &mut progress)
            }
            Direction::Download => {
                let mut file = fs::OpenOptions::new()
                    .create(true)
                    .write(true)
                    .truncate(offset == 0)
                    .open(&f.local)
                    .map_err(io)?;
                if offset > 0 {
                    std::io::Seek::seek(&mut file, std::io::SeekFrom::Start(offset)).map_err(io)?;
                }
                fs.download(&f.remote, offset, &mut file, &mut progress)
            }
        };
        match r {
            Ok(n) => base += offset + n,
            Err(VfsError::Aborted) => {
                let done = match job.direction {
                    Direction::Upload => fs.stat(&f.remote).map(|e| e.size).unwrap_or(offset),
                    Direction::Download => local_size(&f.local).unwrap_or(offset),
                };
                return Err((VfsError::Aborted, base + done));
            }
            Err(e) => return Err((e, base)),
        }
        let _ = out.send(XMsg::Progress { id, done: base });
    }
    // Everything else is done; say honestly what was left out (as a failure, not as success).
    if !skipped.is_empty() {
        let mut names: Vec<&str> = skipped.iter().take(MAX_SKIPPED_SHOWN).map(String::as_str).collect();
        if skipped.len() > MAX_SKIPPED_SHOWN {
            names.push("…");
        }
        let msg = ftpcraft_i18n::trf(
            "{count} names are not allowed on this system and were skipped: {names}",
            &[("count", &skipped.len().to_string()), ("names", &names.join(", "))],
        );
        return Err((VfsError::Io(msg), base));
    }
    Ok(())
}

/// Hostile server names in a folder download (runs in Windows CI; elsewhere `\` is a normal
/// character and nothing is skipped).
#[cfg(all(test, windows))]
mod windows_tests {
    use ftpcraft_vfs::{MemNode, MemoryFs};

    use super::*;

    #[test]
    fn server_names_cannot_leave_the_download_folder() {
        let Ok(tmp) = tempfile::tempdir() else { return };
        let target = tmp.path().join("site");
        let evil = vec![
            MemNode::file("ok.txt", 2, None),
            MemNode::file(r"..\escaped.txt", 2, None),
            MemNode::file(r"C:\Windows\x.dll", 2, None),
            MemNode::file("nul.txt", 2, None),
        ];
        let mut server = MemoryFs::new("evil", VPath::root(), vec![MemNode::dir("site", None, evil)]);
        let Ok(remote) = VPath::parse("/site") else { return };
        let job = Job {
            id: 1,
            direction: Direction::Download,
            local: target.clone(),
            remote,
            is_dir: true,
            resume: false,
            ctl: Arc::new(AtomicU8::new(RUN)),
            chmod: None,
            expect: None,
            report: false,
            sync: None,
            delete: None,
        };
        let (tx, _rx) = channel();
        let r = run(&mut server, &job, &tx);
        assert!(matches!(&r, Err((VfsError::Io(m), _)) if m.contains('3')), "{r:?}");
        assert!(target.join("ok.txt").exists(), "the harmless file still arrives");
        assert!(!tmp.path().join("escaped.txt").exists());
    }
}
