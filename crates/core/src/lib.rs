//! Shared types for FTPCraft: paths, directory entries, sites. No IO happens here.
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

use std::fmt;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

/// Longest path segment we accept from a server or the user.
pub const MAX_NAME_LEN: usize = 1024;
/// Deepest directory nesting we follow.
pub const MAX_DEPTH: usize = 256;

/// An absolute, normalised path made of segments. Used for local and remote paths alike;
/// on Windows the first segment is the drive (`C:`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct VPath(Vec<String>);

impl VPath {
    pub fn root() -> Self {
        Self(Vec::new())
    }

    /// Parse `/a/b/../c` style input. `..` and `.` are resolved, empty segments dropped.
    /// Backslashes count as separators so Windows paths parse too.
    pub fn parse(s: &str) -> Result<Self, CoreError> {
        let mut out: Vec<String> = Vec::new();
        for seg in s.split(['/', '\\']) {
            match seg {
                "" | "." => {}
                ".." => {
                    out.pop();
                }
                seg => {
                    validate_name(seg)?;
                    out.push(seg.to_string());
                }
            }
            if out.len() > MAX_DEPTH {
                return Err(CoreError::PathTooDeep);
            }
        }
        Ok(Self(out))
    }

    pub fn segments(&self) -> &[String] {
        &self.0
    }

    pub fn is_root(&self) -> bool {
        self.0.is_empty()
    }

    pub fn parent(&self) -> Option<Self> {
        let mut v = self.0.clone();
        v.pop().map(|_| Self(v))
    }

    pub fn join(&self, name: &str) -> Result<Self, CoreError> {
        validate_name(name)?;
        if self.0.len() >= MAX_DEPTH {
            return Err(CoreError::PathTooDeep);
        }
        let mut v = self.0.clone();
        v.push(name.to_string());
        Ok(Self(v))
    }

    /// The first `n` segments.
    pub fn prefix(&self, n: usize) -> Self {
        Self(self.0.iter().take(n).cloned().collect())
    }

    pub fn name(&self) -> Option<&str> {
        self.0.last().map(String::as_str)
    }
}

impl fmt::Display for VPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.0.is_empty() {
            return f.write_str("/");
        }
        for s in &self.0 {
            write!(f, "/{s}")?;
        }
        Ok(())
    }
}

/// A single file or folder name: not empty, no separators, not `.`/`..`, bounded length.
pub fn validate_name(name: &str) -> Result<(), CoreError> {
    if name.is_empty() || name == "." || name == ".." {
        return Err(CoreError::InvalidName(name.to_string()));
    }
    if name.len() > MAX_NAME_LEN {
        return Err(CoreError::NameTooLong);
    }
    // Control characters (CR/LF, ESC, …) never belong in a name: they could forge log lines or,
    // in text protocols, start a second command.
    if name.contains('/') || name.chars().any(char::is_control) {
        return Err(CoreError::InvalidName(name.to_string()));
    }
    Ok(())
}

/// A name that may be written to the local disk of this system. Server names are hostile:
/// on Windows `\` and `:` are path syntax (`..\..\x`, `C:\x`, alternate data streams), so a
/// name that is harmless on the server could escape the target folder.
pub fn validate_local_name(name: &str) -> Result<(), CoreError> {
    validate_name(name)?;
    if local_name_ok(name, cfg!(windows)) {
        Ok(())
    } else {
        Err(CoreError::NotAllowedLocally(name.to_string()))
    }
}

/// The rules behind [`validate_local_name`], for either platform (testable everywhere).
pub fn local_name_ok(name: &str, windows: bool) -> bool {
    if !windows {
        return true;
    }
    if name.contains(['\\', ':', '<', '>', '"', '|', '?', '*']) {
        return false;
    }
    // Windows drops trailing dots and spaces, which can make two names the same file.
    if name.ends_with(['.', ' ']) {
        return false;
    }
    // Device names, also with an extension (`nul.txt` is the NUL device).
    let stem = name.split('.').next().unwrap_or(name).trim_end().to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.chars().count() == 4
            && stem
                .chars()
                .nth(3)
                .is_some_and(|c| c.is_ascii_digit() || "¹²³".contains(c)));
    !device
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EntryKind {
    File,
    Dir,
    Symlink,
}

/// One row of a directory listing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub name: String,
    pub kind: EntryKind,
    /// Bytes; for folders the size is unknown and reported as 0.
    pub size: u64,
    pub modified: Option<Timestamp>,
    /// Unix permission bits (`0o755`), if the file system has them.
    pub mode: Option<u32>,
    /// For symlinks: whether the target is a folder (so it can be opened like one).
    pub link_to_dir: bool,
    /// Marked hidden by the file system (Windows attribute); dot-names count as hidden anyway.
    #[serde(default)]
    pub hidden: bool,
}

impl Entry {
    pub fn is_dir(&self) -> bool {
        self.kind == EntryKind::Dir || (self.kind == EntryKind::Symlink && self.link_to_dir)
    }

    pub fn is_hidden(&self) -> bool {
        self.hidden || self.name.starts_with('.')
    }
}

/// `rwxr-xr-x` style text, prefixed with the type letter.
pub fn mode_string(kind: EntryKind, mode: Option<u32>) -> String {
    let Some(m) = mode else { return String::new() };
    let mut s = String::with_capacity(10);
    s.push(match kind {
        EntryKind::Dir => 'd',
        EntryKind::Symlink => 'l',
        EntryKind::File => '-',
    });
    for shift in [6u32, 3, 0] {
        let b = (m >> shift) & 0o7;
        s.push(if b & 4 != 0 { 'r' } else { '-' });
        s.push(if b & 2 != 0 { 'w' } else { '-' });
        s.push(if b & 1 != 0 { 'x' } else { '-' });
    }
    s
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    Sftp,
    Ftps,
    Ftp,
}

impl Protocol {
    pub const ALL: [Protocol; 3] = [Protocol::Sftp, Protocol::Ftps, Protocol::Ftp];

    pub fn label(self) -> &'static str {
        match self {
            Self::Sftp => "SFTP",
            Self::Ftps => "FTPS",
            Self::Ftp => "FTP",
        }
    }

    pub fn default_port(self) -> u16 {
        match self {
            Self::Sftp => 22,
            Self::Ftps | Self::Ftp => 21,
        }
    }

    pub fn encrypted(self) -> bool {
        !matches!(self, Self::Ftp)
    }

    /// `sftp://host` → (Sftp, "host"); no scheme → None.
    pub fn split_url(s: &str) -> Option<(Protocol, &str)> {
        for (p, scheme) in [(Self::Sftp, "sftp://"), (Self::Ftps, "ftps://"), (Self::Ftp, "ftp://")] {
            if let Some(rest) = s.strip_prefix(scheme) {
                return Some((p, rest));
            }
        }
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AuthKind {
    Password,
    KeyFile,
    Agent,
    AskEveryTime,
}

impl AuthKind {
    pub const ALL: [AuthKind; 4] = [
        AuthKind::Password,
        AuthKind::KeyFile,
        AuthKind::Agent,
        AuthKind::AskEveryTime,
    ];
}

/// A saved server. Secrets are never part of this struct; they live in the OS keychain.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Site {
    pub id: u32,
    pub name: String,
    pub group: String,
    pub protocol: Protocol,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub auth: AuthKind,
    pub key_file: String,
    pub remote_dir: String,
    pub local_dir: String,
    pub host_key_known: bool,
    /// Folder pairs to publish (local → server). Changed only by the `pair.*` commands.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pairs: Vec<FolderPair>,
}

/// A local folder and a server folder that belong together; "Publish" uploads what changed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderPair {
    pub id: u32,
    pub name: String,
    /// Local folder as shown in the local pane (`VPath` text).
    pub local: String,
    /// Server folder (absolute).
    pub remote: String,
    /// Names skipped on every level; `None` = the list from the settings.
    #[serde(default)]
    pub exclude: Option<Vec<String>>,
    #[serde(default)]
    pub sizes_only: bool,
    /// Also plan deleting on the server what is missing locally.
    #[serde(default)]
    pub delete: bool,
    /// Open both folders after connecting (at most one pair per server).
    #[serde(default)]
    pub open_on_connect: bool,
    #[serde(default)]
    pub last_published: Option<jiff::Timestamp>,
    /// Items started by the last publish.
    #[serde(default)]
    pub last_count: u64,
}

impl FolderPair {
    pub fn new(id: u32) -> Self {
        Self {
            id,
            name: String::new(),
            local: String::new(),
            remote: String::new(),
            exclude: None,
            sizes_only: false,
            delete: false,
            open_on_connect: false,
            last_published: None,
            last_count: 0,
        }
    }
}

impl Site {
    pub fn new(id: u32) -> Self {
        Self {
            id,
            name: String::new(),
            group: String::new(),
            protocol: Protocol::Sftp,
            host: String::new(),
            port: 22,
            user: String::new(),
            auth: AuthKind::Password,
            key_file: String::new(),
            remote_dir: String::new(),
            local_dir: String::new(),
            host_key_known: false,
            pairs: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CoreError {
    InvalidName(String),
    /// Fine on the server, but not as a file name on this system (see [`validate_local_name`]).
    NotAllowedLocally(String),
    NameTooLong,
    PathTooDeep,
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidName(n) => write!(f, "invalid name: {n:?}"),
            Self::NotAllowedLocally(n) => write!(f, "name not allowed on this system: {n:?}"),
            Self::NameTooLong => f.write_str("name too long"),
            Self::PathTooDeep => f.write_str("path too deep"),
        }
    }
}

impl std::error::Error for CoreError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_resolves_dots_and_never_escapes_root() {
        let p = VPath::parse("/a/./b/../../../c").ok();
        assert_eq!(p.map(|p| p.to_string()), Some("/c".to_string()));
    }

    #[test]
    fn hostile_names_are_rejected() {
        let root = VPath::root();
        for bad in ["", ".", "..", "a/b", "a\0b", "a\r\nDELE b", "esc\u{1b}[2J", "tab\t"] {
            assert!(root.join(bad).is_err(), "{bad:?} accepted");
        }
        assert!(root.join(&"x".repeat(MAX_NAME_LEN + 1)).is_err());
        assert!(VPath::parse(&"/a".repeat(MAX_DEPTH + 1)).is_err());
    }

    #[test]
    fn server_names_cannot_escape_on_windows() {
        for bad in [
            r"..\..\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\Startup\x.exe",
            r"C:\Windows\x.dll",
            "C:x",
            "file.txt:hidden",
            "a<b",
            "what?",
            "star*",
            "pipe|",
            "quote\"",
            "trailing.",
            "trailing ",
            "CON",
            "nul.txt",
            "Com1",
            "lpt9.log",
            "COM¹",
        ] {
            assert!(!local_name_ok(bad, true), "{bad:?} allowed on Windows");
        }
        for good in [
            "index.html",
            "a b.txt",
            ".htaccess",
            "CONTRACT.pdf",
            "com10",
            "console.log",
            "Ünïcødé",
        ] {
            assert!(local_name_ok(good, true), "{good:?} refused on Windows");
        }
        // Elsewhere these characters are ordinary.
        assert!(local_name_ok(r"a\b:c", false));
    }

    #[test]
    fn mode_string_matches_ls() {
        assert_eq!(mode_string(EntryKind::Dir, Some(0o755)), "drwxr-xr-x");
        assert_eq!(mode_string(EntryKind::File, Some(0o640)), "-rw-r-----");
    }
}
