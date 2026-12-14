//! Remote work on a background thread. The connection (SFTP, FTP or FTPS) lives in the
//! worker; the session sends operations and polls results in [`crate::Session::tick`],
//! so neither the GUI nor the command calls ever wait for the network.

use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};

use ftpcraft_core::{EntryKind, VPath};
use ftpcraft_protocol::{ConnectError, ConnectSpec};
use ftpcraft_vfs::{Listing, Vfs, VfsError};

#[derive(Clone, Debug)]
pub enum Op {
    List(VPath),
    Mkdir(VPath, String),
    /// Create an empty file; never overwrites.
    CreateFile(VPath, String),
    Rename(VPath, String, String),
    Remove(VPath, Vec<String>),
    Chmod(VPath, String, u32),
    /// Set the mode on a folder and everything below it (see [`chmod_tree`]).
    ChmodTree(VPath, String, u32, ChmodScope),
    /// Read the start of a file, at most this many bytes (quick preview).
    Read(VPath, u64),
}

/// Which entries a recursive permission change touches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChmodScope {
    All,
    Files,
    Dirs,
}

impl ChmodScope {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "all" => Some(Self::All),
            "files" => Some(Self::Files),
            "dirs" => Some(Self::Dirs),
            _ => None,
        }
    }

    fn files(self) -> bool {
        self != Self::Dirs
    }

    fn dirs(self) -> bool {
        self != Self::Files
    }
}

/// Deepest folder level a recursive permission change descends into.
pub const CHMOD_MAX_DEPTH: usize = 64;
/// Most entries a recursive permission change looks at before it stops.
pub const CHMOD_MAX_ENTRIES: usize = 100_000;
/// Error messages kept per recursive change (the rest are only counted).
const CHMOD_MAX_ERRORS: usize = 20;

#[derive(Debug)]
pub enum OpOut {
    Listing(Listing),
    Done,
    Removed {
        deleted: usize,
        errors: Vec<String>,
    },
    Changed {
        changed: usize,
        failed: usize,
        /// Symbolic links, which are never followed or changed.
        skipped: usize,
        errors: Vec<String>,
    },
    /// File content from [`Op::Read`]; `truncated` when the file was longer.
    Bytes {
        data: Vec<u8>,
        truncated: bool,
    },
}

#[derive(Debug)]
pub enum Msg {
    Connected {
        home: VPath,
        key_type: String,
        fingerprint: String,
    },
    Failed(ConnectError),
    Done {
        id: u64,
        result: Result<OpOut, VfsError>,
    },
    /// The worker stopped (connection lost or thread ended).
    Closed,
    /// The server no longer answers (idle timeout, network gone); the worker has stopped.
    Lost(String),
}

/// How long the browsing connection may sit idle before we check it (and keep it alive).
pub const KEEPALIVE: std::time::Duration = std::time::Duration::from_secs(30);

pub struct Worker {
    jobs: Sender<(u64, Op)>,
    msgs: Receiver<Msg>,
    next: u64,
}

/// Run one operation on any file system (also used for local and demo file systems).
pub fn run_op(fs: &mut dyn Vfs, op: Op) -> Result<OpOut, VfsError> {
    match op {
        Op::List(p) => fs.list(&p).map(OpOut::Listing),
        Op::Mkdir(d, n) => fs.mkdir(&d, &n).map(|()| OpOut::Done),
        Op::CreateFile(d, n) => fs.create_file(&d, &n).map(|()| OpOut::Done),
        Op::Rename(d, a, b) => fs.rename(&d, &a, &b).map(|()| OpOut::Done),
        Op::Chmod(d, n, m) => fs.set_mode(&d, &n, m).map(|()| OpOut::Done),
        Op::ChmodTree(d, n, m, scope) => chmod_tree(fs, &d, &n, m, scope),
        Op::Read(p, max) => crate::preview::read_head(fs, &p, max),
        Op::Remove(d, names) => {
            let mut deleted = 0;
            let mut errors = Vec::new();
            for n in &names {
                match fs.remove(&d, n) {
                    Ok(()) => deleted += 1,
                    Err(e) => errors.push(e.to_string()),
                }
            }
            if deleted == 0 && !errors.is_empty() {
                return Err(VfsError::Io(errors.join("; ")));
            }
            Ok(OpOut::Removed { deleted, errors })
        }
    }
}

enum Step {
    /// List this folder and handle what is inside.
    Visit(VPath, usize),
    /// Change a folder after its contents (when the new mode would lock us out).
    Apply(VPath, String),
}

#[derive(Default)]
struct Tally {
    changed: usize,
    failed: usize,
    skipped: usize,
    errors: Vec<String>,
}

impl Tally {
    fn error(&mut self, msg: String) {
        self.failed += 1;
        if self.errors.len() < CHMOD_MAX_ERRORS {
            self.errors.push(msg);
        }
    }

    fn apply(&mut self, fs: &mut dyn Vfs, dir: &VPath, name: &str, mode: u32) {
        match fs.set_mode(dir, name, mode) {
            Ok(()) => self.changed += 1,
            Err(e) => self.error(format!("{name}: {e}")),
        }
    }
}

/// Set `mode` on the folder `dir/name` and below. Symbolic links are skipped, never followed.
/// A folder is changed before its contents if the new mode still lets the owner read and enter
/// it, otherwise afterwards, so that its contents can still be listed. Depth and the number of
/// entries are limited ([`CHMOD_MAX_DEPTH`], [`CHMOD_MAX_ENTRIES`]); server listings are hostile.
pub fn chmod_tree(fs: &mut dyn Vfs, dir: &VPath, name: &str, mode: u32, scope: ChmodScope) -> Result<OpOut, VfsError> {
    chmod_tree_with(fs, dir, name, mode, scope, &mut |_| true)
}

/// [`chmod_tree`] with progress: `progress` gets the number of entries looked at so far and
/// returns false to stop ([`VfsError::Aborted`]; what was changed until then stays changed).
pub fn chmod_tree_with(
    fs: &mut dyn Vfs,
    dir: &VPath,
    name: &str,
    mode: u32,
    scope: ChmodScope,
    progress: &mut dyn FnMut(usize) -> bool,
) -> Result<OpOut, VfsError> {
    let enterable = mode & 0o500 == 0o500;
    let mut t = Tally::default();
    let mut stack = Vec::new();
    let top = dir.join(name)?;
    if scope.dirs() && !enterable {
        stack.push(Step::Apply(dir.clone(), name.to_string()));
    }
    stack.push(Step::Visit(top, 1));
    if scope.dirs() && enterable {
        t.apply(fs, dir, name, mode);
    }
    let mut seen = 0usize;
    while let Some(step) = stack.pop() {
        let (folder, depth) = match step {
            Step::Apply(d, n) => {
                t.apply(fs, &d, &n, mode);
                continue;
            }
            Step::Visit(d, depth) => (d, depth),
        };
        let listing = match fs.list(&folder) {
            Ok(l) => l,
            Err(e) => {
                t.error(format!("{folder}: {e}"));
                continue;
            }
        };
        if listing.truncated {
            t.error(format!(
                "{folder}: {}",
                ftpcraft_i18n::tr("too many entries, only part was changed")
            ));
        }
        for e in listing.entries {
            if e.name == "." || e.name == ".." {
                continue;
            }
            if !progress(seen) {
                return Err(VfsError::Aborted);
            }
            seen += 1;
            if seen > CHMOD_MAX_ENTRIES {
                t.error(ftpcraft_i18n::trf(
                    "Stopped after {count} entries",
                    &[("count", &CHMOD_MAX_ENTRIES.to_string())],
                ));
                return finish(t);
            }
            match e.kind {
                EntryKind::Symlink => t.skipped += 1,
                EntryKind::File => {
                    if scope.files() {
                        t.apply(fs, &folder, &e.name, mode);
                    }
                }
                EntryKind::Dir => {
                    if depth >= CHMOD_MAX_DEPTH {
                        t.error(format!(
                            "{folder}/{}: {}",
                            e.name,
                            ftpcraft_i18n::tr("folders nested too deeply")
                        ));
                        continue;
                    }
                    let sub = match folder.join(&e.name) {
                        Ok(p) => p,
                        Err(err) => {
                            t.error(format!("{}: {err}", e.name));
                            continue;
                        }
                    };
                    if scope.dirs() && !enterable {
                        stack.push(Step::Apply(folder.clone(), e.name.clone()));
                    }
                    if scope.dirs() && enterable {
                        t.apply(fs, &folder, &e.name, mode);
                    }
                    stack.push(Step::Visit(sub, depth + 1));
                }
            }
        }
    }
    finish(t)
}

fn finish(t: Tally) -> Result<OpOut, VfsError> {
    if t.changed == 0 && t.failed > 0 {
        return Err(VfsError::Io(t.errors.join("; ")));
    }
    Ok(OpOut::Changed {
        changed: t.changed,
        failed: t.failed,
        skipped: t.skipped,
        errors: t.errors,
    })
}

impl Worker {
    /// Connect in the background. While idle, the connection is checked every `keepalive`
    /// (that also keeps servers from closing it); when it is gone the worker reports
    /// [`Msg::Lost`] and stops, so the tab no longer shows itself as connected.
    pub fn spawn(spec: ConnectSpec, keepalive: std::time::Duration) -> std::io::Result<Self> {
        let (jobs_tx, jobs_rx) = channel::<(u64, Op)>();
        let (msg_tx, msg_rx) = channel::<Msg>();
        std::thread::Builder::new()
            .name("ftpcraft-remote".into())
            .spawn(move || {
                let conn = match ftpcraft_protocol::connect(&spec) {
                    Ok(c) => c,
                    Err(e) => {
                        let _ = msg_tx.send(Msg::Failed(e));
                        return;
                    }
                };
                let mut fs = conn.fs;
                let msg = Msg::Connected {
                    home: fs.home(),
                    key_type: conn.key_type,
                    fingerprint: conn.fingerprint,
                };
                if msg_tx.send(msg).is_err() {
                    return;
                }
                // Ends when the session drops its sender (disconnect) or the server is gone.
                loop {
                    match jobs_rx.recv_timeout(keepalive) {
                        Ok((id, op)) => {
                            let result = run_op(fs.as_mut(), op);
                            // A broken connection shows up as an I/O error: look whether
                            // the server still answers at all. Also after a read that was
                            // cut off (FTP aborts the transfer; not every server takes that
                            // well).
                            let check =
                                matches!(result, Err(VfsError::Io(_)) | Ok(OpOut::Bytes { truncated: true, .. }));
                            if msg_tx.send(Msg::Done { id, result }).is_err() {
                                return;
                            }
                            if check && let Err(e) = fs.keepalive() {
                                let _ = msg_tx.send(Msg::Lost(e.to_string()));
                                return;
                            }
                        }
                        Err(RecvTimeoutError::Timeout) => {
                            if let Err(e) = fs.keepalive() {
                                let _ = msg_tx.send(Msg::Lost(e.to_string()));
                                return;
                            }
                        }
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
                let _ = msg_tx.send(Msg::Closed);
            })?;
        Ok(Self {
            jobs: jobs_tx,
            msgs: msg_rx,
            next: 1,
        })
    }

    /// Queue an operation; returns its id, or `None` if the worker is gone.
    pub fn send(&mut self, op: Op) -> Option<u64> {
        let id = self.next;
        self.next += 1;
        self.jobs.send((id, op)).ok().map(|()| id)
    }

    pub fn poll(&self) -> Vec<Msg> {
        let mut out = Vec::new();
        loop {
            match self.msgs.try_recv() {
                Ok(m) => out.push(m),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    out.push(Msg::Closed);
                    break;
                }
            }
        }
        out
    }
}
