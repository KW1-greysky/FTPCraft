//! FTPCraft's own list of trusted server keys: one line per server,
//! `host:port key-type SHA256:fingerprint`. Kept apart from OpenSSH's file so we never
//! change the user's SSH setup.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ftpcraft_i18n::tr;

#[derive(Clone, Debug, Default)]
pub struct KnownHosts {
    path: Option<PathBuf>,
    entries: BTreeMap<String, (String, String)>,
    /// The file is there but not fully understood: it is never written over.
    damaged: bool,
}

/// Largest file we read; anything bigger is ignored rather than loaded.
const MAX_FILE: u64 = 4 * 1024 * 1024;

fn key(host: &str, port: u16) -> String {
    format!("{}:{port}", host.to_ascii_lowercase())
}

impl KnownHosts {
    /// Load from `path`; a missing file gives an empty list. If the file cannot be read or has
    /// lines we do not understand, the good entries still count and [`Self::damaged`] is set.
    pub fn load(path: &Path) -> Self {
        let mut kh = Self {
            path: Some(path.to_path_buf()),
            ..Self::default()
        };
        let text = match std::fs::metadata(path) {
            Ok(m) if m.len() <= MAX_FILE => std::fs::read(path).ok(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return kh,
            _ => None,
        };
        let Some(bytes) = text else {
            kh.damaged = true;
            return kh;
        };
        // One bad byte must not cost all the other pinned keys.
        let text = String::from_utf8_lossy(&bytes);
        for line in text.trim_start_matches('\u{feff}').lines() {
            let mut parts = line.split_whitespace();
            match (parts.next(), parts.next(), parts.next()) {
                (None, ..) => {}
                (Some(h), ..) if h.starts_with('#') => {}
                (Some(h), Some(t), Some(fp)) if fp.starts_with("SHA256:") => {
                    kh.entries.insert(h.to_string(), (t.to_string(), fp.to_string()));
                }
                _ => kh.damaged = true,
            }
        }
        kh
    }

    pub fn damaged(&self) -> bool {
        self.damaged
    }

    /// In memory only (tests, demo).
    pub fn in_memory() -> Self {
        Self::default()
    }

    pub fn fingerprint(&self, host: &str, port: u16) -> Option<&str> {
        self.entries.get(&key(host, port)).map(|(_, fp)| fp.as_str())
    }

    /// Remember a key and write the file. A damaged file is left alone: the key then only
    /// counts until the app closes, and this returns an error.
    pub fn trust(&mut self, host: &str, port: u16, key_type: &str, fingerprint: &str) -> std::io::Result<()> {
        self.entries
            .insert(key(host, port), (key_type.to_string(), fingerprint.to_string()));
        let Some(path) = &self.path else { return Ok(()) };
        if self.damaged {
            return Err(std::io::Error::other(tr(
                "known_hosts is damaged and is not overwritten",
            )));
        }
        let mut text = String::from("# FTPCraft known hosts: host:port key-type fingerprint\n");
        for (h, (t, fp)) in &self.entries {
            text.push_str(&format!("{h} {t} {fp}\n"));
        }
        // Atomic (no half-written list after a crash) and readable by the user only.
        crate::write_private(path, text.as_bytes())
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

    #[test]
    fn damaged_file_keeps_its_good_keys_and_is_not_overwritten() {
        let Ok(dir) = tempfile::tempdir() else { return };
        let path = dir.path().join("known_hosts");
        let bytes = b"a:22 ssh-ed25519 SHA256:abc\nb:22 \xff\n";
        assert!(std::fs::write(&path, bytes).is_ok());
        let mut kh = KnownHosts::load(&path);
        assert!(kh.damaged());
        assert_eq!(kh.fingerprint("a", 22), Some("SHA256:abc"));
        assert!(kh.trust("c", 22, "ssh-ed25519", "SHA256:def").is_err());
        assert_eq!(kh.fingerprint("c", 22), Some("SHA256:def"));
        assert_eq!(std::fs::read(&path).ok().as_deref(), Some(&bytes[..]));
    }

    #[test]
    fn missing_file_comments_and_byte_order_mark_are_fine() {
        let Ok(dir) = tempfile::tempdir() else { return };
        let path = dir.path().join("known_hosts");
        assert!(!KnownHosts::load(&path).damaged());
        assert!(std::fs::write(&path, "\u{feff}# note\r\n\r\na:22 t SHA256:x\r\n").is_ok());
        let kh = KnownHosts::load(&path);
        assert!(!kh.damaged());
        assert_eq!(kh.fingerprint("a", 22), Some("SHA256:x"));
    }
}
