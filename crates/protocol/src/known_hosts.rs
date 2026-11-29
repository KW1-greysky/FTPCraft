//! FTPCraft's own list of trusted server keys: one line per server,
//! `host:port key-type SHA256:fingerprint`. Kept apart from OpenSSH's file so we never
//! change the user's SSH setup.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default)]
pub struct KnownHosts {
    path: Option<PathBuf>,
    entries: BTreeMap<String, (String, String)>,
}

/// Largest file we read; anything bigger is ignored rather than loaded.
const MAX_FILE: u64 = 4 * 1024 * 1024;

fn key(host: &str, port: u16) -> String {
    format!("{}:{port}", host.to_ascii_lowercase())
}

impl KnownHosts {
    /// Load from `path`; a missing or unreadable file gives an empty list.
    pub fn load(path: &Path) -> Self {
        let mut kh = Self {
            path: Some(path.to_path_buf()),
            entries: BTreeMap::new(),
        };
        let small = std::fs::metadata(path).map(|m| m.len() <= MAX_FILE).unwrap_or(false);
        if small && let Ok(text) = std::fs::read_to_string(path) {
            for line in text.lines() {
                let mut parts = line.split_whitespace();
                if let (Some(h), Some(t), Some(fp)) = (parts.next(), parts.next(), parts.next())
                    && fp.starts_with("SHA256:")
                {
                    kh.entries.insert(h.to_string(), (t.to_string(), fp.to_string()));
                }
            }
        }
        kh
    }

    /// In memory only (tests, demo).
    pub fn in_memory() -> Self {
        Self::default()
    }

    pub fn fingerprint(&self, host: &str, port: u16) -> Option<&str> {
        self.entries.get(&key(host, port)).map(|(_, fp)| fp.as_str())
    }

    /// Remember a key and write the file.
    pub fn trust(&mut self, host: &str, port: u16, key_type: &str, fingerprint: &str) -> std::io::Result<()> {
        self.entries
            .insert(key(host, port), (key_type.to_string(), fingerprint.to_string()));
        let Some(path) = &self.path else { return Ok(()) };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut text = String::from("# FTPCraft known hosts: host:port key-type fingerprint\n");
        for (h, (t, fp)) in &self.entries {
            text.push_str(&format!("{h} {t} {fp}\n"));
        }
        // Write to a temp file first so a crash never leaves a half-written list.
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(tmp, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trusted_key_survives_reload() {
        let Ok(dir) = tempfile::tempdir() else { return };
        let path = dir.path().join("known_hosts");
        let mut kh = KnownHosts::load(&path);
        assert!(kh.trust("Example.COM", 22, "ssh-ed25519", "SHA256:abc").is_ok());
        let again = KnownHosts::load(&path);
        assert_eq!(again.fingerprint("example.com", 22), Some("SHA256:abc"));
        assert_eq!(again.fingerprint("example.com", 2222), None);
    }

    #[test]
    fn garbage_lines_are_ignored() {
        let Ok(dir) = tempfile::tempdir() else { return };
        let path = dir.path().join("known_hosts");
        let _ = std::fs::write(&path, "junk\nhost:22 ssh-ed25519 notafingerprint\n\u{0}\u{1}\n");
        assert_eq!(KnownHosts::load(&path).fingerprint("host", 22), None);
    }
}
