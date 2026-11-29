//! Saved servers, settings and passwords.
//!
//! Servers and settings are JSON files in FTPCraft's config folder; passwords never are:
//! they go to the system keychain (Windows Credential Manager, macOS Keychain, Secret
//! Service on Linux). If no keychain is available, passwords stay in memory only.

use std::path::{Path, PathBuf};

use ftpcraft_core::Site;
use serde::{Deserialize, Serialize};

use crate::Settings;

const SERVICE: &str = "FTPCraft";
/// Largest config file we read.
const MAX_FILE: u64 = 8 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
struct SitesFile {
    version: u32,
    sites: Vec<Site>,
}

#[derive(Clone, Debug)]
pub struct Store {
    dir: PathBuf,
}

fn read(path: &Path) -> Option<String> {
    let small = std::fs::metadata(path).map(|m| m.len() <= MAX_FILE).unwrap_or(false);
    if small {
        std::fs::read_to_string(path).ok()
    } else {
        None
    }
}

/// Write via a temp file so a crash never leaves half a file. Readable by the user only:
/// server list and settings name hosts, users and key files.
fn write(path: &Path, text: &str) -> std::io::Result<()> {
    ftpcraft_protocol::write_private(path, text.as_bytes())
}

impl Store {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub fn vault_path(&self) -> PathBuf {
        self.dir.join("vault.json")
    }

    pub fn known_hosts_path(&self) -> PathBuf {
        self.dir.join("known_hosts")
    }

    pub fn load_sites(&self) -> Vec<Site> {
        read(&self.dir.join("sites.json"))
            .and_then(|t| serde_json::from_str::<SitesFile>(&t).ok())
            .map(|f| f.sites)
            .unwrap_or_default()
    }

    pub fn save_sites(&self, sites: &[Site]) -> std::io::Result<()> {
        let text = serde_json::to_string_pretty(&SitesFile {
            version: 1,
            sites: sites.to_vec(),
        })
        .map_err(std::io::Error::other)?;
        write(&self.dir.join("sites.json"), &text)
    }

    pub fn load_settings(&self) -> Option<Settings> {
        read(&self.dir.join("settings.json")).and_then(|t| serde_json::from_str(&t).ok())
    }

    pub fn save_settings(&self, s: &Settings) -> std::io::Result<()> {
        let text = serde_json::to_string_pretty(s).map_err(std::io::Error::other)?;
        write(&self.dir.join("settings.json"), &text)
    }
}

/// Keychain access; errors are text for the user.
pub mod keychain {
    use super::SERVICE;

    pub fn get(account: &str) -> Option<String> {
        keyring::Entry::new(SERVICE, account).ok()?.get_password().ok()
    }

    pub fn set(account: &str, password: &str) -> Result<(), String> {
        // Explain *why* no keychain is there (e.g. no Secret Service running under WSL).
        if let Err(e) = keyring::Entry::store_status() {
            return Err(e.to_string());
        }
        keyring::Entry::new(SERVICE, account)
            .and_then(|e| e.set_password(password))
            .map_err(|e| e.to_string())
    }

    pub fn delete(account: &str) {
        if let Ok(e) = keyring::Entry::new(SERVICE, account) {
            let _ = e.delete_credential();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sites_and_settings_survive_a_restart() {
        let Ok(dir) = tempfile::tempdir() else { return };
        let store = Store::new(dir.path().to_path_buf());
        let mut site = Site::new(7);
        site.name = "Test".into();
        assert!(store.save_sites(std::slice::from_ref(&site)).is_ok());
        assert_eq!(store.load_sites(), vec![site]);

        let s = Settings {
            parallel: 5,
            ..Default::default()
        };
        assert!(store.save_settings(&s).is_ok());
        assert_eq!(store.load_settings().map(|x| x.parallel), Some(5));
    }

    #[cfg(unix)]
    #[test]
    fn config_files_are_private_even_if_they_were_not() {
        use std::os::unix::fs::PermissionsExt;
        let Ok(dir) = tempfile::tempdir() else { return };
        let cfg = dir.path().join("cfg");
        let _ = std::fs::create_dir_all(&cfg);
        // An older version wrote world-readable files.
        let _ = std::fs::write(cfg.join("sites.json"), "[]");
        let _ = std::fs::set_permissions(cfg.join("sites.json"), std::fs::Permissions::from_mode(0o644));
        let store = Store::new(cfg.clone());
        assert!(store.save_sites(&[Site::new(1)]).is_ok());
        assert!(store.save_settings(&Settings::default()).is_ok());
        for f in ["sites.json", "settings.json"] {
            let mode = std::fs::metadata(cfg.join(f)).map(|m| m.permissions().mode() & 0o777);
            assert_eq!(mode.ok(), Some(0o600), "{f}");
        }
        let fresh = dir.path().join("new/sub");
        assert!(Store::new(fresh.clone()).save_sites(&[]).is_ok());
        let mode = std::fs::metadata(&fresh).map(|m| m.permissions().mode() & 0o777);
        assert_eq!(mode.ok(), Some(0o700), "a new config folder is private");
    }

    #[test]
    fn broken_files_are_ignored_not_fatal() {
        let Ok(dir) = tempfile::tempdir() else { return };
        let _ = std::fs::write(dir.path().join("sites.json"), "{not json");
        let _ = std::fs::write(dir.path().join("settings.json"), "\u{0}");
        let store = Store::new(dir.path().to_path_buf());
        assert!(store.load_sites().is_empty());
        assert!(store.load_settings().is_none());
    }
}
