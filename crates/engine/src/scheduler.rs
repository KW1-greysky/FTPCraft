//! Starts queued transfers in the server pools and applies what the workers report.

use super::*;

impl Session {
    /// Start queued real transfers (up to the parallel limit) and apply worker reports.
    pub(crate) fn run_transfers(&mut self, dt: f64) {
        use std::sync::atomic::AtomicU8;
        self.start_deletes();
        if !self.queue_paused {
            let deleting = self.deleting();
            let mut free = self
                .settings
                .parallel
                .saturating_sub({
                    let copies = self.transfers.iter().filter(|t| t.delete.is_none());
                    copies.filter(|t| t.state == TState::Running).count()
                });
            for (priority, i) in Priority::passes(self.transfers.len()) {
                if free == 0 {
                    break;
                }
                let Some(t) = self.transfers.get_mut(i) else { break };
                // `ctl` still set: paused and resumed so quickly that its worker has not stopped yet.
                if t.state != TState::Queued || t.priority != priority || t.ctl.is_some() {
                    continue;
                }
                if t.delete.is_some() || deleting.overlaps(t) {
                    continue;
                }
                // A copy needs both ends; a permission job only its folder.
                let (local, remote, chmod) = match (&t.chmod, &t.sync, &t.local_path, &t.remote_path) {
                    (Some(c), ..) => (std::path::PathBuf::new(), c.path.clone(), Some((c.mode, c.scope))),
                    (None, Some(j), ..) => (std::path::PathBuf::new(), j.remote_root.clone(), None),
                    (None, None, Some(l), Some(r)) => (l.clone(), r.clone(), None),
                    _ => continue,
                };
                // Waits until a tab connects to its server again.
                let Some(pool) = t.pool_key.as_ref().and_then(|k| self.pools.get(k)) else {
                    continue;
                };
                let ctl = std::sync::Arc::new(AtomicU8::new(transfer::RUN));
                // Edited files always go whole (an editor rewrites them) and uploads are checked
                // against what the server had when we last looked.
                let job = transfer::Job {
                    id: t.id,
                    direction: t.direction,
                    local,
                    remote,
                    is_dir: t.is_dir,
                    resume: t.resume && t.edit.is_none(),
                    ctl: ctl.clone(),
                    chmod,
                    expect: t.edit.as_ref().and_then(|e| e.expect),
                    report: t.edit.is_some(),
                    sync: t.sync.clone(),
                    delete: None,
                };
                if pool.send(job) {
                    t.ctl = Some(ctl);
                    t.state = TState::Running;
                    t.speed = 0.0;
                    free -= 1;
                }
            }
        }
        let msgs: Vec<transfer::XMsg> = self.pools.values().flat_map(transfer::Pool::poll).collect();
        let mut finished = Vec::new();
        let mut failed = Vec::new();
        let mut changed = Vec::new();
        let mut deleted = Vec::new();
        let mut edit_msgs = Vec::new();
        let mut planned = Vec::new();
        for m in msgs {
            let id = m.id();
            let Some(t) = self.transfers.iter_mut().find(|t| t.id == id) else {
                continue;
            };
            if let Some(link) = &t.edit {
                match &m {
                    transfer::XMsg::Done { .. }
                    | transfer::XMsg::Failed { .. }
                    | transfer::XMsg::Conflict { .. }
                    | transfer::XMsg::Stat { .. } => edit_msgs.push((link.id, id, t.direction, m.clone())),
                    _ => {}
                }
            }
            // A deletion ends once: it never goes back into the queue by itself.
            let m = match (m, &t.delete) {
                (transfer::XMsg::Stopped { id, .. }, Some(_)) => transfer::XMsg::Deleted {
                    id,
                    outcome: delete::Outcome {
                        deleted: 0,
                        failed: 0,
                        errors: Vec::new(),
                        end: delete::End::Cancelled,
                    },
                },
                (m, _) => m,
            };
            match m {
                transfer::XMsg::Deleted { outcome, .. } => {
                    t.done = outcome.deleted as f64;
                    t.ctl = None;
                    t.state = delete::state_after(&outcome);
                    if let Some(d) = &mut t.delete {
                        d.deleted = outcome.deleted;
                        d.failed = outcome.failed;
                        deleted.push((d.clone(), t.pool_key.clone(), t.state.clone(), outcome.errors));
                    }
                }
                transfer::XMsg::Failed { error, .. } if t.delete.is_some() => {
                    t.ctl = None;
                    t.state = TState::Failed(error);
                    if let Some(d) = &t.delete {
                        deleted.push((d.clone(), t.pool_key.clone(), t.state.clone(), Vec::new()));
                    }
                }
                transfer::XMsg::Conflict { .. } => {
                    // Nothing was sent; the edit reports it. The row leaves the queue.
                    t.state = TState::Done;
                    t.ctl = None;
                    t.speed = 0.0;
                }
                transfer::XMsg::Stat { .. } => {}
                transfer::XMsg::Planned { body, .. } => {
                    t.done = body.seen as f64;
                    t.speed = 0.0;
                    t.ctl = None;
                    t.state = TState::Done;
                    planned.push((id, *body));
                }
                transfer::XMsg::Changed {
                    changed: n,
                    failed: f,
                    skipped,
                    errors,
                    ..
                } => {
                    t.done = n as f64;
                    t.speed = 0.0;
                    t.ctl = None;
                    t.state = TState::Done;
                    if let Some(c) = &mut t.chmod {
                        c.changed = n;
                        c.failed = f;
                        c.skipped = skipped;
                        changed.push((c.clone(), t.pool_key.clone(), errors));
                    }
                }
                transfer::XMsg::Total { total, .. } => t.size = total.max(1),
                transfer::XMsg::Progress { done, .. } => {
                    let delta = (done as f64 - t.done).max(0.0);
                    // Smoothed speed from reports ~10× per second.
                    let inst = if dt > 0.0 { delta / dt.max(0.05) } else { 0.0 };
                    t.speed = if t.speed == 0.0 {
                        inst
                    } else {
                        t.speed * 0.8 + inst * 0.2
                    };
                    t.done = done as f64;
                }
                transfer::XMsg::Done { .. } => {
                    t.done = t.size as f64;
                    t.speed = 0.0;
                    t.state = TState::Done;
                    t.ctl = None;
                    finished.push((
                        t.direction,
                        t.name.clone(),
                        t.size,
                        t.to_dir.clone(),
                        t.pool_key.clone(),
                        t.edit.is_some(),
                    ));
                }
                transfer::XMsg::Stopped { done, .. } => {
                    t.done = done as f64;
                    t.speed = 0.0;
                    t.ctl = None;
                    t.resume = true;
                    if t.state == TState::Running {
                        t.state = TState::Queued;
                    }
                }
                transfer::XMsg::Failed { error, lost, .. } => {
                    t.speed = 0.0;
                    t.ctl = None;
                    t.resume = true;
                    t.state = TState::Failed(error.clone());
                    failed.push(format!("{}: {error}", t.name));
                    // Edited files have their own state and are not restarted behind their back.
                    if lost && t.edit.is_none() {
                        self.lost_transfers.insert(id);
                    }
                }
            }
        }
        for line in failed {
            self.log(LogKind::Error, line);
        }
        for (job, pool, errors) in changed {
            self.report_changed(job.changed, job.failed, job.skipped, &errors);
            self.reload_inside(job.side, &job.path, pool.as_deref());
        }
        for (job, pool, state, errors) in deleted {
            self.report_deleted(&job, pool.as_deref(), &state, &errors);
        }
        for (dir, name, size, to_dir, pool, edited) in finished {
            let text = if dir == Direction::Upload {
                "Uploaded: {name} ({size})"
            } else {
                "Downloaded: {name} ({size})"
            };
            let sz = ftpcraft_i18n::fmt_size(size);
            self.log(LogKind::Reply, trf(text, &[("name", &name), ("size", &sz)]));
            // An edited file is downloaded into a temporary folder, not into a pane.
            if !(edited && dir == Direction::Download) {
                self.reload_where(dir, &to_dir, pool.as_deref());
            }
        }
        // Conflicts leave no row behind.
        let gone: Vec<u64> = edit_msgs
            .iter()
            .filter(|(.., m)| matches!(m, transfer::XMsg::Conflict { .. }))
            .map(|(_, tid, ..)| *tid)
            .collect();
        self.transfers.retain(|t| !gone.contains(&t.id));
        for (edit_id, tid, dir, m) in edit_msgs {
            self.on_edit_transfer(edit_id, tid, dir, m);
        }
        for (tid, body) in planned {
            self.on_sync_planned(tid, body);
        }
    }

    /// After a permission job on `folder`: reload every tab showing it, its parent or anything
    /// inside it (on the server: only tabs connected to the same server).
    pub(crate) fn reload_inside(&mut self, side: Side, folder: &VPath, pool: Option<&str>) {
        let parent = folder.parent();
        self.for_each_tab(|s| {
            let same_server = side == Side::Local || s.tab.pool_key.as_deref() == pool;
            let path = &s.pane(side).path;
            let shows = path.segments().starts_with(folder.segments()) || parent.as_ref() == Some(path);
            if same_server && shows && (side == Side::Local || s.is_online()) {
                let _ = s.reload(side);
            }
        });
    }

    /// After a finished transfer: reload every tab that shows the target folder (for uploads
    /// only tabs connected to the same server).
    pub(crate) fn reload_where(&mut self, dir: Direction, to_dir: &VPath, pool: Option<&str>) {
        let side = if dir == Direction::Upload {
            Side::Remote
        } else {
            Side::Local
        };
        self.for_each_tab(|s| {
            let same_server = side == Side::Local || pool.is_none() || s.tab.pool_key.as_deref() == pool;
            if same_server && s.pane(side).path == *to_dir && (side == Side::Local || s.is_online()) {
                let _ = s.reload(side);
            }
        });
    }
}
