//! Modal dialogs: host key, server editor, conflict, delete, rename, new folder,
//! permissions, settings, about.

use egui::{Align, Id, Key, Layout, Margin, RichText, TextEdit, Ui, vec2};

use crate::app::{App, ConflictChoice, Dialog, LogKind, Side, date_key};
use crate::icons::{self, Icon};
use crate::mock::{self, AuthKind, Node, Protocol};
use crate::theme::{ThemeMode, Tokens};
use crate::widgets;

enum Outcome {
    Keep,
    Close,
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
            outcome = match &mut d {
                Dialog::HostKey { .. } => self.host_key(ui, t, &mut d),
                Dialog::SiteEditor(_) => self.site_editor(ui, t, &mut d),
                Dialog::Conflict { .. } => self.conflict(ui, t, &mut d),
                Dialog::Delete { .. } => self.delete(ui, t, &d),
                Dialog::Rename { .. } | Dialog::NewFolder { .. } => self.name_prompt(ui, t, &mut d),
                Dialog::Permissions { .. } => self.permissions(ui, t, &mut d),
                Dialog::Settings => self.settings_dialog(ui, t),
                Dialog::About => about(ui, t),
            };
        });
        if resp.should_close() {
            outcome = Outcome::Close;
        }
        if matches!(outcome, Outcome::Keep) && self.dialog.is_none() {
            self.dialog = Some(d);
        }
    }

    fn host_key(&mut self, ui: &mut Ui, t: &Tokens, d: &mut Dialog) -> Outcome {
        let Dialog::HostKey { site } = d else {
            return Outcome::Close;
        };
        ui.set_width(500.0);
        header(ui, t, Icon::Key, t.warning, "Unbekannter Server-Schlüssel");
        ui.label(format!(
            "Du verbindest dich zum ersten Mal mit {}:{}. Der Server weist sich mit diesem Schlüssel aus:",
            site.host, site.port
        ));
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
                        ui.label(widgets::muted(t, "Typ"));
                        ui.label("ssh-ed25519");
                        ui.end_row();
                        ui.label(widgets::muted(t, "Fingerprint"));
                        ui.label(RichText::new(mock::fingerprint(site)).monospace());
                        ui.end_row();
                    });
            });
        ui.add_space(8.0);
        ui.label(widgets::muted(
            t,
            "Vergleiche den Fingerprint mit den Angaben deines Hosters. Stimmt er nicht, verbinde dich nicht.",
        ));
        ui.add_space(14.0);
        let mut out = Outcome::Keep;
        footer(ui, |ui| {
            if widgets::primary(ui, t, "Vertrauen und merken").clicked() {
                let s = site.clone();
                self.log(LogKind::Info, format!("Host-Schlüssel für {} gespeichert", s.host));
                self.start_connecting(s);
                out = Outcome::Close;
            }
            if widgets::secondary(ui, t, "Nur dieses Mal").clicked() {
                let s = site.clone();
                self.start_connecting(s);
                out = Outcome::Close;
            }
            if widgets::secondary(ui, t, "Abbrechen").clicked() {
                self.log(
                    LogKind::Error,
                    "Verbindung abgebrochen: Host-Schlüssel nicht bestätigt".into(),
                );
                out = Outcome::Close;
            }
        });
        out
    }

    fn site_editor(&mut self, ui: &mut Ui, t: &Tokens, d: &mut Dialog) -> Outcome {
        let Dialog::SiteEditor(draft) = d else {
            return Outcome::Close;
        };
        ui.set_width(520.0);
        header(
            ui,
            t,
            Icon::Server,
            t.accent,
            if draft.is_new {
                "Neuer Server"
            } else {
                "Server bearbeiten"
            },
        );
        let s = &mut draft.site;
        let groups: Vec<String> = {
            let mut g: Vec<String> = self.sites.iter().map(|s| s.group.clone()).collect();
            g.dedup();
            g
        };
        egui::Grid::new("site")
            .num_columns(2)
            .spacing(vec2(14.0, 10.0))
            .min_col_width(110.0)
            .show(ui, |ui| {
                ui.label("Name");
                ui.add(TextEdit::singleline(&mut s.name).desired_width(f32::INFINITY));
                ui.end_row();
                ui.label("Gruppe");
                egui::ComboBox::from_id_salt("grp")
                    .selected_text(s.group.clone())
                    .width(200.0)
                    .show_ui(ui, |ui| {
                        for g in &groups {
                            ui.selectable_value(&mut s.group, g.clone(), g);
                        }
                    });
                ui.end_row();
                ui.label("Protokoll");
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
                ui.end_row();
                ui.label("Host");
                ui.horizontal(|ui| {
                    ui.add(
                        TextEdit::singleline(&mut s.host)
                            .hint_text("server.example.com")
                            .desired_width(280.0),
                    );
                    ui.label(widgets::muted(t, "Port"));
                    let mut port = s.port.to_string();
                    if ui.add(TextEdit::singleline(&mut port).desired_width(52.0)).changed() {
                        s.port = port.parse().unwrap_or(s.port);
                    }
                });
                ui.end_row();
                ui.label("Benutzer");
                ui.add(TextEdit::singleline(&mut s.user).desired_width(f32::INFINITY));
                ui.end_row();
                ui.label("Anmeldung");
                egui::ComboBox::from_id_salt("auth")
                    .selected_text(s.auth.label())
                    .width(260.0)
                    .show_ui(ui, |ui| {
                        for a in AuthKind::ALL {
                            if matches!(a, AuthKind::KeyFile | AuthKind::Agent) && s.protocol != Protocol::Sftp {
                                continue;
                            }
                            ui.selectable_value(&mut s.auth, a, a.label());
                        }
                    });
                ui.end_row();
                match s.auth {
                    AuthKind::Password => {
                        ui.label("Passwort");
                        ui.vertical(|ui| {
                            ui.add(
                                TextEdit::singleline(&mut draft.password)
                                    .password(true)
                                    .desired_width(f32::INFINITY),
                            );
                            ui.label(
                                widgets::muted(t, "Wird im Schlüsselbund des Systems gespeichert, nicht in FTPCraft.")
                                    .size(11.5),
                            );
                        });
                        ui.end_row();
                    }
                    AuthKind::KeyFile => {
                        ui.label("Schlüsseldatei");
                        ui.horizontal(|ui| {
                            let mut p = "~/.ssh/id_ed25519".to_string();
                            ui.add(TextEdit::singleline(&mut p).desired_width(280.0));
                            let _ = widgets::secondary(ui, t, "Durchsuchen …");
                        });
                        ui.end_row();
                    }
                    AuthKind::Agent | AuthKind::AskEveryTime => {}
                }
            });
        if s.protocol == Protocol::Ftp {
            ui.add_space(8.0);
            notice(
                ui,
                t,
                Icon::Unlock,
                t.warning,
                "FTP überträgt Passwort und Dateien unverschlüsselt. Wenn möglich FTPS oder SFTP verwenden.",
            );
        }
        ui.add_space(8.0);
        let id = ui.make_persistent_id("adv");
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false)
            .show_header(ui, |ui| ui.label(RichText::new("Erweitert").strong()))
            .body(|ui| {
                egui::Grid::new("adv_grid")
                    .num_columns(2)
                    .spacing(vec2(14.0, 10.0))
                    .min_col_width(110.0)
                    .show(ui, |ui| {
                        ui.label("Server-Ordner");
                        ui.add(TextEdit::singleline(&mut s.remote_dir).desired_width(300.0));
                        ui.end_row();
                        ui.label("Lokaler Ordner");
                        ui.add(TextEdit::singleline(&mut s.local_dir).desired_width(300.0));
                        ui.end_row();
                        if s.protocol != Protocol::Sftp {
                            ui.label("Übertragungsmodus");
                            let mut passive = true;
                            widgets::segmented(ui, t, &mut passive, &[(true, "Passiv"), (false, "Aktiv")]);
                            ui.end_row();
                        }
                        ui.label("Zeichensatz");
                        let mut cs = "Automatisch (UTF-8)";
                        egui::ComboBox::from_id_salt("cs").selected_text(cs).show_ui(ui, |ui| {
                            ui.selectable_value(&mut cs, "Automatisch (UTF-8)", "Automatisch (UTF-8)");
                            ui.selectable_value(&mut cs, "ISO-8859-1", "ISO-8859-1");
                        });
                        ui.end_row();
                    });
            });
        ui.add_space(14.0);
        let mut out = Outcome::Keep;
        footer(ui, |ui| {
            if widgets::primary(ui, t, "Speichern und verbinden").clicked() {
                let site = draft.site.clone();
                self.save_site(site.clone());
                self.connect(site);
                out = Outcome::Close;
            }
            if widgets::secondary(ui, t, "Speichern").clicked() {
                self.save_site(draft.site.clone());
                out = Outcome::Close;
            }
            if widgets::secondary(ui, t, "Abbrechen").clicked() {
                out = Outcome::Close;
            }
        });
        out
    }

    fn save_site(&mut self, site: mock::Site) {
        if let Some(s) = self.sites.iter_mut().find(|s| s.id == site.id) {
            *s = site;
        } else {
            self.selected_site = Some(site.id);
            self.sites.push(site);
        }
        self.notify("Server gespeichert");
    }

    fn conflict(&mut self, ui: &mut Ui, t: &Tokens, d: &mut Dialog) -> Outcome {
        let Dialog::Conflict {
            side,
            pending,
            choice,
            apply_all,
        } = d
        else {
            return Outcome::Close;
        };
        let Some(src) = pending.first().cloned() else {
            return Outcome::Close;
        };
        let side = *side;
        ui.set_width(520.0);
        header(ui, t, Icon::Warning, t.warning, "Datei existiert bereits");
        let target_dir = self.pane(side.other()).path_string();
        ui.label(format!("„{}“ gibt es in {} schon.", src.name, target_dir));
        ui.add_space(10.0);
        let dst = self
            .fs(side.other())
            .find(&self.pane(side.other()).path, &src.name)
            .cloned();
        ui.columns(2, |cols| {
            let src_newer = dst
                .as_ref()
                .is_some_and(|d| date_key(&src.modified) > date_key(&d.modified));
            file_card(
                &mut cols[0],
                t,
                if side == Side::Local {
                    "Lokal (Quelle)"
                } else {
                    "Server (Quelle)"
                },
                &src,
                src_newer,
            );
            if let Some(dst) = &dst {
                file_card(
                    &mut cols[1],
                    t,
                    if side == Side::Local {
                        "Server (Ziel)"
                    } else {
                        "Lokal (Ziel)"
                    },
                    dst,
                    !src_newer,
                );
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
                format!("Für alle weiteren {} Konflikte übernehmen", pending.len() - 1),
            );
        } else {
            ui.checkbox(apply_all, "Für alle weiteren Konflikte dieser Übertragung übernehmen");
        }
        ui.add_space(14.0);
        let mut out = Outcome::Keep;
        footer(ui, |ui| {
            if widgets::primary(ui, t, "Weiter").clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
                let take = if *apply_all { pending.len() } else { 1 };
                let nodes: Vec<Node> = pending.drain(..take).collect();
                let ch = *choice;
                for n in nodes {
                    self.resolve_conflict(side, n, ch);
                }
                if pending.is_empty() {
                    out = Outcome::Close;
                }
            }
            if widgets::secondary(ui, t, "Alle abbrechen").clicked() {
                out = Outcome::Close;
            }
        });
        out
    }

    fn delete(&mut self, ui: &mut Ui, t: &Tokens, d: &Dialog) -> Outcome {
        let Dialog::Delete { side, names } = d else {
            return Outcome::Close;
        };
        ui.set_width(440.0);
        let where_ = if *side == Side::Remote {
            "auf dem Server"
        } else {
            "lokal"
        };
        let title = if names.len() == 1 {
            format!("„{}“ {where_} löschen?", names[0])
        } else {
            format!("{} Elemente {where_} löschen?", names.len())
        };
        header(ui, t, Icon::Trash, t.danger, &title);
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
                        ui.label(widgets::muted(t, format!("… und {} weitere", names.len() - 6)));
                    }
                });
            ui.add_space(8.0);
        }
        let dirs = names
            .iter()
            .any(|n| self.fs(*side).find(&self.pane(*side).path, n).is_some_and(|n| n.dir));
        let mut msg = String::from("Das kann nicht rückgängig gemacht werden.");
        if dirs {
            msg += " Ordner werden mit ihrem gesamten Inhalt gelöscht.";
        }
        ui.label(widgets::muted(t, msg));
        ui.add_space(14.0);
        let mut out = Outcome::Keep;
        footer(ui, |ui| {
            if widgets::danger(ui, t, "Löschen").clicked() {
                let path = self.pane(*side).path.clone();
                for n in names {
                    self.fs_mut(*side).remove(&path, n);
                    if *side == Side::Remote {
                        self.log(LogKind::Command, format!("DELE {n}"));
                    }
                }
                self.pane_mut(*side).selected.clear();
                self.notify(format!("{} gelöscht", names.len()));
                out = Outcome::Close;
            }
            if widgets::secondary(ui, t, "Abbrechen").clicked() {
                out = Outcome::Close;
            }
        });
        out
    }

    fn name_prompt(&mut self, ui: &mut Ui, t: &Tokens, d: &mut Dialog) -> Outcome {
        let (side, title, text, is_rename) = match d {
            Dialog::Rename { side, new, .. } => (*side, "Umbenennen", new, true),
            Dialog::NewFolder { side, name } => (*side, "Neuer Ordner", name, false),
            _ => return Outcome::Close,
        };
        ui.set_width(400.0);
        header(
            ui,
            t,
            if is_rename { Icon::File } else { Icon::NewFolder },
            t.accent,
            title,
        );
        let r = ui.add(TextEdit::singleline(text).desired_width(f32::INFINITY));
        if !r.has_focus() && !ui.memory(|m| m.had_focus_last_frame(r.id)) {
            r.request_focus();
        }
        let path = self.pane(side).path.clone();
        let exists = self.fs(side).find(&path, text).is_some();
        let unchanged = matches!(d, Dialog::Rename { old, new, .. } if old == new);
        let text = match d {
            Dialog::Rename { new, .. } => new.clone(),
            Dialog::NewFolder { name, .. } => name.clone(),
            _ => String::new(),
        };
        let invalid = text.trim().is_empty() || text.contains('/');
        if exists && !unchanged {
            ui.label(
                RichText::new("Ein Element mit diesem Namen gibt es schon.")
                    .color(t.danger)
                    .size(12.0),
            );
        } else if invalid {
            ui.label(
                RichText::new("Name darf nicht leer sein und keinen „/“ enthalten.")
                    .color(t.danger)
                    .size(12.0),
            );
        }
        ui.add_space(14.0);
        let ok_enabled = !invalid && (!exists || unchanged);
        let mut out = Outcome::Keep;
        footer(ui, |ui| {
            let ok = ui
                .add_enabled_ui(ok_enabled, |ui| {
                    widgets::primary(ui, t, if is_rename { "Umbenennen" } else { "Anlegen" })
                })
                .inner;
            if ok.clicked() || ok_enabled && ui.input(|i| i.key_pressed(Key::Enter)) {
                match d {
                    Dialog::Rename { old, new, .. } => {
                        let (old, new) = (old.clone(), new.clone());
                        self.fs_mut(side).rename(&path, &old, &new);
                        let pane = self.pane_mut(side);
                        pane.selected.clear();
                        pane.selected.insert(new.clone());
                        if side == Side::Remote {
                            self.log(LogKind::Command, format!("RNFR {old}, RNTO {new}"));
                        }
                    }
                    Dialog::NewFolder { name, .. } => {
                        let name = name.clone();
                        self.fs_mut(side)
                            .insert(&path, Node::dir(&name, "28.11.2026 09:41", Vec::new()));
                        if side == Side::Remote {
                            self.log(LogKind::Command, format!("MKD {name}"));
                        }
                    }
                    _ => {}
                }
                out = Outcome::Close;
            }
            if widgets::secondary(ui, t, "Abbrechen").clicked() {
                out = Outcome::Close;
            }
        });
        out
    }

    fn permissions(&mut self, ui: &mut Ui, t: &Tokens, d: &mut Dialog) -> Outcome {
        let Dialog::Permissions {
            side,
            name,
            bits,
            recursive,
        } = d
        else {
            return Outcome::Close;
        };
        ui.set_width(420.0);
        header(ui, t, Icon::Lock, t.accent, "Rechte ändern");
        ui.label(widgets::muted(t, name.clone()));
        ui.add_space(8.0);
        egui::Grid::new("perm")
            .num_columns(4)
            .spacing(vec2(24.0, 8.0))
            .show(ui, |ui| {
                ui.label("");
                for h in ["Lesen", "Schreiben", "Ausführen"] {
                    ui.label(widgets::muted(t, h));
                }
                ui.end_row();
                for (row, who) in ["Besitzer", "Gruppe", "Andere"].iter().enumerate() {
                    ui.label(*who);
                    for col in 0..3 {
                        ui.checkbox(&mut bits[row * 3 + col], "");
                    }
                    ui.end_row();
                }
            });
        let octal: String = (0..3)
            .map(|r| (bits[r * 3] as u8 * 4 + bits[r * 3 + 1] as u8 * 2 + bits[r * 3 + 2] as u8).to_string())
            .collect();
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label("Zahlenwert");
            ui.label(RichText::new(&octal).monospace().strong());
        });
        let is_dir = self.fs(*side).find(&self.pane(*side).path, name).is_some_and(|n| n.dir);
        if is_dir {
            ui.checkbox(recursive, "Auf Unterordner und Dateien anwenden");
        }
        ui.add_space(14.0);
        let mut out = Outcome::Keep;
        footer(ui, |ui| {
            if widgets::primary(ui, t, "Übernehmen").clicked() {
                let chars = ['r', 'w', 'x'];
                let mut s = String::from(if is_dir { "d" } else { "-" });
                for (i, b) in bits.iter().enumerate() {
                    s.push(if *b { chars[i % 3] } else { '-' });
                }
                let path = self.pane(*side).path.clone();
                self.fs_mut(*side).set_perms(&path, name, s);
                if *side == Side::Remote {
                    self.log(LogKind::Command, format!("SITE CHMOD {octal} {name}"));
                }
                out = Outcome::Close;
            }
            if widgets::secondary(ui, t, "Abbrechen").clicked() {
                out = Outcome::Close;
            }
        });
        out
    }

    fn settings_dialog(&mut self, ui: &mut Ui, t: &Tokens) -> Outcome {
        ui.set_width(480.0);
        header(ui, t, Icon::Gear, t.accent, "Einstellungen");
        egui::Grid::new("settings")
            .num_columns(2)
            .spacing(vec2(18.0, 12.0))
            .min_col_width(170.0)
            .show(ui, |ui| {
                ui.label("Design");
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
                ui.label("Sprache");
                egui::ComboBox::from_id_salt("lang")
                    .selected_text(self.settings.language)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.settings.language, "Deutsch", "Deutsch");
                        ui.selectable_value(&mut self.settings.language, "English", "English");
                    });
                ui.end_row();
                ui.label("Gleichzeitige Übertragungen");
                ui.add(egui::Slider::new(&mut self.settings.parallel, 1..=8));
                ui.end_row();
                ui.label("Wenn Ziel existiert");
                egui::ComboBox::from_id_salt("conf")
                    .selected_text(self.settings.conflict_default)
                    .show_ui(ui, |ui| {
                        for v in ["Fragen", "Überschreiben, wenn neuer", "Überspringen"] {
                            ui.selectable_value(&mut self.settings.conflict_default, v, v);
                        }
                    });
                ui.end_row();
                ui.label("Löschen bestätigen");
                ui.checkbox(&mut self.settings.confirm_delete, "");
                ui.end_row();
                ui.label("Versteckte Dateien");
                ui.checkbox(&mut self.show_hidden, "anzeigen");
                ui.end_row();
            });
        ui.add_space(14.0);
        let mut out = Outcome::Keep;
        footer(ui, |ui| {
            if widgets::primary(ui, t, "Fertig").clicked() {
                out = Outcome::Close;
            }
        });
        out
    }
}

fn about(ui: &mut Ui, t: &Tokens) -> Outcome {
    ui.set_width(380.0);
    header(ui, t, Icon::Upload, t.accent, "FTPCraft");
    ui.label("Version 0.1.0 · Clickdummy");
    ui.label(widgets::muted(
        t,
        "Nativer FTP-, FTPS- und SFTP-Client in Rust. Open Source unter MIT oder Apache-2.0.",
    ));
    ui.add_space(14.0);
    let mut out = Outcome::Keep;
    footer(ui, |ui| {
        if widgets::primary(ui, t, "Schließen").clicked() {
            out = Outcome::Close;
        }
    });
    out
}

fn header(ui: &mut Ui, t: &Tokens, icon: Icon, color: egui::Color32, title: &str) {
    ui.horizontal(|ui| {
        egui::Frame::new()
            .fill(color.gamma_multiply(0.15))
            .corner_radius(8)
            .inner_margin(Margin::same(6))
            .show(ui, |ui| {
                icons::show(ui, icon, 18.0, color);
            });
        ui.add_space(4.0);
        ui.label(RichText::new(title).size(17.0).strong().color(t.text));
    });
    ui.add_space(10.0);
}

fn footer(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.with_layout(Layout::right_to_left(Align::Center), add);
}

fn notice(ui: &mut Ui, t: &Tokens, icon: Icon, color: egui::Color32, text: &str) {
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

fn file_card(ui: &mut Ui, t: &Tokens, title: &str, n: &Node, newer: bool) {
    egui::Frame::new()
        .fill(t.surface_alt)
        .corner_radius(t.r_small())
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(widgets::muted(t, title).size(11.5));
            ui.label(RichText::new(mock::human_size(n.total_size())).strong());
            ui.horizontal(|ui| {
                ui.label(widgets::muted(t, &n.modified));
                if newer {
                    widgets::badge(ui, t, "neuer", t.success);
                }
            });
        });
}
