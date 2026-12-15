//! Commands for servers: connect, disconnect, reconnect and the saved server list.

use super::*;

pub(crate) fn connect_site(s: &mut Session, site: Site, p: &Json, command: &str) -> Result<Json> {
    if site.host.trim().is_empty() {
        return err(tr("Please enter a host"));
    }
    // Connecting (also to another server) ends a planned automatic reconnect.
    s.tab.reconnect = None;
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
        reconnect: None,
    });
    s.tab.conn = Conn::Connecting { site, since: s.now };
    Ok(json!({"status": "connecting"}))
}

pub(super) fn site_connect(s: &mut Session, p: &Json) -> Result<Json> {
    let id = req_u64(p, "id")? as u32;
    let Some(site) = s.site(id).cloned() else {
        return err(tr("Unknown server"));
    };
    connect_site(s, site, p, "site.connect")
}

pub(super) fn site_quick_connect(s: &mut Session, p: &Json) -> Result<Json> {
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

pub(super) fn disconnect(s: &mut Session, _: &Json) -> Result<Json> {
    s.disconnect_tab();
    Ok(json!({}))
}

pub(super) fn reconnect(s: &mut Session, p: &Json) -> Result<Json> {
    // After a lost connection: the same server and folder, right now (also while an
    // automatic attempt is still planned). `p` may carry a password or host-key answer.
    if matches!(s.tab.conn, Conn::Off)
        && let Some(r) = s.tab.reconnect.take()
    {
        let r = crate::reconnect::Reconnect {
            // A manual attempt does not start another automatic round.
            attempt: crate::reconnect::RECONNECT_DELAYS.len(),
            at: None,
            ..r
        };
        let out = connect_site(s, r.site.clone(), p, "site.reconnect")?;
        match s.tab.connect_ctx.as_mut() {
            Some(ctx) => ctx.reconnect = Some(r),
            None => s.tab.reconnect = Some(r),
        }
        return Ok(out);
    }
    let site = match &s.tab.conn {
        Conn::Online { site } | Conn::Connecting { site, .. } => Some(site.clone()),
        Conn::Off => s.selected_site.and_then(|id| s.site(id).cloned()),
    };
    let Some(site) = site else {
        return err(tr("No server selected"));
    };
    connect_site(s, site, &json!({}), "site.reconnect")
}

pub(super) fn site_save(s: &mut Session, p: &Json) -> Result<Json> {
    let v = p.get("site").cloned().unwrap_or(Json::Null);
    let mut site: Site = serde_json::from_value(v)
        .map_err(|e| crate::EngineError(trf("Invalid input: {detail}", &[("detail", &e.to_string())])))?;
    if site.name.trim().is_empty() {
        return err(tr("Please enter a name"));
    }
    // Folder pairs change only through the pair.* commands: keep the saved ones.
    site.pairs = s.site(site.id).map(|x| x.pairs.clone()).unwrap_or_default();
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

pub(super) fn site_delete(s: &mut Session, p: &Json) -> Result<Json> {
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

pub(super) fn site_duplicate(s: &mut Session, p: &Json) -> Result<Json> {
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

pub(crate) fn secret_key(site: &Site) -> String {
    format!("{}@{}:{}", site.user, site.host.to_ascii_lowercase(), site.port)
}

pub(crate) fn persist_sites(s: &mut Session) {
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

pub(super) fn site_select(s: &mut Session, p: &Json) -> Result<Json> {
    let id = req_u64(p, "id")? as u32;
    if s.site(id).is_none() {
        return err(tr("Unknown server"));
    }
    s.selected_site = Some(id);
    Ok(json!({}))
}

pub(super) fn site_list(s: &mut Session, _: &Json) -> Result<Json> {
    Ok(serde_json::to_value(&s.sites).unwrap_or(Json::Null))
}
