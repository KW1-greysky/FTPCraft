//! Commands for transfers and the queue: enqueue uploads and downloads, resolve conflicts, pause, resume, retry, cancel.

use super::*;

/// Queue one entry of `copy` under the name `as_name`.
fn enqueue(s: &mut Session, copy: &Copy, entry: &Entry, as_name: &str) -> Result<()> {
    let (src, dst, name) = (&copy.source, &copy.to, entry.name.as_str());
    let join = |base: &VPath, n: &str| base.join(n).map(|p| p.to_string()).unwrap_or_default();
    let direction = if copy.from == Side::Local {
        Direction::Upload
    } else {
        Direction::Download
    };
    if s.demo {
        let payload = s.fs_mut(copy.from)?.as_memory_mut().and_then(|m| m.export(src, name));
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
            join(src, name),
            join(dst, as_name),
            dst.clone(),
            size,
            Some(node),
            None,
            None,
        );
        return Ok(());
    }
    // A link to a file is transferred as that file; links to folders as folders.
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
        join(src, name),
        join(dst, as_name),
        dst.clone(),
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
        priority: Priority::Normal,
        tab: s.tab.id,
        pool_key: s.tab.pool_key.clone(),
        chmod: None,
        edit: None,
        sync: None,
        delete: None,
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

/// The entries `names` of the folder open on `side`.
fn entries(s: &Session, side: Side, names: &[String]) -> Result<Vec<Entry>> {
    let listing = &s.pane(side).listing;
    names
        .iter()
        .map(|n| match listing.iter().find(|e| &e.name == n) {
            Some(e) => Ok(e.clone()),
            None => err(trf("Not found: {path}", &[("path", n)])),
        })
        .collect()
}

/// `to`: the target folder; without it, the folder open on the other side.
fn target(s: &Session, p: &Json, from: Side) -> Result<VPath> {
    match p.get("to") {
        None | Some(Json::Null) => Ok(s.pane(from.other()).path.clone()),
        Some(Json::String(t)) => Ok(VPath::parse(t)?),
        Some(_) => err(tr("to must be the path of a folder")),
    }
}

/// Find out which names exist in the target folder, then queue. A server folder that is not
/// open is read in the background: the answer comes as [`Event::TransferPrepared`].
fn start_copy(s: &mut Session, copy: Copy) -> Result<Json> {
    let side = copy.from.other();
    if s.pane(side).path == copy.to {
        let existing = s.pane(side).listing.clone();
        return finish_copy(s, &copy, &existing);
    }
    log_remote(s, side, format!("LIST {}", copy.to));
    if side == Side::Remote && s.tab.worker.is_some() {
        s.send(Op::List(copy.to.clone()), Pending::Copy(copy))?;
        return Ok(json!({"status": "pending"}));
    }
    let existing = s.fs_mut(side)?.list(&copy.to)?.entries;
    finish_copy(s, &copy, &existing)
}

/// Queue `copy`; `existing` is what its target folder contains. Names that exist there follow
/// `copy.choice`, or are reported (and not queued) when there is none.
pub(crate) fn finish_copy(s: &mut Session, copy: &Copy, existing: &[Entry]) -> Result<Json> {
    let there: std::collections::HashMap<&str, &Entry> = existing.iter().map(|e| (e.name.as_str(), e)).collect();
    let mut queued = 0;
    let mut conflicts: Vec<&Entry> = Vec::new();
    for e in &copy.entries {
        let name = e.name.as_str();
        let Some(old) = there.get(name) else {
            enqueue(s, copy, e, name)?;
            queued += 1;
            continue;
        };
        match copy.choice {
            None => conflicts.push(old),
            Some(ConflictChoice::Overwrite) => {
                enqueue(s, copy, e, name)?;
                queued += 1;
            }
            Some(ConflictChoice::OverwriteIfNewer) => {
                if e.modified > old.modified {
                    enqueue(s, copy, e, name)?;
                    queued += 1;
                } else {
                    s.log(LogKind::Info, trf("Skipped (target is newer): {name}", &[("name", name)]));
                }
            }
            Some(ConflictChoice::Rename) => {
                let (stem, ext) = match name.rsplit_once('.') {
                    Some((a, b)) if !a.is_empty() => (a, format!(".{b}")),
                    _ => (name, String::new()),
                };
                let mut i = 1;
                let free = loop {
                    let cand = format!("{stem} ({i}){ext}");
                    let taken = there.contains_key(cand.as_str()) || copy.entries.iter().any(|e| e.name == cand);
                    if !taken || i > 9_999 {
                        break cand;
                    }
                    i += 1;
                };
                enqueue(s, copy, e, &free)?;
                queued += 1;
            }
            Some(ConflictChoice::Skip) => s.log(LogKind::Info, trf("Skipped: {name}", &[("name", name)])),
        }
    }
    let names: Vec<&str> = conflicts.iter().map(|e| e.name.as_str()).collect();
    Ok(json!({
        "queued": queued,
        "conflicts": names,
        "side": copy.from,
        "source": copy.source.to_string(),
        "to": copy.to.to_string(),
        "existing": conflicts,
    }))
}

pub(super) fn transfer(s: &mut Session, p: &Json, from: Side) -> Result<Json> {
    let names = names(s, p, from);
    if names.is_empty() {
        return err(tr("Nothing selected"));
    }
    let copy = Copy {
        from,
        source: s.pane(from).path.clone(),
        entries: entries(s, from, &names)?,
        to: target(s, p, from)?,
        choice: s.settings.conflict_default,
    };
    start_copy(s, copy)
}

pub(super) fn transfer_upload(s: &mut Session, p: &Json) -> Result<Json> {
    transfer(s, p, Side::Local)
}

pub(super) fn transfer_download(s: &mut Session, p: &Json) -> Result<Json> {
    transfer(s, p, Side::Remote)
}

pub(super) fn transfer_resolve(s: &mut Session, p: &Json) -> Result<Json> {
    let from = side(s, p)?;
    let choice: ConflictChoice = serde_json::from_value(p.get("choice").cloned().unwrap_or(Json::Null))
        .map_err(|_| crate::EngineError(tr("choice must be overwrite, overwriteIfNewer, rename or skip").into()))?;
    let names = names(s, p, from);
    if choice == ConflictChoice::Skip {
        for n in &names {
            s.log(LogKind::Info, trf("Skipped: {name}", &[("name", n)]));
        }
        return Ok(json!({"queued": 0}));
    }
    // The names belong to the folder the question was about, not to one opened since.
    let source = s.pane(from).path.clone();
    if let Some(asked) = p.get("source").and_then(Json::as_str)
        && VPath::parse(asked)? != source
    {
        return err(tr("Another folder is open now, so nothing was transferred. Please try again."));
    }
    let copy = Copy {
        from,
        source,
        entries: entries(s, from, &names)?,
        to: target(s, p, from)?,
        choice: Some(choice),
    };
    start_copy(s, copy)
}

pub(super) fn set_all(s: &mut Session, paused: bool) -> Result<Json> {
    s.queue_paused = paused;
    if paused {
        // Running real transfers stop now and resume later from where they are.
        for t in &mut s.transfers {
            // Deletions go on: they can only be cancelled.
            if t.state == TState::Running
                && t.delete.is_none()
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
        if matches!(t.state, TState::Failed(_)) && t.delete.is_none() {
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

/// Pausing or repeating a deletion could hit what has been put there since.
fn not_a_delete(s: &Session, p: &Json) -> Result<()> {
    let id = req_u64(p, "id")?;
    if s.transfers.iter().any(|t| t.id == id && t.delete.is_some()) {
        return err(tr("Deleting can only be cancelled. To delete what is left, select it again."));
    }
    Ok(())
}

pub(super) fn queue_pause(s: &mut Session, p: &Json) -> Result<Json> {
    not_a_delete(s, p)?;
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
    not_a_delete(s, p)?;
    with_transfer(s, p, |t| {
        t.state = TState::Queued;
        t.resume = true;
        if t.payload.is_some() {
            t.done = 0.0;
        }
    })
}

/// Waiting transfers with a higher priority start first; within one, the order stays.
pub(super) fn queue_set_priority(s: &mut Session, p: &Json) -> Result<Json> {
    let priority: Priority = serde_json::from_value(p.get("priority").cloned().unwrap_or(Json::Null))
        .map_err(|_| crate::EngineError(tr("priority must be high, normal or low").into()))?;
    with_transfer(s, p, |t| t.priority = priority)
}

pub(super) fn queue_cancel(s: &mut Session, p: &Json) -> Result<Json> {
    let id = req_u64(p, "id")?;
    if let Some(t) = s.transfers.iter().find(|t| t.id == id)
        && let Some(c) = &t.ctl
    {
        c.store(crate::transfer::CANCEL, std::sync::atomic::Ordering::Relaxed);
    }
    // A running deletion stays until its worker says how much is gone.
    s.transfers
        .retain(|t| t.id != id || t.delete.is_some() && t.state == TState::Running);
    Ok(json!({}))
}

pub(super) fn queue_list(s: &mut Session, _: &Json) -> Result<Json> {
    Ok(Json::Array(s.transfers.iter().map(Transfer::to_json).collect()))
}
