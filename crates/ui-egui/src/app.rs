//! UI state around an engine [`Session`]. Engine state changes only through
//! [`App::exec`] (engine commands); this file adds UI-only commands, menus and dialogs.

use ftpcraft_core::{Entry, Protocol, Site, VPath};
use ftpcraft_engine::{ConflictChoice, Event, Session, Side, TState};
use ftpcraft_i18n::{Lang, tr, trf};
use serde_json::{Value as Json, json};

use crate::theme::ThemeMode;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BottomTab {
    Queue,
    Failed,
    Done,
    /// Server files open in a local editor.
    Edits,
    Log,
}

#[derive(Clone, Debug)]
pub struct SiteDraft {
    pub site: Site,
    pub password: String,
    /// Put the password into the system keychain.
    pub save_password: bool,
    pub is_new: bool,
    pub error: Option<String>,
}

#[derive(Clone, Debug)]
pub enum Dialog {
    /// The update settings on their own, opened from the Help menu.
    Updates,
    /// Asked once: may FTPCraft look for updates on its own?
    UpdateConsent,
    /// What the newer release brings.
    Update,
    /// The previous version is back; stays until the user closes it.
    UpdateFailed,
    /// `retry` is the command (and params) to run again with `trust` set.
    HostKey {
        retry: (String, Json),
        host: String,
        port: u16,
        key_type: String,
        fingerprint: String,
    },
    /// Ask for a password or key passphrase, then run `retry` again with `password` set.
    Password {
        retry: (String, Json),
        host: String,
        user: String,
        failed: bool,
        passphrase: bool,
        input: String,
        save: bool,
    },
    /// Unlock the password vault, then run `retry` again (if any).
    VaultUnlock {
        retry: Option<(String, Json)>,
        input: String,
        error: Option<String>,
    },
    /// Create the vault (`change: false`) or set a new master password (`change: true`).
    VaultSetup {
        change: bool,
        input: String,
        repeat: String,
        error: Option<String>,
    },
    SiteEditor(SiteDraft),
    DeleteSite {
        id: u32,
        name: String,
    },
    Conflict {
        side: Side,
        pending: Vec<String>,
        /// Folders the question is about; `None` = the two open ones.
        place: Option<ConflictPlace>,
        choice: ConflictChoice,
        apply_all: bool,
    },
    Delete {
        side: Side,
        names: Vec<String>,
    },
    Rename {
        side: Side,
        old: String,
        new: String,
        error: Option<String>,
    },
    NewFolder {
        side: Side,
        name: String,
        error: Option<String>,
    },
    /// New empty file; `open` opens it afterwards (server: editor, local: default program).
    NewFile {
        side: Side,
        name: String,
        open: bool,
        error: Option<String>,
    },
    Permissions {
        side: Side,
        name: String,
        /// rwx for owner, group, others.
        bits: [bool; 9],
        /// setuid, setgid, sticky (kept as they were, editable via the number).
        special: u32,
        /// The numeric value as typed; follows the checkboxes and vice versa.
        text: String,
        is_dir: bool,
        recursive: bool,
        /// "all", "files" or "dirs" (for `recursive`).
        apply: &'static str,
        error: Option<String>,
    },
    Settings,
    About,
    /// An edited file changed on the server; nothing was uploaded.
    EditConflict {
        id: u64,
        name: String,
        server: String,
        deleted: bool,
    },
    /// Stop editing although changes were not uploaded?
    EditStop {
        id: u64,
        name: String,
    },
    /// Quit although edited files have changes that are not on the server?
    QuitUnsaved {
        count: usize,
        /// Deletions that have not finished.
        deletes: usize,
    },
    /// Choose direction and options, then compare (`sync.plan`).
    SyncSetup {
        upload: bool,
        sizes_only: bool,
        delete: bool,
    },
    /// The plan: tick what should happen, then run it.
    SyncPreview {
        id: u64,
        chosen: Vec<bool>,
        /// Second step when deletions are ticked.
        confirm_delete: bool,
    },
    /// Import servers from FileZilla: file, preview with boxes, passwords yes/no.
    Import(ImportDraft),
    /// The folder pairs of a server.
    Pairs {
        site: u32,
        /// Pair whose "Delete" was clicked once (second click deletes).
        confirm_delete: Option<u32>,
        error: Option<String>,
    },
    PairEditor(crate::pairs::PairDraft),
}

#[derive(Clone, Debug, Default)]
pub struct ImportDraft {
    /// Path as typed.
    pub path: String,
    /// Site manager files found on this computer.
    pub found: Vec<String>,
    /// Rows from `site.importPreview` (`None` = not loaded yet).
    pub rows: Option<Vec<Json>>,
    pub chosen: Vec<bool>,
    pub passwords: bool,
    pub error: Option<String>,
}

impl ImportDraft {
    /// Load the preview of `path` (errors are shown in the dialog).
    pub fn load(&mut self, s: &mut ftpcraft_engine::Session) {
        self.rows = None;
        self.error = None;
        match s.execute("site.importPreview", &json!({ "path": self.path.trim() })) {
            Ok(v) => self.show(v["servers"].as_array().cloned().unwrap_or_default()),
            Err(e) => self.error = Some(e.0),
        }
    }

    /// Show these rows, with the importable ones that are not there yet ticked.
    pub fn show(&mut self, rows: Vec<Json>) {
        self.chosen = rows
            .iter()
            .map(|r| r["supported"] == true && r["duplicate"] == false)
            .collect();
        self.rows = Some(rows);
    }
}

#[derive(Clone, Debug, Default)]
pub struct Palette {
    pub query: String,
    pub selected: usize,
}

pub struct QuickConnect {
    pub protocol: Protocol,
    pub host: String,
    pub user: String,
    pub password: String,
    pub port: String,
}

/// Where a transfer met names that already exist.
#[derive(Clone, Debug)]
pub struct ConflictPlace {
    pub source: String,
    pub to: String,
    /// The entries in `to` that are in the way.
    pub existing: Vec<Entry>,
}

/// What a drag carries between panes.
#[derive(Clone, Debug)]
pub struct Drag {
    pub from: Side,
    pub names: Vec<String>,
    /// Folder row under the pointer: the drop goes in there, not into the open folder.
    pub into: Option<VPath>,
}

/// A UI-only command (menus, palette, shortcuts).
pub struct UiCommand {
    pub id: &'static str,
    pub label: &'static str,
    pub shortcut: Option<&'static str>,
}

const fn u(id: &'static str, label: &'static str, shortcut: Option<&'static str>) -> UiCommand {
    UiCommand { id, label, shortcut }
}

pub static UI_COMMANDS: &[UiCommand] = &[
    u("app.palette", "Search commands…", Some("Cmd+K")),
    u("app.settings", "Settings…", Some("Cmd+,")),
    u("app.updates", "Check for updates…", None),
    u("app.about", "About FTPCraft", None),
    u("app.quit", "Quit", Some("Cmd+Q")),
    u("site.new", "New server…", Some("Cmd+N")),
    u("site.edit", "Edit server…", None),
    u("site.importFileZilla", "Import from FileZilla…", None),
    u("file.copyPath", "Copy path", None),
    u("sync.setup", "Synchronize…", None),
    u("pairs.publish", "Publish", Some("Cmd+Shift+P")),
    u("pairs.new", "Save current folders as folder pair…", None),
    u("pairs.manage", "Folder pairs…", None),
    u("view.toggleSidebar", "Toggle server list", Some("Cmd+B")),
    u("view.toggleQueue", "Toggle transfer queue", Some("Cmd+J")),
    u("view.showLog", "Show log", None),
    u("view.themeSystem", "Theme: System", None),
    u("view.themeLight", "Theme: Light", None),
    u("view.themeDark", "Theme: Dark", None),
];

/// Menu bar layout; `-` is a separator. Ids come from the engine or [`UI_COMMANDS`].
pub static MENUS: &[(&str, &[&str])] = &[
    (
        "File",
        &[
            "file.preview",
            "file.edit",
            "file.open",
            "file.reveal",
            "-",
            "file.mkdir",
            "file.create",
            "file.rename",
            "file.delete",
            "file.chmod",
            "file.copyPath",
            "-",
            "app.settings",
            "-",
            "app.quit",
        ],
    ),
    (
        "Server",
        &[
            "site.new",
            "site.edit",
            "site.importFileZilla",
            "-",
            "pairs.publish",
            "pairs.new",
            "pairs.manage",
            "-",
            "site.reconnect",
            "site.disconnect",
        ],
    ),
    (
        "Transfer",
        &[
            "transfer.upload",
            "transfer.download",
            "sync.setup",
            "-",
            "queue.pauseAll",
            "queue.resumeAll",
            "queue.retryFailed",
            "queue.clearDone",
        ],
    ),
    (
        "View",
        &[
            "pane.refresh",
            "pane.up",
            "-",
            "view.toggleSidebar",
            "view.toggleQueue",
            "view.showLog",
            "view.toggleHidden",
            "-",
            "compare.toggle",
            "compare.onlyDifferences",
            "browse.sync",
            "-",
            "view.themeSystem",
            "view.themeLight",
            "view.themeDark",
        ],
    ),
    ("Help", &["app.palette", "-", "app.updates", "app.about"]),
];

/// English label and shortcut of any command id.
pub fn command_meta(id: &str) -> Option<(&'static str, Option<&'static str>)> {
    if let Some(c) = UI_COMMANDS.iter().find(|c| c.id == id) {
        return Some((c.label, c.shortcut));
    }
    let c = ftpcraft_engine::cmd::find(id)?;
    // Menu wording differs from the API label where the menu opens a dialog.
    let label = match c.id {
        "file.mkdir" => "New folder…",
        "file.create" => "New file…",
        "file.rename" => "Rename…",
        "file.delete" => "Delete…",
        "file.chmod" => "Change permissions…",
        _ => c.label,
    };
    Some((label, c.shortcut))
}

/// Shortcut text for the running platform and language.
pub fn shortcut_text(s: &str) -> String {
    if cfg!(target_os = "macos") {
        // Words, not ⌘⌃⇧⌥: the bundled fonts have no glyphs for them.
        let s = s.replace("Del", "Cmd+Backspace").replace("Alt", "Option");
        if ftpcraft_i18n::lang() == Lang::De {
            s.replace("Shift", "Umschalt")
                .replace("Backspace", "Rücktaste")
                .replace("Space", "Leertaste")
                .replace("PageUp", "Bild↑")
                .replace("PageDown", "Bild↓")
        } else {
            s
        }
    } else if ftpcraft_i18n::lang() == Lang::De {
        s.replace("Cmd", "Strg")
            .replace("Ctrl", "Strg")
            .replace("Shift", "Umschalt")
            .replace("Del", "Entf")
            .replace("Backspace", "Rücktaste")
            .replace("Space", "Leertaste")
            .replace("PageUp", "Bild↑")
            .replace("PageDown", "Bild↓")
    } else {
        s.replace("Cmd", "Ctrl")
    }
}

/// A tab held with the mouse in the tab bar.
#[derive(Clone, Copy, Debug)]
pub struct TabDrag {
    pub id: u32,
    /// Pointer x minus the tab's left edge where the mouse went down: the tab stays under
    /// the same spot of the pointer.
    pub grab: f32,
    /// Esc pressed: the tabs go back, the drop does nothing.
    pub cancelled: bool,
}

pub struct App {
    pub s: Session,
    pub theme: ThemeMode,
    pub lang: Lang,
    pub site_filter: String,
    pub tab: BottomTab,
    pub dialog: Option<Dialog>,
    pub palette: Option<Palette>,
    pub quick: QuickConnect,
    pub sidebar_open: bool,
    pub queue_open: bool,
    pub drag: Option<Drag>,
    /// A tab being dragged to a new place in the tab bar.
    pub tab_drag: Option<TabDrag>,
    pub(crate) swipe: crate::swipe::Swipe,
    /// A swipe on the trackpad in this frame.
    pub(crate) swiped: Option<crate::swipe::Swiped>,
    pub notice: Option<(String, f64)>,
    pub quit_requested: bool,
    /// The user agreed to quit although edited files have unsaved changes.
    pub quit_confirmed: bool,
    /// Sync exclusions as typed in the settings dialog (while it is open).
    pub exclude_buf: Option<String>,
    /// Draw our own title bar and window controls instead of the system frame.
    pub custom_frame: bool,
    /// The menus are in the system menu bar (macOS), not inside the window.
    pub native_menu: bool,
    /// Measured width of the quick-connect card, used to centre it.
    pub qc_width: f32,
    /// Keyboard cursor per pane (local, remote): the row arrow keys move from.
    pub cursor: [Option<String>; 2],
    /// Type-ahead: letters typed so far and when the last one came.
    pub type_ahead: (String, f64),
    /// Row to scroll into view after a keyboard move.
    pub scroll_to: Option<(Side, usize)>,
    /// Last scroll offset of each file list (to scroll only when needed).
    pub scroll_off: [f32; 2],
    /// Text to put on the clipboard this frame.
    pub clipboard: Option<String>,
    /// Last saved GUI preferences, to save only on change.
    pub saved_prefs: Json,
    /// Tab shown in the last frame; on a switch the per-pane UI state starts fresh.
    pub seen_tab: u32,
    /// Text lines or picture of the open quick preview.
    pub(crate) preview_view: Option<crate::preview::View>,
    /// Just updated and not yet confirmed to the previous version: save nothing.
    pub unconfirmed: bool,
    /// Filled when the app closes to install an update.
    pub handover: crate::Handover,
}

impl App {
    pub fn new(s: Session, theme: ThemeMode, lang: Lang) -> Self {
        ftpcraft_i18n::set_lang(lang);
        Self {
            s,
            theme,
            lang,
            site_filter: String::new(),
            tab: BottomTab::Queue,
            dialog: None,
            palette: None,
            quick: QuickConnect {
                protocol: Protocol::Sftp,
                host: String::new(),
                user: String::new(),
                password: String::new(),
                port: String::new(),
            },
            sidebar_open: true,
            queue_open: true,
            drag: None,
            tab_drag: None,
            swipe: Default::default(),
            swiped: None,
            notice: None,
            quit_requested: false,
            quit_confirmed: false,
            exclude_buf: None,
            native_menu: false,
            custom_frame: true,
            qc_width: 0.0,
            cursor: [None, None],
            type_ahead: (String::new(), 0.0),
            scroll_to: None,
            scroll_off: [0.0, 0.0],
            clipboard: None,
            saved_prefs: Json::Null,
            seen_tab: 0,
            preview_view: None,
            unconfirmed: false,
            handover: Default::default(),
        }
    }

    /// Keyboard cursor, type-ahead and scroll positions belong to the panes of one tab.
    pub fn follow_tab_switch(&mut self) {
        if self.s.active_tab != self.seen_tab {
            self.seen_tab = self.s.active_tab;
            self.cursor = [None, None];
            self.type_ahead.0.clear();
            self.scroll_to = None;
            self.scroll_off = [0.0, 0.0];
            self.drag = None;
            // The preview shows a file of the tab that was left.
            if self.s.preview.as_ref().is_some_and(|p| p.tab != self.s.active_tab) {
                self.exec("preview.close", json!({}));
            }
        }
    }

    /// A question from a background tab: show that tab, so it is clear what is asked.
    fn show_tab_of(&mut self, params: &Json) {
        if let Some(id) = params.get("tab").and_then(Json::as_u64)
            && id != u64::from(self.s.active_tab)
        {
            self.exec("tab.select", json!({"tab": id}));
        }
    }

    fn prefs(&self) -> Json {
        let theme = match self.theme {
            ThemeMode::System => "system",
            ThemeMode::Light => "light",
            ThemeMode::Dark => "dark",
        };
        let lang = match self.lang {
            Lang::De => "de",
            Lang::En => "en",
        };
        json!({"theme": theme, "lang": lang, "sidebarOpen": self.sidebar_open, "queueOpen": self.queue_open})
    }

    /// Take theme, language and panel visibility from the saved settings.
    /// Command-line options (`theme`, `lang` when given) win.
    pub fn load_prefs(&mut self, theme_forced: bool, lang_forced: bool) {
        let ui = self.s.settings.ui.clone();
        if !theme_forced {
            match ui["theme"].as_str() {
                Some("light") => self.theme = ThemeMode::Light,
                Some("dark") => self.theme = ThemeMode::Dark,
                Some("system") => self.theme = ThemeMode::System,
                _ => {}
            }
        }
        if !lang_forced {
            match ui["lang"].as_str() {
                Some("de") => self.lang = Lang::De,
                Some("en") => self.lang = Lang::En,
                _ => {}
            }
            ftpcraft_i18n::set_lang(self.lang);
        }
        if let Some(b) = ui["sidebarOpen"].as_bool() {
            self.sidebar_open = b;
        }
        if let Some(b) = ui["queueOpen"].as_bool() {
            self.queue_open = b;
        }
        self.saved_prefs = self.prefs();
    }

    /// Save GUI preferences when they changed (not in demo mode).
    pub fn save_ui_prefs(&mut self) {
        if self.unconfirmed {
            return;
        }
        if self.s.demo {
            return;
        }
        let now = self.prefs();
        if now != self.saved_prefs {
            self.saved_prefs = now.clone();
            let _ = self.s.execute("settings.set", &json!({ "ui": now }));
        }
    }

    pub fn notify(&mut self, text: impl Into<String>) {
        self.notice = Some((text.into(), self.s.now + 5.0));
    }

    /// Focus a pane through the `pane.focus` command, so the CLI and MCP see the same state.
    pub(crate) fn focus(&mut self, side: Side) {
        if self.s.tab.focus != side {
            self.exec("pane.focus", json!({ "side": side }));
        }
    }

    /// Run an engine command. Errors are shown in the status bar; results that need a
    /// follow-up (host key, conflicts) open the matching dialog.
    pub fn exec(&mut self, id: &str, params: Json) -> Option<Json> {
        match self.s.execute(id, &params) {
            Ok(v) => {
                self.follow_up(id, &params, &v);
                Some(v)
            }
            Err(e) => {
                self.notify(e.0);
                None
            }
        }
    }

    fn follow_up(&mut self, id: &str, params: &Json, v: &Json) {
        let _ = params;
        if id == "file.edit" {
            self.tab = BottomTab::Edits;
            self.queue_open = true;
        }
        if id == "sync.plan" || id == "sync.run" {
            self.tab = BottomTab::Queue;
            self.queue_open = true;
        }
        if id == "edit.stop"
            && v["status"] == "unsaved"
            && let Some(eid) = v["id"].as_u64()
        {
            let name = self
                .s
                .edits
                .iter()
                .find(|e| e.id == eid)
                .map(|e| e.name.clone())
                .unwrap_or_default();
            self.dialog = Some(Dialog::EditStop { id: eid, name });
            return;
        }
        if let Some(c) = v.get("conflicts").and_then(Json::as_array)
            && !c.is_empty()
        {
            let side = serde_json::from_value(v["side"].clone()).unwrap_or(Side::Local);
            let pending = c.iter().filter_map(|n| n.as_str().map(String::from)).collect();
            let text = |key: &str| v[key].as_str().map(String::from);
            let place = match (text("source"), text("to")) {
                (Some(source), Some(to)) => Some(ConflictPlace {
                    source,
                    to,
                    existing: serde_json::from_value(v["existing"].clone()).unwrap_or_default(),
                }),
                _ => None,
            };
            self.dialog = Some(Dialog::Conflict {
                side,
                pending,
                place,
                choice: ConflictChoice::Overwrite,
                apply_all: false,
            });
        }
        if v.get("queued").and_then(Json::as_u64).is_some_and(|n| n > 0) {
            self.tab = BottomTab::Queue;
            self.queue_open = true;
        }
    }

    /// Close the window so the downloaded version can take this one's place.
    pub fn restart_for_update(&mut self) {
        let Some(staged) = self.s.update_take_staged() else {
            return;
        };
        if let Ok(mut slot) = self.handover.lock() {
            *slot = Some(staged);
            // The user chose to restart, knowing what gets lost.
            self.quit_confirmed = true;
            self.quit_requested = true;
            self.dialog = None;
        }
    }

    /// Help > Check for updates. Looks at once only if the update question was answered:
    /// this command is also reachable from the control channel, which must not answer it.
    fn show_updates(&mut self) {
        if matches!(self.s.update.status, ftpcraft_engine::UpdateStatus::Available { .. }) {
            self.dialog = Some(Dialog::Update);
            return;
        }
        self.dialog = Some(Dialog::Updates);
        if self.enabled("update.check") {
            self.exec("update.check", json!({}));
        }
    }

    /// Deletions still waiting or running: quitting would leave them half done.
    fn running_deletes(&self) -> usize {
        self.s
            .transfers
            .iter()
            .filter(|t| t.delete.is_some() && matches!(t.state, TState::Queued | TState::Running))
            .count()
    }

    /// The window is about to close: ask first if edited files have unsaved changes.
    /// Returns true if closing may go on.
    pub fn may_quit(&mut self) -> bool {
        let count = self.s.unsaved_edits();
        let deletes = self.running_deletes();
        // The demo has no real files to lose (and screenshots must be able to close).
        if (count == 0 && deletes == 0) || self.quit_confirmed || self.s.demo {
            return true;
        }
        self.quit_requested = false;
        self.dialog = Some(Dialog::QuitUnsaved { count, deletes });
        false
    }

    /// React to what the engine reported (also from background work): open dialogs,
    /// show errors and notices.
    pub fn handle_events(&mut self) {
        for e in self.s.take_events() {
            match e {
                Event::HostKeyUnknown {
                    command,
                    params,
                    host,
                    port,
                    key_type,
                    fingerprint,
                } => {
                    self.show_tab_of(&params);
                    self.dialog = Some(Dialog::HostKey {
                        retry: (command, params),
                        host,
                        port,
                        key_type,
                        fingerprint,
                    });
                }
                Event::PasswordRequired {
                    command,
                    params,
                    host,
                    user,
                    failed,
                    passphrase,
                } => {
                    self.show_tab_of(&params);
                    self.dialog = Some(Dialog::Password {
                        retry: (command, params),
                        host,
                        user,
                        failed,
                        passphrase,
                        input: String::new(),
                        save: false,
                    });
                }
                Event::VaultLocked { command, params } => {
                    if command.is_some() {
                        self.show_tab_of(&params);
                    }
                    if !matches!(self.dialog, Some(Dialog::VaultUnlock { .. })) {
                        self.dialog = Some(Dialog::VaultUnlock {
                            retry: command.map(|c| (c, params)),
                            input: String::new(),
                            error: None,
                        });
                    }
                }
                Event::EditConflict {
                    id,
                    name,
                    server,
                    deleted,
                } => {
                    self.tab = BottomTab::Edits;
                    self.queue_open = true;
                    self.dialog = Some(Dialog::EditConflict {
                        id,
                        name,
                        server,
                        deleted,
                    });
                }
                Event::SyncPlanned { id } => {
                    if let Some(plan) = self.s.sync_plan(id) {
                        let chosen = plan.body.items.iter().map(|i| i.selected).collect();
                        self.dialog = Some(Dialog::SyncPreview {
                            id,
                            chosen,
                            confirm_delete: false,
                        });
                    }
                }
                Event::TransferPrepared { tab, result } => {
                    // A question must be asked in the tab it is about.
                    if result["conflicts"].as_array().is_some_and(|c| !c.is_empty()) {
                        self.show_tab_of(&json!({ "tab": tab }));
                    }
                    self.follow_up("transfer.prepared", &Json::Null, &result);
                }
                Event::Error { message } => self.notice = Some((message, self.s.now + 10.0)),
                Event::Notice { message } => self.notify(message),
                // Never over another dialog; the settings still offer it.
                Event::UpdateReady => {
                    // Restart at once only while the user is still looking at the progress and
                    // nothing gets lost. Over another dialog nothing happens; the settings
                    // still offer the restart.
                    let watching = matches!(self.dialog, Some(Dialog::Update));
                    if watching && self.s.update_at_risk() == (0, 0) && !self.s.update_server_work() {
                        self.restart_for_update();
                    } else if matches!(self.dialog, None | Some(Dialog::Update | Dialog::Settings)) {
                        self.dialog = Some(Dialog::Update);
                    }
                }
                Event::UpdateAvailable => {
                    if matches!(self.dialog, None | Some(Dialog::Settings | Dialog::Updates)) {
                        self.dialog = Some(Dialog::Update);
                    }
                }
            }
        }
    }

    pub fn transfer(&mut self, from: Side, names: Vec<String>) {
        self.transfer_into(from, names, None);
    }

    /// `into`: the target folder, if it is not the one open on the other side.
    pub fn transfer_into(&mut self, from: Side, names: Vec<String>, into: Option<VPath>) {
        let id = if from == Side::Local {
            "transfer.upload"
        } else {
            "transfer.download"
        };
        let mut params = json!({ "names": names });
        if let Some(to) = into {
            params["to"] = json!(to.to_string());
        }
        self.exec(id, params);
    }

    /// Run any command by id: UI command, dialog-opening engine command, or plain engine command.
    pub fn run(&mut self, id: &str) {
        let side = self.s.tab.focus;
        let selection: Vec<String> = self.s.pane(side).selected.iter().cloned().collect();
        match id {
            "app.palette" => self.palette = Some(Palette::default()),
            "app.settings" => self.dialog = Some(Dialog::Settings),
            "app.updates" => self.show_updates(),
            "app.about" => self.dialog = Some(Dialog::About),
            "app.quit" => self.quit_requested = true,
            "site.importFileZilla" => {
                let found: Vec<String> = self
                    .exec("site.importFind", json!({}))
                    .and_then(|v| v["files"].as_array().cloned())
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|f| f.as_str().map(String::from))
                    .collect();
                let mut d = ImportDraft {
                    path: found.first().cloned().unwrap_or_default(),
                    found,
                    passwords: true,
                    ..ImportDraft::default()
                };
                if !d.path.is_empty() {
                    d.load(&mut self.s);
                }
                self.dialog = Some(Dialog::Import(d));
            }
            "sync.setup" => {
                self.dialog = Some(Dialog::SyncSetup {
                    upload: true,
                    sizes_only: false,
                    delete: false,
                })
            }
            "site.new" => {
                let mut site = Site::new(0);
                site.group = self.s.sites.first().map(|s| s.group.clone()).unwrap_or_default();
                self.dialog = Some(Dialog::SiteEditor(SiteDraft {
                    site,
                    password: String::new(),
                    save_password: true,
                    is_new: true,
                    error: None,
                }));
            }
            "site.edit" => match self.s.selected_site.and_then(|id| self.s.site(id)).cloned() {
                Some(site) => {
                    self.dialog = Some(Dialog::SiteEditor(SiteDraft {
                        site,
                        password: String::new(),
                        save_password: true,
                        is_new: false,
                        error: None,
                    }))
                }
                None => self.notify(tr("No server selected")),
            },
            "file.copyPath" => {
                if let Some(name) = selection.first()
                    && let Ok(p) = self.s.pane(side).path.join(name)
                {
                    let text = p.to_string();
                    self.clipboard = Some(text.clone());
                    self.notify(ftpcraft_i18n::trf("Copied: {path}", &[("path", &text)]));
                }
            }
            "view.toggleSidebar" => self.sidebar_open = !self.sidebar_open,
            "view.toggleQueue" => self.queue_open = !self.queue_open,
            "view.showLog" => {
                self.queue_open = true;
                self.tab = BottomTab::Log;
            }
            "view.themeSystem" => self.theme = ThemeMode::System,
            "view.themeLight" => self.theme = ThemeMode::Light,
            "view.themeDark" => self.theme = ThemeMode::Dark,
            "file.mkdir" => {
                self.dialog = Some(Dialog::NewFolder {
                    side,
                    name: tr("New folder").into(),
                    error: None,
                })
            }
            "pairs.publish" => self.publish_default(),
            "pairs.new" => {
                if let Some(draft) = self.pair_draft_current() {
                    self.dialog = Some(Dialog::PairEditor(draft));
                }
            }
            "pairs.manage" => {
                if let Some(site) = self.tab_site_id().or(self.s.selected_site) {
                    self.dialog = Some(crate::pairs::pairs_dialog(site));
                }
            }
            "file.create" => {
                self.dialog = Some(Dialog::NewFile {
                    side,
                    name: tr("new.txt").into(),
                    open: true,
                    error: None,
                })
            }
            "file.rename" => {
                if let Some(old) = selection.first() {
                    self.dialog = Some(Dialog::Rename {
                        side,
                        old: old.clone(),
                        new: old.clone(),
                        error: None,
                    });
                }
            }
            "file.delete" => {
                if selection.is_empty() {
                    return;
                }
                if self.s.settings.confirm_delete {
                    self.dialog = Some(Dialog::Delete { side, names: selection });
                } else {
                    self.exec("file.delete", json!({"side": side, "names": selection}));
                }
            }
            "file.chmod" => {
                if let Some(name) = selection.first() {
                    let entry = self.s.pane(side).listing.iter().find(|e| &e.name == name).cloned();
                    let mode = entry.as_ref().and_then(|e| e.mode).unwrap_or(0o644);
                    // Only real folders: recursion never follows symbolic links.
                    let is_dir = entry.is_some_and(|e| e.kind == ftpcraft_core::EntryKind::Dir);
                    self.dialog = Some(Dialog::Permissions {
                        side,
                        name: name.clone(),
                        bits: crate::dialogs::mode_bits(mode),
                        special: mode & 0o7000,
                        text: crate::dialogs::mode_text(mode),
                        is_dir,
                        recursive: false,
                        apply: "all",
                        error: None,
                    });
                }
            }
            // Without a history, back goes one level up.
            "pane.back" => {
                self.exec(id, json!({"side": side, "orUp": true}));
            }
            other => {
                self.exec(other, json!({}));
            }
        }
    }

    /// Whether a menu entry / palette item can run right now.
    pub fn enabled(&self, id: &str) -> bool {
        let side = self.s.tab.focus;
        let pane_ok = side == Side::Local || self.s.is_online();
        let has_sel = !self.s.pane(side).selected.is_empty();
        match id {
            "site.edit" => self.s.selected_site.is_some(),
            "sync.setup" => self.s.is_online() && !self.s.demo,
            "pairs.publish" => self
                .tab_site_id()
                .is_some_and(|id| !self.pairs_of(id).is_empty() && !self.s.demo),
            "pairs.new" => self.tab_site_id().is_some(),
            "pairs.manage" => self
                .tab_site_id()
                .or(self.s.selected_site)
                .is_some_and(|id| self.s.site(id).is_some()),
            "file.rename" | "file.delete" | "file.chmod" | "file.copyPath" | "file.preview" => pane_ok && has_sel,
            "file.mkdir" | "file.create" | "pane.refresh" | "pane.up" => pane_ok,
            // Local only, real files only.
            "file.open" => {
                let sel = &self.s.tab.local.selected;
                side == Side::Local
                    && !self.s.demo
                    && sel.len() == 1
                    && sel.iter().next().is_some_and(|n| {
                        self.s.tab.local.listing.iter().any(|e| &e.name == n && !e.is_dir())
                    })
            }
            "file.reveal" => side == Side::Local && !self.s.demo && self.s.tab.local.selected.len() <= 1,
            "transfer.upload" => self.s.is_online() && !self.s.tab.local.selected.is_empty(),
            "transfer.download" => self.s.is_online() && !self.s.tab.remote.selected.is_empty(),
            // One file on the server (also by F4 while the local pane has the focus).
            "file.edit" => {
                let sel = &self.s.tab.remote.selected;
                self.s.is_online()
                    && sel.len() == 1
                    && sel
                        .iter()
                        .all(|n| self.s.tab.remote.listing.iter().any(|e| &e.name == n && !e.is_dir()))
            }
            "browse.sync" => self.s.is_online() || self.s.tab.sync_browse.is_some(),
            "queue.pauseAll" => !self.s.queue_paused,
            "queue.resumeAll" => self.s.queue_paused,
            _ if UI_COMMANDS.iter().any(|c| c.id == id) => true,
            _ => ftpcraft_engine::cmd::find(id).is_some_and(|c| (c.enabled)(&self.s).is_ok()),
        }
    }

    /// What the window shows right now (for the control channel).
    pub fn state_json(&self) -> Json {
        let dialog = self.dialog.as_ref().map(|d| match d {
            Dialog::Updates => "updates",
            Dialog::UpdateConsent => "updateConsent",
            Dialog::Update => "update",
            Dialog::UpdateFailed => "updateFailed",
            Dialog::HostKey { .. } => "hostKey",
            Dialog::Password { .. } => "password",
            Dialog::VaultUnlock { .. } => "vaultUnlock",
            Dialog::VaultSetup { .. } => "vaultSetup",
            Dialog::SiteEditor(_) => "siteEditor",
            Dialog::DeleteSite { .. } => "deleteSite",
            Dialog::Conflict { .. } => "conflict",
            Dialog::Delete { .. } => "delete",
            Dialog::Rename { .. } => "rename",
            Dialog::NewFolder { .. } => "newFolder",
            Dialog::NewFile { .. } => "newFile",
            Dialog::Permissions { .. } => "permissions",
            Dialog::Settings => "settings",
            Dialog::About => "about",
            Dialog::EditConflict { .. } => "editConflict",
            Dialog::EditStop { .. } => "editStop",
            Dialog::QuitUnsaved { .. } => "quitUnsaved",
            Dialog::SyncSetup { .. } => "syncSetup",
            Dialog::SyncPreview { .. } => "syncPreview",
            Dialog::Import(_) => "import",
            Dialog::Pairs { .. } => "pairs",
            Dialog::PairEditor(_) => "pairEditor",
        });
        let mut state = self.s.execute_readonly_state();
        if let Some(o) = state.as_object_mut() {
            o.insert("dialog".into(), json!(dialog));
            o.insert("palette".into(), json!(self.palette.is_some()));
            o.insert(
                "preview".into(),
                json!(self.s.preview.as_ref().map(|p| p.to_json(false))),
            );
            o.insert("notice".into(), json!(self.notice.as_ref().map(|n| n.0.clone())));
            o.insert("focus".into(), json!(self.s.tab.focus));
            o.insert("ui".into(), self.prefs());
        }
        state
    }

    /// Put the demo into a named state for screenshots.
    pub fn apply_scene(&mut self, scene: &str) {
        ftpcraft_engine::demo::scene(&mut self.s, scene);
        match scene {
            "updates" => self.run("app.updates"),
            "quit" => {
                self.dialog = Some(Dialog::QuitUnsaved { count: 2, deletes: 1 });
            }
            "updateconsent" => self.dialog = Some(Dialog::UpdateConsent),
            "updatefailed" => self.dialog = Some(Dialog::UpdateFailed),
            "update" | "updateloading" | "updateready" => {
                self.s.update.install = match scene {
                    "updateloading" => ftpcraft_engine::InstallStatus::Downloading { done: 6, total: 10 },
                    "updateready" => ftpcraft_engine::InstallStatus::Ready,
                    _ => ftpcraft_engine::InstallStatus::None,
                };
                self.s.update.status = ftpcraft_engine::UpdateStatus::Available {
                    version: "9.9.9".into(),
                    date: "2026-01-31".into(),
                    notes: "Example text for this screenshot.\n\n- A first change\n- A second change".into(),
                };
                self.dialog = Some(Dialog::Update);
            }
            "conflict" => {
                self.dialog = Some(Dialog::Conflict {
                    side: Side::Local,
                    pending: vec!["index.html".into()],
                    place: None,
                    choice: ConflictChoice::Overwrite,
                    apply_all: false,
                })
            }
            "hostkey" => {
                self.exec("site.connect", json!({"id": 2}));
            }
            "palette" => {
                self.palette = Some(Palette {
                    query: tr("Connect").chars().take(3).collect::<String>().to_lowercase(),
                    selected: 0,
                })
            }
            "site" => self.run("site.edit"),
            "newfile" => {
                self.focus(Side::Remote);
                self.run("file.create");
                if let Some(Dialog::NewFile { name, .. }) = &mut self.dialog {
                    *name = "robots.txt".into();
                }
            }
            "settings" => self.dialog = Some(Dialog::Settings),
            "delete" => {
                self.focus(Side::Local);
                self.run("file.delete");
            }
            "permissions" => {
                self.exec("pane.select", json!({"side": "remote", "names": ["cgi-bin"]}));
                self.run("file.chmod");
                if let Some(Dialog::Permissions { recursive, .. }) = &mut self.dialog {
                    *recursive = true;
                }
            }
            "jobs" | "jobsdone" => {
                // Permission jobs in the queue (the demo itself runs them instantly).
                use ftpcraft_engine::remote::ChmodScope;
                let job = |id, path: &str, scope, done: f64, state, changed, failed| {
                    let path = ftpcraft_core::VPath::parse(path).unwrap_or_default();
                    ftpcraft_engine::Transfer {
                        id,
                        direction: ftpcraft_engine::Direction::Upload,
                        name: path.name().unwrap_or_default().to_string(),
                        is_dir: true,
                        from: path.to_string(),
                        to: match scope {
                            ChmodScope::Files => format!("644 ({})", tr("files only")),
                            _ => format!("755 ({})", tr("folders only")),
                        },
                        to_dir: path.parent().unwrap_or_default(),
                        size: 0,
                        done,
                        speed: 0.0,
                        state,
                        payload: None,
                        local_path: None,
                        remote_path: None,
                        resume: false,
                        ctl: None,
                        priority: ftpcraft_engine::Priority::Normal,
                        tab: self.s.tab.id,
                        pool_key: None,
                        chmod: Some(ftpcraft_engine::ChmodJob {
                            side: Side::Remote,
                            path,
                            mode: if scope == ChmodScope::Files { 0o644 } else { 0o755 },
                            scope,
                            changed,
                            failed,
                            skipped: 0,
                        }),
                        edit: None,
                        sync: None,
                        delete: None,
                    }
                };
                self.s.transfers.clear();
                self.s.transfers.push(job(901, "/var/www/html/assets", ChmodScope::Files, 1_284.0, TState::Running, 0, 0));
                self.s.transfers.push(job(902, "/var/www/html/images", ChmodScope::Dirs, 0.0, TState::Queued, 0, 0));
                self.s.transfers.push(job(903, "/var/www/html/cgi-bin", ChmodScope::Files, 41.0, TState::Done, 39, 2));
                self.s.queue_paused = false;
                let delete = |id, n: usize, state, deleted: usize, failed| {
                    let mut t = job(id, "/var/www/html/old-shop", ChmodScope::Files, deleted as f64, state, 0, 0);
                    let dir = t.to_dir.clone();
                    let names = (0..n).map(|i| format!("old-shop-{i}")).collect();
                    if n > 1 {
                        t.name = trf("{count} items", &[("count", &n.to_string())]);
                        t.from = dir.to_string();
                    }
                    t.to = String::new();
                    t.chmod = None;
                    t.delete = Some(ftpcraft_engine::delete::DeleteJob {
                        side: Side::Remote,
                        items: vec![(dir, names)],
                        deleted,
                        failed,
                    });
                    t
                };
                self.s.transfers.push(delete(904, 1, TState::Running, 2_310, 0));
                self.s.transfers.push(delete(905, 12, TState::Done, 12, 0));
                self.s.transfers.push(delete(
                    906,
                    3,
                    TState::Failed(trf(
                        "{count} deleted, {failed} failed: {error}",
                        &[("count", "57"), ("failed", "1"), ("error", "permission denied: /var/www/html/x")],
                    )),
                    57,
                    1,
                ));
                self.tab = if scene == "jobsdone" {
                    BottomTab::Done
                } else {
                    BottomTab::Queue
                };
            }
            "tabs" => {
                // Three tabs: online, online elsewhere, still connecting; the log names the server.
                self.exec("tab.new", json!({"site": 3}));
                self.exec("tab.new", json!({"site": 4}));
                self.s.tick(1.0);
                self.exec("tab.new", json!({"site": 5}));
                self.exec("tab.select", json!({"tab": 1}));
                self.tab = BottomTab::Log;
            }
            "log" => self.tab = BottomTab::Log,
            "import" => {
                // Example data only: never the real site manager of this computer.
                let found = ftpcraft_engine::filezilla::parse(ftpcraft_engine::filezilla::DEMO_XML).unwrap_or_default();
                let mut d = ImportDraft {
                    path: "~/.config/filezilla/sitemanager.xml".into(),
                    passwords: true,
                    ..ImportDraft::default()
                };
                d.show(ftpcraft_engine::filezilla::preview(&found, &self.s.sites));
                self.dialog = Some(Dialog::Import(d));
            }
            "reconnect" => {
                ftpcraft_engine::reconnect::demo_lost(&mut self.s);
                self.tab = BottomTab::Log;
            }
            "compare" => {
                self.exec("compare.toggle", json!({"on": true}));
            }
            "syncbrowse" => {
                self.exec("browse.sync", json!({"on": true}));
                self.exec("pane.enter", json!({"side": "local", "name": "assets"}));
            }
            "syncsetup" => self.run("sync.setup"),
            "pairs" => {
                ftpcraft_engine::pairs::demo_pairs(&mut self.s);
                self.run("pairs.manage");
            }
            "publish" => {
                if let Some(id) = ftpcraft_engine::pairs::demo_publish_plan(&mut self.s) {
                    let chosen = self
                        .s
                        .sync_plan(id)
                        .map(|p| p.body.items.iter().map(|i| i.selected).collect())
                        .unwrap_or_default();
                    self.dialog = Some(Dialog::SyncPreview {
                        id,
                        chosen,
                        confirm_delete: false,
                    });
                }
            }
            "paireditor" => {
                ftpcraft_engine::pairs::demo_pairs(&mut self.s);
                if let Some(site) = self.tab_site_id()
                    && let Some(p) = self.pairs_of(site).get(1)
                {
                    self.dialog = Some(Dialog::PairEditor(crate::pairs::PairDraft::from_pair(site, p)));
                }
            }
            "syncpreview" => {
                if let Some(id) = ftpcraft_engine::sync::demo_plan(&mut self.s) {
                    let chosen = self
                        .s
                        .sync_plan(id)
                        .map(|p| p.body.items.iter().map(|i| i.selected).collect())
                        .unwrap_or_default();
                    self.dialog = Some(Dialog::SyncPreview {
                        id,
                        chosen,
                        confirm_delete: false,
                    });
                }
            }
            "edits" | "editconflict" => {
                self.s.queue_paused = false;
                self.tab = BottomTab::Edits;
                if scene == "editconflict" {
                    let e = self
                        .s
                        .edits
                        .iter()
                        .find(|e| matches!(e.state, ftpcraft_engine::edit::EditState::Conflict { .. }));
                    if let Some(e) = e {
                        self.dialog = Some(Dialog::EditConflict {
                            id: e.id,
                            name: e.name.clone(),
                            server: e.server.clone(),
                            deleted: false,
                        });
                    }
                }
            }
            "vault" => {
                self.dialog = Some(Dialog::VaultSetup { change: false, input: String::new(), repeat: String::new(), error: None })
            }
            "unlock" => {
                self.dialog = Some(Dialog::VaultUnlock { retry: None, input: String::new(), error: Some(tr("Wrong master password").into()) })
            }
            "password" => {
                self.dialog = Some(Dialog::Password {
                    retry: ("site.connect".into(), json!({"id": 3})),
                    host: "ftp.example.net".into(),
                    user: "web42".into(),
                    failed: true,
                    passphrase: false,
                    input: String::new(),
                    save: true,
                })
            }
            "cert" => {
                self.dialog = Some(Dialog::HostKey {
                    retry: ("site.connect".into(), json!({"id": 3})),
                    host: "ftp.example.net".into(),
                    port: 21,
                    key_type: "x509 (self-signed)".into(),
                    fingerprint: "SHA256:3A:91:0C:7F:22:B4:5E:19:AA:40:6D:E2:08:CF:71:93:5B:12:C8:E0:47:9D:31:6A:BE:05:F3:28:84:7C:D1:66".into(),
                })
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_menu_entry_is_a_known_command() {
        for (_, ids) in MENUS {
            for id in ids.iter().filter(|i| **i != "-") {
                assert!(command_meta(id).is_some(), "menu entry {id} has no command");
            }
        }
    }

    #[test]
    fn check_for_updates_opens_without_answering_the_question() {
        let mut app = App::new(ftpcraft_engine::demo::session(), ThemeMode::Dark, Lang::En);
        app.run("app.updates");
        assert!(matches!(app.dialog, Some(Dialog::Updates)));
        assert_eq!(app.s.update.prefs.consent, None);
    }

    #[test]
    fn only_unfinished_deletions_hold_up_quitting() {
        let mut app = App::new(ftpcraft_engine::demo::session(), ThemeMode::Dark, Lang::En);
        assert_eq!(app.running_deletes(), 0);
        // One running, one finished and one failed deletion.
        app.apply_scene("jobs");
        assert_eq!(app.running_deletes(), 1);
    }

    #[test]
    fn ui_and_engine_ids_do_not_overlap() {
        for c in UI_COMMANDS {
            assert!(ftpcraft_engine::cmd::find(c.id).is_none(), "{} defined twice", c.id);
        }
    }
}
