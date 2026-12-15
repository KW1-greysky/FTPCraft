//! Folder pairs (#3): the list of a server's pairs (publish, open, edit, delete) and the
//! editor. Every change runs a `pair.*` engine command.

use egui::{Align, Layout, Margin, RichText, TextEdit, Ui, vec2};
use ftpcraft_core::FolderPair;
use ftpcraft_engine::Conn;
use ftpcraft_i18n::{fmt_datetime, tr, trf};
use serde_json::json;

use crate::app::{App, Dialog};
use crate::dialogs::{Outcome, W_LARGE, W_MEDIUM, footer, header, notice};
use crate::icons::Icon;
use crate::theme::Tokens;
use crate::widgets;

/// A pair being edited; `id` 0 = new.
#[derive(Clone, Debug)]
pub struct PairDraft {
    pub site: u32,
    pub id: u32,
    pub name: String,
    pub local: String,
    pub remote: String,
    /// Use the exclusion list from the settings.
    pub default_exclude: bool,
    /// Own exclusions, separated by commas or lines.
    pub exclude: String,
    pub sizes_only: bool,
    pub delete: bool,
    pub open_on_connect: bool,
    pub error: Option<String>,
}

impl PairDraft {
    pub fn from_pair(site: u32, p: &FolderPair) -> Self {
        Self {
            site,
            id: p.id,
            name: p.name.clone(),
            local: p.local.clone(),
            remote: p.remote.clone(),
            default_exclude: p.exclude.is_none(),
            exclude: p.exclude.clone().unwrap_or_default().join(", "),
            sizes_only: p.sizes_only,
            delete: p.delete,
            open_on_connect: p.open_on_connect,
            error: None,
        }
    }

    fn to_json(&self) -> serde_json::Value {
        let exclude = (!self.default_exclude).then(|| {
            self.exclude
                .split([',', '\n'])
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .collect::<Vec<_>>()
        });
        json!({
            "id": self.id,
            "name": self.name.trim(),
            "local": self.local.trim(),
            "remote": self.remote.trim(),
            "exclude": exclude,
            "sizesOnly": self.sizes_only,
            "delete": self.delete,
            "openOnConnect": self.open_on_connect,
        })
    }
}

impl App {
    /// The saved server the active tab is connected to (pairs belong to it).
    pub(crate) fn tab_site_id(&self) -> Option<u32> {
        match &self.s.tab.conn {
            Conn::Online { site } if site.id != 0 && self.s.site(site.id).is_some() => Some(site.id),
            _ => None,
        }
    }

    pub(crate) fn pairs_of(&self, site: u32) -> Vec<FolderPair> {
        self.s.site(site).map(|x| x.pairs.clone()).unwrap_or_default()
    }

    /// A draft from the folders the panes show now.
    pub(crate) fn pair_draft_current(&self) -> Option<PairDraft> {
        let site = self.tab_site_id()?;
        let mut p = FolderPair::new(0);
        p.local = self.s.tab.local.path.to_string();
        p.remote = self.s.tab.remote.path.to_string();
        p.name = self.s.tab.local.path.name().unwrap_or("/").to_string();
        Some(PairDraft::from_pair(site, &p))
    }

    /// Ctrl+Shift+P / the Publish button without a choice: the only pair, or the one whose
    /// local folder is open; otherwise the list to choose from.
    pub(crate) fn publish_default(&mut self) {
        let Some(site) = self.tab_site_id() else { return };
        let pairs = self.pairs_of(site);
        let here = self.s.tab.local.path.to_string();
        let pick = match pairs.as_slice() {
            [one] => Some(one.id),
            _ => pairs.iter().find(|p| p.local == here).map(|p| p.id),
        };
        match pick {
            Some(id) => {
                self.exec("pair.publish", json!({ "id": id }));
            }
            None => self.dialog = Some(pairs_dialog(site)),
        }
    }

    /// "Publish" in the server pane's header, when the connected server has pairs: one pair
    /// publishes directly, several open a menu (publish one, or open its folders).
    pub(crate) fn publish_button(&mut self, ui: &mut Ui, t: &Tokens) {
        let Some(site) = self.tab_site_id() else { return };
        let pairs = self.pairs_of(site);
        if pairs.is_empty() {
            return;
        }
        let enabled = !self.s.demo;
        let tip = format!(
            "{} ({})",
            tr("Upload what changed in the folder pair, with a preview first"),
            crate::app::shortcut_text("Cmd+Shift+P")
        );
        let text = RichText::new(tr("Publish")).color(if enabled { t.accent } else { t.text_muted }).strong();
        if let [one] = pairs.as_slice() {
            let r = ui.add_enabled(enabled, egui::Button::new(text)).on_hover_text(tip);
            if r.clicked() {
                self.exec("pair.publish", json!({ "id": one.id }));
            }
            return;
        }
        let mut chosen: Option<(&'static str, u32)> = None;
        ui.add_enabled_ui(enabled, |ui| {
            ui.menu_button(text, |ui| {
                ui.set_min_width(240.0);
                for p in &pairs {
                    if ui.button(trf("Publish “{name}”", &[("name", &p.name)])).clicked() {
                        chosen = Some(("pair.publish", p.id));
                        ui.close();
                    }
                }
                ui.separator();
                for p in &pairs {
                    if ui.button(trf("Open “{name}”", &[("name", &p.name)])).clicked() {
                        chosen = Some(("pair.open", p.id));
                        ui.close();
                    }
                }
                ui.separator();
                if ui.button(tr("Folder pairs…")).clicked() {
                    chosen = Some(("manage", site));
                    ui.close();
                }
            })
            .response
            .on_hover_text(tip);
        });
        match chosen {
            Some(("manage", site)) => self.dialog = Some(pairs_dialog(site)),
            Some((cmd, id)) => {
                self.exec(cmd, json!({ "id": id }));
            }
            None => {}
        }
    }

    pub(crate) fn pairs_dialog(&mut self, ui: &mut Ui, t: &Tokens, d: &mut Dialog) -> Outcome {
        let Dialog::Pairs {
            site,
            confirm_delete,
            error,
        } = d
        else {
            return Outcome::Close;
        };
        let site = *site;
        let Some(server) = self.s.site(site).map(|x| x.name.clone()) else {
            return Outcome::Close;
        };
        let pairs = self.pairs_of(site);
        let here = self.tab_site_id() == Some(site);
        let can_publish = here && !self.s.demo;
        ui.set_width(W_LARGE);
        header(ui, t, Icon::Upload, t.accent, &trf("Folder pairs – {server}", &[("server", &server)]));
        ui.label(widgets::muted(
            t,
            tr("Publish compares the local folder with the server folder and shows what would be uploaded. Nothing is uploaded before you confirm."),
        ));
        ui.add_space(8.0);
        enum Act {
            Publish(u32),
            Open(u32),
            Edit(FolderPair),
            Delete(u32),
        }
        let mut act = None;
        if pairs.is_empty() {
            notice(
                ui,
                t,
                Icon::Folder,
                t.accent,
                tr("No folder pairs yet. Open the matching folders on both sides and save them as a pair."),
            );
        }
        egui::ScrollArea::vertical()
            .max_height(360.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for p in &pairs {
                    egui::Frame::new()
                        .fill(t.surface_alt)
                        .corner_radius(t.r_small())
                        .inner_margin(Margin::same(10))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&p.name).strong());
                                if p.open_on_connect {
                                    widgets::badge(ui, t, tr("opens on connect"), t.accent);
                                }
                                if p.delete {
                                    widgets::badge(ui, t, tr("deletes on the server"), t.danger);
                                }
                            });
                            ui.label(widgets::muted(t, format!("{}  »  {}", p.local, p.remote)));
                            let last = match p.last_published {
                                Some(ts) => trf(
                                    "Last published {when} ({count} items)",
                                    &[("when", &fmt_datetime(&ts)), ("count", &p.last_count.to_string())],
                                ),
                                None => tr("Not published yet").to_string(),
                            };
                            ui.label(widgets::muted(t, last).size(11.5));
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                let publish = ui
                                    .add_enabled_ui(can_publish, |ui| widgets::primary(ui, t, tr("Publish")))
                                    .inner;
                                if publish.clicked() {
                                    act = Some(Act::Publish(p.id));
                                }
                                if ui
                                    .add_enabled_ui(here, |ui| widgets::secondary(ui, t, tr("Open folders")))
                                    .inner
                                    .clicked()
                                {
                                    act = Some(Act::Open(p.id));
                                }
                                if widgets::secondary(ui, t, tr("Edit…")).clicked() {
                                    act = Some(Act::Edit(p.clone()));
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if *confirm_delete == Some(p.id) {
                                        if widgets::danger(ui, t, tr("Delete pair")).clicked() {
                                            act = Some(Act::Delete(p.id));
                                        }
                                    } else if widgets::secondary(ui, t, tr("Delete…")).clicked() {
                                        *confirm_delete = Some(p.id);
                                    }
                                });
                            });
                        });
                    ui.add_space(6.0);
                }
            });
        if !here {
            ui.label(widgets::muted(t, tr("Connect to this server to publish or open a pair.")).size(11.5));
        }
        if let Some(e) = error.as_ref() {
            ui.label(RichText::new(e).color(t.danger).size(12.0));
        }
        let mut out = Outcome::Keep;
        footer(ui, |ui| {
            if widgets::secondary(ui, t, tr("Close")).clicked() {
                out = Outcome::Close;
            }
            let add = ui
                .add_enabled_ui(here && pairs.len() < ftpcraft_engine::pairs::MAX_PAIRS, |ui| {
                    widgets::secondary(ui, t, tr("Save current folders…"))
                })
                .inner;
            if add.clicked()
                && let Some(draft) = self.pair_draft_current()
            {
                self.dialog = Some(Dialog::PairEditor(draft));
                out = Outcome::Close;
            }
        });
        match act {
            Some(Act::Publish(id)) => match self.s.execute("pair.publish", &json!({ "id": id })) {
                // The preview opens once the comparison is done.
                Ok(_) => out = Outcome::Close,
                Err(e) => *error = Some(e.0),
            },
            Some(Act::Open(id)) => match self.s.execute("pair.open", &json!({ "id": id })) {
                Ok(_) => out = Outcome::Close,
                Err(e) => *error = Some(e.0),
            },
            Some(Act::Edit(p)) => {
                self.dialog = Some(Dialog::PairEditor(PairDraft::from_pair(site, &p)));
                out = Outcome::Close;
            }
            Some(Act::Delete(id)) => {
                match self.s.execute("pair.delete", &json!({ "site": site, "id": id })) {
                    Ok(_) => *error = None,
                    Err(e) => *error = Some(e.0),
                }
                *confirm_delete = None;
            }
            None => {}
        }
        out
    }

    pub(crate) fn pair_editor(&mut self, ui: &mut Ui, t: &Tokens, d: &mut Dialog) -> Outcome {
        let Dialog::PairEditor(draft) = d else {
            return Outcome::Close;
        };
        ui.set_width(W_MEDIUM);
        let title = if draft.id == 0 { tr("New folder pair") } else { tr("Edit folder pair") };
        header(ui, t, Icon::Folder, t.accent, title);
        egui::Grid::new("pair-grid")
            .num_columns(2)
            .spacing(vec2(14.0, 10.0))
            .min_col_width(110.0)
            .show(ui, |ui| {
                // Hints double as the fields' accessible names (screen readers).
                ui.label(tr("Name"));
                ui.add(
                    TextEdit::singleline(&mut draft.name)
                        .hint_text(tr("Name"))
                        .desired_width(f32::INFINITY),
                );
                ui.end_row();
                ui.label(tr("Local folder"));
                ui.add(
                    TextEdit::singleline(&mut draft.local)
                        .hint_text(tr("Local folder"))
                        .desired_width(f32::INFINITY),
                );
                ui.end_row();
                ui.label(tr("Server folder"));
                ui.add(
                    TextEdit::singleline(&mut draft.remote)
                        .hint_text(tr("Server folder"))
                        .desired_width(f32::INFINITY),
                );
                ui.end_row();
            });
        ui.add_space(10.0);
        ui.label(tr("Compare by"));
        ui.radio_value(&mut draft.sizes_only, false, tr("Size and modification time"));
        ui.radio_value(&mut draft.sizes_only, true, tr("Size only (for servers with unreliable times)"));
        ui.add_space(8.0);
        ui.checkbox(&mut draft.default_exclude, tr("Skip the names from the settings"));
        if draft.default_exclude {
            let ex = self.s.settings.sync_exclude.join(", ");
            ui.label(widgets::muted(t, if ex.is_empty() { "—".to_string() } else { ex }).size(11.5));
        } else {
            ui.add(
                TextEdit::singleline(&mut draft.exclude)
                    .hint_text("node_modules, .git, *.log")
                    .desired_width(f32::INFINITY),
            );
            ui.label(widgets::muted(t, tr("Names to skip, separated by commas; * and ? work.")).size(11.5));
        }
        ui.add_space(8.0);
        ui.checkbox(&mut draft.open_on_connect, tr("Open these folders when connecting"));
        ui.checkbox(&mut draft.delete, tr("Delete on the server what is not in the local folder"));
        if draft.delete {
            notice(
                ui,
                t,
                Icon::Warning,
                t.warning,
                tr("Deletions are shown in the preview and need a second confirmation."),
            );
        }
        if let Some(e) = &draft.error {
            ui.add_space(6.0);
            ui.label(RichText::new(e).color(t.danger).size(12.0));
        }
        let mut out = Outcome::Keep;
        let mut save = false;
        footer(ui, |ui| {
            if widgets::primary(ui, t, tr("Save")).clicked() {
                save = true;
            }
            if widgets::secondary(ui, t, tr("Cancel")).clicked() {
                self.dialog = Some(pairs_dialog(draft.site));
                out = Outcome::Close;
            }
        });
        if save {
            let r = self
                .s
                .execute("pair.save", &json!({ "site": draft.site, "pair": draft.to_json() }));
            match r {
                Ok(_) => {
                    self.dialog = Some(pairs_dialog(draft.site));
                    out = Outcome::Close;
                }
                Err(e) => draft.error = Some(e.0),
            }
        }
        out
    }
}

pub(crate) fn pairs_dialog(site: u32) -> Dialog {
    Dialog::Pairs {
        site,
        confirm_delete: None,
        error: None,
    }
}
