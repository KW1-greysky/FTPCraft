//! FTPCraft's own password vault, protected by a master password.
//!
//! - Key: Argon2id(master password, random salt) → 256 bits. Parameters are stored in the
//!   file so they can be raised later.
//! - Each password: XChaCha20-Poly1305 with a random 192-bit nonce; the account name
//!   (`user@host:port`) is authenticated data, so entries can't be swapped.
//! - A fixed check value tells a wrong master password apart from a damaged file.
//! - The master password is never stored; the derived key lives in memory while unlocked
//!   and is wiped on lock.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

/// Argon2id: 64 MiB, 3 passes, 1 lane (OWASP recommendation level).
const M_COST: u32 = 64 * 1024;
const T_COST: u32 = 3;
const P_COST: u32 = 1;
const CHECK: &[u8] = b"FTPCraft vault v1";
/// Largest vault file we read.
const MAX_FILE: u64 = 16 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Sealed {
    nonce: String,
    data: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Kdf {
    alg: String,
    m: u32,
    t: u32,
    p: u32,
    salt: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct VaultFile {
    version: u32,
    kdf: Kdf,
    check: Sealed,
    entries: BTreeMap<String, Sealed>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum VaultError {
    WrongPassword,
    Locked,
    NoVault,
    Exists,
    TooShort,
    Damaged(String),
    Io(String),
}

impl std::fmt::Display for VaultError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use ftpcraft_i18n::{tr, trf};
        f.write_str(&match self {
            Self::WrongPassword => tr("Wrong master password").to_string(),
            Self::Locked => tr("The password vault is locked").to_string(),
            Self::NoVault => tr("There is no password vault yet").to_string(),
            Self::Exists => tr("A password vault already exists").to_string(),
            Self::TooShort => tr("The master password must have at least 8 characters").to_string(),
            Self::Damaged(d) => trf("The password vault is damaged: {detail}", &[("detail", d)]),
            Self::Io(d) => d.clone(),
        })
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Result<Vec<u8>, VaultError> {
    if !s.len().is_multiple_of(2) {
        return Err(VaultError::Damaged("hex".into()));
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2).unwrap_or("zz"), 16).map_err(|_| VaultError::Damaged("hex".into())))
        .collect()
}

fn random<const N: usize>() -> Result<[u8; N], VaultError> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).map_err(|e| VaultError::Io(e.to_string()))?;
    Ok(b)
}

fn derive(master: &str, kdf: &Kdf) -> Result<Zeroizing<[u8; 32]>, VaultError> {
    if kdf.alg != "argon2id" {
        return Err(VaultError::Damaged(format!("unknown kdf {}", kdf.alg)));
    }
    // Bound the parameters a (possibly tampered) file may ask for.
    if kdf.m > 4 * 1024 * 1024 || kdf.t > 64 || kdf.p > 16 {
        return Err(VaultError::Damaged("kdf parameters".into()));
    }
    let params = argon2::Params::new(kdf.m, kdf.t, kdf.p, Some(32)).map_err(|e| VaultError::Damaged(e.to_string()))?;
    let argon = argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
    let salt = unhex(&kdf.salt)?;
    let mut key = Zeroizing::new([0u8; 32]);
    argon
        .hash_password_into(master.as_bytes(), &salt, key.as_mut())
        .map_err(|e| VaultError::Damaged(e.to_string()))?;
    Ok(key)
}

fn cipher(key: &[u8; 32]) -> Result<XChaCha20Poly1305, VaultError> {
    XChaCha20Poly1305::new_from_slice(key).map_err(|_| VaultError::Damaged("key".into()))
}

fn seal(key: &[u8; 32], aad: &str, plain: &[u8]) -> Result<Sealed, VaultError> {
    let nonce_bytes = random::<24>()?;
    let nonce = XNonce::try_from(&nonce_bytes[..]).map_err(|_| VaultError::Damaged("nonce".into()))?;
    let data = cipher(key)?
        .encrypt(
            &nonce,
            Payload {
                msg: plain,
                aad: aad.as_bytes(),
            },
        )
        .map_err(|_| VaultError::Damaged("encrypt".into()))?;
    Ok(Sealed {
        nonce: hex(&nonce_bytes),
        data: hex(&data),
    })
}

fn open(key: &[u8; 32], aad: &str, s: &Sealed) -> Result<Zeroizing<Vec<u8>>, VaultError> {
    let nonce_bytes = unhex(&s.nonce)?;
    let nonce = XNonce::try_from(&nonce_bytes[..]).map_err(|_| VaultError::Damaged("nonce".into()))?;
    let data = unhex(&s.data)?;
    cipher(key)?
        .decrypt(
            &nonce,
            Payload {
                msg: &data,
                aad: aad.as_bytes(),
            },
        )
        .map(Zeroizing::new)
        .map_err(|_| VaultError::WrongPassword)
}

pub struct Vault {
    path: PathBuf,
    file: Option<VaultFile>,
    key: Option<Zeroizing<[u8; 32]>>,
}

impl Vault {
    /// Load the vault file if there is one; it starts locked.
    pub fn load(path: &Path) -> Result<Self, VaultError> {
        let file = if path.exists() {
            let small = std::fs::metadata(path).map(|m| m.len() <= MAX_FILE).unwrap_or(false);
            if !small {
                return Err(VaultError::Damaged("file too large".into()));
            }
            let text = std::fs::read_to_string(path).map_err(|e| VaultError::Io(e.to_string()))?;
            Some(serde_json::from_str::<VaultFile>(&text).map_err(|e| VaultError::Damaged(e.to_string()))?)
        } else {
            None
        };
        Ok(Self {
            path: path.to_path_buf(),
            file,
            key: None,
        })
    }

    pub fn exists(&self) -> bool {
        self.file.is_some()
    }

    pub fn unlocked(&self) -> bool {
        self.key.is_some()
    }

    fn save(&self) -> Result<(), VaultError> {
        let Some(f) = &self.file else {
            return Err(VaultError::NoVault);
        };
        let text = serde_json::to_string_pretty(f).map_err(|e| VaultError::Io(e.to_string()))?;
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| VaultError::Io(e.to_string()))?;
        }
        let tmp = self.path.with_extension("tmp");
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut out = opts.open(&tmp).map_err(|e| VaultError::Io(e.to_string()))?;
        std::io::Write::write_all(&mut out, text.as_bytes()).map_err(|e| VaultError::Io(e.to_string()))?;
        drop(out);
        std::fs::rename(&tmp, &self.path).map_err(|e| VaultError::Io(e.to_string()))
    }

    /// Create a new, empty vault and leave it unlocked.
    pub fn create(&mut self, master: &str) -> Result<(), VaultError> {
        if self.file.is_some() {
            return Err(VaultError::Exists);
        }
        if master.chars().count() < 8 {
            return Err(VaultError::TooShort);
        }
        let kdf = Kdf {
            alg: "argon2id".into(),
            m: M_COST,
            t: T_COST,
            p: P_COST,
            salt: hex(&random::<16>()?),
        };
        let key = derive(master, &kdf)?;
        let check = seal(&key, "check", CHECK)?;
        self.file = Some(VaultFile {
            version: 1,
            kdf,
            check,
            entries: BTreeMap::new(),
        });
        self.key = Some(key);
        self.save()
    }

    pub fn unlock(&mut self, master: &str) -> Result<(), VaultError> {
        let Some(f) = &self.file else {
            return Err(VaultError::NoVault);
        };
        let key = derive(master, &f.kdf)?;
        let check = open(&key, "check", &f.check)?;
        if check.as_slice() != CHECK {
            return Err(VaultError::WrongPassword);
        }
        self.key = Some(key);
        Ok(())
    }

    pub fn lock(&mut self) {
        if let Some(mut k) = self.key.take() {
            k.zeroize();
        }
    }

    pub fn get(&self, account: &str) -> Result<Option<String>, VaultError> {
        let (Some(f), Some(key)) = (&self.file, &self.key) else {
            return Err(VaultError::Locked);
        };
        let Some(s) = f.entries.get(account) else {
            return Ok(None);
        };
        let plain = open(key, account, s).map_err(|_| VaultError::Damaged(account.into()))?;
        String::from_utf8(plain.to_vec())
            .map(Some)
            .map_err(|_| VaultError::Damaged(account.into()))
    }

    pub fn set(&mut self, account: &str, password: &str) -> Result<(), VaultError> {
        let Some(key) = &self.key else {
            return Err(VaultError::Locked);
        };
        let sealed = seal(key, account, password.as_bytes())?;
        let Some(f) = &mut self.file else {
            return Err(VaultError::NoVault);
        };
        f.entries.insert(account.to_string(), sealed);
        self.save()
    }

    pub fn remove(&mut self, account: &str) -> Result<(), VaultError> {
        let Some(f) = &mut self.file else { return Ok(()) };
        if f.entries.remove(account).is_some() {
            self.save()?;
        }
        Ok(())
    }

    /// Re-encrypt everything under a new master password (needs the vault unlocked).
    pub fn change_master(&mut self, new_master: &str) -> Result<(), VaultError> {
        if new_master.chars().count() < 8 {
            return Err(VaultError::TooShort);
        }
        let Some(f) = &self.file else {
            return Err(VaultError::NoVault);
        };
        let mut plain = Vec::new();
        for k in f.entries.keys() {
            if let Some(p) = self.get(k)? {
                plain.push((k.clone(), Zeroizing::new(p)));
            }
        }
        let kdf = Kdf {
            alg: "argon2id".into(),
            m: M_COST,
            t: T_COST,
            p: P_COST,
            salt: hex(&random::<16>()?),
        };
        let key = derive(new_master, &kdf)?;
        let mut entries = BTreeMap::new();
        for (k, p) in &plain {
            entries.insert(k.clone(), seal(&key, k, p.as_bytes())?);
        }
        let check = seal(&key, "check", CHECK)?;
        self.file = Some(VaultFile {
            version: 1,
            kdf,
            check,
            entries,
        });
        self.lock();
        self.key = Some(key);
        self.save()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> Option<(tempfile::TempDir, PathBuf)> {
        let d = tempfile::tempdir().ok()?;
        let p = d.path().join("vault.json");
        Some((d, p))
    }

    #[test]
    fn passwords_survive_reload_and_need_the_master_password() {
        let Some((_d, path)) = tmp() else { return };
        let Ok(mut v) = Vault::load(&path) else { return };
        assert!(v.create("correct horse").is_ok());
        assert!(v.set("test@host:22", "s3cret").is_ok());
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(!text.contains("s3cret"), "never in plain text");

        let Ok(mut again) = Vault::load(&path) else { return };
        assert_eq!(again.get("test@host:22"), Err(VaultError::Locked));
        assert_eq!(again.unlock("wrong password"), Err(VaultError::WrongPassword));
        assert!(again.unlock("correct horse").is_ok());
        assert_eq!(again.get("test@host:22"), Ok(Some("s3cret".into())));
        again.lock();
        assert_eq!(again.get("test@host:22"), Err(VaultError::Locked));
    }

    #[test]
    fn swapped_or_tampered_entries_are_detected() {
        let Some((_d, path)) = tmp() else { return };
        let Ok(mut v) = Vault::load(&path) else { return };
        let _ = v.create("correct horse");
        let _ = v.set("a@x:22", "one");
        let _ = v.set("b@x:22", "two");
        // Move b's sealed value to a: the account is authenticated, so this must fail.
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let mut f: VaultFile = serde_json::from_str(&text).unwrap_or_else(|_| VaultFile {
            version: 0,
            kdf: Kdf {
                alg: String::new(),
                m: 0,
                t: 0,
                p: 0,
                salt: String::new(),
            },
            check: Sealed {
                nonce: String::new(),
                data: String::new(),
            },
            entries: BTreeMap::new(),
        });
        if let Some(b) = f.entries.get("b@x:22").cloned() {
            f.entries.insert("a@x:22".into(), b);
        }
        let _ = std::fs::write(&path, serde_json::to_string(&f).unwrap_or_default());
        let Ok(mut again) = Vault::load(&path) else { return };
        let _ = again.unlock("correct horse");
        assert!(matches!(again.get("a@x:22"), Err(VaultError::Damaged(_))));
        assert_eq!(again.get("b@x:22"), Ok(Some("two".into())));
    }

    #[test]
    fn changing_the_master_password_keeps_the_entries() {
        let Some((_d, path)) = tmp() else { return };
        let Ok(mut v) = Vault::load(&path) else { return };
        let _ = v.create("correct horse");
        let _ = v.set("a@x:22", "one");
        assert!(v.change_master("battery staple").is_ok());
        let Ok(mut again) = Vault::load(&path) else { return };
        assert_eq!(again.unlock("correct horse"), Err(VaultError::WrongPassword));
        assert!(again.unlock("battery staple").is_ok());
        assert_eq!(again.get("a@x:22"), Ok(Some("one".into())));
    }

    #[test]
    fn short_master_passwords_are_refused() {
        let Some((_d, path)) = tmp() else { return };
        let Ok(mut v) = Vault::load(&path) else { return };
        assert_eq!(v.create("short"), Err(VaultError::TooShort));
        assert!(!path.exists());
    }
}
