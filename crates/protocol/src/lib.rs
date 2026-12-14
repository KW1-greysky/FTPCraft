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

mod ftp;
pub mod keys;
mod known_hosts;
mod sftp;
#[cfg(any(test, feature = "test-server"))]
pub mod testing;
mod tls;

use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

pub use ftp::FtpFs;
pub use ftpcraft_core::Protocol;
pub use known_hosts::KnownHosts;
pub use sftp::SftpFs;

/// How long connecting (TCP + SSH handshake + login) may take.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
/// How long a single file system operation may take.
pub const OP_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Clone)]
pub enum Auth {
    Password(String),
    KeyFile {
        path: PathBuf,
        passphrase: Option<String>,
    },
    /// Keys from the running SSH agent (SFTP only).
    Agent,
}

impl fmt::Debug for Auth {
    // Never print secrets.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Password(_) => f.write_str("Password(***)"),
            Self::KeyFile { path, .. } => write!(f, "KeyFile({})", path.display()),
            Self::Agent => f.write_str("Agent"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct ConnectSpec {
    pub protocol: Protocol,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub auth: Auth,
    /// Fingerprint stored for this host (`SHA256:…`): the SSH host key, or for FTPS a
    /// certificate that is not signed by a public authority.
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
    /// The key file could not be read: missing, not a key, unsupported or unsafe.
    KeyFile(String),
    /// The key is encrypted: the passphrase is missing (`wrong: false`) or wrong.
    KeyPassphrase {
        wrong: bool,
    },
    /// The SSH agent is not running or has no usable key.
    Agent(String),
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
            Self::KeyPassphrase { wrong: false } => f.write_str("key file: passphrase needed"),
            Self::KeyPassphrase { wrong: true } => f.write_str("key file: wrong passphrase"),
            Self::Agent(m) => write!(f, "SSH agent: {m}"),
            Self::Timeout => f.write_str("timed out"),
            Self::Network(m) => write!(f, "network: {m}"),
            Self::Protocol(m) => write!(f, "protocol: {m}"),
        }
    }
}

impl std::error::Error for ConnectError {}

/// An open connection and the identity the server presented.
pub struct Connection {
    pub fs: Box<dyn ftpcraft_vfs::Vfs>,
    /// `ssh-ed25519`, `x509` … (empty for plain FTP).
    pub key_type: String,
    pub fingerprint: String,
}

/// Connect with any supported protocol. Blocking; run it on a worker thread.
pub fn connect(spec: &ConnectSpec) -> Result<Connection, ConnectError> {
    match spec.protocol {
        Protocol::Sftp => {
            let fs = SftpFs::connect(spec)?;
            let (key_type, fingerprint) = fs.host_key.clone();
            Ok(Connection {
                fs: Box::new(fs),
                key_type,
                fingerprint,
            })
        }
        Protocol::Ftp | Protocol::Ftps => {
            let fs = FtpFs::connect(spec)?;
            let (key_type, fingerprint) = fs.server_identity.clone();
            Ok(Connection {
                fs: Box::new(fs),
                key_type,
                fingerprint,
            })
        }
    }
}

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

/// Write a config file atomically (temp file + rename), readable by the user only (0600 in a
/// 0700 folder on Unix; Windows keeps the per-user ACL of the profile folder).
pub fn write_private(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        let mut b = std::fs::DirBuilder::new();
        b.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            b.mode(0o700);
        }
        b.create(dir)?;
    }
    let tmp = path.with_extension("tmp");
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(&tmp)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    drop(f);
    // An older file may still have wider rights; the rename replaces it with the 0600 one.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    }
    std::fs::rename(tmp, path)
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
