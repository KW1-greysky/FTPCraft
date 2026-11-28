//! Remote file systems. SFTP is implemented on top of `russh` + `russh-sftp`; FTP and FTPS
//! follow later. Every backend is a blocking [`ftpcraft_vfs::Vfs`]: the engine runs it on a
//! worker thread, so the GUI never waits for the network.
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

mod known_hosts;
mod sftp;
#[cfg(any(test, feature = "test-server"))]
pub mod testing;

use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

pub use known_hosts::KnownHosts;
pub use sftp::SftpFs;

/// How long connecting (TCP + SSH handshake + login) may take.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
/// How long a single file system operation may take.
pub const OP_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Clone)]
pub enum Auth {
    Password(String),
    KeyFile { path: PathBuf, passphrase: Option<String> },
}

impl fmt::Debug for Auth {
    // Never print secrets.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Password(_) => f.write_str("Password(***)"),
            Self::KeyFile { path, .. } => write!(f, "KeyFile({})", path.display()),
        }
    }
}

#[derive(Clone, Debug)]
pub struct ConnectSpec {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub auth: Auth,
    /// Fingerprint stored for this host (`SHA256:…`), if any.
    pub known_fingerprint: Option<String>,
    /// Fingerprint the user has just confirmed for an unknown host.
    pub accept_fingerprint: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectError {
    /// The server's key is not known yet; ask the user.
    HostKeyUnknown {
        key_type: String,
        fingerprint: String,
    },
    /// The server's key differs from the stored one: possible attack, never connect.
    HostKeyChanged {
        key_type: String,
        expected: String,
        got: String,
    },
    /// Login refused. `methods` lists what the server would accept.
    AuthFailed {
        methods: Vec<String>,
    },
    /// The key file could not be read or decrypted.
    KeyFile(String),
    Timeout,
    Network(String),
    Protocol(String),
}

impl fmt::Display for ConnectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::HostKeyUnknown { fingerprint, .. } => write!(f, "unknown host key {fingerprint}"),
            Self::HostKeyChanged { expected, got, .. } => write!(f, "host key changed: expected {expected}, got {got}"),
            Self::AuthFailed { methods } => write!(f, "authentication failed (server accepts: {})", methods.join(", ")),
            Self::KeyFile(m) => write!(f, "key file: {m}"),
            Self::Timeout => f.write_str("timed out"),
            Self::Network(m) => write!(f, "network: {m}"),
            Self::Protocol(m) => write!(f, "protocol: {m}"),
        }
    }
}

impl std::error::Error for ConnectError {}

/// Folder for FTPCraft's own files (`known_hosts`, later settings and sites).
pub fn config_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("FTPCRAFT_CONFIG_DIR") {
        return Some(PathBuf::from(dir));
    }
    if cfg!(windows) {
        return std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("FTPCraft"));
    }
    if cfg!(target_os = "macos") {
        return std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support/FTPCraft"));
    }
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .map(|c| c.join("ftpcraft"))
}

/// `~/x` → home + `x`.
pub fn expand_home(p: &str) -> PathBuf {
    if let Some(rest) = p.strip_prefix("~/").or_else(|| p.strip_prefix("~\\"))
        && let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))
    {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(p)
}
