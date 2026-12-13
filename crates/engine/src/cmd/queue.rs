//! Commands for transfers and the queue: enqueue uploads and downloads, resolve conflicts, pause, resume, retry, cancel.

use super::*;

pub(super) fn enqueue(s: &mut Session, from: Side, name: &str, as_name: &str) -> Result<()> {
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
pub(super) fn push_transfer(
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
pub(super) fn transfer_upload_paths(s: &mut Session, p: &Json) -> Result<Json> {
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

pub(super) fn exists_in(s: &Session, side: Side, name: &str) -> bool {
    s.pane(side).listing.iter().any(|e| e.name == name)
}

pub(super) fn transfer(s: &mut Session, p: &Json, from: Side) -> Result<Json> {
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

pub(super) fn transfer_upload(s: &mut Session, p: &Json) -> Result<Json> {
    transfer(s, p, Side::Local)
}

pub(super) fn transfer_download(s: &mut Session, p: &Json) -> Result<Json> {
    transfer(s, p, Side::Remote)
}

pub(super) fn resolve(s: &mut Session, from: Side, names: Vec<String>, choice: ConflictChoice) -> Result<usize> {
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

pub(super) fn transfer_resolve(s: &mut Session, p: &Json) -> Result<Json> {
    let from = side(s, p)?;
    let choice: ConflictChoice = serde_json::from_value(p.get("choice").cloned().unwrap_or(Json::Null))
        .map_err(|_| crate::EngineError(tr("choice must be overwrite, overwriteIfNewer, rename or skip").into()))?;
    let names = names(s, p, from);
    let queued = resolve(s, from, names, choice)?;
    Ok(json!({"queued": queued}))
}

pub(super) fn set_all(s: &mut Session, paused: bool) -> Result<Json> {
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

pub(super) fn queue_pause_all(s: &mut Session, _: &Json) -> Result<Json> {
    set_all(s, true)
}

pub(super) fn queue_resume_all(s: &mut Session, _: &Json) -> Result<Json> {
    set_all(s, false)
}

pub(super) fn queue_retry_failed(s: &mut Session, _: &Json) -> Result<Json> {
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

pub(super) fn queue_clear_done(s: &mut Session, _: &Json) -> Result<Json> {
    s.transfers.retain(|t| t.state != TState::Done);
    Ok(json!({}))
}

pub(super) fn with_transfer(s: &mut Session, p: &Json, f: impl FnOnce(&mut Transfer)) -> Result<Json> {
    let id = req_u64(p, "id")?;
    let t = s
        .transfers
        .iter_mut()
        .find(|t| t.id == id)
        .ok_or_else(|| crate::EngineError(tr("Unknown transfer").into()))?;
    f(t);
    Ok(json!({}))
}

pub(super) fn queue_pause(s: &mut Session, p: &Json) -> Result<Json> {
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

pub(super) fn queue_resume(s: &mut Session, p: &Json) -> Result<Json> {
    with_transfer(s, p, |t| {
        if t.state == TState::Paused {
            t.state = TState::Queued;
            t.resume = true;
        }
    })
}

pub(super) fn queue_retry(s: &mut Session, p: &Json) -> Result<Json> {
    with_transfer(s, p, |t| {
        t.state = TState::Queued;
        t.resume = true;
        if t.payload.is_some() {
            t.done = 0.0;
        }
    })
}

pub(super) fn queue_cancel(s: &mut Session, p: &Json) -> Result<Json> {
    let id = req_u64(p, "id")?;
    if let Some(t) = s.transfers.iter().find(|t| t.id == id)
        && let Some(c) = &t.ctl
    {
        c.store(crate::transfer::CANCEL, std::sync::atomic::Ordering::Relaxed);
    }
    s.transfers.retain(|t| t.id != id);
    Ok(json!({}))
}

pub(super) fn queue_list(s: &mut Session, _: &Json) -> Result<Json> {
    Ok(Json::Array(s.transfers.iter().map(Transfer::to_json).collect()))
}
