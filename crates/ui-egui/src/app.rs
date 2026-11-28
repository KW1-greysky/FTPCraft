//! App state and behaviour of the clickdummy. Everything here runs on fake data.

use std::collections::BTreeSet;

use crate::mock::{self, MockFs, Node, Protocol, Site};
use crate::theme::ThemeMode;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Local,
    Remote,
}

impl Side {
    pub fn other(self) -> Self {
        match self {
            Self::Local => Self::Remote,
            Self::Remote => Self::Local,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortCol {
    Name,
    Size,
    Modified,
    Perms,
}

#[derive(Clone, Debug)]
pub struct Pane {
    pub path: Vec<String>,
    pub back: Vec<Vec<String>>,
    pub fwd: Vec<Vec<String>>,
    pub selected: BTreeSet<String>,
    pub anchor: Option<String>,
    pub filter: String,
    pub sort: SortCol,
    pub asc: bool,
    pub path_edit: Option<String>,
}

impl Pane {
    pub fn new(path: &str) -> Self {
        Self {
            path: mock::path_from(path),
            back: Vec::new(),
            fwd: Vec::new(),
            selected: BTreeSet::new(),
            anchor: None,
            filter: String::new(),
            sort: SortCol::Name,
            asc: true,
            path_edit: None,
        }
    }

    pub fn path_string(&self) -> String {
        format!("/{}", self.path.join("/"))
    }

    pub fn go(&mut self, path: Vec<String>) {
        if path != self.path {
            self.back.push(std::mem::replace(&mut self.path, path));
            self.fwd.clear();
            self.selected.clear();
            self.anchor = None;
            self.filter.clear();
        }
    }
}

#[derive(Clone, Debug)]
pub enum Conn {
    Off,
    Connecting { site: Site, since: f64 },
    Online { site: Site },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Up,
    Down,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TState {
    Queued,
    Running,
    Paused,
    Done,
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct Transfer {
    pub id: u64,
    pub dir: Dir,
    pub node: Node,
    pub from: String,
    pub to: String,
    pub to_path: Vec<String>,
    pub size: u64,
    pub done: f64,
    pub speed: f64,
    pub state: TState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogKind {
    Info,
    Command,
    Reply,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BottomTab {
    Queue,
    Failed,
    Done,
    Log,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictChoice {
    Overwrite,
    OverwriteIfNewer,
    Skip,
    Rename,
}

impl ConflictChoice {
    pub const ALL: [ConflictChoice; 4] = [
        ConflictChoice::Overwrite,
        ConflictChoice::OverwriteIfNewer,
        ConflictChoice::Rename,
        ConflictChoice::Skip,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Overwrite => "Überschreiben",
            Self::OverwriteIfNewer => "Überschreiben, wenn Quelle neuer",
            Self::Skip => "Überspringen",
            Self::Rename => "Umbenennen (Kopie behalten)",
        }
    }
}

#[derive(Clone, Debug)]
pub struct SiteDraft {
    pub site: Site,
    pub password: String,
    pub is_new: bool,
    pub advanced: bool,
}

#[derive(Clone, Debug)]
pub enum Dialog {
    HostKey {
        site: Site,
    },
    SiteEditor(SiteDraft),
    Conflict {
        side: Side,
        pending: Vec<Node>,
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
    },
    NewFolder {
        side: Side,
        name: String,
    },
    Permissions {
        side: Side,
        name: String,
        bits: [bool; 9],
        recursive: bool,
    },
    Settings,
    About,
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

pub struct Settings {
    pub parallel: usize,
    pub language: &'static str,
    pub conflict_default: &'static str,
    pub confirm_delete: bool,
}

/// What a drag carries between panes.
#[derive(Clone, Debug)]
pub struct Drag {
    pub from: Side,
    pub names: Vec<String>,
}

pub struct App {
    pub theme: ThemeMode,
    pub local_fs: MockFs,
    pub remote_fs: MockFs,
    pub local: Pane,
    pub remote: Pane,
    pub focus: Side,
    pub sites: Vec<Site>,
    pub site_filter: String,
    pub selected_site: Option<u32>,
    pub conn: Conn,
    pub transfers: Vec<Transfer>,
    pub next_id: u64,
    pub log: Vec<(String, LogKind, String)>,
    pub tab: BottomTab,
    pub dialog: Option<Dialog>,
    pub palette: Option<Palette>,
    pub quick: QuickConnect,
    pub settings: Settings,
    pub sidebar_open: bool,
    pub queue_open: bool,
    pub show_hidden: bool,
    pub drag: Option<Drag>,
    pub notice: Option<(String, f64)>,
    pub queue_paused: bool,
    pub now: f64,
    pub quit_requested: bool,
    /// Draw our own title bar and window controls instead of the system frame.
    pub custom_frame: bool,
    /// Measured width of the quick-connect card, used to centre it.
    pub qc_width: f32,
}

impl App {
    pub fn new(theme: ThemeMode) -> Self {
        let mut app = Self {
            theme,
            local_fs: mock::local_fs(),
            remote_fs: mock::remote_fs(),
            local: Pane::new("/home/user/projekte/kundenportal"),
            remote: Pane::new("/var/www/html"),
            focus: Side::Local,
            sites: mock::sites(),
            site_filter: String::new(),
            selected_site: None,
            conn: Conn::Off,
            transfers: Vec::new(),
            next_id: 1,
            log: Vec::new(),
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
            settings: Settings {
                parallel: 2,
                language: "Deutsch",
                conflict_default: "Fragen",
                confirm_delete: true,
            },
            sidebar_open: true,
            queue_open: true,
            show_hidden: false,
            drag: None,
            notice: None,
            queue_paused: false,
            now: 0.0,
            quit_requested: false,
            custom_frame: true,
            qc_width: 0.0,
        };
        app.log(
            LogKind::Info,
            "FTPCraft gestartet (Clickdummy, keine echten Verbindungen)".into(),
        );
        app
    }

    pub fn pane(&self, side: Side) -> &Pane {
        match side {
            Side::Local => &self.local,
            Side::Remote => &self.remote,
        }
    }

    pub fn pane_mut(&mut self, side: Side) -> &mut Pane {
        match side {
            Side::Local => &mut self.local,
            Side::Remote => &mut self.remote,
        }
    }

    pub fn fs(&self, side: Side) -> &MockFs {
        match side {
            Side::Local => &self.local_fs,
            Side::Remote => &self.remote_fs,
        }
    }

    pub fn fs_mut(&mut self, side: Side) -> &mut MockFs {
        match side {
            Side::Local => &mut self.local_fs,
            Side::Remote => &mut self.remote_fs,
        }
    }

    pub fn online_site(&self) -> Option<&Site> {
        match &self.conn {
            Conn::Online { site } => Some(site),
            _ => None,
        }
    }

    pub fn is_online(&self) -> bool {
        matches!(self.conn, Conn::Online { .. })
    }

    pub fn log(&mut self, kind: LogKind, text: String) {
        let secs = 9 * 3600 + 41 * 60 + self.now as u64;
        let ts = format!("{:02}:{:02}:{:02}", secs / 3600 % 24, secs / 60 % 60, secs % 60);
        self.log.push((ts, kind, text));
    }

    pub fn notify(&mut self, text: impl Into<String>) {
        self.notice = Some((text.into(), self.now + 4.0));
    }

    /// Visible, sorted entries of a pane.
    pub fn entries(&self, side: Side) -> Vec<Node> {
        let pane = self.pane(side);
        let filter = pane.filter.to_lowercase();
        let mut v: Vec<Node> = self
            .fs(side)
            .list(&pane.path)
            .iter()
            .filter(|n| self.show_hidden || !n.name.starts_with('.'))
            .filter(|n| filter.is_empty() || n.name.to_lowercase().contains(&filter))
            .cloned()
            .collect();
        v.sort_by(|a, b| {
            let ord = match pane.sort {
                SortCol::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                SortCol::Size => a.total_size().cmp(&b.total_size()),
                SortCol::Modified => date_key(&a.modified).cmp(&date_key(&b.modified)),
                SortCol::Perms => a.perms.cmp(&b.perms),
            };
            let ord = if pane.asc { ord } else { ord.reverse() };
            b.dir.cmp(&a.dir).then(ord)
        });
        v
    }

    // ---- connection -------------------------------------------------------------------------

    pub fn connect(&mut self, site: Site) {
        self.selected_site = Some(site.id);
        if !site.host_key_known && site.protocol == Protocol::Sftp {
            self.log(LogKind::Info, format!("Unbekannter Host-Schlüssel für {}", site.host));
            self.dialog = Some(Dialog::HostKey { site });
            return;
        }
        self.start_connecting(site);
    }

    pub fn start_connecting(&mut self, site: Site) {
        self.log(
            LogKind::Info,
            format!("Verbinde mit {}:{} ({}) …", site.host, site.port, site.protocol.label()),
        );
        self.conn = Conn::Connecting { site, since: self.now };
    }

    pub fn quick_connect(&mut self) {
        let host = self.quick.host.trim().to_string();
        if host.is_empty() {
            self.notify("Bitte einen Host eingeben");
            return;
        }
        let (protocol, host) = if let Some(h) = host.strip_prefix("sftp://") {
            (Protocol::Sftp, h.to_string())
        } else if let Some(h) = host.strip_prefix("ftps://") {
            (Protocol::Ftps, h.to_string())
        } else if let Some(h) = host.strip_prefix("ftp://") {
            (Protocol::Ftp, h.to_string())
        } else {
            (self.quick.protocol, host)
        };
        let port = self.quick.port.parse().unwrap_or(protocol.default_port());
        let site = Site {
            id: 0,
            name: host.clone(),
            group: String::new(),
            protocol,
            host,
            port,
            user: if self.quick.user.is_empty() {
                "anonymous".into()
            } else {
                self.quick.user.clone()
            },
            auth: mock::AuthKind::Password,
            remote_dir: "/var/www/html".into(),
            local_dir: String::new(),
            host_key_known: false,
        };
        self.connect(site);
    }

    pub fn disconnect(&mut self) {
        if let Conn::Online { site } | Conn::Connecting { site, .. } = &self.conn {
            let host = site.host.clone();
            self.log(LogKind::Info, format!("Verbindung zu {host} getrennt"));
        }
        self.conn = Conn::Off;
        for t in &mut self.transfers {
            if t.state == TState::Running {
                t.state = TState::Queued;
            }
        }
    }

    // ---- per-frame simulation ---------------------------------------------------------------

    /// Advance fake connections and transfers. Returns true while something animates.
    pub fn tick(&mut self, dt: f64) -> bool {
        self.now += dt;
        let mut busy = false;

        if let Conn::Connecting { site, since } = &self.conn {
            busy = true;
            if self.now - since > 0.9 {
                let site = site.clone();
                let user = site.user.clone();
                let enc = match site.protocol {
                    Protocol::Sftp => "SSH-2.0, aes256-gcm",
                    Protocol::Ftps => "TLS 1.3",
                    Protocol::Ftp => "unverschlüsselt",
                };
                self.log(LogKind::Reply, format!("Verbunden ({enc})"));
                if site.protocol == Protocol::Ftp {
                    self.log(
                        LogKind::Error,
                        "Warnung: FTP überträgt Passwort und Daten im Klartext".into(),
                    );
                }
                self.log(LogKind::Command, format!("USER {user}"));
                self.log(LogKind::Reply, format!("Angemeldet als {user}"));
                self.log(LogKind::Command, format!("LIST {}", site.remote_dir));
                let path = mock::path_from(&site.remote_dir);
                let n = self.remote_fs.list(&path).len();
                self.log(LogKind::Reply, format!("Verzeichnisinhalt abgerufen: {n} Einträge"));
                self.remote = Pane::new(&site.remote_dir);
                if let Some(s) = self.sites.iter_mut().find(|s| s.id == site.id) {
                    s.host_key_known = true;
                }
                self.conn = Conn::Online { site };
            }
        }

        if self.is_online() && !self.queue_paused {
            let running = self.transfers.iter().filter(|t| t.state == TState::Running).count();
            let mut free = self.settings.parallel.saturating_sub(running);
            for t in &mut self.transfers {
                if free == 0 {
                    break;
                }
                if t.state == TState::Queued {
                    t.state = TState::Running;
                    free -= 1;
                }
            }
            let mut finished = Vec::new();
            let now = self.now;
            for t in &mut self.transfers {
                if t.state != TState::Running {
                    continue;
                }
                busy = true;
                let jitter = 1.0 + 0.25 * ((now * 1.7 + t.id as f64).sin());
                t.speed = 2_400_000.0 * jitter;
                // Tiny files still take a moment, so the demo shows progress.
                let duration = (t.size as f64 / t.speed).max(2.5);
                t.done = (t.done + t.size as f64 / duration * dt).min(t.size as f64);
                if t.done >= t.size as f64 {
                    t.state = TState::Done;
                    finished.push(t.clone());
                }
            }
            for t in finished {
                let side = if t.dir == Dir::Up { Side::Remote } else { Side::Local };
                self.fs_mut(side).insert(&t.to_path, t.node.clone());
                let verb = if t.dir == Dir::Up {
                    "Hochgeladen"
                } else {
                    "Heruntergeladen"
                };
                self.log(
                    LogKind::Reply,
                    format!("{verb}: {} ({})", t.node.name, mock::human_size(t.size)),
                );
            }
        }

        if let Some((_, until)) = &self.notice
            && self.now > *until
        {
            self.notice = None;
        }
        busy
    }

    // ---- transfers --------------------------------------------------------------------------

    /// Start transferring `names` from `from` into the other pane's folder.
    pub fn request_transfer(&mut self, from: Side, names: Vec<String>) {
        if !self.is_online() {
            self.notify("Nicht verbunden – erst mit einem Server verbinden");
            return;
        }
        let src = self.pane(from).path.clone();
        let dst = self.pane(from.other()).path.clone();
        let nodes: Vec<Node> = names
            .iter()
            .filter_map(|n| self.fs(from).find(&src, n).cloned())
            .collect();
        let (clash, free): (Vec<Node>, Vec<Node>) = nodes
            .into_iter()
            .partition(|n| self.fs(from.other()).find(&dst, &n.name).is_some());
        for n in free {
            self.enqueue(from, n);
        }
        if !clash.is_empty() {
            self.dialog = Some(Dialog::Conflict {
                side: from,
                pending: clash,
                choice: ConflictChoice::Overwrite,
                apply_all: false,
            });
        }
    }

    pub fn enqueue(&mut self, from: Side, node: Node) {
        let src = self.pane(from).path_string();
        let to_path = self.pane(from.other()).path.clone();
        let dst = self.pane(from.other()).path_string();
        let size = node.total_size().max(1);
        let join = |base: &str, name: &str| {
            if base == "/" {
                format!("/{name}")
            } else {
                format!("{base}/{name}")
            }
        };
        let t = Transfer {
            id: self.next_id,
            dir: if from == Side::Local { Dir::Up } else { Dir::Down },
            from: join(&src, &node.name),
            to: join(&dst, &node.name),
            to_path,
            size,
            node,
            done: 0.0,
            speed: 0.0,
            state: TState::Queued,
        };
        self.next_id += 1;
        self.transfers.push(t);
        self.tab = BottomTab::Queue;
        self.queue_open = true;
    }

    pub fn resolve_conflict(&mut self, side: Side, node: Node, choice: ConflictChoice) {
        let dst = self.pane(side.other()).path.clone();
        match choice {
            ConflictChoice::Overwrite => self.enqueue(side, node),
            ConflictChoice::OverwriteIfNewer => {
                let newer = self
                    .fs(side.other())
                    .find(&dst, &node.name)
                    .is_none_or(|existing| date_key(&node.modified) > date_key(&existing.modified));
                if newer {
                    self.enqueue(side, node);
                } else {
                    self.log(LogKind::Info, format!("Übersprungen (Ziel ist neuer): {}", node.name));
                }
            }
            ConflictChoice::Rename => {
                let mut n = node;
                let (stem, ext) = match n.name.rsplit_once('.') {
                    Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
                    _ => (n.name.clone(), String::new()),
                };
                let mut i = 1;
                loop {
                    let cand = format!("{stem} ({i}){ext}");
                    if self.fs(side.other()).find(&dst, &cand).is_none() {
                        n.name = cand;
                        break;
                    }
                    i += 1;
                }
                self.enqueue(side, n);
            }
            ConflictChoice::Skip => self.log(LogKind::Info, format!("Übersprungen: {}", node.name)),
        }
    }

    // ---- commands ---------------------------------------------------------------------------

    /// Run a registered command. Panels, menus, palette and shortcuts all go through here.
    pub fn run(&mut self, id: &str) {
        let side = self.focus;
        let selection: Vec<String> = self.pane(side).selected.iter().cloned().collect();
        match id {
            "app.palette" => self.palette = Some(Palette::default()),
            "app.settings" => self.dialog = Some(Dialog::Settings),
            "app.about" => self.dialog = Some(Dialog::About),
            "app.quit" => self.quit_requested = true,
            "site.new" => {
                let site = Site {
                    id: self.sites.iter().map(|s| s.id).max().unwrap_or(0) + 1,
                    name: "Neuer Server".into(),
                    group: "Kunden".into(),
                    protocol: Protocol::Sftp,
                    host: String::new(),
                    port: 22,
                    user: String::new(),
                    auth: mock::AuthKind::Password,
                    remote_dir: "/".into(),
                    local_dir: String::new(),
                    host_key_known: false,
                };
                self.dialog = Some(Dialog::SiteEditor(SiteDraft {
                    site,
                    password: String::new(),
                    is_new: true,
                    advanced: false,
                }));
            }
            "site.edit" => {
                let id = self.selected_site.or(self.online_site().map(|s| s.id));
                if let Some(site) = id.and_then(|id| self.sites.iter().find(|s| s.id == id)).cloned() {
                    self.dialog = Some(Dialog::SiteEditor(SiteDraft {
                        site,
                        password: "••••••••".into(),
                        is_new: false,
                        advanced: false,
                    }));
                } else {
                    self.notify("Kein Server ausgewählt");
                }
            }
            "site.reconnect" => {
                let site = match &self.conn {
                    Conn::Online { site } | Conn::Connecting { site, .. } => Some(site.clone()),
                    Conn::Off => self
                        .selected_site
                        .and_then(|id| self.sites.iter().find(|s| s.id == id).cloned()),
                };
                if let Some(site) = site {
                    self.disconnect();
                    self.start_connecting(site);
                }
            }
            "site.disconnect" => self.disconnect(),
            "transfer.upload" => {
                let names: Vec<String> = self.local.selected.iter().cloned().collect();
                self.request_transfer(Side::Local, names);
            }
            "transfer.download" => {
                let names: Vec<String> = self.remote.selected.iter().cloned().collect();
                self.request_transfer(Side::Remote, names);
            }
            "queue.pauseAll" => self.queue_paused = true,
            "queue.resumeAll" => self.queue_paused = false,
            "queue.retryFailed" => {
                for t in &mut self.transfers {
                    if matches!(t.state, TState::Failed(_)) {
                        t.state = TState::Queued;
                        t.done = 0.0;
                    }
                }
            }
            "queue.clearDone" => self.transfers.retain(|t| t.state != TState::Done),
            "pane.refresh" => {
                let p = self.pane(side).path_string();
                if side == Side::Remote {
                    self.log(LogKind::Command, format!("LIST {p}"));
                }
                self.notify(format!("{p} aktualisiert"));
            }
            "pane.up" => {
                let pane = self.pane_mut(side);
                if !pane.path.is_empty() {
                    let mut p = pane.path.clone();
                    p.pop();
                    pane.go(p);
                }
            }
            "pane.newFolder" => {
                self.dialog = Some(Dialog::NewFolder {
                    side,
                    name: "Neuer Ordner".into(),
                })
            }
            "file.rename" => {
                if let Some(old) = selection.first() {
                    self.dialog = Some(Dialog::Rename {
                        side,
                        old: old.clone(),
                        new: old.clone(),
                    });
                }
            }
            "file.delete" => {
                if !selection.is_empty() {
                    self.dialog = Some(Dialog::Delete { side, names: selection });
                }
            }
            "file.permissions" => {
                if let Some(name) = selection.first() {
                    let perms = self
                        .fs(side)
                        .find(&self.pane(side).path, name)
                        .map(|n| n.perms.clone())
                        .unwrap_or_default();
                    let mut bits = [false; 9];
                    for (i, ch) in perms.chars().skip(1).take(9).enumerate() {
                        bits[i] = ch != '-';
                    }
                    self.dialog = Some(Dialog::Permissions {
                        side,
                        name: name.clone(),
                        bits,
                        recursive: false,
                    });
                }
            }
            "file.copyPath" => {
                if let Some(name) = selection.first() {
                    let p = format!("{}/{}", self.pane(side).path_string().trim_end_matches('/'), name);
                    self.notify(format!("Kopiert: {p}"));
                }
            }
            "view.toggleSidebar" => self.sidebar_open = !self.sidebar_open,
            "view.toggleQueue" => self.queue_open = !self.queue_open,
            "view.showLog" => {
                self.queue_open = true;
                self.tab = BottomTab::Log;
            }
            "view.toggleHidden" => self.show_hidden = !self.show_hidden,
            "view.themeSystem" => self.theme = ThemeMode::System,
            "view.themeLight" => self.theme = ThemeMode::Light,
            "view.themeDark" => self.theme = ThemeMode::Dark,
            other => self.notify(format!("Unbekannter Befehl: {other}")),
        }
    }

    /// Whether a command can run right now (greys out menu entries).
    pub fn enabled(&self, id: &str) -> bool {
        let has_sel = !self.pane(self.focus).selected.is_empty();
        let remote_ok = self.focus == Side::Local || self.is_online();
        match id {
            "site.disconnect" => !matches!(self.conn, Conn::Off),
            "site.edit" => self.selected_site.is_some(),
            "transfer.upload" => self.is_online() && !self.local.selected.is_empty(),
            "transfer.download" => self.is_online() && !self.remote.selected.is_empty(),
            "file.rename" | "file.delete" | "file.permissions" | "file.copyPath" => has_sel && remote_ok,
            "pane.newFolder" | "pane.refresh" | "pane.up" => remote_ok,
            "queue.pauseAll" => !self.queue_paused,
            "queue.resumeAll" => self.queue_paused,
            _ => true,
        }
    }

    // ---- scenes for screenshots / demos -------------------------------------------------------

    /// Put the dummy into a named state. Used by `--scene` to screenshot each screen.
    pub fn apply_scene(&mut self, scene: &str) {
        if scene == "empty" {
            return;
        }
        if let Some(site) = self.sites.first().cloned() {
            self.selected_site = Some(site.id);
            self.log(
                LogKind::Info,
                format!("Verbinde mit {}:{} (SFTP) …", site.host, site.port),
            );
            self.log(LogKind::Reply, "Verbunden (SSH-2.0, aes256-gcm)".into());
            self.log(LogKind::Command, format!("USER {}", site.user));
            self.log(LogKind::Reply, format!("Angemeldet als {}", site.user));
            self.log(LogKind::Command, "LIST /var/www/html".into());
            self.log(LogKind::Reply, "Verzeichnisinhalt abgerufen: 7 Einträge".into());
            self.remote = Pane::new(&site.remote_dir);
            self.conn = Conn::Online { site };
        }
        self.local
            .selected
            .extend(["index.html".to_string(), "sitemap.xml".to_string()]);
        // A realistic queue: two running, one queued, one failed, some done.
        let local = self.local.path.clone();
        let mk = |app: &mut App, name: &str, done: f64, state: TState| {
            if let Some(node) = app.local_fs.find(&local, name).cloned() {
                app.enqueue(Side::Local, node);
                if let Some(t) = app.transfers.last_mut() {
                    t.done = t.size as f64 * done;
                    t.speed = 3_600_000.0;
                    t.state = state;
                }
            }
        };
        mk(self, "images", 0.42, TState::Running);
        mk(self, "sitemap.xml", 0.8, TState::Running);
        mk(self, "robots.txt", 0.0, TState::Queued);
        mk(self, "kontakt.html", 1.0, TState::Done);
        mk(self, "index.html", 0.0, TState::Failed("550 Keine Berechtigung".into()));
        self.queue_paused = scene != "live";

        match scene {
            "conflict" => {
                if let Some(n) = self.local_fs.find(&local, "index.html").cloned() {
                    self.dialog = Some(Dialog::Conflict {
                        side: Side::Local,
                        pending: vec![n],
                        choice: ConflictChoice::Overwrite,
                        apply_all: false,
                    });
                }
            }
            "hostkey" => {
                if let Some(site) = self.sites.get(1).cloned() {
                    self.dialog = Some(Dialog::HostKey { site });
                }
            }
            "palette" => {
                self.palette = Some(Palette {
                    query: "ver".into(),
                    selected: 0,
                })
            }
            "site" => self.run("site.edit"),
            "settings" => self.dialog = Some(Dialog::Settings),
            "delete" => {
                self.focus = Side::Local;
                self.run("file.delete");
            }
            "permissions" => {
                self.focus = Side::Remote;
                self.remote.selected.insert("cgi-bin".into());
                self.run("file.permissions");
            }
            "log" => self.tab = BottomTab::Log,
            _ => {}
        }
    }
}

/// `dd.mm.yyyy hh:mm` → sortable key.
pub fn date_key(s: &str) -> String {
    let (d, t) = s.split_once(' ').unwrap_or((s, ""));
    let parts: Vec<&str> = d.split('.').collect();
    match parts.as_slice() {
        [dd, mm, yy] => format!("{yy}{mm}{dd}{t}"),
        _ => s.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn online_app() -> App {
        let mut app = App::new(ThemeMode::Dark);
        app.apply_scene("live");
        app.transfers.clear();
        app
    }

    #[test]
    fn upload_without_clash_lands_on_server_after_ticks() {
        let mut app = online_app();
        app.request_transfer(Side::Local, vec!["robots.txt".into()]);
        assert!(app.dialog.is_none(), "no conflict expected");
        for _ in 0..50 {
            app.tick(0.1);
        }
        assert!(app.remote_fs.find(&app.remote.path, "robots.txt").is_some());
        assert!(app.transfers.iter().all(|t| t.state == TState::Done));
    }

    #[test]
    fn existing_target_opens_conflict_dialog_instead_of_queueing() {
        let mut app = online_app();
        app.request_transfer(Side::Local, vec!["index.html".into(), "robots.txt".into()]);
        assert!(matches!(app.dialog, Some(Dialog::Conflict { ref pending, .. }) if pending.len() == 1));
        assert_eq!(app.transfers.len(), 1, "only the non-clashing file is queued");
    }

    #[test]
    fn rename_choice_keeps_both_files() {
        let mut app = online_app();
        let node = app.local_fs.find(&app.local.path, "index.html").cloned();
        let Some(node) = node else { return };
        app.resolve_conflict(Side::Local, node, ConflictChoice::Rename);
        assert!(app.transfers.iter().any(|t| t.node.name == "index (1).html"));
    }

    #[test]
    fn transfers_need_a_connection() {
        let mut app = App::new(ThemeMode::Dark);
        app.request_transfer(Side::Local, vec!["robots.txt".into()]);
        assert!(app.transfers.is_empty());
        assert!(app.notice.is_some());
    }

    #[test]
    fn every_registered_command_is_handled() {
        let mut app = online_app();
        for c in crate::commands::COMMANDS {
            app.notice = None;
            app.run(c.id);
            let unknown = app
                .notice
                .as_ref()
                .is_some_and(|(m, _)| m.starts_with("Unbekannter Befehl"));
            assert!(!unknown, "command {} has no handler", c.id);
            app.dialog = None;
            app.palette = None;
        }
    }
}
