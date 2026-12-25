//! Saved servers, settings and passwords.
//!
//! Servers and settings are JSON files in FTPCraft's config folder; passwords never are:
//! they go to the system keychain (Windows Credential Manager, macOS Keychain, Secret
//! Service on Linux). If no keychain is available, passwords stay in memory only.

use std::path::{Path, PathBuf};

use ftpcraft_core::Site;
use ftpcraft_i18n::trf;
use serde::{Deserialize, Serialize};

use crate::{Settings, UpdatePrefs};

const SERVICE: &str = "FTPCraft";
/// Largest config file we read.
const MAX_FILE: u64 = 8 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
struct SitesFile {
    version: u32,
    sites: Vec<Site>,
}

const SITES: &str = "sites.json";
const SETTINGS: &str = "settings.json";
const UPDATES: &str = "updates.json";

#[derive(Clone, Debug)]
pub struct Store {
    dir: PathBuf,
    /// Unreadable files that could not be moved aside: never written over.
    keep: Vec<&'static str>,
}

/// A config file that is there but could not be used.
#[derive(Debug)]
pub struct Unreadable {
    pub file: PathBuf,
    /// Where it is now; `None` = it could not be moved and stays untouched.
    pub kept_as: Option<PathBuf>,
}

/// `Ok(None)` only if there is no such file.
fn read(path: &Path) -> std::io::Result<Option<String>> {
    match std::fs::metadata(path) {
        Ok(m) if m.len() > MAX_FILE => Err(std::io::ErrorKind::FileTooLarge.into()),
        Ok(_) => std::fs::read_to_string(path).map(Some),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Rename to a free `<name>.unreadable[-n]`, never over an earlier one.
fn move_aside(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_str()?;
    let free = (1..100)
        .map(|n| match n {
            1 => path.with_file_name(format!("{name}.unreadable")),
            _ => path.with_file_name(format!("{name}.unreadable-{n}")),
        })
        .find(|p| matches!(p.try_exists(), Ok(false)))?;
    std::fs::rename(path, &free).ok()?;
    Some(free)
}

/// Write via a temp file so a crash never leaves half a file. Readable by the user only:
/// server list and settings name hosts, users and key files.
fn write(path: &Path, text: &str) -> std::io::Result<()> {
    ftpcraft_protocol::write_private(path, text.as_bytes())
}

impl Store {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir, keep: Vec::new() }
    }

    /// The config folder.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn vault_path(&self) -> PathBuf {
        self.dir.join("vault.json")
    }

    pub fn known_hosts_path(&self) -> PathBuf {
        self.dir.join("known_hosts")
    }

    /// Load a JSON file; `Ok(None)` if there is none yet. An unreadable one is moved aside, so
    /// the next save does not destroy what is in it.
    fn load<T: serde::de::DeserializeOwned>(&mut self, name: &'static str) -> Result<Option<T>, Unreadable> {
        let file = self.dir.join(name);
        match read(&file) {
            Ok(None) => return Ok(None),
            Ok(Some(text)) => {
                if let Ok(value) = serde_json::from_str(&text) {
                    return Ok(Some(value));
                }
            }
            Err(_) => {}
        }
        let kept_as = move_aside(&file);
        if kept_as.is_none() {
            self.keep.push(name);
        }
        Err(Unreadable { file, kept_as })
    }

    fn save(&self, name: &str, text: &str) -> std::io::Result<()> {
        if self.keep.contains(&name) {
            return Err(std::io::Error::other(trf(
                "{file} could not be read and is not overwritten",
                &[("file", name)],
            )));
        }
        write(&self.dir.join(name), text)
    }

    pub fn load_sites(&mut self) -> Result<Vec<Site>, Unreadable> {
        Ok(self.load::<SitesFile>(SITES)?.map(|f| f.sites).unwrap_or_default())
    }

    pub fn save_sites(&self, sites: &[Site]) -> std::io::Result<()> {
        let text = serde_json::to_string_pretty(&SitesFile {
            version: 1,
            sites: sites.to_vec(),
        })
        .map_err(std::io::Error::other)?;
        self.save(SITES, &text)
    }

    pub fn load_settings(&mut self) -> Result<Option<Settings>, Unreadable> {
        self.load(SETTINGS)
    }

    pub fn load_update_prefs(&mut self) -> Result<Option<UpdatePrefs>, Unreadable> {
        self.load(UPDATES)
    }

    pub fn save_update_prefs(&self, prefs: &UpdatePrefs) -> std::io::Result<()> {
        let text = serde_json::to_string_pretty(prefs).map_err(std::io::Error::other)?;
        self.save(UPDATES, &text)
    }

    pub fn save_settings(&self, s: &Settings) -> std::io::Result<()> {
        let text = serde_json::to_string_pretty(s).map_err(std::io::Error::other)?;
        self.save(SETTINGS, &text)
    }
}

/// Keychain access; errors are text for the user.
pub mod keychain {
    use super::SERVICE;

    /// `Ok(None)` = nothing saved. A keychain that is missing or refuses access is an error.
    pub fn get(account: &str) -> Result<Option<String>, String> {
        if let Err(e) = keyring::Entry::store_status() {
            return Err(e.to_string());
        }
        found(keyring::Entry::new(SERVICE, account).and_then(|e| e.get_password()))
    }

    pub(super) fn found(result: Result<String, keyring::Error>) -> Result<Option<String>, String> {
        match result {
            Ok(password) => Ok(Some(password)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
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
        let mut store = Store::new(dir.path().to_path_buf());
        let mut site = Site::new(7);
        site.name = "Test".into();
        assert!(store.save_sites(std::slice::from_ref(&site)).is_ok());
        assert_eq!(store.load_sites().ok(), Some(vec![site]));

        let s = Settings {
            parallel: 5,
            ..Default::default()
        };
        assert!(store.save_settings(&s).is_ok());
        assert_eq!(store.load_settings().ok().flatten().map(|x| x.parallel), Some(5));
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
    fn missing_files_are_not_a_problem() {
        let Ok(dir) = tempfile::tempdir() else { return };
        let mut store = Store::new(dir.path().to_path_buf());
        assert!(matches!(store.load_sites(), Ok(s) if s.is_empty()));
        assert!(matches!(store.load_settings(), Ok(None)));
    }

    #[test]
    fn unreadable_files_are_kept_not_overwritten() {
        let Ok(dir) = tempfile::tempdir() else { return };
        let path = dir.path().join("sites.json");
        let mut store = Store::new(dir.path().to_path_buf());
        for (text, aside) in [("{not json", "sites.json.unreadable"), ("\u{0}", "sites.json.unreadable-2")] {
            assert!(std::fs::write(&path, text).is_ok());
            let problem = store.load_sites().err();
            assert_eq!(problem.and_then(|p| p.kept_as), Some(dir.path().join(aside)));
            assert!(store.save_sites(&[Site::new(1)]).is_ok());
            assert_eq!(std::fs::read_to_string(dir.path().join(aside)).ok().as_deref(), Some(text));
        }
        assert!(std::fs::write(dir.path().join("settings.json"), "[").is_ok());
        assert!(store.load_settings().is_err());
        assert!(dir.path().join("settings.json.unreadable").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_file_that_cannot_be_moved_is_never_written() {
        use std::os::unix::fs::PermissionsExt;
        let Ok(dir) = tempfile::tempdir() else { return };
        let path = dir.path().join("sites.json");
        assert!(std::fs::write(&path, "{not json").is_ok());
        let mode = |m| std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(m));
        assert!(mode(0o500).is_ok());
        let mut store = Store::new(dir.path().to_path_buf());
        let problem = store.load_sites().err();
        assert!(mode(0o700).is_ok());
        assert!(problem.is_some_and(|p| p.kept_as.is_none()));
        assert!(store.save_sites(&[]).is_err());
        assert_eq!(std::fs::read_to_string(&path).ok().as_deref(), Some("{not json"));
    }

    #[test]
    fn only_a_missing_entry_means_no_password() {
        use keyring::Error;
        assert_eq!(keychain::found(Err(Error::NoEntry)), Ok(None));
        assert_eq!(keychain::found(Ok("x".into())), Ok(Some("x".into())));
        assert!(keychain::found(Err(Error::NoStorageAccess("denied".into()))).is_err());
    }
}
