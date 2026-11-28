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

use ftpcraft_core::{CoreError, Entry, VPath};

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

/// Result of [`Vfs::list`].
#[derive(Clone, Debug, Default)]
pub struct Listing {
    pub entries: Vec<Entry>,
    /// True when the folder had more than [`MAX_ENTRIES`] entries.
    pub truncated: bool,
}

pub trait Vfs: Send {
    /// Short description for the UI and logs, e.g. `local` or `demo`.
    fn label(&self) -> &str;
    /// Folder to start in.
    fn home(&self) -> VPath;
    fn list(&mut self, dir: &VPath) -> Result<Listing>;
    fn mkdir(&mut self, dir: &VPath, name: &str) -> Result<()>;
    fn rename(&mut self, dir: &VPath, from: &str, to: &str) -> Result<()>;
    /// Removes files and folders (recursively).
    fn remove(&mut self, dir: &VPath, name: &str) -> Result<()>;
    fn set_mode(&mut self, dir: &VPath, name: &str, mode: u32) -> Result<()>;
    /// Only the demo file system supports in-memory copies between instances.
    fn as_memory_mut(&mut self) -> Option<&mut MemoryFs> {
        None
    }
}
