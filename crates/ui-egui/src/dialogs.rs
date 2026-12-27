//! Modal dialogs. Every confirmed action runs an engine command; errors stay in the dialog.

use egui::{Align, Id, Key, Layout, Margin, RichText, TextEdit, Ui, vec2};
use ftpcraft_core::{AuthKind, Entry, Protocol};
use ftpcraft_engine::{InstallStatus, Session, UpdateStatus, ConflictChoice, Side};
use ftpcraft_i18n::{Lang, fmt_datetime, fmt_size, tr, trf};
use serde_json::json;

use crate::app::{App, BottomTab, Dialog};
use crate::icons::{self, Icon};
use crate::theme::{ThemeMode, Tokens};
use crate::widgets;

pub(crate) enum Outcome {
    Keep,
    Close,
}

fn auth_label(a: AuthKind) -> &'static str {
    match a {
        AuthKind::Password => tr("Password (keychain)"),
        AuthKind::KeyFile => tr("SSH key file"),
        AuthKind::Agent => tr("SSH agent"),
        AuthKind::AskEveryTime => tr("Ask every time"),
    }
}

impl App {
    pub fn dialogs(&mut self, ui: &mut Ui, t: &Tokens) {
        let Some(mut d) = self.dialog.take() else { return };
        let ctx = ui.ctx().clone();
        let modal = egui::Modal::new(Id::unique("dialog"))
            .backdrop_color(egui::Color32::from_black_alpha(if t.dark { 130 } else { 70 }))
            .frame(
                egui::Frame::popup(&ctx.global_style())
                    .fill(t.surface)
                    .corner_radius(12)
                    .inner_margin(Margin::same(22)),
            );
        let mut outcome = Outcome::Keep;
        let resp = modal.show(&ctx, |ui| {
            outcome = match &d {
                Dialog::HostKey { .. } => self.host_key(ui, t, &d),
                Dialog::Password { .. } => self.password(ui, t, &mut d),
                Dialog::VaultUnlock { .. } => self.vault_unlock(ui, t, &mut d),
                Dialog::VaultSetup { .. } => self.vault_setup(ui, t, &mut d),
                Dialog::SiteEditor(_) => self.site_editor(ui, t, &mut d),
                Dialog::DeleteSite { .. } => self.delete_site(ui, t, &d),
                Dialog::Conflict { .. } => self.conflict(ui, t, &mut d),
                Dialog::Delete { .. } => self.delete(ui, t, &d),
                Dialog::Rename { .. } | Dialog::NewFolder { .. } | Dialog::NewFile { .. } => {
                    self.name_prompt(ui, t, &mut d)
                }
                Dialog::Permissions { .. } => self.permissions(ui, t, &mut d),
                Dialog::Settings => self.settings_dialog(ui, t),
                Dialog::About => about(ui, t),
                Dialog::Updates => self.updates_dialog(ui, t),
                Dialog::UpdateConsent => self.update_consent(ui, t),
                Dialog::Update => self.update_found(ui, t),
                Dialog::UpdateFailed => update_failed(ui, t),
                Dialog::EditConflict { .. } => self.edit_conflict(ui, t, &d),
                Dialog::EditStop { .. } => self.edit_stop(ui, t, &d),
                Dialog::QuitUnsaved { .. } => self.quit_unsaved(ui, t, &d),
                Dialog::SyncSetup { .. } => self.sync_setup(ui, t, &mut d),
                Dialog::SyncPreview { .. } => self.sync_preview(ui, t, &mut d),
                Dialog::Import(_) => self.import(ui, t, &mut d),
                Dialog::Pairs { .. } => self.pairs_dialog(ui, t, &mut d),
                Dialog::PairEditor(_) => self.pair_editor(ui, t, &mut d),
            };
        });
        if resp.should_close() {
            outcome = Outcome::Close;
        }
        // A closed dialog must not keep keyboard focus (its text field is gone).
        if matches!(outcome, Outcome::Close) {
            ui.ctx().memory_mut(|m| {
                if let Some(id) = m.focused() {
                    m.surrender_focus(id);
                }
            });
        }
        // A command run from the dialog may have opened a follow-up dialog; that one wins.
        if matches!(outcome, Outcome::Keep) && self.dialog.is_none() {
            self.dialog = Some(d);
        }
    }

    fn host_key(&mut self, ui: &mut Ui, t: &Tokens, d: &Dialog) -> Outcome {
        let Dialog::HostKey {
            retry,
            host,
            port,
            key_type,
            fingerprint,
        } = d
        else {
            return Outcome::Close;
        };
        ui.set_width(W_MEDIUM);
        let cert = key_type.starts_with("x509");
        header(
            ui,
            t,
            if cert {
                tr("Unknown certificate")
            } else {
                tr("Unknown server key")
            },
        );
        let text = if cert {
            "The FTPS server {host}:{port} uses a certificate that no public authority vouches for (for example self-signed):"
        } else {
            "This is your first connection to {host}:{port}. The server identifies itself with this key:"
        };
        ui.label(trf(text, &[("host", host), ("port", &port.to_string())]));
        ui.add_space(8.0);
        egui::Frame::new()
            .fill(t.surface_alt)
            .corner_radius(t.r_small())
            .inner_margin(Margin::same(12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                egui::Grid::new("hk")
                    .num_columns(2)
                    .spacing(vec2(14.0, 6.0))
                    .show(ui, |ui| {
                        ui.label(widgets::muted(t, tr("Type")));
                        ui.label(key_type);
                        ui.end_row();
                        ui.label(widgets::muted(t, tr("Fingerprint")));
                        ui.label(RichText::new(fingerprint).monospace());
                        ui.end_row();
                    });
            });
        ui.add_space(8.0);
        ui.label(widgets::muted(
            t,
            tr("Compare the fingerprint with what your hosting provider shows. If it differs, do not connect."),
        ));
        let mut out = Outcome::Keep;
        let mut trust = None;
        footer(ui, |ui| {
            if widgets::primary(ui, t, tr("Trust and remember")).clicked() {
                trust = Some("remember");
            }
            if widgets::secondary(ui, t, tr("Only this time")).clicked() {
                trust = Some("once");
            }
            if widgets::secondary(ui, t, tr("Cancel")).clicked() {
                out = Outcome::Close;
            }
        });
        if let Some(trust) = trust {
            let (id, params) = retry;
            let mut params = params.clone();
            if let Some(obj) = params.as_object_mut() {
                obj.insert("trust".into(), json!(trust));
                obj.insert("fingerprint".into(), json!(fingerprint));
            }
            self.exec(id, params);
            out = Outcome::Close;
        }
        out
    }

    fn password(&mut self, ui: &mut Ui, t: &Tokens, d: &mut Dialog) -> Outcome {
        let Dialog::Password {
            retry,
            host,
            user,
            failed,
            passphrase,
            input,
            save,
        } = d
        else {
            return Outcome::Close;
        };
        ui.set_width(W_SMALL);
        let title = if *passphrase {
            tr("Key passphrase")
        } else {
            tr("Password")
        };
        header(ui, t, title);
        ui.label(trf("{user} on {host}", &[("user", user), ("host", host)]));
        if *failed {
            let msg = if *passphrase {
                tr("Wrong passphrase. Please try again.")
            } else {
                tr("Login failed. Please check user and password.")
            };
            ui.label(RichText::new(msg).color(t.danger).size(12.5));
        }
        ui.add_space(6.0);
        let r = ui.add(TextEdit::singleline(input).password(true).desired_width(f32::INFINITY));
        if !ui.memory(|m| m.had_focus_last_frame(r.id)) {
            r.request_focus();
        }
        if !*passphrase {
            ui.checkbox(save, self.save_label());
        }
        let mut out = Outcome::Keep;
        let mut go = false;
        footer(ui, |ui| {
            if widgets::primary(ui, t, tr("Connect")).clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
                go = true;
            }
            if widgets::secondary(ui, t, tr("Cancel")).clicked() {
                out = Outcome::Close;
            }
        });
        if go {
            let (id, params) = retry;
            let mut params = params.clone();
            if let Some(obj) = params.as_object_mut() {
                obj.insert("password".into(), json!(input.as_str()));
                obj.insert("savePassword".into(), json!(*save));
            }
            input.clear();
            let id = id.clone();
            self.exec(&id, params);
            out = Outcome::Close;
        }
        out
    }

    /// "Save in …" checkbox text for the chosen password store.
    fn save_label(&self) -> &'static str {
        if self.s.settings.password_store == "vault" {
            tr("Save in the FTPCraft vault")
        } else {
            tr("Save in the system keychain")
        }
    }

    fn vault_unlock(&mut self, ui: &mut Ui, t: &Tokens, d: &mut Dialog) -> Outcome {
        let Dialog::VaultUnlock { retry, input, error } = d else {
            return Outcome::Close;
        };
        ui.set_width(W_SMALL);
        header(ui, t, tr("Unlock password vault"));
        ui.label(widgets::muted(
            t,
            tr("Enter your master password to use the saved passwords."),
        ));
        ui.add_space(6.0);
        let r = ui.add(TextEdit::singleline(input).password(true).desired_width(f32::INFINITY));
        if !ui.memory(|m| m.had_focus_last_frame(r.id)) {
            r.request_focus();
        }
        if let Some(e) = error.as_ref() {
            ui.label(RichText::new(e.as_str()).color(t.danger).size(12.5));
        }
        let mut out = Outcome::Keep;
        let mut go = false;
        footer(ui, |ui| {
            if widgets::primary(ui, t, tr("Unlock")).clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
                go = true;
            }
            if widgets::secondary(ui, t, tr("Cancel")).clicked() {
                out = Outcome::Close;
            }
        });
        if go {
            match self.s.execute("vault.unlock", &json!({"password": input.as_str()})) {
                Ok(_) => {
                    input.clear();
                    out = Outcome::Close;
                    if let Some((id, params)) = retry.take() {
                        self.exec(&id, params);
                    }
                }
                Err(e) => {
                    input.clear();
                    *error = Some(e.0);
                }
            }
        }
        out
    }

    fn vault_setup(&mut self, ui: &mut Ui, t: &Tokens, d: &mut Dialog) -> Outcome {
        let Dialog::VaultSetup {
            change,
            input,
            repeat,
            error,
        } = d
        else {
            return Outcome::Close;
        };
        ui.set_width(W_MEDIUM);
        let title = if *change {
            tr("Change master password")
        } else {
            tr("Create password vault")
        };
        header(ui, t, title);
        ui.label(tr(
            "Passwords are encrypted with a key derived from your master password (Argon2id, XChaCha20-Poly1305).",
        ));
        ui.add_space(4.0);
        notice(
            ui,
            t,
            Icon::Warning,
            t.warning,
            tr("There is no way to recover a forgotten master password. Saved passwords would be lost."),
        );
        ui.add_space(8.0);
        egui::Grid::new("vault")
            .num_columns(2)
            .spacing(vec2(14.0, 10.0))
            .show(ui, |ui| {
                ui.label(tr("Master password"));
                ui.add(TextEdit::singleline(input).password(true).desired_width(240.0));
                ui.end_row();
                ui.label(tr("Repeat"));
                ui.add(TextEdit::singleline(repeat).password(true).desired_width(240.0));
                ui.end_row();
            });
        let short = input.chars().count() < 8;
        let differ = input != repeat;
        if !input.is_empty() && short {
            ui.label(RichText::new(tr("At least 8 characters.")).color(t.danger).size(12.0));
        } else if !repeat.is_empty() && differ {
            ui.label(
                RichText::new(tr("The passwords do not match."))
                    .color(t.danger)
                    .size(12.0),
            );
        }
        if let Some(e) = error.as_ref() {
            ui.label(RichText::new(e.as_str()).color(t.danger).size(12.5));
        }
        let ok = !short && !differ;
        let mut out = Outcome::Keep;
        let mut go = false;
        footer(ui, |ui| {
            let label = if *change { tr("Change") } else { tr("Create") };
            if ui
                .add_enabled_ui(ok, |ui| widgets::primary(ui, t, label))
                .inner
                .clicked()
            {
                go = true;
            }
            if widgets::secondary(ui, t, tr("Cancel")).clicked() {
                out = Outcome::Close;
            }
        });
        if go {
            let cmd = if *change {
                "vault.changePassword"
            } else {
                "vault.create"
            };
            let r = self.s.execute(cmd, &json!({"password": input.as_str()}));
            input.clear();
            repeat.clear();
            match r {
                Ok(_) => {
                    self.notify(if *change {
                        tr("Master password changed")
                    } else {
                        tr("Password vault created")
                    });
                    out = Outcome::Close;
                }
                Err(e) => *error = Some(e.0),
            }
        }
        out
    }

    fn site_editor(&mut self, ui: &mut Ui, t: &Tokens, d: &mut Dialog) -> Outcome {
        let save_label = self.save_label();
        let Dialog::SiteEditor(draft) = d else {
            return Outcome::Close;
        };
        ui.set_width(W_LARGE);
        header(
            ui,
            t,
            if draft.is_new {
                tr("New server")
            } else {
                tr("Edit server")
            },
        );
        let mut groups: Vec<String> = self
            .s
            .sites
            .iter()
            .map(|s| s.group.clone())
            .filter(|g| !g.is_empty())
            .collect();
        groups.sort();
        groups.dedup();
        let s = &mut draft.site;
        egui::Grid::new("site")
            .num_columns(2)
            .spacing(vec2(14.0, 10.0))
            .min_col_width(120.0)
            .show(ui, |ui| {
                ui.label(tr("Name"));
                ui.add(TextEdit::singleline(&mut s.name).desired_width(f32::INFINITY));
                ui.end_row();
                ui.label(tr("Group"));
                ui.horizontal(|ui| {
                    ui.add(TextEdit::singleline(&mut s.group).desired_width(200.0));
                    if !groups.is_empty() {
                        egui::ComboBox::from_id_salt("grp")
                            .selected_text("")
                            .width(24.0)
                            .show_ui(ui, |ui| {
                                for g in &groups {
                                    ui.selectable_value(&mut s.group, g.clone(), g);
                                }
                            });
                    }
                });
                ui.end_row();
                ui.label(tr("Protocol"));
                let before = s.protocol;
                widgets::segmented(
                    ui,
                    t,
                    &mut s.protocol,
                    &[
                        (Protocol::Sftp, "SFTP"),
                        (Protocol::Ftps, "FTPS"),
                        (Protocol::Ftp, "FTP"),
                    ],
                );
                if before != s.protocol && s.port == before.default_port() {
                    s.port = s.protocol.default_port();
                }
                if s.protocol != Protocol::Sftp && matches!(s.auth, AuthKind::KeyFile | AuthKind::Agent) {
                    s.auth = AuthKind::Password;
                }
                ui.end_row();
                ui.label(tr("Host"));
                ui.horizontal(|ui| {
                    ui.add(
                        TextEdit::singleline(&mut s.host)
                            .hint_text("server.example.com")
                            .desired_width(280.0),
                    );
                    ui.label(widgets::muted(t, tr("Port")));
                    let mut port = s.port.to_string();
                    if ui.add(TextEdit::singleline(&mut port).desired_width(52.0)).changed() {
                        s.port = port.parse().unwrap_or(s.port);
                    }
                });
                ui.end_row();
                ui.label(tr("User"));
                ui.add(TextEdit::singleline(&mut s.user).desired_width(f32::INFINITY));
                ui.end_row();
                ui.label(tr("Login"));
                egui::ComboBox::from_id_salt("auth")
                    .selected_text(auth_label(s.auth))
                    .width(260.0)
                    .show_ui(ui, |ui| {
                        for a in AuthKind::ALL {
                            if matches!(a, AuthKind::KeyFile | AuthKind::Agent) && s.protocol != Protocol::Sftp {
                                continue;
                            }
                            ui.selectable_value(&mut s.auth, a, auth_label(a));
                        }
                    });
                ui.end_row();
                match s.auth {
                    AuthKind::Password => {
                        ui.label(tr("Password"));
                        ui.vertical(|ui| {
                            ui.add(
                                TextEdit::singleline(&mut draft.password)
                                    .password(true)
                                    .desired_width(f32::INFINITY),
                            );
                            ui.checkbox(&mut draft.save_password, save_label);
                            if !draft.is_new && draft.password.is_empty() {
                                ui.label(widgets::muted(t, tr("Leave empty to keep the saved password.")).size(11.5));
                            }
                        });
                        ui.end_row();
                    }
                    AuthKind::KeyFile => {
                        ui.label(tr("Key file"));
                        ui.vertical(|ui| {
                            ui.add(
                                TextEdit::singleline(&mut s.key_file)
                                    .hint_text("~/.ssh/id_ed25519")
                                    .desired_width(f32::INFINITY),
                            );
                            ui.label(widgets::muted(t, tr("OpenSSH or PuTTY (.ppk) private key")).size(11.5));
                        });
                        ui.end_row();
                    }
                    AuthKind::Agent | AuthKind::AskEveryTime => {}
                }
            });
        if s.protocol == Protocol::Ftps {
            ui.add_space(4.0);
            ui.label(widgets::muted(t, tr("Port 21: TLS after connecting (explicit, recommended). Port 990: TLS from the start (implicit).")).size(11.5));
        }
        if s.protocol == Protocol::Ftp {
            ui.add_space(8.0);
            notice(
                ui,
                t,
                Icon::Unlock,
                t.warning,
                tr("FTP sends password and files unencrypted. Use FTPS or SFTP if you can."),
            );
        }
        ui.add_space(8.0);
        let id = ui.make_persistent_id("adv");
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false)
            .show_header(ui, |ui| ui.label(RichText::new(tr("Advanced")).strong()))
            .body(|ui| {
                egui::Grid::new("adv_grid")
                    .num_columns(2)
                    .spacing(vec2(14.0, 10.0))
                    .min_col_width(120.0)
                    .show(ui, |ui| {
                        ui.label(tr("Server folder"));
                        ui.add(
                            TextEdit::singleline(&mut s.remote_dir)
                                .hint_text(tr("empty = home folder"))
                                .desired_width(300.0),
                        );
                        ui.end_row();
                        ui.label(tr("Local folder"));
                        ui.add(TextEdit::singleline(&mut s.local_dir).desired_width(300.0));
                        ui.end_row();
                    });
            });
        if let Some(e) = &draft.error {
            ui.add_space(8.0);
            ui.label(RichText::new(e).color(t.danger).size(12.5));
        }
        let mut out = Outcome::Keep;
        let mut action = None;
        footer(ui, |ui| {
            if widgets::primary(ui, t, tr("Save and connect")).clicked() {
                action = Some(true);
            }
            if widgets::secondary(ui, t, tr("Save")).clicked() {
                action = Some(false);
            }
            if widgets::secondary(ui, t, tr("Cancel")).clicked() {
                out = Outcome::Close;
            }
        });
        if let Some(connect) = action {
            let site = serde_json::to_value(&draft.site).unwrap_or_default();
            let params = json!({ "site": site, "password": draft.password, "savePassword": draft.save_password });
            let r = self.s.execute("site.save", &params);
            self.handle_events();
            match r {
                Ok(v) => {
                    out = Outcome::Close;
                    self.notify(tr("Server saved"));
                    if connect && let Some(id) = v["id"].as_u64() {
                        let mut params = json!({"id": id});
                        if !draft.password.is_empty()
                            && let Some(o) = params.as_object_mut()
                        {
                            o.insert("password".into(), json!(draft.password));
                        }
                        self.exec("site.connect", params);
                    }
                }
                Err(e) => draft.error = Some(e.0),
            }
        }
        out
    }

    fn delete_site(&mut self, ui: &mut Ui, t: &Tokens, d: &Dialog) -> Outcome {
        let Dialog::DeleteSite { id, name } = d else {
            return Outcome::Close;
        };
        ui.set_width(W_SMALL);
        header(
            ui,
            t,
            &trf("Delete server “{name}”?", &[("name", name)]),
        );
        ui.label(widgets::muted(
            t,
            tr("Only the saved entry is removed. Files on the server stay untouched."),
        ));
        let mut out = Outcome::Keep;
        footer(ui, |ui| {
            if widgets::danger(ui, t, tr("Delete")).clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
                self.exec("site.delete", json!({"id": id}));
                out = Outcome::Close;
            }
            if widgets::secondary(ui, t, tr("Cancel")).clicked() {
                out = Outcome::Close;
            }
        });
        out
    }

    fn conflict(&mut self, ui: &mut Ui, t: &Tokens, d: &mut Dialog) -> Outcome {
        let Dialog::Conflict {
            side,
            pending,
            place,
            choice,
            apply_all,
        } = d
        else {
            return Outcome::Close;
        };
        let Some(name) = pending.first().cloned() else {
            return Outcome::Close;
        };
        let side = *side;
        ui.set_width(W_MEDIUM);
        header(ui, t, tr("File already exists"));
        let target_dir = match place {
            Some(p) => p.to.clone(),
            None => self.s.pane(side.other()).path.to_string(),
        };
        ui.label(trf(
            "“{name}” already exists in {folder}.",
            &[("name", &name), ("folder", &target_dir)],
        ));
        ui.add_space(10.0);
        let src = self.s.pane(side).listing.iter().find(|e| e.name == name).cloned();
        let there = match place {
            Some(p) => &p.existing,
            None => &self.s.pane(side.other()).listing,
        };
        let dst = there.iter().find(|e| e.name == name).cloned();
        let src_newer = match (&src, &dst) {
            (Some(a), Some(b)) => a.modified > b.modified,
            _ => false,
        };
        let (src_title, dst_title) = if side == Side::Local {
            (tr("Local (source)"), tr("Server (target)"))
        } else {
            (tr("Server (source)"), tr("Local (target)"))
        };
        ui.columns(2, |cols| {
            if let Some(e) = &src {
                file_card(&mut cols[0], t, src_title, e, src_newer);
            }
            if let Some(e) = &dst {
                file_card(&mut cols[1], t, dst_title, e, !src_newer);
            }
        });
        ui.add_space(12.0);
        for c in ConflictChoice::ALL {
            ui.radio_value(choice, c, c.label());
        }
        ui.add_space(6.0);
        if pending.len() > 1 {
            ui.checkbox(
                apply_all,
                trf(
                    "Apply to the other {count} conflicts",
                    &[("count", &(pending.len() - 1).to_string())],
                ),
            );
        }
        let mut out = Outcome::Keep;
        let mut go = false;
        footer(ui, |ui| {
            if widgets::primary(ui, t, tr("Continue")).clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
                go = true;
            }
            if widgets::secondary(ui, t, tr("Cancel all")).clicked() {
                out = Outcome::Close;
            }
        });
        if go {
            let take = if *apply_all { pending.len() } else { 1 };
            let names: Vec<String> = pending.drain(..take).collect();
            let mut params = json!({"side": side, "names": names, "choice": *choice});
            if let Some(p) = place {
                params["source"] = json!(p.source);
                params["to"] = json!(p.to);
            }
            self.exec("transfer.resolve", params);
            if pending.is_empty() {
                out = Outcome::Close;
            }
        }
        out
    }

    /// An edited file changed on the server: overwrite, take the server version, or decide later.
    fn edit_conflict(&mut self, ui: &mut Ui, t: &Tokens, d: &Dialog) -> Outcome {
        let Dialog::EditConflict {
            id,
            name,
            server,
            deleted,
        } = d
        else {
            return Outcome::Close;
        };
        ui.set_width(W_MEDIUM);
        let title = if *deleted {
            trf("“{name}” was deleted on the server", &[("name", name)])
        } else {
            trf("“{name}” was changed on the server", &[("name", name)])
        };
        header(ui, t, &title);
        let text = if *deleted {
            trf(
                "Since you opened it, someone deleted it on {server}. Your changes were not uploaded.",
                &[("server", server)],
            )
        } else {
            trf(
                "Since you opened it, someone else changed it on {server}. Your changes were not uploaded, so nothing was lost.",
                &[("server", server)],
            )
        };
        ui.label(text);
        ui.add_space(8.0);
        ui.label(widgets::muted(
            t,
            tr("Overwrite: your version replaces the one on the server. Load server version: your editor gets the server's file; your version is kept as a copy."),
        ));
        let mut out = Outcome::Keep;
        footer(ui, |ui| {
            if widgets::danger(ui, t, tr("Overwrite")).clicked() {
                self.exec("edit.resolve", json!({"id": id, "choice": "overwrite"}));
                out = Outcome::Close;
            }
            if !*deleted && widgets::secondary(ui, t, tr("Load server version")).clicked() {
                self.exec("edit.resolve", json!({"id": id, "choice": "reload"}));
                out = Outcome::Close;
            }
            if widgets::secondary(ui, t, tr("Decide later")).clicked() {
                out = Outcome::Close;
            }
        });
        out
    }

    /// Direction and options for syncing; "Compare" starts the comparison job.
    fn sync_setup(&mut self, ui: &mut Ui, t: &Tokens, d: &mut Dialog) -> Outcome {
        let Dialog::SyncSetup {
            upload,
            sizes_only,
            delete,
        } = d
        else {
            return Outcome::Close;
        };
        ui.set_width(W_MEDIUM);
        header(ui, t, tr("Synchronize folders"));
        let local = self.s.tab.local.path.to_string();
        let remote = self.s.tab.remote.path.to_string();
        egui::Grid::new("sync-folders")
            .num_columns(2)
            .spacing(vec2(12.0, 6.0))
            .show(ui, |ui| {
                ui.label(widgets::muted(t, tr("Local")));
                ui.label(&local);
                ui.end_row();
                ui.label(widgets::muted(t, tr("Server")));
                ui.label(&remote);
                ui.end_row();
            });
        ui.add_space(10.0);
        widgets::segmented(
            ui,
            t,
            upload,
            &[(true, tr("Local » Server")), (false, tr("Server » Local"))],
        );
        ui.label(widgets::muted(
            t,
            tr("The source wins: the target is made like it. Nothing happens before you have seen the preview."),
        ));
        ui.add_space(10.0);
        ui.label(tr("Compare by"));
        ui.radio_value(sizes_only, false, tr("Size and modification time"));
        ui.radio_value(sizes_only, true, tr("Size only (for servers with unreliable times)"));
        ui.add_space(8.0);
        ui.checkbox(delete, tr("Delete on the target what is not in the source"));
        if *delete {
            notice(
                ui,
                t,
                Icon::Warning,
                t.warning,
                tr("Deletions are shown in the preview and need a second confirmation."),
            );
        }
        ui.add_space(6.0);
        let ex = self.s.settings.sync_exclude.join(", ");
        ui.label(widgets::muted(
            t,
            trf(
                "Skipped: {names} (change in the settings)",
                &[("names", if ex.is_empty() { "—" } else { &ex })],
            ),
        ));
        let mut out = Outcome::Keep;
        footer(ui, |ui| {
            if widgets::primary(ui, t, tr("Compare")).clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
                let direction = if *upload { "upload" } else { "download" };
                let mode = if *sizes_only { "size" } else { "time" };
                if self
                    .exec(
                        "sync.plan",
                        json!({"direction": direction, "mode": mode, "delete": *delete}),
                    )
                    .is_some()
                {
                    out = Outcome::Close;
                }
            }
            if widgets::secondary(ui, t, tr("Cancel")).clicked() {
                out = Outcome::Close;
            }
        });
        out
    }

    /// The plan: every action with a box; deletions need a second step.
    fn sync_preview(&mut self, ui: &mut Ui, t: &Tokens, d: &mut Dialog) -> Outcome {
        use ftpcraft_engine::sync::{Action, Reason};
        let Dialog::SyncPreview {
            id,
            chosen,
            confirm_delete,
        } = d
        else {
            return Outcome::Close;
        };
        let Some(plan) = self.s.sync_plan(*id).cloned() else {
            return Outcome::Close;
        };
        let items = &plan.body.items;
        ui.set_width(760.0);
        let upload = plan.direction == ftpcraft_engine::Direction::Upload;
        let (from, to) = if upload {
            (plan.local_root.to_string(), plan.remote_root.to_string())
        } else {
            (plan.remote_root.to_string(), plan.local_root.to_string())
        };
        let pair = plan.pair.as_ref().map(|p| p.name.clone());
        match &pair {
            Some(name) => header(ui, t, &trf("Publish “{name}”", &[("name", name)])),
            None => header(ui, t, tr("Sync preview")),
        }
        ui.label(widgets::muted(t, format!("{from}  »  {to}")));
        ui.add_space(8.0);
        if plan.body.incomplete {
            notice(
                ui,
                t,
                Icon::Warning,
                t.warning,
                tr(
                    "The comparison stopped at a limit (folder depth or number of entries). Some files were not looked at, so nothing can be deleted.",
                ),
            );
            ui.add_space(6.0);
        }
        if plan.body.sizes_only {
            ui.label(widgets::muted(t, tr("Compared by size only.")));
        }
        if !plan.body.kind_conflicts.is_empty() {
            ui.label(widgets::muted(
                t,
                trf(
                    "{count} names are a folder on one side and a file on the other; they are left alone.",
                    &[("count", &plan.body.kind_conflicts.len().to_string())],
                ),
            ));
        }
        if !plan.body.bad_names.is_empty() {
            ui.label(widgets::muted(
                t,
                trf(
                    "{count} server names are not allowed on this computer and are skipped.",
                    &[("count", &plan.body.bad_names.len().to_string())],
                ),
            ));
        }
        if items.is_empty() {
            ui.add_space(8.0);
            notice(
                ui,
                t,
                Icon::Check,
                t.success,
                tr("Nothing to do: the target is up to date."),
            );
            let mut out = Outcome::Keep;
            footer(ui, |ui| {
                if widgets::primary(ui, t, tr("Close")).clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
                    out = Outcome::Close;
                }
            });
            return out;
        }
        chosen.resize(items.len(), false);
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if widgets::secondary(ui, t, tr("Select all")).clicked() {
                for (c, i) in chosen.iter_mut().zip(items) {
                    // Deletions only when they could run.
                    *c = i.action == Action::Copy || !plan.body.incomplete;
                }
            }
            if widgets::secondary(ui, t, tr("Select none")).clicked() {
                chosen.iter_mut().for_each(|c| *c = false);
            }
        });
        ui.add_space(4.0);
        let row_h = 26.0;
        egui::Frame::new()
            .fill(t.surface_alt)
            .corner_radius(t.r_small())
            .inner_margin(Margin::same(6))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                egui::ScrollArea::vertical()
                    .max_height(340.0)
                    .auto_shrink([false, true])
                    .show_rows(ui, row_h, items.len(), |ui, range| {
                        for i in range {
                            let (Some(item), Some(c)) = (items.get(i), chosen.get_mut(i)) else {
                                continue;
                            };
                            ui.horizontal(|ui| {
                                ui.set_height(row_h);
                                // No visible text; screen readers get the path.
                                let on = *c;
                                ui.checkbox(c, "").widget_info(|| {
                                    egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, &item.path)
                                });
                                let (icon, color) = match (item.action, item.reason) {
                                    (Action::Delete, _) => (Icon::Trash, t.danger),
                                    (_, Reason::TargetNewer) => (Icon::Warning, t.warning),
                                    _ if upload => (Icon::Upload, t.accent),
                                    _ => (Icon::Download, t.accent),
                                };
                                icons::show(ui, icon, 14.0, color);
                                let name = if item.is_dir {
                                    format!("{}/", item.path)
                                } else {
                                    item.path.clone()
                                };
                                ui.label(name);
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if item.action == Action::Copy && !item.is_dir {
                                        ui.label(widgets::muted(t, fmt_size(item.size)));
                                    }
                                    let what = match item.action {
                                        Action::Delete => tr("delete"),
                                        Action::Copy if item.is_dir => tr("copy folder"),
                                        Action::Copy => item.reason.label(),
                                    };
                                    ui.label(widgets::muted(t, what));
                                });
                            });
                        }
                    });
            });
        let n_copy = items
            .iter()
            .zip(chosen.iter())
            .filter(|(i, c)| **c && i.action == Action::Copy)
            .count();
        let n_del = items
            .iter()
            .zip(chosen.iter())
            .filter(|(i, c)| **c && i.action == Action::Delete)
            .count();
        let bytes: u64 = items
            .iter()
            .zip(chosen.iter())
            .filter(|(i, c)| **c && i.action == Action::Copy)
            .map(|(i, _)| i.size)
            .sum();
        ui.add_space(6.0);
        ui.label(trf(
            "Chosen: {copies} to copy ({size}), {deletes} to delete",
            &[
                ("copies", &n_copy.to_string()),
                ("size", &fmt_size(bytes)),
                ("deletes", &n_del.to_string()),
            ],
        ));
        if n_del == 0 {
            *confirm_delete = false;
        }
        if *confirm_delete {
            ui.add_space(6.0);
            let place = if upload { tr("on the server") } else { tr("locally") };
            notice(
                ui,
                t,
                Icon::Trash,
                t.danger,
                &trf(
                    "{count} items will be deleted {place}. This cannot be undone.",
                    &[("count", &n_del.to_string()), ("place", place)],
                ),
            );
        }
        let mut out = Outcome::Keep;
        let mut run = false;
        footer(ui, |ui| {
            let total = n_copy + n_del;
            if *confirm_delete {
                if widgets::danger(ui, t, &trf("Delete {count} and run", &[("count", &n_del.to_string())])).clicked() {
                    run = true;
                }
            } else if ui
                .add_enabled_ui(total > 0, |ui| {
                    let count = total.to_string();
                    let label = if pair.is_some() {
                        trf("Publish ({count})", &[("count", &count)])
                    } else {
                        trf("Run ({count})", &[("count", &count)])
                    };
                    widgets::primary(ui, t, &label)
                })
                .inner
                .clicked()
            {
                if n_del > 0 {
                    *confirm_delete = true;
                } else {
                    run = true;
                }
            }
            if widgets::secondary(ui, t, tr("Discard")).clicked() {
                out = Outcome::Close;
            }
        });
        if run {
            let picked: Vec<usize> = chosen.iter().enumerate().filter(|(_, c)| **c).map(|(i, _)| i).collect();
            if self
                .exec(
                    "sync.run",
                    json!({"id": plan.id, "items": picked, "allowDelete": n_del > 0}),
                )
                .is_some()
            {
                out = Outcome::Close;
            }
        }
        out
    }

    /// Import servers from FileZilla: choose the file, tick servers, passwords yes/no.
    fn import(&mut self, ui: &mut Ui, t: &Tokens, d: &mut Dialog) -> Outcome {
        let Dialog::Import(draft) = d else {
            return Outcome::Close;
        };
        ui.set_width(720.0);
        header(ui, t, tr("Import servers from FileZilla"));
        ui.label(widgets::muted(
            t,
            tr("FileZilla keeps its servers in sitemanager.xml; an exported file works too."),
        ));
        ui.add_space(8.0);
        let mut load = false;
        ui.horizontal(|ui| {
            let r = ui.add(
                TextEdit::singleline(&mut draft.path)
                    .hint_text(tr("Path to sitemanager.xml"))
                    .desired_width(560.0),
            );
            if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                load = true;
            }
            if widgets::secondary(ui, t, tr("Load")).clicked() {
                load = true;
            }
        });
        if draft.found.len() > 1 {
            // Several Windows users under WSL, or Linux and Windows FileZilla.
            ui.horizontal_wrapped(|ui| {
                ui.label(widgets::muted(t, tr("Found:")).size(12.0));
                for f in draft.found.clone() {
                    if ui.link(RichText::new(&f).size(12.0)).clicked() {
                        draft.path = f;
                        load = true;
                    }
                }
            });
        } else if draft.found.is_empty() && draft.rows.is_none() && draft.error.is_none() {
            ui.label(
                widgets::muted(
                    t,
                    tr("No FileZilla server list found on this computer; enter the path."),
                )
                .size(12.0),
            );
        }
        if load {
            draft.load(&mut self.s);
        }
        if let Some(e) = &draft.error {
            ui.add_space(6.0);
            notice(ui, t, Icon::Warning, t.danger, e);
        }
        let mut out = Outcome::Keep;
        let Some(rows) = draft.rows.clone() else {
            footer(ui, |ui| {
                if widgets::secondary(ui, t, tr("Cancel")).clicked() {
                    out = Outcome::Close;
                }
            });
            return out;
        };
        draft.chosen.resize(rows.len(), false);
        ui.add_space(8.0);
        if rows.is_empty() {
            notice(ui, t, Icon::Warning, t.warning, tr("The file contains no servers."));
        } else {
            ui.horizontal(|ui| {
                if widgets::secondary(ui, t, tr("Select all")).clicked() {
                    for (c, r) in draft.chosen.iter_mut().zip(&rows) {
                        *c = r["supported"] == true;
                    }
                }
                if widgets::secondary(ui, t, tr("Select none")).clicked() {
                    draft.chosen.iter_mut().for_each(|c| *c = false);
                }
            });
            ui.add_space(4.0);
            let row_h = 40.0;
            egui::Frame::new()
                .fill(t.surface_alt)
                .corner_radius(t.r_small())
                .inner_margin(Margin::same(6))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    egui::ScrollArea::vertical()
                        .max_height(330.0)
                        .auto_shrink([false, true])
                        .show_rows(ui, row_h, rows.len(), |ui, range| {
                            for i in range {
                                let (Some(r), Some(c)) = (rows.get(i), draft.chosen.get_mut(i)) else {
                                    continue;
                                };
                                import_row(ui, t, r, c, row_h);
                            }
                        });
                });
        }
        let n = rows
            .iter()
            .zip(&draft.chosen)
            .filter(|(r, c)| **c && r["supported"] == true)
            .count();
        let with_pw = rows
            .iter()
            .zip(&draft.chosen)
            .filter(|(r, c)| **c && r["password"] == "available")
            .count();
        if with_pw > 0 {
            ui.add_space(8.0);
            let place = if self.s.settings.password_store == "vault" {
                tr("FTPCraft vault")
            } else {
                tr("System keychain")
            };
            ui.checkbox(
                &mut draft.passwords,
                trf(
                    "Also import saved passwords ({count}) into: {place}",
                    &[("count", &with_pw.to_string()), ("place", place)],
                ),
            );
        }
        let mut import = false;
        footer(ui, |ui| {
            if ui
                .add_enabled_ui(n > 0, |ui| {
                    widgets::primary(ui, t, &trf("Import ({count})", &[("count", &n.to_string())]))
                })
                .inner
                .clicked()
            {
                import = true;
            }
            if widgets::secondary(ui, t, tr("Cancel")).clicked() {
                out = Outcome::Close;
            }
        });
        if import {
            let items: Vec<usize> = draft
                .chosen
                .iter()
                .enumerate()
                .filter(|(_, c)| **c)
                .map(|(i, _)| i)
                .collect();
            let params = json!({"path": draft.path.trim(), "items": items, "passwords": draft.passwords});
            if let Some(r) = self.exec("site.import", params) {
                let count = r["imported"].as_u64().unwrap_or(0).to_string();
                self.notify(trf("Imported {count} servers from FileZilla", &[("count", &count)]));
                out = Outcome::Close;
            }
        }
        out
    }

    /// Stop editing a file whose changes are not on the server.
    fn edit_stop(&mut self, ui: &mut Ui, t: &Tokens, d: &Dialog) -> Outcome {
        let Dialog::EditStop { id, name } = d else {
            return Outcome::Close;
        };
        ui.set_width(W_SMALL);
        header(
            ui,
            t,
            &trf("Stop editing “{name}”?", &[("name", name)]),
        );
        ui.label(tr(
            "Your changes are not on the server. If you stop now, the local copy is deleted and they are lost.",
        ));
        let mut out = Outcome::Keep;
        footer(ui, |ui| {
            if widgets::danger(ui, t, tr("Discard changes")).clicked() {
                self.exec("edit.stop", json!({"id": id, "force": true}));
                out = Outcome::Close;
            }
            if widgets::secondary(ui, t, tr("Keep editing")).clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
                out = Outcome::Close;
            }
        });
        out
    }

    /// Quit although edited files have changes that are not on the server.
    fn quit_unsaved(&mut self, ui: &mut Ui, t: &Tokens, d: &Dialog) -> Outcome {
        let Dialog::QuitUnsaved { count, deletes } = d else {
            return Outcome::Close;
        };
        let (count, deletes) = (*count, *deletes);
        ui.set_width(W_SMALL);
        header(ui, t, tr("Quit FTPCraft?"));
        if deletes > 0 {
            ui.label(trf(
                "Unfinished deletions: {count}",
                &[("count", &deletes.to_string())],
            ));
            ui.label(widgets::muted(t, tr("If you quit, what is not deleted yet stays.")));
        }
        if count > 0 {
            ui.label(trf(
                "{count} edited files have changes that are not on the server.",
                &[("count", &count.to_string())],
            ));
            ui.label(widgets::muted(
                t,
                tr("If you quit, the local copies stay in the temporary folder, but FTPCraft no longer uploads them."),
            ));
        }
        let mut out = Outcome::Keep;
        footer(ui, |ui| {
            if widgets::danger(ui, t, tr("Quit anyway")).clicked() {
                self.quit_confirmed = true;
                self.quit_requested = true;
                out = Outcome::Close;
            }
            // The safe choice is also what Enter does.
            let (label, tab) = if count > 0 {
                (tr("Show files"), BottomTab::Edits)
            } else {
                (tr("Show queue"), BottomTab::Queue)
            };
            if widgets::secondary(ui, t, label).clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
                self.tab = tab;
                self.queue_open = true;
                out = Outcome::Close;
            }
        });
        out
    }

    fn delete(&mut self, ui: &mut Ui, t: &Tokens, d: &Dialog) -> Outcome {
        let Dialog::Delete { side, names } = d else {
            return Outcome::Close;
        };
        ui.set_width(W_SMALL);
        let title = match (names.as_slice(), side) {
            ([one], Side::Remote) => trf("Delete “{name}” on the server?", &[("name", one)]),
            ([one], Side::Local) => trf("Delete “{name}” locally?", &[("name", one)]),
            (_, Side::Remote) => trf(
                "Delete {count} items on the server?",
                &[("count", &names.len().to_string())],
            ),
            (_, Side::Local) => trf("Delete {count} items locally?", &[("count", &names.len().to_string())]),
        };
        header(ui, t, &title);
        if names.len() > 1 {
            egui::Frame::new()
                .fill(t.surface_alt)
                .corner_radius(t.r_small())
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    for n in names.iter().take(6) {
                        ui.label(n);
                    }
                    if names.len() > 6 {
                        ui.label(widgets::muted(
                            t,
                            trf("… and {count} more", &[("count", &(names.len() - 6).to_string())]),
                        ));
                    }
                });
            ui.add_space(8.0);
        }
        let dirs = names
            .iter()
            .any(|n| self.s.pane(*side).listing.iter().any(|e| &e.name == n && e.is_dir()));
        let mut msg = tr("This cannot be undone.").to_string();
        if dirs {
            msg += " ";
            msg += tr("Folders are deleted with everything inside.");
        }
        ui.label(widgets::muted(t, msg));
        let mut out = Outcome::Keep;
        footer(ui, |ui| {
            if widgets::danger(ui, t, tr("Delete")).clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
                if let Some(v) = self.exec("file.delete", json!({"side": side, "names": names})) {
                    let n = v["deleted"].as_u64().unwrap_or(0).to_string();
                    self.notify(trf("{count} deleted", &[("count", &n)]));
                }
                out = Outcome::Close;
            }
            if widgets::secondary(ui, t, tr("Cancel")).clicked() {
                out = Outcome::Close;
            }
        });
        out
    }

    fn name_prompt(&mut self, ui: &mut Ui, t: &Tokens, d: &mut Dialog) -> Outcome {
        let (side, title, is_rename) = match d {
            Dialog::Rename { side, .. } => (*side, tr("Rename"), true),
            Dialog::NewFolder { side, .. } => (*side, tr("New folder"), false),
            Dialog::NewFile { side, .. } => (*side, tr("New file"), false),
            _ => return Outcome::Close,
        };
        ui.set_width(W_SMALL);
        header(ui, t, title);
        let text = match d {
            Dialog::Rename { new, .. } => new,
            Dialog::NewFolder { name, .. } | Dialog::NewFile { name, .. } => name,
            _ => return Outcome::Close,
        };
        // The hint doubles as the field's accessible name (screen readers).
        let r = ui.add(TextEdit::singleline(text).hint_text(tr("Name")).desired_width(f32::INFINITY));
        if !ui.memory(|m| m.had_focus_last_frame(r.id)) {
            r.request_focus();
        }
        let invalid = ftpcraft_core::validate_name(text.trim()).is_err();
        let exists = self.s.pane(side).listing.iter().any(|e| e.name == text.trim());
        let unchanged = matches!(d, Dialog::Rename { old, new, .. } if old == new);
        if exists && !unchanged {
            ui.label(
                RichText::new(tr("An item with this name already exists."))
                    .color(t.danger)
                    .size(12.0),
            );
        } else if invalid {
            ui.label(
                RichText::new(tr("The name must not be empty or contain “/”."))
                    .color(t.danger)
                    .size(12.0),
            );
        }
        let error = match d {
            Dialog::Rename { error, .. } | Dialog::NewFolder { error, .. } | Dialog::NewFile { error, .. } => {
                error.clone()
            }
            _ => None,
        };
        if let Some(e) = &error {
            ui.label(RichText::new(e).color(t.danger).size(12.0));
        }
        if let Dialog::NewFile { open, .. } = d {
            let label = match side {
                Side::Remote => tr("Open for editing afterwards"),
                Side::Local => tr("Open afterwards"),
            };
            // Neither exists for real in demo mode.
            if !self.s.demo {
                ui.checkbox(open, label);
            }
        }
        let ok_enabled = !invalid && (!exists || unchanged);
        let mut out = Outcome::Keep;
        let mut go = false;
        footer(ui, |ui| {
            let ok = ui
                .add_enabled_ui(ok_enabled, |ui| {
                    widgets::primary(ui, t, if is_rename { tr("Rename") } else { tr("Create") })
                })
                .inner;
            if ok.clicked() || ok_enabled && ui.input(|i| i.key_pressed(Key::Enter)) {
                go = true;
            }
            if widgets::secondary(ui, t, tr("Cancel")).clicked() {
                out = Outcome::Close;
            }
        });
        if go {
            let r = match d {
                Dialog::Rename { old, new, .. } => self
                    .s
                    .execute("file.rename", &json!({"side": side, "from": old, "to": new.trim()})),
                Dialog::NewFolder { name, .. } => self
                    .s
                    .execute("file.mkdir", &json!({"side": side, "name": name.trim()})),
                Dialog::NewFile { name, open, .. } => self.s.execute(
                    "file.create",
                    &json!({"side": side, "name": name.trim(), "open": *open}),
                ),
                _ => return Outcome::Close,
            };
            match r {
                Ok(_) => out = Outcome::Close,
                Err(e) => {
                    if let Dialog::Rename { error, .. } | Dialog::NewFolder { error, .. } | Dialog::NewFile { error, .. } = d
                    {
                        *error = Some(e.0);
                    }
                }
            }
        }
        out
    }

    fn permissions(&mut self, ui: &mut Ui, t: &Tokens, d: &mut Dialog) -> Outcome {
        let Dialog::Permissions {
            side,
            name,
            bits,
            special,
            text,
            is_dir,
            recursive,
            apply,
            error,
        } = d
        else {
            return Outcome::Close;
        };
        ui.set_width(W_SMALL);
        header(ui, t, tr("Change permissions"));
        ui.label(widgets::muted(t, name.clone()));
        ui.add_space(8.0);
        let mut ticked = false;
        egui::Grid::new("perm")
            .num_columns(4)
            .spacing(vec2(24.0, 8.0))
            .show(ui, |ui| {
                ui.label("");
                for h in [tr("Read"), tr("Write"), tr("Execute")] {
                    ui.label(widgets::muted(t, h));
                }
                ui.end_row();
                for (row, who) in [tr("Owner"), tr("Group"), tr("Others")].iter().enumerate() {
                    ui.label(*who);
                    for col in 0..3 {
                        ticked |= ui.checkbox(&mut bits[row * 3 + col], "").changed();
                    }
                    ui.end_row();
                }
            });
        if ticked {
            *text = mode_text(*special | bits_mode(bits));
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(tr("Numeric value"));
            let r = ui.add(
                TextEdit::singleline(text)
                    .font(egui::TextStyle::Monospace)
                    .char_limit(4)
                    .desired_width(56.0),
            );
            if r.changed()
                && let Some(m) = parse_mode(text)
            {
                *bits = mode_bits(m);
                *special = m & 0o7000;
            }
            ui.label(widgets::muted(t, tr("e.g. 755 or 644")).size(11.5));
        });
        let mode = parse_mode(text);
        if mode.is_none() {
            ui.label(
                RichText::new(tr("Enter 3 or 4 digits from 0 to 7."))
                    .color(t.danger)
                    .size(12.0),
            );
        }
        if *is_dir {
            ui.add_space(6.0);
            ui.checkbox(recursive, tr("Also apply to everything inside"));
            if *recursive {
                ui.indent("perm-apply", |ui| {
                    ui.radio_value(apply, "all", tr("All files and folders"));
                    ui.radio_value(apply, "files", tr("Only files"));
                    ui.radio_value(apply, "dirs", tr("Only folders"));
                });
                ui.label(widgets::muted(t, tr("Symbolic links are skipped.")).size(11.5));
            }
        }
        if let Some(e) = error {
            ui.label(RichText::new(e.as_str()).color(t.danger).size(12.0));
        }
        let mut out = Outcome::Keep;
        let mut go = false;
        footer(ui, |ui| {
            let apply_btn = ui
                .add_enabled_ui(mode.is_some(), |ui| widgets::primary(ui, t, tr("Apply")))
                .inner;
            if apply_btn.clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
                go = true;
            }
            if widgets::secondary(ui, t, tr("Cancel")).clicked() {
                out = Outcome::Close;
            }
        });
        if go && let Some(mode) = mode {
            let deep = *is_dir && *recursive;
            match self.s.execute(
                "file.chmod",
                &json!({"side": side, "name": name, "mode": format!("{mode:o}"), "recursive": deep, "apply": apply}),
            ) {
                Ok(v) => {
                    // Recursive changes run as a job: show it in the queue.
                    if v["status"] == "queued" {
                        self.tab = BottomTab::Queue;
                        self.queue_open = true;
                    }
                    out = Outcome::Close;
                }
                Err(e) => *error = Some(e.0),
            }
        }
        out
    }

    fn update_consent(&mut self, ui: &mut Ui, t: &Tokens) -> Outcome {
        ui.set_width(W_SMALL);
        header(ui, t, tr("Look for updates automatically?"));
        ui.label(tr(
            "FTPCraft can ask GitHub once a day whether there is a new version. GitHub then sees your IP address; nothing else about you is sent.",
        ));
        ui.label(widgets::muted(t, tr("You can change this in the settings.")));
        let mut out = Outcome::Keep;
        footer(ui, |ui| {
            // No default on Enter: this needs a deliberate answer.
            if widgets::secondary(ui, t, tr("Yes, check automatically")).clicked() {
                self.s.update_consent(true);
                out = Outcome::Close;
            }
            if widgets::secondary(ui, t, tr("No")).clicked() {
                self.s.update_consent(false);
                out = Outcome::Close;
            }
        });
        out
    }

    fn update_found(&mut self, ui: &mut Ui, t: &Tokens) -> Outcome {
        let UpdateStatus::Available { version, date, notes } = self.s.update.status.clone() else {
            return Outcome::Close;
        };
        ui.set_width(W_LARGE);
        header(ui, t, tr("Update available"));
        ui.label(trf("FTPCraft {version} is available", &[("version", &version)]));
        let current = trf("You have version {current}.", &[("current", Session::VERSION)]);
        ui.label(widgets::muted(t, format!("{current}  ·  {date}")));
        egui::Frame::new()
            .fill(t.surface_alt)
            .corner_radius(t.r_small())
            .inner_margin(Margin::same(10))
            .show(ui, |ui| {
                egui::ScrollArea::vertical().max_height(280.0).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(notes);
                });
            });
        let install = self.s.update.install.clone();
        let can_install = self.s.update_can_install();
        match &install {
            InstallStatus::Downloading { done, total } => {
                let part = if *total == 0 { 0.0 } else { *done as f32 / *total as f32 };
                ui.label(tr("Downloading …"));
                ui.add(egui::ProgressBar::new(part).show_percentage());
            }
            InstallStatus::Failed { message } => {
                ui.colored_label(t.danger, message);
                ui.hyperlink_to(tr("Open download page"), ftpcraft_engine::DOWNLOAD_PAGE);
            }
            InstallStatus::Ready => self.update_warnings(ui, t),
            InstallStatus::None if can_install => self.update_warnings(ui, t),
            _ => {}
        }
        let mut out = Outcome::Keep;
        footer(ui, |ui| match install {
            InstallStatus::Downloading { .. } => {
                if widgets::secondary(ui, t, tr("Cancel")).clicked() {
                    self.s.update_cancel();
                }
            }
            InstallStatus::Ready => {
                if widgets::primary(ui, t, tr("Restart now")).clicked() {
                    self.restart_for_update();
                    out = Outcome::Close;
                }
                if widgets::secondary(ui, t, tr("Later")).clicked() {
                    self.s.update_discard();
                    out = Outcome::Close;
                }
            }
            InstallStatus::None | InstallStatus::Failed { .. } => {
                if can_install {
                    if widgets::primary(ui, t, tr("Install and restart")).clicked() {
                        self.s.update_install();
                    }
                } else if widgets::primary(ui, t, tr("Open download page")).clicked() {
                    ui.ctx()
                        .open_url(egui::OpenUrl::new_tab(ftpcraft_engine::DOWNLOAD_PAGE));
                    out = Outcome::Close;
                }
                if widgets::secondary(ui, t, tr("Later")).clicked() {
                    out = Outcome::Close;
                }
                if widgets::secondary(ui, t, tr("Skip this version")).clicked() {
                    self.exec("update.skip", json!({}));
                    out = Outcome::Close;
                }
            }
        });
        out
    }

    /// What the user should know before the restart.
    fn update_warnings(&self, ui: &mut Ui, t: &Tokens) {
        let (queued, edits) = self.s.update_at_risk();
        if queued > 0 {
            let text = trf(
                "{count} entries in the queue are not finished. The queue is lost on restart.",
                &[("count", &queued.to_string())],
            );
            ui.colored_label(t.warning, text);
        }
        if edits > 0 {
            let text = trf(
                "{count} edited files have changes that are not on the server.",
                &[("count", &edits.to_string())],
            );
            ui.colored_label(t.warning, text);
        }
        if self.s.update_server_work() {
            ui.colored_label(t.warning, tr("Something is still being done on a server."));
        }
        ui.label(
            widgets::muted(
                t,
                tr("Close other FTPCraft windows first. macOS may ask again for access to saved passwords."),
            )
            .size(12.0),
        );
    }

    fn updates_dialog(&mut self, ui: &mut Ui, t: &Tokens) -> Outcome {
        ui.set_width(W_SMALL);
        header(ui, t, tr("Updates"));
        ui.label(trf("You have version {current}.", &[("current", Session::VERSION)]));
        self.update_settings(ui, t);
        let mut out = Outcome::Keep;
        footer(ui, |ui| {
            if widgets::primary(ui, t, tr("Close")).clicked() {
                out = Outcome::Close;
            }
        });
        out
    }

    /// The "Updates" row of the settings, also shown by [`Self::updates_dialog`].
    fn update_settings(&mut self, ui: &mut Ui, t: &Tokens) {
        ui.vertical(|ui| {
            let mut automatic = self.s.update.prefs.consent == Some(true);
            if ui.checkbox(&mut automatic, tr("Check automatically")).changed() {
                self.s.update_consent(automatic);
            }
            ui.horizontal(|ui| {
                if widgets::secondary(ui, t, tr("Check now")).clicked() {
                    // Pressing the button is an answer too: without automatic checks.
                    if self.s.update.prefs.consent.is_none() {
                        self.s.update_consent(false);
                    }
                    self.exec("update.check", json!({}));
                }
                let status = match &self.s.update.status {
                    UpdateStatus::Idle => String::new(),
                    UpdateStatus::Checking => tr("Checking …").into(),
                    UpdateStatus::UpToDate => tr("FTPCraft is up to date").into(),
                    UpdateStatus::Available { version, .. } => {
                        trf("FTPCraft {version} is available", &[("version", version)])
                    }
                    UpdateStatus::Failed { message } => message.clone(),
                };
                ui.add(egui::Label::new(widgets::muted(t, status).size(12.0)).wrap());
                if matches!(self.s.update.status, UpdateStatus::Available { .. })
                    && widgets::secondary(ui, t, tr("Show")).clicked()
                {
                    self.dialog = Some(Dialog::Update);
                }
            });
            if matches!(self.s.update.status, UpdateStatus::Failed { .. }) {
                ui.hyperlink_to(tr("Open download page"), ftpcraft_engine::DOWNLOAD_PAGE);
            }
        });
    }

    fn settings_dialog(&mut self, ui: &mut Ui, t: &Tokens) -> Outcome {
        ui.set_width(W_LARGE);
        header(ui, t, tr("Settings"));
        let st = self.s.settings.clone();
        let mut parallel = st.parallel;
        let mut hidden = st.show_hidden;
        let mut confirm = st.confirm_delete;
        let mut conflict = st.conflict_default;
        let mut lang = self.lang;
        let mut store: &str = if st.password_store == "vault" {
            "vault"
        } else {
            "keychain"
        };
        let mut vault_action: Option<&str> = None;
        let mut editor = st.editor.clone();
        let mut edit_max = st.edit_max_mb;
        let mut exclude_changed = false;
        let mut mcp_run = st.mcp_sync_run;
        let mut reconnect = st.auto_reconnect;
        egui::Grid::new("settings")
            .num_columns(2)
            .spacing(vec2(18.0, 12.0))
            .min_col_width(190.0)
            .show(ui, |ui| {
                ui.label(tr("Theme"));
                widgets::segmented(
                    ui,
                    t,
                    &mut self.theme,
                    &[
                        (ThemeMode::System, ThemeMode::System.label()),
                        (ThemeMode::Light, ThemeMode::Light.label()),
                        (ThemeMode::Dark, ThemeMode::Dark.label()),
                    ],
                );
                ui.end_row();
                ui.label(tr("Language"));
                egui::ComboBox::from_id_salt("lang")
                    .selected_text(lang.native_name())
                    .show_ui(ui, |ui| {
                        for l in Lang::ALL {
                            ui.selectable_value(&mut lang, l, l.native_name());
                        }
                    });
                ui.end_row();
                ui.label(tr("Parallel transfers"));
                ui.add(egui::Slider::new(&mut parallel, 1..=8));
                ui.end_row();
                ui.label(tr("If the target exists"));
                let label = |c: Option<ConflictChoice>| c.map(ConflictChoice::label).unwrap_or(tr("Ask"));
                egui::ComboBox::from_id_salt("conf")
                    .selected_text(label(conflict))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut conflict, None, tr("Ask"));
                        for c in ConflictChoice::ALL {
                            ui.selectable_value(&mut conflict, Some(c), c.label());
                        }
                    });
                ui.end_row();
                ui.label(tr("Confirm deletion"));
                ui.checkbox(&mut confirm, "");
                ui.end_row();
                ui.label(tr("Hidden files"));
                ui.checkbox(&mut hidden, tr("show"));
                ui.end_row();
                ui.label(tr("Lost connection"));
                ui.checkbox(&mut reconnect, tr("reconnect automatically"));
                ui.end_row();
                ui.label(tr("Editor for server files"));
                ui.vertical(|ui| {
                    ui.add(
                        TextEdit::singleline(&mut editor)
                            .hint_text(tr("System default"))
                            .desired_width(300.0),
                    );
                    ui.label(widgets::muted(t, tr("e.g. code or the path to notepad++.exe")).size(11.5));
                });
                ui.end_row();
                ui.label(tr("Edit files up to"));
                ui.add(egui::DragValue::new(&mut edit_max).range(1..=2_048).suffix(" MB"));
                ui.end_row();
                ui.label(tr("Skip when syncing"));
                ui.vertical(|ui| {
                    // Kept as typed while the dialog is open (parsing on every key would eat
                    // commas and spaces); saved whenever it changes.
                    let buf = self
                        .exclude_buf
                        .get_or_insert_with(|| st.sync_exclude.join(", "));
                    if ui
                        .add(TextEdit::singleline(buf).desired_width(300.0))
                        .changed()
                    {
                        exclude_changed = true;
                    }
                    ui.label(widgets::muted(t, tr("Names separated by commas; * and ? as wildcards")).size(11.5));
                });
                ui.end_row();
                ui.label(tr("AI agents (MCP)"));
                ui.vertical(|ui| {
                    ui.checkbox(&mut mcp_run, tr("may run syncs"));
                    ui.label(
                        widgets::muted(
                            t,
                            tr("Off: preview only. Deleting is never allowed. Applies when the MCP server starts next."),
                        )
                        .size(11.5),
                    );
                });
                ui.end_row();
                ui.label(tr("Save passwords in"));
                ui.vertical(|ui| {
                    widgets::segmented(
                        ui,
                        t,
                        &mut store,
                        &[("keychain", tr("System keychain")), ("vault", tr("FTPCraft vault"))],
                    );
                    if store == "vault" {
                        let (exists, unlocked) = self
                            .s
                            .vault
                            .as_ref()
                            .map(|v| (v.exists(), v.unlocked()))
                            .unwrap_or((false, false));
                        ui.horizontal(|ui| {
                            if !exists {
                                if widgets::secondary(ui, t, tr("Create vault…")).clicked() {
                                    vault_action = Some("create");
                                }
                            } else if unlocked {
                                ui.label(widgets::muted(t, tr("unlocked")).size(12.0));
                                if widgets::secondary(ui, t, tr("Lock")).clicked() {
                                    vault_action = Some("lock");
                                }
                                if widgets::secondary(ui, t, tr("Change master password…")).clicked() {
                                    vault_action = Some("change");
                                }
                            } else {
                                ui.label(widgets::muted(t, tr("locked")).size(12.0));
                                if widgets::secondary(ui, t, tr("Unlock…")).clicked() {
                                    vault_action = Some("unlock");
                                }
                            }
                        });
                    }
                });
                ui.end_row();
                ui.label(tr("Updates"));
                self.update_settings(ui, t);
                ui.end_row();
            });

        if lang != self.lang {
            self.lang = lang;
            ftpcraft_i18n::set_lang(lang);
        }
        if parallel != st.parallel
            || hidden != st.show_hidden
            || confirm != st.confirm_delete
            || conflict != st.conflict_default
        {
            let conflict_json = match conflict {
                None => json!("ask"),
                Some(c) => json!(c),
            };
            self.exec(
                "settings.set",
                json!({"parallel": parallel, "showHidden": hidden, "confirmDelete": confirm, "conflictDefault": conflict_json}),
            );
        }
        if editor != st.editor || edit_max != st.edit_max_mb {
            self.exec("settings.set", json!({"editor": editor, "editMaxMb": edit_max}));
        }
        if exclude_changed && let Some(buf) = &self.exclude_buf {
            let list: Vec<&str> = buf.split(',').map(str::trim).filter(|x| !x.is_empty()).collect();
            self.exec("settings.set", json!({ "syncExclude": list }));
        }
        if mcp_run != st.mcp_sync_run {
            self.exec("settings.set", json!({ "mcpSyncRun": mcp_run }));
        }
        if reconnect != st.auto_reconnect {
            self.exec("settings.set", json!({ "autoReconnect": reconnect }));
        }
        if store != st.password_store {
            self.exec("settings.set", json!({ "passwordStore": store }));
            let exists = self.s.vault.as_ref().is_some_and(|v| v.exists());
            if store == "vault" && !exists {
                vault_action = Some("create");
            }
        }
        match vault_action {
            Some("create") | Some("change") => {
                self.dialog = Some(Dialog::VaultSetup {
                    change: vault_action == Some("change"),
                    input: String::new(),
                    repeat: String::new(),
                    error: None,
                })
            }
            Some("unlock") => {
                self.dialog = Some(Dialog::VaultUnlock {
                    retry: None,
                    input: String::new(),
                    error: None,
                })
            }
            Some("lock") => {
                self.exec("vault.lock", json!({}));
            }
            _ => {}
        }
        let mut out = Outcome::Keep;
        footer(ui, |ui| {
            if widgets::primary(ui, t, tr("Done")).clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
                out = Outcome::Close;
            }
        });
        if matches!(out, Outcome::Close) {
            self.exclude_buf = None;
        }
        out
    }
}

fn update_failed(ui: &mut Ui, t: &Tokens) -> Outcome {
    ui.set_width(W_SMALL);
    header(ui, t, tr("Update failed"));
    ui.label(tr("The update did not work. The previous version was started again."));
    let mut out = Outcome::Keep;
    footer(ui, |ui| {
        if widgets::secondary(ui, t, tr("Close")).clicked() {
            out = Outcome::Close;
        }
    });
    out
}

fn about(ui: &mut Ui, t: &Tokens) -> Outcome {
    ui.set_width(W_SMALL);
    header(ui, t, "FTPCraft");
    ui.label(trf("Version {version}", &[("version", env!("CARGO_PKG_VERSION"))]));
    ui.label(widgets::muted(
        t,
        tr("Native FTP, FTPS and SFTP client written in Rust. Open source under MIT or Apache-2.0."),
    ));
    let mut out = Outcome::Keep;
    footer(ui, |ui| {
        if widgets::primary(ui, t, tr("Close")).clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
            out = Outcome::Close;
        }
    });
    out
}

/// One server in the import preview: box, name, where it connects, and what to know.
fn import_row(ui: &mut Ui, t: &Tokens, r: &serde_json::Value, chosen: &mut bool, height: f32) {
    let supported = r["supported"] == true;
    let s = |k: &str| r[k].as_str().unwrap_or_default().to_string();
    ui.horizontal(|ui| {
        ui.set_height(height);
        ui.add_enabled_ui(supported, |ui| ui.checkbox(chosen, ""));
        ui.vertical(|ui| {
            ui.add_space(2.0);
            let group = s("group");
            let name = if group.is_empty() {
                s("name")
            } else {
                format!("{group} / {}", s("name"))
            };
            ui.label(RichText::new(name).strong());
            let proto = s("protocol").to_uppercase();
            let user = s("user");
            // Not importable: no protocol or port of ours to show, only where it pointed.
            let target = if !supported {
                s("host")
            } else if user.is_empty() {
                format!("{proto} · {}:{}", s("host"), r["port"])
            } else {
                format!("{proto} · {user}@{}:{}", s("host"), r["port"])
            };
            ui.label(widgets::muted(t, target).size(12.0));
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            // Text, not colour alone, says why a row is special.
            if !supported {
                ui.label(RichText::new(s("reason")).size(12.0).color(t.text_muted));
            } else if r["duplicate"] == true {
                ui.label(widgets::muted(t, tr("already in your list")).size(12.0));
            } else {
                match r["password"].as_str() {
                    Some("available") => ui.label(widgets::muted(t, tr("with password")).size(12.0)),
                    Some("encrypted") => ui.label(widgets::muted(t, tr("password encrypted")).size(12.0)),
                    _ => ui.label(""),
                };
            }
            if let Some(note) = r["note"].as_str() {
                let resp = icons::show(ui, Icon::Warning, 14.0, t.warning);
                resp.on_hover_text(note);
            }
        });
    });
}

pub(crate) fn header(ui: &mut Ui, t: &Tokens, title: &str) {
    widgets::bold(ui, RichText::new(title).size(17.0).color(t.text));
    ui.add_space(10.0);
}

/// Dialog widths: every dialog uses one of these.
pub(crate) const W_SMALL: f32 = 440.0;
pub(crate) const W_MEDIUM: f32 = 520.0;
pub(crate) const W_LARGE: f32 = 580.0;

/// Button row at the bottom: same gap above and same height in every dialog.
/// (A plain `with_layout` would stretch over the remaining height.)
pub(crate) fn footer(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.add_space(20.0);
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), 32.0),
        Layout::right_to_left(Align::Center),
        add,
    );
}

/// rwx checkboxes (owner, group, others) from a mode.
pub(crate) fn mode_bits(mode: u32) -> [bool; 9] {
    let mut bits = [false; 9];
    for (i, b) in bits.iter_mut().enumerate() {
        *b = mode & (1 << (8 - i)) != 0;
    }
    bits
}

fn bits_mode(bits: &[bool; 9]) -> u32 {
    bits.iter().fold(0, |acc, b| (acc << 1) | u32::from(*b))
}

/// `755`, or `4755` when setuid, setgid or sticky is set.
pub(crate) fn mode_text(mode: u32) -> String {
    if mode & 0o7000 == 0 {
        format!("{:03o}", mode & 0o777)
    } else {
        format!("{:04o}", mode & 0o7777)
    }
}

/// Three or four octal digits, nothing else.
fn parse_mode(text: &str) -> Option<u32> {
    let t = text.trim();
    if !(3..=4).contains(&t.len()) || !t.bytes().all(|b| (b'0'..=b'7').contains(&b)) {
        return None;
    }
    u32::from_str_radix(t, 8).ok()
}

pub(crate) fn notice(ui: &mut Ui, t: &Tokens, icon: Icon, color: egui::Color32, text: &str) {
    egui::Frame::new()
        .fill(color.gamma_multiply(0.12))
        .corner_radius(t.r_small())
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                icons::show(ui, icon, 14.0, color);
                ui.label(RichText::new(text).color(color).size(12.5));
            });
        });
}

fn file_card(ui: &mut Ui, t: &Tokens, title: &str, e: &Entry, newer: bool) {
    egui::Frame::new()
        .fill(t.surface_alt)
        .corner_radius(t.r_small())
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(widgets::muted(t, title).size(11.5));
            let size = if e.is_dir() {
                tr("Folder").to_string()
            } else {
                fmt_size(e.size)
            };
            ui.label(RichText::new(size).strong());
            ui.horizontal(|ui| {
                ui.label(widgets::muted(
                    t,
                    e.modified.as_ref().map(fmt_datetime).unwrap_or_default(),
                ));
                if newer {
                    widgets::badge(ui, t, tr("newer"), t.success);
                }
            });
        });
}

#[cfg(test)]
mod mode_tests {
    use super::*;

    #[test]
    fn numbers_and_checkboxes_agree() {
        assert_eq!(parse_mode("755"), Some(0o755));
        assert_eq!(parse_mode(" 0644 "), Some(0o644));
        assert_eq!(parse_mode("2775"), Some(0o2775));
        for bad in ["", "75", "758", "77777", "rwx", "-755"] {
            assert_eq!(parse_mode(bad), None, "{bad}");
        }
        assert_eq!(bits_mode(&mode_bits(0o751)), 0o751);
        assert_eq!(mode_text(0o644), "644");
        assert_eq!(mode_text(0o4755), "4755");
        assert_eq!(mode_text(0o7), "007");
    }
}
