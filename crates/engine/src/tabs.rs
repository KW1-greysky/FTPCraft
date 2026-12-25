//! Tabs: each has its own panes and connection; `Session` switches between them.

use super::*;

/// Most tabs open at the same time.
pub const MAX_TABS: usize = 16;

/// One tab: its own two panes and its own server connection.
pub struct Tab {
    pub id: u32,
    pub local: Pane,
    pub remote: Pane,
    pub focus: Side,
    pub conn: Conn,
    /// Demo server file system (real servers live in the worker thread).
    pub remote_fs: Option<Box<dyn Vfs>>,
    /// Background connection (real servers).
    pub(crate) worker: Option<Worker>,
    pub(crate) pending: HashMap<u64, Pending>,
    pub(crate) connect_ctx: Option<ConnectCtx>,
    /// Transfer pool of the current connection (set while online with a real server).
    pub(crate) pool_key: Option<String>,
    /// Last folder comparison, keyed by the generations of both panes.
    pub(crate) compare_cache: std::cell::RefCell<Option<compare::Cached>>,
    /// After a lost connection: server and folder to connect to again (see [`reconnect`]).
    pub reconnect: Option<reconnect::Reconnect>,
    /// Synchronized browsing is on and links these folders (see [`crate::browse`]).
    pub sync_browse: Option<crate::browse::Linked>,
}

impl Tab {
    pub(crate) fn new(id: u32, local: Pane) -> Self {
        Self {
            id,
            local,
            remote: Pane::new(VPath::root()),
            focus: Side::Local,
            conn: Conn::Off,
            remote_fs: None,
            worker: None,
            pending: HashMap::new(),
            connect_ctx: None,
            pool_key: None,
            compare_cache: std::cell::RefCell::new(None),
            reconnect: None,
            sync_browse: None,
        }
    }

    /// Server name, or "Not connected".
    pub fn title(&self) -> String {
        match &self.conn {
            Conn::Off => match self.waiting_reconnect() {
                Some(r) => r.site.name.clone(),
                None => tr("Not connected").to_string(),
            },
            Conn::Connecting { site, .. } | Conn::Online { site } => site.name.clone(),
        }
    }

    /// `off`, `reconnecting` (waiting for the next automatic attempt), `connecting` or `online`.
    pub fn state(&self) -> &'static str {
        match self.conn {
            Conn::Off if self.waiting_reconnect().is_some() => "reconnecting",
            Conn::Off => "off",
            Conn::Connecting { .. } => "connecting",
            Conn::Online { .. } => "online",
        }
    }

    /// The planned automatic reconnect, if one is still to come.
    pub fn waiting_reconnect(&self) -> Option<&reconnect::Reconnect> {
        self.reconnect.as_ref().filter(|r| r.at.is_some())
    }

    pub(crate) fn busy(&self) -> bool {
        matches!(self.conn, Conn::Connecting { .. }) || !self.pending.is_empty() || self.waiting_reconnect().is_some()
    }
}

/// A tab as shown in the tab bar.
#[derive(Clone, Debug, Serialize)]
pub struct TabInfo {
    pub id: u32,
    pub title: String,
    /// `off`, `reconnecting`, `connecting` or `online`.
    pub state: &'static str,
    pub active: bool,
}

/// Transfers to the same server share one pool, whichever tab started them.
pub(crate) fn pool_key(site: &Site) -> String {
    format!(
        "{}://{}@{}:{}",
        site.protocol.label().to_ascii_lowercase(),
        site.user,
        site.host.to_ascii_lowercase(),
        site.port
    )
}

impl Session {
    /// Make tab `id` the one commands work on. False if there is no such tab.
    pub(crate) fn enter_tab(&mut self, id: u32) -> bool {
        if self.tab.id == id {
            return true;
        }
        match self.others.iter_mut().find(|t| t.id == id) {
            Some(t) => {
                std::mem::swap(&mut self.tab, t);
                true
            }
            None => false,
        }
    }

    /// Questions that rerun a command (password, host key, vault) get the tab they belong to,
    /// so answering them works even after the user switched tabs.
    pub(crate) fn tag_events(&mut self, from: usize) {
        let id = self.tab.id;
        for e in self.events.iter_mut().skip(from) {
            let params = match e {
                Event::HostKeyUnknown { params, .. } | Event::PasswordRequired { params, .. } => params,
                Event::VaultLocked {
                    command: Some(_),
                    params,
                } => params,
                _ => continue,
            };
            if params.is_null() {
                *params = json!({});
            }
            if let Some(o) = params.as_object_mut() {
                o.insert("tab".into(), json!(id));
            }
        }
    }

    /// Run `f` once in the context of every tab (in display order).
    pub(crate) fn for_each_tab(&mut self, mut f: impl FnMut(&mut Session)) {
        let back = self.tab.id;
        for id in self.tab_order.clone() {
            if self.enter_tab(id) {
                f(self);
            }
        }
        self.enter_tab(back);
    }

    pub(crate) fn all_tabs(&self) -> impl Iterator<Item = &Tab> {
        std::iter::once(&self.tab).chain(self.others.iter())
    }

    /// Tabs in display order, for the tab bar.
    pub fn tabs(&self) -> Vec<TabInfo> {
        self.tab_order
            .iter()
            .filter_map(|id| self.all_tabs().find(|t| t.id == *id))
            .map(|t| TabInfo {
                id: t.id,
                title: t.title(),
                state: t.state(),
                active: t.id == self.active_tab,
            })
            .collect()
    }

    /// Saved servers some tab is connected to: (site id, online; false = still connecting).
    pub fn connected_sites(&self) -> Vec<(u32, bool)> {
        self.all_tabs()
            .filter_map(|t| match &t.conn {
                Conn::Online { site } => Some((site.id, true)),
                Conn::Connecting { site, .. } => Some((site.id, false)),
                Conn::Off => None,
            })
            .filter(|(id, _)| *id != 0)
            .collect()
    }

    /// Open a new tab next to the current one (same local folder) and make it the current
    /// and active tab. Returns its id.
    pub(crate) fn open_tab(&mut self) -> Result<u32> {
        if self.tab_order.len() >= MAX_TABS {
            return err(trf("At most {count} tabs", &[("count", &MAX_TABS.to_string())]));
        }
        let id = self.next_tab;
        self.next_tab += 1;
        let mut local = self.tab.local.clone();
        local.back.clear();
        local.fwd.clear();
        let pos = self
            .tab_order
            .iter()
            .position(|t| *t == self.tab.id)
            .map_or(self.tab_order.len(), |p| p + 1);
        self.tab_order.insert(pos, id);
        self.others.push(Tab::new(id, local));
        self.active_tab = id;
        self.enter_tab(id);
        Ok(id)
    }

    /// Close the current tab. Its transfers keep running. The last tab is not closed but
    /// disconnected.
    pub(crate) fn close_tab(&mut self) {
        let id = self.tab.id;
        if self.tab_order.len() <= 1 || self.others.is_empty() {
            self.disconnect_tab();
            return;
        }
        // Demo transfers land in this tab's file system, which goes away with it.
        for t in &mut self.transfers {
            if t.tab == id
                && t.payload.is_some()
                && matches!(t.state, TState::Queued | TState::Running | TState::Paused)
            {
                t.state = TState::Failed(tr("The tab was closed").into());
                t.speed = 0.0;
            }
        }
        if let Conn::Online { site } | Conn::Connecting { site, .. } = &self.tab.conn {
            let host = site.host.clone();
            self.log(LogKind::Info, trf("Disconnected from {host}", &[("host", &host)]));
        }
        let pos = self.tab_order.iter().position(|t| *t == id).unwrap_or(0);
        self.tab_order.retain(|t| *t != id);
        let next = self
            .tab_order
            .get(pos.min(self.tab_order.len().saturating_sub(1)))
            .copied()
            .unwrap_or(self.active_tab);
        if self.active_tab == id {
            self.active_tab = next;
        }
        // Take the next tab out of `others` and drop the closed one (and with it the browsing
        // connection). Transfer pools stay; see `gc_pools`.
        if let Some(p) = self.others.iter().position(|t| t.id == next) {
            let closed = std::mem::replace(&mut self.tab, self.others.swap_remove(p));
            drop(closed);
        }
        self.gc_pools();
    }

    /// Disconnect the current tab (log line, connection dropped, demo transfers back to queued).
    pub(crate) fn disconnect_tab(&mut self) {
        if let Conn::Online { site } | Conn::Connecting { site, .. } = &self.tab.conn {
            let host = site.host.clone();
            self.log(LogKind::Info, trf("Disconnected from {host}", &[("host", &host)]));
        }
        self.drop_connection();
        // Disconnecting on purpose also ends automatic reconnecting.
        self.tab.reconnect = None;
        let id = self.tab.id;
        for t in &mut self.transfers {
            if t.tab == id && t.payload.is_some() && t.state == TState::Running {
                t.state = TState::Queued;
            }
        }
    }

    /// Drop pools no tab is connected with and no transfer still needs.
    pub(crate) fn gc_pools(&mut self) {
        let used: std::collections::HashSet<String> = self
            .all_tabs()
            .filter_map(|t| t.pool_key.clone())
            .chain(
                self.transfers
                    .iter()
                    .filter(|t| t.ctl.is_some() || matches!(t.state, TState::Queued | TState::Running))
                    .filter_map(|t| t.pool_key.clone()),
            )
            .collect();
        self.pools.retain(|k, _| used.contains(k));
    }

    /// Whether a transfer can start now (its server pool or, in the demo, its tab is there).
    pub(crate) fn can_run(&self, t: &Transfer) -> bool {
        match &t.pool_key {
            Some(k) => self.pools.contains_key(k),
            None => {
                t.payload.is_some()
                    && self
                        .all_tabs()
                        .any(|x| x.id == t.tab && matches!(x.conn, Conn::Online { .. }))
            }
        }
    }
}
