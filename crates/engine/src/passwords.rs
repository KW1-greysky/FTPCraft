//! Saving and looking up passwords: system keychain or FTPCraft's vault.

use super::*;

impl Session {
    /// Store a password where the settings say (system keychain or FTPCraft vault).
    /// Reports problems as events; never fails the calling command.
    pub(crate) fn save_password(&mut self, account: &str, password: &str) {
        if self.settings.password_store == "vault" {
            match self.vault.as_mut() {
                Some(v) if v.unlocked() => match v.set(account, password) {
                    Ok(()) => self.log(LogKind::Info, tr("Password saved in the FTPCraft vault").to_string()),
                    Err(e) => self.events.push(Event::Error { message: e.to_string() }),
                },
                Some(v) if v.exists() => {
                    // Save after the user unlocked the vault.
                    self.vault_queue.retain(|(a, _)| a != account);
                    self.vault_queue.push((account.to_string(), password.to_string()));
                    self.events.push(Event::VaultLocked {
                        command: None,
                        params: Json::Null,
                    });
                }
                _ => self.events.push(Event::Notice {
                    message: tr(
                        "Create the password vault in the settings first; the password is kept for this session only.",
                    )
                    .into(),
                }),
            }
            return;
        }
        if !self.use_keychain {
            return;
        }
        match store::keychain::set(account, password) {
            Ok(()) => self.log(LogKind::Info, tr("Password saved in the system keychain").to_string()),
            Err(e) => {
                let msg = trf(
                    "Keychain not available ({detail}); the password is kept for this session only.",
                    &[("detail", &e)],
                );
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
        Ok(if self.use_keychain {
            store::keychain::get(account)
        } else {
            None
        })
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
