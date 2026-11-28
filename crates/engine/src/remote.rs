//! Remote work on a background thread. The connection (SFTP for now) lives in the
//! worker; the session sends operations and polls results in [`crate::Session::tick`],
//! so neither the GUI nor the command calls ever wait for the network.

use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};

use ftpcraft_core::VPath;
use ftpcraft_protocol::{ConnectError, ConnectSpec, SftpFs};
use ftpcraft_vfs::{Listing, Vfs, VfsError};

#[derive(Clone, Debug)]
pub enum Op {
    List(VPath),
    Mkdir(VPath, String),
    Rename(VPath, String, String),
    Remove(VPath, Vec<String>),
    Chmod(VPath, String, u32),
}

#[derive(Debug)]
pub enum OpOut {
    Listing(Listing),
    Done,
    Removed { deleted: usize, errors: Vec<String> },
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
}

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
        Op::Rename(d, a, b) => fs.rename(&d, &a, &b).map(|()| OpOut::Done),
        Op::Chmod(d, n, m) => fs.set_mode(&d, &n, m).map(|()| OpOut::Done),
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

impl Worker {
    pub fn spawn(spec: ConnectSpec) -> std::io::Result<Self> {
        let (jobs_tx, jobs_rx) = channel::<(u64, Op)>();
        let (msg_tx, msg_rx) = channel::<Msg>();
        std::thread::Builder::new()
            .name("ftpcraft-remote".into())
            .spawn(move || {
                let mut fs = match SftpFs::connect(&spec) {
                    Ok(fs) => fs,
                    Err(e) => {
                        let _ = msg_tx.send(Msg::Failed(e));
                        return;
                    }
                };
                let (key_type, fingerprint) = fs.host_key.clone();
                if msg_tx
                    .send(Msg::Connected {
                        home: fs.home(),
                        key_type,
                        fingerprint,
                    })
                    .is_err()
                {
                    return;
                }
                // Ends when the session drops its sender (disconnect).
                while let Ok((id, op)) = jobs_rx.recv() {
                    let result = run_op(&mut fs, op);
                    if msg_tx.send(Msg::Done { id, result }).is_err() {
                        return;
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
