//! Command registry. Ids are `area.action`; params and results are JSON so the GUI, the CLI
//! and the MCP server share one interface. `ftpcraft-cli commands` prints this table.

use ftpcraft_core::{AuthKind, Protocol, Site, VPath, validate_name};
use ftpcraft_i18n::{tr, trf};
use ftpcraft_protocol::{Auth, ConnectSpec};
use serde::Serialize;
use serde_json::{Value as Json, json};

use crate::remote::{ChmodScope, Op, Worker};
use crate::{
    After, ConflictChoice, Conn, ConnectCtx, Direction, EngineError, Event, Hist, LogKind, Result, Session, Side,
    SortCol, TState, Transfer, demo, err,
};
use ftpcraft_vfs::LocalFs;

pub type Run = fn(&mut Session, &Json) -> Result<Json>;
pub type Enabled = fn(&Session) -> std::result::Result<(), String>;

pub struct CommandSpec {
    pub id: &'static str,
    /// English label; translate with `tr` for display.
    pub label: &'static str,
    /// Portable shortcut notation; `Cmd` is ⌘ on macOS and Ctrl elsewhere.
    pub shortcut: Option<&'static str>,
    /// Parameters, for humans and agents.
    pub params: &'static str,
    /// Shown in the command palette (only commands that work without params).
    pub palette: bool,
    pub enabled: Enabled,
    pub run: Run,
}

#[derive(Clone, Debug, Serialize)]
pub struct CommandInfo {
    pub id: &'static str,
    pub label: &'static str,
    pub shortcut: Option<&'static str>,
    pub params: &'static str,
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disabled_reason: Option<String>,
}

impl CommandSpec {
    pub fn info(&self, s: &Session) -> CommandInfo {
        let e = (self.enabled)(s);
        CommandInfo {
            id: self.id,
            label: self.label,
            shortcut: self.shortcut,
            params: self.params,
            enabled: e.is_ok(),
            disabled_reason: e.err(),
        }
    }
}

pub fn find(id: &str) -> Option<&'static CommandSpec> {
    COMMANDS.iter().find(|c| c.id == id)
}

// ---- enabled checks ----------------------------------------------------------------------

fn always(_: &Session) -> std::result::Result<(), String> {
    Ok(())
}

fn online(s: &Session) -> std::result::Result<(), String> {
    if s.is_online() {
        Ok(())
    } else {
        Err(tr("Not connected").into())
    }
}

fn connected_or_connecting(s: &Session) -> std::result::Result<(), String> {
    if matches!(s.tab.conn, Conn::Off) {
        Err(tr("Not connected").into())
    } else {
        Ok(())
    }
}

// ---- param helpers -----------------------------------------------------------------------

fn side(s: &Session, p: &Json) -> Result<Side> {
    match p.get("side") {
        None | Some(Json::Null) => Ok(s.tab.focus),
        Some(v) => serde_json::from_value(v.clone())
            .map_err(|_| crate::EngineError(tr("side must be \"local\" or \"remote\"").into())),
    }
}

pub(crate) fn req_str<'a>(p: &'a Json, key: &str) -> Result<&'a str> {
    p.get(key)
        .and_then(Json::as_str)
        .ok_or_else(|| crate::EngineError(trf("Missing parameter: {name}", &[("name", key)])))
}

pub(crate) fn req_u64(p: &Json, key: &str) -> Result<u64> {
    p.get(key)
        .and_then(Json::as_u64)
        .ok_or_else(|| crate::EngineError(trf("Missing parameter: {name}", &[("name", key)])))
}

/// `names` param, or the pane's selection.
fn names(s: &Session, p: &Json, side: Side) -> Vec<String> {
    match p.get("names").and_then(Json::as_array) {
        Some(a) => a.iter().filter_map(|v| v.as_str().map(String::from)).collect(),
        None => s.pane(side).selected.iter().cloned().collect(),
    }
}

fn need_side(s: &Session, side: Side) -> Result<()> {
    if side == Side::Remote && !s.is_online() {
        err(tr("Not connected"))
    } else {
        Ok(())
    }
}

fn log_remote(s: &mut Session, side: Side, line: String) {
    if side == Side::Remote {
        s.log(LogKind::Command, line);
    }
}

// ---- site ----------------------------------------------------------------------------------

fn connect_site(s: &mut Session, site: Site, p: &Json, command: &str) -> Result<Json> {
    if site.host.trim().is_empty() {
        return err(tr("Please enter a host"));
    }
    s.selected_site = if site.id == 0 { s.selected_site } else { Some(site.id) };
    // Params for a retry, without anything secret or one-off.
    let mut retry = p.clone();
    if let Some(o) = retry.as_object_mut() {
        for k in ["password", "trust", "fingerprint"] {
            o.remove(k);
        }
    }
    let trust = p.get("trust").and_then(Json::as_str);
    if s.demo {
        if site.protocol == Protocol::Sftp && !site.host_key_known && trust.is_none() {
            s.log(
                LogKind::Info,
                trf("Unknown host key for {host}", &[("host", &site.host)]),
            );
            s.events.push(Event::HostKeyUnknown {
                command: command.into(),
                params: retry,
                host: site.host.clone(),
                port: site.port,
                key_type: "ssh-ed25519".into(),
                fingerprint: demo::fingerprint(&site.host),
            });
            return Ok(json!({"status": "hostKeyUnknown"}));
        }
        if trust == Some("remember")
            && let Some(known) = s.sites.iter_mut().find(|x| x.id == site.id)
        {
            known.host_key_known = true;
        }
    } else if site.protocol != Protocol::Sftp && matches!(site.auth, AuthKind::KeyFile | AuthKind::Agent) {
        return err(tr("FTP and FTPS only support password login."));
    }
    if !matches!(s.tab.conn, Conn::Off) {
        disconnect(s, &Json::Null)?;
    }
    // The tab is not "connecting" yet (a password may still be missing); name the server anyway.
    s.log_from(
        LogKind::Info,
        trf(
            "Connecting to {host}:{port} ({protocol}) …",
            &[
                ("host", &site.host),
                ("port", &site.port.to_string()),
                ("protocol", site.protocol.label()),
            ],
        ),
        site.name.clone(),
    );
    if s.demo {
        s.tab.conn = Conn::Connecting { site, since: s.now };
        return Ok(json!({"status": "connecting"}));
    }

    let secret_key = secret_key(&site);
    if let Some(pw) = p.get("password").and_then(Json::as_str) {
        s.secrets.insert(secret_key.clone(), pw.to_string());
    }
    let mut secret = s.secrets.get(&secret_key).cloned();
    // Saved in the keychain or vault? (Never for "ask every time".)
    if secret.is_none() && site.auth == AuthKind::Password {
        match s.saved_password(&secret_key) {
            Ok(found) => {
                secret = found;
                if let Some(pw) = &secret {
                    s.secrets.insert(secret_key.clone(), pw.clone());
                }
            }
            Err(()) => {
                s.events.push(Event::VaultLocked {
                    command: Some(command.into()),
                    params: retry,
                });
                return Ok(json!({"status": "vaultLocked"}));
            }
        }
    }
    let anonymous = site.protocol != Protocol::Sftp && site.user.eq_ignore_ascii_case("anonymous");
    let auth = match site.auth {
        AuthKind::KeyFile => {
            if site.key_file.trim().is_empty() {
                return err(tr("Please choose a key file"));
            }
            Auth::KeyFile {
                path: ftpcraft_protocol::expand_home(site.key_file.trim()),
                passphrase: secret,
            }
        }
        AuthKind::Agent => Auth::Agent,
        _ if anonymous && secret.is_none() => Auth::Password("ftpcraft@".into()),
        _ => match secret {
            Some(pw) => Auth::Password(pw),
            None => {
                s.events.push(Event::PasswordRequired {
                    command: command.into(),
                    params: retry,
                    host: site.host.clone(),
                    user: site.user.clone(),
                    failed: false,
                    passphrase: false,
                });
                return Ok(json!({"status": "passwordRequired"}));
            }
        },
    };
    let accept = if trust.is_some() {
        p.get("fingerprint").and_then(Json::as_str).map(String::from)
    } else {
        None
    };
    let spec = ConnectSpec {
        protocol: site.protocol,
        host: site.host.clone(),
        port: site.port,
        user: site.user.clone(),
        auth,
        known_fingerprint: s.known_hosts.fingerprint(&site.host, site.port).map(String::from),
        accept_fingerprint: accept,
    };
    let worker = Worker::spawn(spec.clone(), s.keepalive).map_err(|e| EngineError(e.to_string()))?;
    s.tab.worker = Some(worker);
    s.tab.connect_ctx = Some(ConnectCtx {
        site: site.clone(),
        command: command.into(),
        params: retry,
        secret_key,
        remember: trust == Some("remember"),
        save_password: p.get("savePassword").and_then(Json::as_bool) == Some(true) && site.auth == AuthKind::Password,
        spec,
    });
    s.tab.conn = Conn::Connecting { site, since: s.now };
    Ok(json!({"status": "connecting"}))
}

fn site_connect(s: &mut Session, p: &Json) -> Result<Json> {
    let id = req_u64(p, "id")? as u32;
    let Some(site) = s.site(id).cloned() else {
        return err(tr("Unknown server"));
    };
    connect_site(s, site, p, "site.connect")
}

fn site_quick_connect(s: &mut Session, p: &Json) -> Result<Json> {
    let raw = req_str(p, "host")?.trim();
    let given: Option<Protocol> = p.get("protocol").and_then(|v| serde_json::from_value(v.clone()).ok());
    let (protocol, host) = match Protocol::split_url(raw) {
        Some((proto, h)) => (proto, h.to_string()),
        None => (given.unwrap_or(Protocol::Sftp), raw.to_string()),
    };
    let mut site = Site::new(0);
    site.name = host.clone();
    site.protocol = protocol;
    site.port = p
        .get("port")
        .and_then(Json::as_u64)
        .and_then(|v| u16::try_from(v).ok())
        .unwrap_or(protocol.default_port());
    site.user = p
        .get("user")
        .and_then(Json::as_str)
        .filter(|u| !u.is_empty())
        .unwrap_or("anonymous")
        .to_string();
    site.host = host;
    // Empty = the user's home folder on the server.
    site.remote_dir = String::new();
    connect_site(s, site, p, "site.quickConnect")
}

fn disconnect(s: &mut Session, _: &Json) -> Result<Json> {
    s.disconnect_tab();
    Ok(json!({}))
}

// ---- tabs ----------------------------------------------------------------------------------

fn tab_new(s: &mut Session, p: &Json) -> Result<Json> {
    let id = s.open_tab()?;
    // Optionally connect right away (e.g. middle click in the server list).
    if let Some(site_id) = p.get("site").and_then(Json::as_u64) {
        let Some(site) = u32::try_from(site_id).ok().and_then(|i| s.site(i).cloned()) else {
            return err(tr("Unknown server"));
        };
        let mut params = p.clone();
        if let Some(o) = params.as_object_mut() {
            o.remove("site");
            o.insert("id".into(), json!(site.id));
        }
        let r = connect_site(s, site, &params, "site.connect")?;
        return Ok(json!({"tab": id, "connect": r}));
    }
    Ok(json!({"tab": id}))
}

fn tab_close(s: &mut Session, _: &Json) -> Result<Json> {
    let id = s.tab.id;
    s.close_tab();
    Ok(json!({"closed": id, "active": s.active_tab}))
}

fn tab_select(s: &mut Session, _: &Json) -> Result<Json> {
    // `execute` already switched to the tab given in `params.tab`.
    activate(s, s.tab.id);
    Ok(json!({"active": s.active_tab}))
}

/// Make `id` the active tab; the server list selection follows its connection.
fn activate(s: &mut Session, id: u32) {
    if !s.enter_tab(id) {
        return;
    }
    s.active_tab = id;
    if let Conn::Online { site } | Conn::Connecting { site, .. } = &s.tab.conn
        && site.id != 0
    {
        s.selected_site = Some(site.id);
    }
}

fn tab_step(s: &mut Session, delta: isize) -> Result<Json> {
    let n = s.tab_order.len() as isize;
    let pos = s.tab_order.iter().position(|t| *t == s.active_tab).unwrap_or(0) as isize;
    if let Some(id) = s.tab_order.get((pos + delta).rem_euclid(n.max(1)) as usize).copied() {
        activate(s, id);
    }
    Ok(json!({"active": s.active_tab}))
}

fn tab_next(s: &mut Session, _: &Json) -> Result<Json> {
    tab_step(s, 1)
}

fn tab_prev(s: &mut Session, _: &Json) -> Result<Json> {
    tab_step(s, -1)
}

fn tab_list(s: &mut Session, _: &Json) -> Result<Json> {
    Ok(serde_json::to_value(s.tabs()).unwrap_or(Json::Null))
}

fn several_tabs(s: &Session) -> std::result::Result<(), String> {
    if s.tab_order.len() > 1 {
        Ok(())
    } else {
        Err(tr("Only one tab is open").into())
    }
}

fn reconnect(s: &mut Session, _: &Json) -> Result<Json> {
    let site = match &s.tab.conn {
        Conn::Online { site } | Conn::Connecting { site, .. } => Some(site.clone()),
        Conn::Off => s.selected_site.and_then(|id| s.site(id).cloned()),
    };
    let Some(site) = site else {
        return err(tr("No server selected"));
    };
    connect_site(s, site, &json!({}), "site.reconnect")
}

fn site_save(s: &mut Session, p: &Json) -> Result<Json> {
    let v = p.get("site").cloned().unwrap_or(Json::Null);
    let mut site: Site = serde_json::from_value(v)
        .map_err(|e| crate::EngineError(trf("Invalid input: {detail}", &[("detail", &e.to_string())])))?;
    if site.name.trim().is_empty() {
        return err(tr("Please enter a name"));
    }
    if site.id == 0 || s.site(site.id).is_none() {
        site.id = s.sites.iter().map(|x| x.id).max().unwrap_or(0) + 1;
        s.sites.push(site.clone());
    } else if let Some(x) = s.sites.iter_mut().find(|x| x.id == site.id) {
        *x = site.clone();
    }
    s.selected_site = Some(site.id);
    // The password goes to the session (and, if wanted, the keychain), never into sites.json.
    let key = secret_key(&site);
    if let Some(pw) = p.get("password").and_then(Json::as_str).filter(|p| !p.is_empty()) {
        s.secrets.insert(key.clone(), pw.to_string());
        if p.get("savePassword").and_then(Json::as_bool) == Some(true) && site.auth == AuthKind::Password {
            s.save_password(&key, pw);
        }
    }
    persist_sites(s);
    Ok(json!({"id": site.id}))
}

fn site_delete(s: &mut Session, p: &Json) -> Result<Json> {
    let id = req_u64(p, "id")? as u32;
    let before = s.sites.len();
    if let Some(site) = s.site(id).cloned() {
        s.forget_password(&secret_key(&site));
    }
    s.sites.retain(|x| x.id != id);
    if s.sites.len() == before {
        return err(tr("Unknown server"));
    }
    persist_sites(s);
    if s.selected_site == Some(id) {
        s.selected_site = None;
    }
    Ok(json!({}))
}

fn site_duplicate(s: &mut Session, p: &Json) -> Result<Json> {
    let id = req_u64(p, "id")? as u32;
    let Some(mut site) = s.site(id).cloned() else {
        return err(tr("Unknown server"));
    };
    site.id = s.sites.iter().map(|x| x.id).max().unwrap_or(0) + 1;
    site.name = trf("{name} (copy)", &[("name", &site.name)]);
    s.sites.push(site.clone());
    s.selected_site = Some(site.id);
    persist_sites(s);
    Ok(json!({"id": site.id}))
}

fn secret_key(site: &Site) -> String {
    format!("{}@{}:{}", site.user, site.host.to_ascii_lowercase(), site.port)
}

fn persist_sites(s: &mut Session) {
    if s.demo {
        return;
    }
    if let Some(st) = &s.store
        && let Err(e) = st.save_sites(&s.sites)
    {
        let msg = trf(
            "Could not save the server list: {detail}",
            &[("detail", &e.to_string())],
        );
        s.log(LogKind::Error, msg.clone());
        s.events.push(Event::Error { message: msg });
    }
}

pub(crate) fn persist_settings(s: &mut Session) {
    if s.demo {
        return;
    }
    if let Some(st) = &s.store
        && let Err(e) = st.save_settings(&s.settings)
    {
        s.log(
            LogKind::Error,
            trf("Could not save the settings: {detail}", &[("detail", &e.to_string())]),
        );
    }
}

fn site_select(s: &mut Session, p: &Json) -> Result<Json> {
    let id = req_u64(p, "id")? as u32;
    if s.site(id).is_none() {
        return err(tr("Unknown server"));
    }
    s.selected_site = Some(id);
    Ok(json!({}))
}

fn site_list(s: &mut Session, _: &Json) -> Result<Json> {
    Ok(serde_json::to_value(&s.sites).unwrap_or(Json::Null))
}

// ---- panes ---------------------------------------------------------------------------------

/// Path after navigating, or `pending` while a server listing is on its way.
fn nav_result(s: &Session, side: Side) -> Json {
    if s.pane(side).loading {
        json!({"status": "pending"})
    } else {
        json!({"path": s.pane(side).path.to_string()})
    }
}

fn pane_open(s: &mut Session, p: &Json) -> Result<Json> {
    let side = side(s, p)?;
    need_side(s, side)?;
    let path = VPath::parse(req_str(p, "path")?)?;
    s.navigate(side, path)?;
    Ok(nav_result(s, side))
}

fn pane_enter(s: &mut Session, p: &Json) -> Result<Json> {
    let side = side(s, p)?;
    need_side(s, side)?;
    let name = req_str(p, "name")?;
    let path = s.pane(side).path.join(name)?;
    s.navigate(side, path)?;
    Ok(nav_result(s, side))
}

fn pane_up(s: &mut Session, p: &Json) -> Result<Json> {
    let side = side(s, p)?;
    need_side(s, side)?;
    if let Some(parent) = s.pane(side).path.parent() {
        // Select the folder we came from, like file managers do.
        let from = s.pane(side).path.name().map(String::from);
        s.navigate_with(side, parent, Hist::Push, from)?;
    }
    Ok(nav_result(s, side))
}

fn pane_history(s: &mut Session, p: &Json, back: bool) -> Result<Json> {
    let side = side(s, p)?;
    need_side(s, side)?;
    let pane = s.pane_mut(side);
    let target = if back { pane.back.pop() } else { pane.fwd.pop() };
    let Some(target) = target else { return Ok(json!({})) };
    let hist = if back { Hist::Back } else { Hist::Forward };
    if let Err(e) = s.navigate_with(side, target.clone(), hist, None) {
        let pane = s.pane_mut(side);
        if back {
            pane.back.push(target)
        } else {
            pane.fwd.push(target)
        }
        return Err(e);
    }
    Ok(nav_result(s, side))
}

fn pane_back(s: &mut Session, p: &Json) -> Result<Json> {
    pane_history(s, p, true)
}

fn pane_forward(s: &mut Session, p: &Json) -> Result<Json> {
    pane_history(s, p, false)
}

fn pane_refresh(s: &mut Session, p: &Json) -> Result<Json> {
    let side = side(s, p)?;
    need_side(s, side)?;
    let path = s.pane(side).path.to_string();
    log_remote(s, side, format!("LIST {path}"));
    s.reload(side)?;
    Ok(json!({}))
}

fn pane_list(s: &mut Session, p: &Json) -> Result<Json> {
    let side = side(s, p)?;
    need_side(s, side)?;
    Ok(json!({
        "path": s.pane(side).path.to_string(),
        "entries": s.visible(side).as_slice(),
        "truncated": s.pane(side).truncated,
    }))
}

fn pane_select(s: &mut Session, p: &Json) -> Result<Json> {
    let side = side(s, p)?;
    let names = names(s, p, side);
    let pane = s.pane_mut(side);
    pane.selected = names
        .into_iter()
        .filter(|n| pane.listing.iter().any(|e| &e.name == n))
        .collect();
    pane.anchor = match p.get("anchor").and_then(Json::as_str) {
        Some(a) => Some(a.to_string()),
        None => pane.selected.iter().next().cloned(),
    };
    s.tab.focus = side;
    Ok(json!({"selected": s.pane(side).selected}))
}

fn pane_focus(s: &mut Session, p: &Json) -> Result<Json> {
    s.tab.focus = side(s, p)?;
    Ok(json!({}))
}

fn pane_sort(s: &mut Session, p: &Json) -> Result<Json> {
    let side = side(s, p)?;
    let col: SortCol = serde_json::from_value(p.get("column").cloned().unwrap_or(Json::Null))
        .map_err(|_| crate::EngineError(tr("column must be name, size, modified or mode").into()))?;
    let pane = s.pane_mut(side);
    match p.get("ascending").and_then(Json::as_bool) {
        Some(asc) => pane.asc = asc,
        None if pane.sort == col => pane.asc = !pane.asc,
        None => pane.asc = true,
    }
    pane.sort = col;
    Ok(json!({}))
}

fn pane_filter(s: &mut Session, p: &Json) -> Result<Json> {
    let side = side(s, p)?;
    s.pane_mut(side).filter = p
        .get("text")
        .and_then(Json::as_str)
        .unwrap_or("")
        .chars()
        .take(256)
        .collect();
    Ok(json!({}))
}

// ---- files ---------------------------------------------------------------------------------

fn file_mkdir(s: &mut Session, p: &Json) -> Result<Json> {
    let side = side(s, p)?;
    need_side(s, side)?;
    let name = req_str(p, "name")?.trim().to_string();
    validate_name(&name)?;
    let dir = s.pane(side).path.clone();
    let after = After {
        logs: vec![format!("MKD {name}")],
        select: Some(name.clone()),
    };
    s.fs_op(side, Op::Mkdir(dir, name), after)
}

fn file_rename(s: &mut Session, p: &Json) -> Result<Json> {
    let side = side(s, p)?;
    need_side(s, side)?;
    let from = req_str(p, "from")?.to_string();
    let to = req_str(p, "to")?.trim().to_string();
    validate_name(&to)?;
    if from == to {
        return Ok(json!({}));
    }
    let dir = s.pane(side).path.clone();
    let after = After {
        logs: vec![format!("RNFR {from}"), format!("RNTO {to}")],
        select: Some(to.clone()),
    };
    s.fs_op(side, Op::Rename(dir, from, to), after)
}

fn file_delete(s: &mut Session, p: &Json) -> Result<Json> {
    let side = side(s, p)?;
    need_side(s, side)?;
    let names = names(s, p, side);
    if names.is_empty() {
        return err(tr("Nothing selected"));
    }
    let dir = s.pane(side).path.clone();
    let after = After {
        logs: names.iter().map(|n| format!("DELE {n}")).collect(),
        select: None,
    };
    s.fs_op(side, Op::Remove(dir, names), after)
}

fn file_chmod(s: &mut Session, p: &Json) -> Result<Json> {
    let side = side(s, p)?;
    need_side(s, side)?;
    let name = req_str(p, "name")?.to_string();
    let mode = match p.get("mode") {
        Some(Json::String(t)) => u32::from_str_radix(t, 8).ok(),
        Some(v) => v.as_u64().and_then(|v| u32::try_from(v).ok()),
        None => None,
    }
    .filter(|m| *m <= 0o7777)
    .ok_or_else(|| crate::EngineError(tr("mode must be octal, e.g. \"755\"").into()))?;
    let recursive = match p.get("recursive") {
        None | Some(Json::Null) => false,
        Some(v) => v
            .as_bool()
            .ok_or_else(|| crate::EngineError(tr("recursive must be true or false").into()))?,
    };
    let scope = match p.get("apply").and_then(Json::as_str) {
        None => ChmodScope::All,
        Some(a) => ChmodScope::parse(a)
            .ok_or_else(|| crate::EngineError(tr("apply must be \"all\", \"files\" or \"dirs\"").into()))?,
    };
    let dir = s.pane(side).path.clone();
    if recursive && !s.demo {
        return queue_chmod(s, side, dir.join(&name)?, mode, scope);
    }
    let op = if recursive {
        // Demo: the in-memory file system cannot move to a worker thread; it is quick anyway.
        Op::ChmodTree(dir, name.clone(), mode, scope)
    } else {
        Op::Chmod(dir, name.clone(), mode)
    };
    let log = if recursive {
        format!("SITE CHMOD {mode:o} {name} (recursive)")
    } else {
        format!("SITE CHMOD {mode:o} {name}")
    };
    let after = After {
        logs: vec![log],
        select: Some(name),
    };
    s.fs_op(side, op, after)
}

/// A recursive permission change as a job in the queue: runs on its own connection (or a
/// local worker), shows progress, can be paused and cancelled. Resuming starts over, which is
/// harmless because setting a mode twice changes nothing.
fn queue_chmod(s: &mut Session, side: Side, path: VPath, mode: u32, scope: ChmodScope) -> Result<Json> {
    let name = path.name().unwrap_or_default().to_string();
    let is_folder = s
        .pane(side)
        .listing
        .iter()
        .any(|e| e.name == name && e.kind == ftpcraft_core::EntryKind::Dir);
    if !is_folder {
        return err(trf("Not a folder: {path}", &[("path", &path.to_string())]));
    }
    let pool_key = match side {
        Side::Remote => s.tab.pool_key.clone(),
        Side::Local => {
            s.pools
                .entry(crate::transfer::LOCAL_POOL.to_string())
                .or_insert_with(crate::transfer::Pool::local);
            Some(crate::transfer::LOCAL_POOL.to_string())
        }
    };
    let Some(pool_key) = pool_key else {
        return err(tr("Not connected"));
    };
    let what = match scope {
        ChmodScope::All => tr("all"),
        ChmodScope::Files => tr("files only"),
        ChmodScope::Dirs => tr("folders only"),
    };
    log_remote(s, side, format!("SITE CHMOD {mode:o} {path} (recursive)"));
    let id = s.next_id;
    s.next_id += 1;
    let parent = path.parent().unwrap_or_default();
    s.transfers.push(Transfer {
        id,
        direction: if side == Side::Remote {
            Direction::Upload
        } else {
            Direction::Download
        },
        name,
        is_dir: true,
        from: path.to_string(),
        to: format!("{mode:03o} ({what})"),
        to_dir: parent,
        size: 0,
        done: 0.0,
        speed: 0.0,
        state: TState::Queued,
        payload: None,
        local_path: None,
        remote_path: None,
        resume: false,
        ctl: None,
        tab: s.tab.id,
        pool_key: Some(pool_key),
        chmod: Some(crate::ChmodJob {
            side,
            path,
            mode,
            scope,
            changed: 0,
            failed: 0,
            skipped: 0,
        }),
        edit: None,
        sync: None,
    });
    Ok(json!({"status": "queued", "id": id}))
}

// ---- transfers -----------------------------------------------------------------------------

fn enqueue(s: &mut Session, from: Side, name: &str, as_name: &str) -> Result<()> {
    let src = s.pane(from).path.clone();
    let dst = s.pane(from.other()).path.clone();
    let join = |base: &VPath, n: &str| base.join(n).map(|p| p.to_string()).unwrap_or_default();
    let direction = if from == Side::Local {
        Direction::Upload
    } else {
        Direction::Download
    };
    if s.demo {
        let payload = s.fs_mut(from)?.as_memory_mut().and_then(|m| m.export(&src, name));
        let Some(mut node) = payload else {
            return err(tr("Not found"));
        };
        node.entry.name = as_name.to_string();
        let size = node.total_size().max(1);
        push_transfer(
            s,
            direction,
            as_name,
            node.entry.is_dir(),
            join(&src, name),
            join(&dst, as_name),
            dst,
            size,
            Some(node),
            None,
            None,
        );
        return Ok(());
    }
    let entry = s.pane(from).listing.iter().find(|e| e.name == name).cloned();
    let Some(entry) = entry else {
        return err(trf("Not found: {path}", &[("path", name)]));
    };
    if entry.kind == ftpcraft_core::EntryKind::Symlink && !entry.is_dir() {
        // A link to a file is transferred as that file; links to folders as folders.
    }
    let (local, remote) = match direction {
        Direction::Upload => (LocalFs::os_checked(&src.join(name)?)?, dst.join(as_name)?),
        // The local name comes from the server: it must be a plain name on this system.
        Direction::Download => (LocalFs::os_checked(&dst.join(as_name)?)?, src.join(name)?),
    };
    push_transfer(
        s,
        direction,
        as_name,
        entry.is_dir(),
        join(&src, name),
        join(&dst, as_name),
        dst,
        entry.size.max(1),
        None,
        Some(local),
        Some(remote),
    );
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn push_transfer(
    s: &mut Session,
    direction: Direction,
    name: &str,
    is_dir: bool,
    from: String,
    to: String,
    to_dir: VPath,
    size: u64,
    payload: Option<ftpcraft_vfs::MemNode>,
    local_path: Option<std::path::PathBuf>,
    remote_path: Option<VPath>,
) {
    let id = s.next_id;
    s.next_id += 1;
    s.transfers.push(Transfer {
        id,
        direction,
        name: name.to_string(),
        is_dir,
        from,
        to,
        to_dir,
        size,
        done: 0.0,
        speed: 0.0,
        state: TState::Queued,
        payload,
        local_path,
        remote_path,
        resume: false,
        ctl: None,
        tab: s.tab.id,
        pool_key: s.tab.pool_key.clone(),
        chmod: None,
        edit: None,
        sync: None,
    });
}

/// Files and folders dropped from the system's file manager onto FTPCraft.
fn transfer_upload_paths(s: &mut Session, p: &Json) -> Result<Json> {
    if s.demo {
        return err(tr(
            "Dropping files from outside works with real servers only, not in demo mode.",
        ));
    }
    let paths: Vec<String> = p
        .get("paths")
        .and_then(Json::as_array)
        .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
        .unwrap_or_default();
    let dst = s.tab.remote.path.clone();
    let mut queued = 0;
    let mut skipped = Vec::new();
    for path in paths.iter().take(10_000) {
        let local = std::path::PathBuf::from(path);
        let Some(name) = local.file_name().map(|n| n.to_string_lossy().to_string()) else {
            continue;
        };
        if validate_name(&name).is_err() {
            continue;
        }
        let Ok(meta) = std::fs::metadata(&local) else { continue };
        if exists_in(s, Side::Remote, &name) {
            skipped.push(name);
            continue;
        }
        let remote = dst.join(&name)?;
        push_transfer(
            s,
            Direction::Upload,
            &name,
            meta.is_dir(),
            local.display().to_string(),
            remote.to_string(),
            dst.clone(),
            meta.len().max(1),
            None,
            Some(local),
            Some(remote),
        );
        queued += 1;
    }
    if !skipped.is_empty() {
        s.events.push(Event::Notice {
            message: trf(
                "Already on the server, skipped: {names}",
                &[("names", &skipped.join(", "))],
            ),
        });
    }
    Ok(json!({"queued": queued, "skipped": skipped}))
}

fn exists_in(s: &Session, side: Side, name: &str) -> bool {
    s.pane(side).listing.iter().any(|e| e.name == name)
}

fn transfer(s: &mut Session, p: &Json, from: Side) -> Result<Json> {
    let names = names(s, p, from);
    if names.is_empty() {
        return err(tr("Nothing selected"));
    }
    let mut queued = 0;
    let mut conflicts = Vec::new();
    for n in names {
        if exists_in(s, from.other(), &n) {
            conflicts.push(n);
        } else {
            enqueue(s, from, &n, &n)?;
            queued += 1;
        }
    }
    if let Some(choice) = s.settings.conflict_default
        && !conflicts.is_empty()
    {
        let r = resolve(s, from, std::mem::take(&mut conflicts), choice)?;
        queued += r;
    }
    Ok(json!({"queued": queued, "conflicts": conflicts, "side": from}))
}

fn transfer_upload(s: &mut Session, p: &Json) -> Result<Json> {
    transfer(s, p, Side::Local)
}

fn transfer_download(s: &mut Session, p: &Json) -> Result<Json> {
    transfer(s, p, Side::Remote)
}

fn resolve(s: &mut Session, from: Side, names: Vec<String>, choice: ConflictChoice) -> Result<usize> {
    let mut queued = 0;
    for n in names {
        match choice {
            ConflictChoice::Overwrite => {
                enqueue(s, from, &n, &n)?;
                queued += 1;
            }
            ConflictChoice::OverwriteIfNewer => {
                let src = s
                    .pane(from)
                    .listing
                    .iter()
                    .find(|e| e.name == n)
                    .and_then(|e| e.modified);
                let dst = s
                    .pane(from.other())
                    .listing
                    .iter()
                    .find(|e| e.name == n)
                    .and_then(|e| e.modified);
                if src > dst {
                    enqueue(s, from, &n, &n)?;
                    queued += 1;
                } else {
                    s.log(LogKind::Info, trf("Skipped (target is newer): {name}", &[("name", &n)]));
                }
            }
            ConflictChoice::Rename => {
                let (stem, ext) = match n.rsplit_once('.') {
                    Some((a, b)) if !a.is_empty() => (a.to_string(), format!(".{b}")),
                    _ => (n.clone(), String::new()),
                };
                let mut i = 1;
                let target = loop {
                    let cand = format!("{stem} ({i}){ext}");
                    if !exists_in(s, from.other(), &cand) || i > 9_999 {
                        break cand;
                    }
                    i += 1;
                };
                enqueue(s, from, &n, &target)?;
                queued += 1;
            }
            ConflictChoice::Skip => s.log(LogKind::Info, trf("Skipped: {name}", &[("name", &n)])),
        }
    }
    Ok(queued)
}

fn transfer_resolve(s: &mut Session, p: &Json) -> Result<Json> {
    let from = side(s, p)?;
    let choice: ConflictChoice = serde_json::from_value(p.get("choice").cloned().unwrap_or(Json::Null))
        .map_err(|_| crate::EngineError(tr("choice must be overwrite, overwriteIfNewer, rename or skip").into()))?;
    let names = names(s, p, from);
    let queued = resolve(s, from, names, choice)?;
    Ok(json!({"queued": queued}))
}

// ---- queue ---------------------------------------------------------------------------------

fn set_all(s: &mut Session, paused: bool) -> Result<Json> {
    s.queue_paused = paused;
    if paused {
        // Running real transfers stop now and resume later from where they are.
        for t in &mut s.transfers {
            if t.state == TState::Running
                && let Some(c) = &t.ctl
            {
                c.store(crate::transfer::PAUSE, std::sync::atomic::Ordering::Relaxed);
            }
        }
    }
    Ok(json!({}))
}

fn queue_pause_all(s: &mut Session, _: &Json) -> Result<Json> {
    set_all(s, true)
}

fn queue_resume_all(s: &mut Session, _: &Json) -> Result<Json> {
    set_all(s, false)
}

fn queue_retry_failed(s: &mut Session, _: &Json) -> Result<Json> {
    for t in &mut s.transfers {
        if matches!(t.state, TState::Failed(_)) {
            t.state = TState::Queued;
            t.resume = true;
            if t.payload.is_some() {
                t.done = 0.0;
            }
        }
    }
    Ok(json!({}))
}

fn queue_clear_done(s: &mut Session, _: &Json) -> Result<Json> {
    s.transfers.retain(|t| t.state != TState::Done);
    Ok(json!({}))
}

fn with_transfer(s: &mut Session, p: &Json, f: impl FnOnce(&mut Transfer)) -> Result<Json> {
    let id = req_u64(p, "id")?;
    let t = s
        .transfers
        .iter_mut()
        .find(|t| t.id == id)
        .ok_or_else(|| crate::EngineError(tr("Unknown transfer").into()))?;
    f(t);
    Ok(json!({}))
}

fn queue_pause(s: &mut Session, p: &Json) -> Result<Json> {
    with_transfer(s, p, |t| {
        if matches!(t.state, TState::Queued | TState::Running) {
            if let Some(c) = &t.ctl {
                c.store(crate::transfer::PAUSE, std::sync::atomic::Ordering::Relaxed);
            }
            t.state = TState::Paused;
            t.speed = 0.0;
        }
    })
}

fn queue_resume(s: &mut Session, p: &Json) -> Result<Json> {
    with_transfer(s, p, |t| {
        if t.state == TState::Paused {
            t.state = TState::Queued;
            t.resume = true;
        }
    })
}

fn queue_retry(s: &mut Session, p: &Json) -> Result<Json> {
    with_transfer(s, p, |t| {
        t.state = TState::Queued;
        t.resume = true;
        if t.payload.is_some() {
            t.done = 0.0;
        }
    })
}

fn queue_cancel(s: &mut Session, p: &Json) -> Result<Json> {
    let id = req_u64(p, "id")?;
    if let Some(t) = s.transfers.iter().find(|t| t.id == id)
        && let Some(c) = &t.ctl
    {
        c.store(crate::transfer::CANCEL, std::sync::atomic::Ordering::Relaxed);
    }
    s.transfers.retain(|t| t.id != id);
    Ok(json!({}))
}

fn queue_list(s: &mut Session, _: &Json) -> Result<Json> {
    Ok(Json::Array(s.transfers.iter().map(Transfer::to_json).collect()))
}

// ---- settings, state -----------------------------------------------------------------------

fn toggle_hidden(s: &mut Session, _: &Json) -> Result<Json> {
    s.settings.show_hidden = !s.settings.show_hidden;
    persist_settings(s);
    Ok(json!({"showHidden": s.settings.show_hidden}))
}

fn settings_set(s: &mut Session, p: &Json) -> Result<Json> {
    // Check first, so a bad value changes nothing.
    if let Some(editor) = p.get("editor").and_then(Json::as_str)
        && (editor.len() > crate::edit::MAX_EDITOR_LEN || editor.chars().any(char::is_control))
    {
        return err(tr("The editor setting is too long or contains control characters"));
    }
    let exclude = match p.get("syncExclude") {
        None | Some(Json::Null) => None,
        Some(v) => Some(crate::sync::parse_excludes(v)?),
    };
    if let Some(list) = exclude {
        s.settings.sync_exclude = list;
    }
    if let Some(b) = p.get("mcpSyncRun").and_then(Json::as_bool) {
        s.settings.mcp_sync_run = b;
    }
    if let Some(n) = p.get("parallel").and_then(Json::as_u64) {
        s.settings.parallel = (n as usize).clamp(1, 8);
    }
    if let Some(b) = p.get("showHidden").and_then(Json::as_bool) {
        s.settings.show_hidden = b;
    }
    if let Some(b) = p.get("confirmDelete").and_then(Json::as_bool) {
        s.settings.confirm_delete = b;
    }
    if let Some(v) = p.get("conflictDefault") {
        s.settings.conflict_default = if v.as_str() == Some("ask") {
            None
        } else {
            serde_json::from_value(v.clone()).ok()
        };
    }
    if let Some(store) = p.get("passwordStore").and_then(Json::as_str)
        && matches!(store, "keychain" | "vault")
    {
        s.settings.password_store = store.to_string();
    }
    // Kept as typed (the settings field saves on every key, so trimming would eat spaces);
    // surrounding blanks do not matter when it is split into program and arguments.
    if let Some(editor) = p.get("editor").and_then(Json::as_str) {
        s.settings.editor = editor.to_string();
    }
    if let Some(mb) = p.get("editMaxMb").and_then(Json::as_u64) {
        s.settings.edit_max_mb = mb.clamp(1, 2_048);
    }
    // GUI preferences: merged key by key.
    if let Some(ui) = p.get("ui").and_then(Json::as_object) {
        if !s.settings.ui.is_object() {
            s.settings.ui = json!({});
        }
        if let Some(dst) = s.settings.ui.as_object_mut() {
            for (k, v) in ui {
                dst.insert(k.clone(), v.clone());
            }
        }
    }
    persist_settings(s);
    Ok(json!({}))
}

// ---- password vault -------------------------------------------------------------------

fn vault_status(s: &mut Session, _: &Json) -> Result<Json> {
    let (exists, unlocked) = s
        .vault
        .as_ref()
        .map(|v| (v.exists(), v.unlocked()))
        .unwrap_or((false, false));
    Ok(
        json!({"store": s.settings.password_store, "available": s.vault.is_some(), "exists": exists, "unlocked": unlocked}),
    )
}

fn vault_mut(s: &mut Session) -> Result<&mut crate::vault::Vault> {
    s.vault
        .as_mut()
        .ok_or_else(|| EngineError(tr("The password vault is not available (no config folder)").into()))
}

fn vault_create(s: &mut Session, p: &Json) -> Result<Json> {
    let pw = req_str(p, "password")?.to_string();
    vault_mut(s)?.create(&pw).map_err(|e| EngineError(e.to_string()))?;
    s.settings.password_store = "vault".into();
    persist_settings(s);
    s.flush_vault_queue();
    Ok(json!({"created": true}))
}

fn vault_unlock(s: &mut Session, p: &Json) -> Result<Json> {
    let pw = req_str(p, "password")?.to_string();
    vault_mut(s)?.unlock(&pw).map_err(|e| EngineError(e.to_string()))?;
    s.flush_vault_queue();
    Ok(json!({"unlocked": true}))
}

fn vault_lock(s: &mut Session, _: &Json) -> Result<Json> {
    vault_mut(s)?.lock();
    Ok(json!({"unlocked": false}))
}

fn vault_change(s: &mut Session, p: &Json) -> Result<Json> {
    let pw = req_str(p, "password")?.to_string();
    vault_mut(s)?
        .change_master(&pw)
        .map_err(|e| EngineError(e.to_string()))?;
    Ok(json!({"changed": true}))
}

fn log_clear(s: &mut Session, _: &Json) -> Result<Json> {
    s.log.clear();
    Ok(json!({}))
}

fn session_state(s: &mut Session, _: &Json) -> Result<Json> {
    let conn = match &s.tab.conn {
        Conn::Off => json!({"state": "off"}),
        Conn::Connecting { site, .. } => json!({"state": "connecting", "host": site.host}),
        Conn::Online { site } => {
            json!({"state": "online", "host": site.host, "protocol": site.protocol, "user": site.user})
        }
    };
    Ok(json!({
        "demo": s.demo,
        "tab": s.tab.id,
        "tabs": s.tabs(),
        "connection": conn,
        "local": s.tab.local.path.to_string(),
        "remote": if s.is_online() { Json::String(s.tab.remote.path.to_string()) } else { Json::Null },
        "transfers": s.transfers.len(),
    }))
}

macro_rules! spec {
    ($id:literal, $label:literal, $shortcut:expr, $params:literal, $palette:literal, $enabled:path, $run:path) => {
        CommandSpec {
            id: $id,
            label: $label,
            shortcut: $shortcut,
            params: $params,
            palette: $palette,
            enabled: $enabled,
            run: $run,
        }
    };
}

pub static COMMANDS: &[CommandSpec] = &[
    spec!(
        "site.connect",
        "Connect",
        None,
        "{id, trust?: \"once\"|\"remember\"}",
        false,
        always,
        site_connect
    ),
    spec!(
        "site.quickConnect",
        "Quick connect",
        None,
        "{host, protocol?, user?, port?, trust?}",
        false,
        always,
        site_quick_connect
    ),
    spec!(
        "site.disconnect",
        "Disconnect",
        Some("Cmd+D"),
        "{}",
        true,
        connected_or_connecting,
        disconnect
    ),
    spec!(
        "site.reconnect",
        "Reconnect",
        Some("Cmd+R"),
        "{}",
        true,
        always,
        reconnect
    ),
    spec!(
        "tab.new",
        "New tab",
        Some("Cmd+T"),
        "{site?: id to connect}",
        true,
        always,
        tab_new
    ),
    spec!(
        "tab.close",
        "Close tab",
        Some("Cmd+W"),
        "{tab?}",
        true,
        always,
        tab_close
    ),
    spec!("tab.select", "Switch to tab", None, "{tab}", false, always, tab_select),
    spec!(
        "tab.next",
        "Next tab",
        Some("Ctrl+Tab"),
        "{}",
        true,
        several_tabs,
        tab_next
    ),
    spec!(
        "tab.previous",
        "Previous tab",
        Some("Ctrl+Shift+Tab"),
        "{}",
        true,
        several_tabs,
        tab_prev
    ),
    spec!("tab.list", "List tabs", None, "{}", false, always, tab_list),
    spec!("site.save", "Save server", None, "{site}", false, always, site_save),
    spec!("site.delete", "Delete server", None, "{id}", false, always, site_delete),
    spec!(
        "site.duplicate",
        "Duplicate server",
        None,
        "{id}",
        false,
        always,
        site_duplicate
    ),
    spec!("site.select", "Select server", None, "{id}", false, always, site_select),
    spec!("site.list", "List servers", None, "{}", false, always, site_list),
    spec!(
        "pane.open",
        "Open folder",
        None,
        "{side?, path}",
        false,
        always,
        pane_open
    ),
    spec!(
        "pane.enter",
        "Open subfolder",
        None,
        "{side?, name}",
        false,
        always,
        pane_enter
    ),
    spec!(
        "pane.up",
        "Parent folder",
        Some("Backspace"),
        "{side?}",
        true,
        always,
        pane_up
    ),
    spec!(
        "pane.back",
        "Back",
        Some("Alt+Left"),
        "{side?}",
        true,
        always,
        pane_back
    ),
    spec!(
        "pane.forward",
        "Forward",
        Some("Alt+Right"),
        "{side?}",
        true,
        always,
        pane_forward
    ),
    spec!(
        "pane.refresh",
        "Refresh",
        Some("F5"),
        "{side?}",
        true,
        always,
        pane_refresh
    ),
    spec!("pane.list", "List folder", None, "{side?}", false, always, pane_list),
    spec!(
        "pane.select",
        "Select",
        None,
        "{side?, names, anchor?}",
        false,
        always,
        pane_select
    ),
    spec!("pane.focus", "Focus pane", None, "{side}", false, always, pane_focus),
    spec!(
        "pane.sort",
        "Sort",
        None,
        "{side?, column, ascending?}",
        false,
        always,
        pane_sort
    ),
    spec!(
        "pane.filter",
        "Filter",
        None,
        "{side?, text}",
        false,
        always,
        pane_filter
    ),
    spec!(
        "file.mkdir",
        "New folder",
        Some("Cmd+Shift+N"),
        "{side?, name}",
        false,
        always,
        file_mkdir
    ),
    spec!(
        "file.rename",
        "Rename",
        Some("F2"),
        "{side?, from, to}",
        false,
        always,
        file_rename
    ),
    spec!(
        "file.delete",
        "Delete",
        Some("Del"),
        "{side?, names?}",
        false,
        always,
        file_delete
    ),
    spec!(
        "file.chmod",
        "Change permissions",
        None,
        "{side?, name, mode, recursive?, apply?: all|files|dirs}",
        false,
        always,
        file_chmod
    ),
    spec!(
        "compare.toggle",
        "Compare folders",
        Some("Cmd+Shift+C"),
        "{on?}",
        true,
        always,
        crate::compare::compare_toggle
    ),
    spec!(
        "compare.onlyDifferences",
        "Show only differences",
        None,
        "{on?}",
        true,
        always,
        crate::compare::compare_only_differences
    ),
    spec!(
        "compare.list",
        "List folder differences",
        None,
        "{}",
        false,
        online,
        crate::compare::compare_list
    ),
    spec!(
        "sync.plan",
        "Compare for sync",
        None,
        "{direction: upload|download, mode?: time|size, delete?, exclude?: [names]}",
        false,
        online,
        crate::sync::sync_plan
    ),
    spec!("sync.show", "Show sync plan", None, "{id}", false, always, crate::sync::sync_show),
    spec!(
        "sync.run",
        "Run sync plan",
        None,
        "{id, items?: [index], allowDelete?}",
        false,
        online,
        crate::sync::sync_run
    ),
    spec!(
        "file.edit",
        "Edit file",
        Some("F4"),
        "{name?}",
        true,
        online,
        crate::edit::file_edit
    ),
    spec!(
        "edit.open",
        "Open edited file again",
        None,
        "{id}",
        false,
        always,
        crate::edit::edit_open
    ),
    spec!(
        "edit.upload",
        "Upload edited file now",
        None,
        "{id}",
        false,
        always,
        crate::edit::edit_upload
    ),
    spec!(
        "edit.resolve",
        "Resolve edit conflict",
        None,
        "{id, choice: overwrite|reload}",
        false,
        always,
        crate::edit::edit_resolve
    ),
    spec!(
        "edit.stop",
        "Stop editing",
        None,
        "{id, force?}",
        false,
        always,
        crate::edit::edit_stop
    ),
    spec!("edit.list", "List edited files", None, "{}", false, always, crate::edit::edit_list),
    spec!(
        "transfer.upload",
        "Upload selection",
        None,
        "{names?}",
        true,
        online,
        transfer_upload
    ),
    spec!(
        "transfer.download",
        "Download selection",
        None,
        "{names?}",
        true,
        online,
        transfer_download
    ),
    spec!(
        "vault.status",
        "Password vault status",
        None,
        "{}",
        false,
        always,
        vault_status
    ),
    spec!(
        "vault.create",
        "Create password vault",
        None,
        "{password}",
        false,
        always,
        vault_create
    ),
    spec!(
        "vault.unlock",
        "Unlock password vault",
        None,
        "{password}",
        false,
        always,
        vault_unlock
    ),
    spec!(
        "vault.lock",
        "Lock password vault",
        None,
        "{}",
        true,
        always,
        vault_lock
    ),
    spec!(
        "vault.changePassword",
        "Change master password",
        None,
        "{password}",
        false,
        always,
        vault_change
    ),
    spec!(
        "transfer.uploadPaths",
        "Upload files from the computer",
        None,
        "{paths}",
        false,
        online,
        transfer_upload_paths
    ),
    spec!(
        "transfer.resolve",
        "Resolve conflicts",
        None,
        "{side, names, choice}",
        false,
        online,
        transfer_resolve
    ),
    spec!("queue.pauseAll", "Pause all", None, "{}", true, always, queue_pause_all),
    spec!(
        "queue.resumeAll",
        "Resume all",
        None,
        "{}",
        true,
        always,
        queue_resume_all
    ),
    spec!(
        "queue.retryFailed",
        "Retry failed",
        None,
        "{}",
        true,
        always,
        queue_retry_failed
    ),
    spec!(
        "queue.clearDone",
        "Clear finished",
        None,
        "{}",
        true,
        always,
        queue_clear_done
    ),
    spec!(
        "queue.pause",
        "Pause transfer",
        None,
        "{id}",
        false,
        always,
        queue_pause
    ),
    spec!(
        "queue.resume",
        "Resume transfer",
        None,
        "{id}",
        false,
        always,
        queue_resume
    ),
    spec!(
        "queue.retry",
        "Retry transfer",
        None,
        "{id}",
        false,
        always,
        queue_retry
    ),
    spec!(
        "queue.cancel",
        "Cancel transfer",
        None,
        "{id}",
        false,
        always,
        queue_cancel
    ),
    spec!("queue.list", "List transfers", None, "{}", false, always, queue_list),
    spec!(
        "view.toggleHidden",
        "Show hidden files",
        Some("Cmd+H"),
        "{}",
        true,
        always,
        toggle_hidden
    ),
    spec!(
        "settings.set",
        "Change settings",
        None,
        "{parallel?, showHidden?, confirmDelete?, conflictDefault?, passwordStore?, editor?, editMaxMb?, syncExclude?, mcpSyncRun?}",
        false,
        always,
        settings_set
    ),
    spec!("log.clear", "Clear log", None, "{}", false, always, log_clear),
    spec!(
        "session.state",
        "Session state",
        None,
        "{}",
        false,
        always,
        session_state
    ),
];
