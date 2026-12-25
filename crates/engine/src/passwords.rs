//! Saving and looking up passwords: system keychain or FTPCraft's vault.

use super::*;

/// Where [`Session::store_password`] put a password.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Stored {
    Vault,
    Keychain,
    /// The vault is locked; saved once the user unlocks it.
    WaitingForVault,
    /// Not saved (tests and the demo keep passwords for the session only).
    SessionOnly,
    /// Not saved: the message (translated) says why; kept for this session only.
    Failed(String),
}

impl Session {
    /// Store a password where the settings say, without telling the user (callers report).
    pub(crate) fn store_password(&mut self, account: &str, password: &str) -> Stored {
        if self.settings.password_store == "vault" {
            return match self.vault.as_mut() {
                Some(v) if v.unlocked() => match v.set(account, password) {
                    Ok(()) => Stored::Vault,
                    Err(e) => Stored::Failed(e.to_string()),
                },
                Some(v) if v.exists() => {
                    self.vault_queue.retain(|(a, _)| a != account);
                    self.vault_queue.push((account.to_string(), password.to_string()));
                    Stored::WaitingForVault
                }
                _ => Stored::Failed(
                    tr("Create the password vault in the settings first; the password is kept for this session only.")
                        .into(),
                ),
            };
        }
        if !self.use_keychain {
            return Stored::SessionOnly;
        }
        match store::keychain::set(account, password) {
            Ok(()) => Stored::Keychain,
            Err(e) => Stored::Failed(trf(
                "Keychain not available ({detail}); the password is kept for this session only.",
                &[("detail", &e)],
            )),
        }
    }

    /// Store a password where the settings say (system keychain or FTPCraft vault).
    /// Reports problems as events; never fails the calling command.
    pub(crate) fn save_password(&mut self, account: &str, password: &str) {
        match self.store_password(account, password) {
            Stored::Vault => self.log(LogKind::Info, tr("Password saved in the FTPCraft vault").to_string()),
            Stored::Keychain => self.log(LogKind::Info, tr("Password saved in the system keychain").to_string()),
            // Save after the user unlocked the vault.
            Stored::WaitingForVault => self.events.push(Event::VaultLocked {
                command: None,
                params: Json::Null,
            }),
            Stored::SessionOnly => {}
            Stored::Failed(msg) => {
                self.log(LogKind::Error, msg.clone());
                self.events.push(Event::Notice { message: msg });
            }
        }
    }

    /// Saved password for `account`. `Err(())` = the vault holds passwords but is locked.
    pub(crate) fn saved_password(&mut self, account: &str) -> std::result::Result<Option<String>, ()> {
        if self.settings.password_store == "vault" {
            return match &self.vault {
                Some(v) if v.unlocked() => Ok(v.get(account).ok().flatten()),
                Some(v) if v.exists() => Err(()),
                _ => Ok(None),
            };
        }
        if !self.use_keychain {
            return Ok(None);
        }
        Ok(store::keychain::get(account).unwrap_or_else(|detail| {
            // The password dialog follows; say why the saved one is not used.
            let message = trf(
                "Could not read the saved password from the keychain: {detail}",
                &[("detail", &detail)],
            );
            self.log(LogKind::Error, message.clone());
            self.events.push(Event::Notice { message });
            None
        }))
    }

    pub(crate) fn forget_password(&mut self, account: &str) {
        if let Some(v) = self.vault.as_mut() {
            let _ = v.remove(account);
        }
        if self.use_keychain {
            store::keychain::delete(account);
        }
    }

    /// After unlocking: save what was waiting.
    pub(crate) fn flush_vault_queue(&mut self) {
        let queue = std::mem::take(&mut self.vault_queue);
        for (a, p) in queue {
            self.save_password(&a, &p);
        }
    }
}
