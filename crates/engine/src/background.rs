//! Messages from the browsing worker: connected, failed, lost, operation results.

use super::*;

impl Session {
    pub(crate) fn poll_worker(&mut self) {
        let Some(w) = &self.tab.worker else { return };
        for m in w.poll() {
            match m {
                Msg::Connected {
                    home,
                    key_type,
                    fingerprint,
                } => self.on_connected(home, key_type, fingerprint),
                Msg::Failed(e) => self.on_connect_failed(e),
                Msg::Done { id, result } => self.on_done(id, result),
                Msg::Lost(detail) if self.tab.worker.is_some() && self.is_online() => {
                    // Logs while the line can still name the server, then plans a reconnect.
                    self.on_lost(&detail);
                    return;
                }
                Msg::Closed | Msg::Lost(_) => {
                    if self.tab.worker.is_some() {
                        if self.is_online() {
                            let msg = tr("The connection was closed").to_string();
                            self.log(LogKind::Error, msg.clone());
                            self.events.push(Event::Error { message: msg });
                        }
                        self.drop_connection();
                    }
                    return;
                }
            }
        }
    }

    /// Drop the current tab's connection. If no other tab is connected to the same server,
    /// its running transfers stop and continue from where they are after reconnecting.
    pub(crate) fn drop_connection(&mut self) {
        if let Some(key) = self.tab.pool_key.take()
            && !self.others.iter().any(|t| t.pool_key.as_ref() == Some(&key))
        {
            let mut cut_off = Vec::new();
            for t in &mut self.transfers {
                if t.delete.is_some() {
                    if matches!(t.state, TState::Queued | TState::Running) && t.pool_key.as_ref() == Some(&key) {
                        if let Some(c) = t.ctl.take() {
                            c.store(transfer::CANCEL, std::sync::atomic::Ordering::Relaxed);
                        }
                        t.state = delete::lost(t.done as usize);
                        cut_off.push(t.state.clone());
                    }
                    continue;
                }
                if t.pool_key.as_ref() != Some(&key) {
                    continue;
                }
                if t.state != TState::Running {
                    // Its worker may still be stopping; nobody will hear of that any more.
                    if let Some(c) = t.ctl.take() {
                        c.store(transfer::PAUSE, std::sync::atomic::Ordering::Relaxed);
                    }
                } else {
                    if let Some(c) = &t.ctl {
                        c.store(transfer::PAUSE, std::sync::atomic::Ordering::Relaxed);
                    }
                    t.state = TState::Queued;
                    t.resume = true;
                    t.speed = 0.0;
                    t.ctl = None;
                }
            }
            self.pools.remove(&key);
            for state in cut_off {
                if let TState::Failed(message) = state {
                    self.log(LogKind::Error, message.clone());
                    self.events.push(Event::Error { message });
                }
            }
        }
        self.tab.worker = None;
        self.tab.pending.clear();
        self.preview_connection_lost();
        self.tab.remote_fs = None;
        self.tab.remote = Pane::new(VPath::root());
        self.tab.conn = Conn::Off;
        self.tab.connect_ctx = None;
        self.tab.sync_browse = None;
    }

    pub(crate) fn on_connected(&mut self, home: VPath, key_type: String, fingerprint: String) {
        let Some(ctx) = self.tab.connect_ctx.take() else { return };
        if ctx.remember {
            match self
                .known_hosts
                .trust(&ctx.site.host, ctx.site.port, &key_type, &fingerprint)
            {
                Ok(()) => self.log(
                    LogKind::Info,
                    trf("Host key for {host} saved", &[("host", &ctx.site.host)]),
                ),
                Err(e) => self.log(
                    LogKind::Error,
                    trf("Could not save the host key: {detail}", &[("detail", &e.to_string())]),
                ),
            }
        }
        if let Some(x) = self.sites.iter_mut().find(|x| x.id == ctx.site.id) {
            x.host_key_known = true;
        }
        if ctx.save_password
            && let Some(pw) = self.secrets.get(&ctx.secret_key).cloned()
        {
            self.save_password(&ctx.secret_key, &pw);
        }
        let detail = if key_type.is_empty() {
            ctx.site.protocol.label().to_string()
        } else {
            format!("{}, {key_type}", ctx.site.protocol.label())
        };
        self.log(LogKind::Reply, trf("Connected ({detail})", &[("detail", &detail)]));
        if ctx.site.protocol == ftpcraft_core::Protocol::Ftp {
            self.log(
                LogKind::Error,
                tr("Warning: FTP sends password and data in plain text").to_string(),
            );
        }
        // Transfer workers open their own connections with the verified identity.
        let mut spec = ctx.spec.clone();
        if !fingerprint.is_empty() {
            spec.known_fingerprint = Some(fingerprint.clone());
        }
        spec.accept_fingerprint = None;
        // Up to 8 workers; each connects only when it gets its first job. A second tab on the
        // same server reuses the pool that is already there.
        let key = pool_key(&ctx.site);
        self.pools
            .entry(key.clone())
            .or_insert_with(|| transfer::Pool::new(spec, 8));
        self.resume_lost(&key);
        self.tab.pool_key = Some(key);
        self.log(LogKind::Reply, trf("Logged in as {user}", &[("user", &ctx.site.user)]));
        // A fresh connection starts in the pair marked "open on connect", else in the
        // server's start folders.
        let (start_local, start_remote) = crate::pairs::start_folders(&ctx.site);
        let target = match (&ctx.reconnect, start_remote) {
            // Connected again after a loss: back to the folder the tab showed.
            (Some(r), _) => {
                self.log(LogKind::Info, tr("Reconnected").to_string());
                r.dir.clone()
            }
            (None, Some(p)) => p,
            _ => home.clone(),
        };
        if ctx.reconnect.is_none()
            && let Some(local) = start_local
            && local != self.tab.local.path
            && ftpcraft_vfs::LocalFs::os_checked(&local).is_ok_and(|p| p.is_dir())
        {
            let _ = self.navigate(Side::Local, local);
        }
        self.tab.remote = Pane::new(target.clone());
        self.tab.conn = Conn::Online { site: ctx.site };
        let p = target.to_string();
        self.log(LogKind::Command, format!("LIST {p}"));
        let fallback = (target != home).then_some(home);
        let _ = self.send(
            Op::List(target.clone()),
            Pending::Navigate {
                side: Side::Remote,
                target,
                hist: Hist::None,
                select: None,
                fallback,
                mirror: false,
            },
        );
    }

    pub(crate) fn on_connect_failed(&mut self, e: ConnectError) {
        let ctx = self.tab.connect_ctx.take();
        self.drop_connection();
        let Some(ctx) = ctx else { return };
        let site = &ctx.site;
        // An automatic attempt that failed on the network: try again later. Anything else
        // (password, host key) needs the user and is handled below as usual.
        if let Some(r) = &ctx.reconnect
            && let ConnectError::Timeout | ConnectError::Network(_) | ConnectError::Protocol(_) = &e
        {
            self.log_from(LogKind::Error, e.to_string(), site.name.clone());
            self.reconnect_failed(r.clone());
            return;
        }
        if let Some(r) = &ctx.reconnect {
            // Keep server and folder: answering the question reruns `site.reconnect`.
            self.tab.reconnect = Some(reconnect::Reconnect { at: None, ..r.clone() });
        }
        match e {
            ConnectError::HostKeyUnknown { key_type, fingerprint } => {
                self.log(
                    LogKind::Info,
                    trf("Unknown host key for {host}", &[("host", &site.host)]),
                );
                self.events.push(Event::HostKeyUnknown {
                    command: ctx.command,
                    params: ctx.params,
                    host: site.host.clone(),
                    port: site.port,
                    key_type,
                    fingerprint,
                });
            }
            ConnectError::HostKeyChanged { expected, got, .. } => {
                let msg = trf(
                    "Warning: the server key of {host} has changed (stored {expected}, now {got}). This can mean an attack. Not connected.",
                    &[("host", &site.host), ("expected", &expected), ("got", &got)],
                );
                self.log(LogKind::Error, msg.clone());
                self.events.push(Event::Error { message: msg });
            }
            ConnectError::AuthFailed { .. } | ConnectError::KeyPassphrase { .. } => {
                self.secrets.remove(&ctx.secret_key);
                let (passphrase, failed, msg) = match e {
                    ConnectError::KeyPassphrase { wrong: false } => {
                        (true, false, tr("The key file is protected by a passphrase").to_string())
                    }
                    ConnectError::KeyPassphrase { wrong: true } => {
                        (true, true, tr("Wrong passphrase for the key file").to_string())
                    }
                    _ => (false, true, tr("Login failed: user or password wrong").to_string()),
                };
                self.log(if failed { LogKind::Error } else { LogKind::Info }, msg);
                self.events.push(Event::PasswordRequired {
                    command: ctx.command,
                    params: ctx.params,
                    host: site.host.clone(),
                    user: site.user.clone(),
                    failed,
                    passphrase,
                });
            }
            ConnectError::KeyFile(d) => {
                let msg = trf("Could not read the key file: {detail}", &[("detail", &d)]);
                self.log(LogKind::Error, msg.clone());
                self.events.push(Event::Error { message: msg });
            }
            ConnectError::Agent(d) => {
                let msg = trf("SSH agent: {detail}", &[("detail", &d)]);
                self.log(LogKind::Error, msg.clone());
                self.events.push(Event::Error { message: msg });
            }
            ConnectError::Timeout => {
                let msg = trf("Connection to {host} timed out", &[("host", &site.host)]);
                self.log(LogKind::Error, msg.clone());
                self.events.push(Event::Error { message: msg });
            }
            ConnectError::Network(d) | ConnectError::Protocol(d) => {
                let msg = trf(
                    "Could not connect to {host}: {detail}",
                    &[("host", &site.host), ("detail", &d)],
                );
                self.log(LogKind::Error, msg.clone());
                self.events.push(Event::Error { message: msg });
            }
        }
    }

    pub(crate) fn on_done(&mut self, id: u64, result: std::result::Result<OpOut, ftpcraft_vfs::VfsError>) {
        let Some(pending) = self.tab.pending.remove(&id) else {
            return;
        };
        match (pending, result) {
            (Pending::Preview { id }, result) => self.finish_preview(id, result),
            (
                Pending::Navigate {
                    side,
                    target,
                    hist,
                    select,
                    mirror,
                    ..
                },
                Ok(OpOut::Listing(l)),
            ) => {
                self.arrive(side, target, hist, l, select, mirror);
                if side == Side::Remote {
                    let n = self.tab.remote.listing.len().to_string();
                    self.log(
                        LogKind::Reply,
                        trf("Directory listing received: {count} entries", &[("count", &n)]),
                    );
                }
            }
            (
                Pending::Navigate {
                    side,
                    fallback: Some(home),
                    ..
                },
                Err(e),
            ) => {
                self.log(LogKind::Error, EngineError::from(e).0);
                let _ = self.send(
                    Op::List(home.clone()),
                    Pending::Navigate {
                        side,
                        target: home,
                        hist: Hist::None,
                        select: None,
                        fallback: None,
                        mirror: false,
                    },
                );
            }
            (Pending::Reload { side, select, then }, Ok(OpOut::Listing(l))) => {
                self.set_listing(side, l, select);
                self.run_then(then);
            }
            (Pending::Op { side, mut after }, Ok(out)) => {
                let then = after.then.take();
                let (_, select) = self.finish_op(side, out, after);
                let _ = self.reload_then(side, select, then);
            }
            (
                Pending::Navigate {
                    side,
                    target,
                    mirror: true,
                    ..
                },
                Err(e),
            ) => {
                self.pane_mut(side).loading = false;
                self.log(LogKind::Error, EngineError::from(e).0);
                self.counterpart_failed(side, &target);
            }
            (Pending::Navigate { side, .. } | Pending::Reload { side, .. }, Err(e)) => {
                self.pane_mut(side).loading = false;
                let msg = EngineError::from(e).0;
                self.log(LogKind::Error, msg.clone());
                self.events.push(Event::Error { message: msg });
            }
            (Pending::Copy(copy), Ok(OpOut::Listing(l))) => match cmd::finish_copy(self, &copy, &l.entries) {
                Ok(result) => self.events.push(Event::TransferPrepared {
                    tab: self.tab.id,
                    result,
                }),
                Err(e) => {
                    self.log(LogKind::Error, e.0.clone());
                    self.events.push(Event::Error { message: e.0 });
                }
            },
            (Pending::Op { .. } | Pending::Copy(_), Err(e)) => {
                let msg = EngineError::from(e).0;
                self.log(LogKind::Error, msg.clone());
                self.events.push(Event::Error { message: msg });
            }
            (p, Ok(_)) => self.log(LogKind::Error, format!("unexpected reply for {p:?}")),
        }
    }
}
