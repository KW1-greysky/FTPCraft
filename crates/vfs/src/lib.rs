//! File system abstraction. The local disk ([`LocalFs`]) and the in-memory demo/test file
//! system ([`MemoryFs`]) implement it now; SFTP, FTP and FTPS follow in `crates/protocol`.
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

mod local;
mod memory;

use std::fmt;
use std::io::{Read, Write};

use ftpcraft_core::{CoreError, Entry, VPath, validate_name};

pub use local::LocalFs;
pub use memory::{MemNode, MemoryFs};

/// Most entries we read from one folder; more are cut off and reported.
pub const MAX_ENTRIES: usize = 200_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VfsError {
    NotFound(String),
    AlreadyExists(String),
    PermissionDenied(String),
    NotADirectory(String),
    Invalid(String),
    /// Operation exists in the interface but this backend can't do it.
    Unsupported(&'static str),
    /// Stopped on request (pause or cancel).
    Aborted,
    Io(String),
}

impl fmt::Display for VfsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(p) => write!(f, "not found: {p}"),
            Self::AlreadyExists(p) => write!(f, "already exists: {p}"),
            Self::PermissionDenied(p) => write!(f, "permission denied: {p}"),
            Self::NotADirectory(p) => write!(f, "not a folder: {p}"),
            Self::Invalid(m) => write!(f, "invalid: {m}"),
            Self::Unsupported(what) => write!(f, "not supported: {what}"),
            Self::Aborted => f.write_str("aborted"),
            Self::Io(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for VfsError {}

impl From<CoreError> for VfsError {
    fn from(e: CoreError) -> Self {
        Self::Invalid(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, VfsError>;

/// Progress callback for transfers: bytes done in this call; return false to stop.
pub type Progress<'a> = &'a mut dyn FnMut(u64) -> bool;

/// Size of one read/write step in transfers.
pub const CHUNK: usize = 256 * 1024;

/// Copy `src` to `dst` in chunks, reporting progress; used by backends.
pub fn copy_with_progress(src: &mut dyn Read, dst: &mut dyn Write, progress: Progress<'_>) -> Result<u64> {
    let mut buf = vec![0u8; CHUNK];
    let mut total = 0u64;
    loop {
        let n = src.read(&mut buf).map_err(|e| VfsError::Io(e.to_string()))?;
        if n == 0 {
            break;
        }
        dst.write_all(&buf[..n]).map_err(|e| VfsError::Io(e.to_string()))?;
        total += n as u64;
        if !progress(total) {
            return Err(VfsError::Aborted);
        }
    }
    dst.flush().map_err(|e| VfsError::Io(e.to_string()))?;
    Ok(total)
}

/// Result of [`Vfs::list`].
#[derive(Clone, Debug, Default)]
pub struct Listing {
    pub entries: Vec<Entry>,
    /// True when the folder had more than [`MAX_ENTRIES`] entries.
    pub truncated: bool,
    /// Modification times are the server's local time without a zone (FTP `LIST`), often
    /// without seconds or even the time of day: shown, but not compared with other clocks.
    pub zoneless_times: bool,
}

pub trait Vfs: Send {
    /// Short description for the UI and logs, e.g. `local` or `demo`.
    fn label(&self) -> &str;
    /// Folder to start in.
    fn home(&self) -> VPath;
    fn list(&mut self, dir: &VPath) -> Result<Listing>;
    fn mkdir(&mut self, dir: &VPath, name: &str) -> Result<()>;
    /// Create an empty file; never overwrites ([`VfsError::AlreadyExists`]). The default
    /// looks at the folder listing first, then uploads nothing; file systems that can create
    /// a file exclusively in one step do so.
    fn create_file(&mut self, dir: &VPath, name: &str) -> Result<()> {
        validate_name(name)?;
        if self.list(dir)?.entries.iter().any(|e| e.name == name) {
            return Err(VfsError::AlreadyExists(dir.join(name)?.to_string()));
        }
        self.upload(&dir.join(name)?, 0, &mut std::io::empty(), &mut |_| true)
            .map(|_| ())
    }
    fn rename(&mut self, dir: &VPath, from: &str, to: &str) -> Result<()>;
    /// Removes files and folders (recursively).
    fn remove(&mut self, dir: &VPath, name: &str) -> Result<()>;
    /// Removes one file or link, or one *empty* folder.
    fn remove_one(&mut self, dir: &VPath, name: &str, is_dir: bool) -> Result<()>;
    /// Is this a symbolic link? File systems that cannot tell cheaply say no; the listing
    /// has told already then.
    fn is_link(&mut self, _path: &VPath) -> Result<bool> {
        Ok(false)
    }
    fn set_mode(&mut self, dir: &VPath, name: &str, mode: u32) -> Result<()>;
    /// Only the demo file system supports in-memory copies between instances.
    /// Size, type and date of one path.
    fn stat(&mut self, _path: &VPath) -> Result<Entry> {
        Err(VfsError::Unsupported("stat"))
    }

    /// Write `src` to `to`, starting at byte `offset` (0 = create or truncate, more = resume).
    /// `progress` gets the bytes written so far and returns false to stop ([`VfsError::Aborted`]).
    fn upload(&mut self, _to: &VPath, _offset: u64, _src: &mut dyn Read, _progress: Progress<'_>) -> Result<u64> {
        Err(VfsError::Unsupported("upload"))
    }

    /// Read `from` into `dst`, starting at byte `offset`.
    fn download(&mut self, _from: &VPath, _offset: u64, _dst: &mut dyn Write, _progress: Progress<'_>) -> Result<u64> {
        Err(VfsError::Unsupported("download"))
    }

    fn as_memory_mut(&mut self) -> Option<&mut MemoryFs> {
        None
    }

    /// A small round trip to the server while idle: keeps the session from timing out and
    /// fails when the connection is gone. Nothing to do for local and demo file systems.
    fn keepalive(&mut self) -> Result<()> {
        Ok(())
    }
}
