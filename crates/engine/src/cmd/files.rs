//! Commands that change files: new folder, new file, rename, delete, permissions (also
//! recursive as a queue job); and handing local files to the desktop (open, show in folder).

use super::*;

pub(super) fn file_mkdir(s: &mut Session, p: &Json) -> Result<Json> {
    let side = side(s, p)?;
    need_side(s, side)?;
    let name = req_str(p, "name")?.trim().to_string();
    validate_name(&name)?;
    let dir = s.pane(side).path.clone();
    s.not_deleting(side, &dir.join(&name)?)?;
    let after = After {
        logs: vec![format!("MKD {name}")],
        select: Some(name.clone()),
        ..Default::default()
    };
    s.fs_op(side, Op::Mkdir(dir, name), after)
}

pub(super) fn file_create(s: &mut Session, p: &Json) -> Result<Json> {
    let side = side(s, p)?;
    need_side(s, side)?;
    let name = req_str(p, "name")?.trim().to_string();
    validate_name(&name)?;
    let open = match p.get("open") {
        None | Some(Json::Null) => false,
        Some(v) => v
            .as_bool()
            .ok_or_else(|| crate::EngineError(tr("open must be true or false").into()))?,
    };
    // Open afterwards: server files in the editor (F4), local ones with their program.
    // Not in demo mode, where neither exists for real.
    let then = match side {
        _ if !open || s.demo => None,
        Side::Remote => Some(crate::Then {
            command: "file.edit",
            params: json!({ "name": name }),
        }),
        Side::Local if local_is_real(s) => Some(crate::Then {
            command: "file.open",
            params: json!({ "side": "local", "name": name }),
        }),
        Side::Local => None,
    };
    let dir = s.pane(side).path.clone();
    s.not_deleting(side, &dir.join(&name)?)?;
    let after = After {
        logs: vec![format!("STOR {name} (empty)")],
        select: Some(name.clone()),
        then,
    };
    s.fs_op(side, Op::CreateFile(dir, name), after)
}

pub(super) fn file_open(s: &mut Session, p: &Json) -> Result<Json> {
    let (path, _) = local_target(s, p, true)?;
    if !s.launch_editor {
        return Ok(json!({ "opened": path.display().to_string(), "launched": false }));
    }
    crate::desktop::open_default(&path).map_err(|e| {
        let shown = path.display().to_string();
        crate::EngineError(trf("Could not open {path}: {detail}", &[("path", &shown), ("detail", &e)]))
    })?;
    Ok(json!({ "opened": path.display().to_string() }))
}

pub(super) fn file_reveal(s: &mut Session, p: &Json) -> Result<Json> {
    let (path, select) = local_target(s, p, false)?;
    if !s.launch_editor {
        return Ok(json!({ "shown": path.display().to_string(), "launched": false }));
    }
    crate::desktop::reveal(&path, select).map_err(|e| {
        crate::EngineError(trf(
            "Could not open the file manager: {detail}",
            &[("detail", &e)],
        ))
    })?;
    Ok(json!({ "shown": path.display().to_string() }))
}

/// The local file system is the real disk (not the demo's in-memory one).
fn local_is_real(s: &mut Session) -> bool {
    !s.demo && s.local_fs.as_memory_mut().is_none()
}

/// Real path of `name` in the local folder, or of the single selected item. Without either,
/// `need_item` = false gives the folder itself. The flag says whether an item was picked.
fn local_target(s: &mut Session, p: &Json, need_item: bool) -> Result<(std::path::PathBuf, bool)> {
    if side(s, p)? != Side::Local {
        return err(tr("Only for local files. On the server, use Open / edit (F4)."));
    }
    if !local_is_real(s) {
        return err(tr("Works with real local files only, not in demo mode."));
    }
    let pane = &s.tab.local;
    let folder = !need_item && p.get("folder").and_then(Json::as_bool) == Some(true);
    let name = match p.get("name").and_then(Json::as_str) {
        Some(n) => Some(n.to_string()),
        None if folder => None,
        None => match (pane.selected.len(), pane.selected.iter().next()) {
            (1, Some(n)) => Some(n.clone()),
            (0, _) if !need_item => None,
            _ => return err(tr("Select one local file")),
        },
    };
    let path = match &name {
        Some(n) => {
            validate_name(n)?;
            if !pane.listing.iter().any(|e| &e.name == n) {
                return err(trf("Not found: {path}", &[("path", n)]));
            }
            pane.path.join(n)?
        }
        None => pane.path.clone(),
    };
    let os = ftpcraft_vfs::LocalFs::os_checked(&path).map_err(crate::EngineError::from)?;
    Ok((os, name.is_some()))
}

pub(super) fn file_rename(s: &mut Session, p: &Json) -> Result<Json> {
    let side = side(s, p)?;
    need_side(s, side)?;
    let from = req_str(p, "from")?.to_string();
    let to = req_str(p, "to")?.trim().to_string();
    validate_name(&to)?;
    if from == to {
        return Ok(json!({}));
    }
    let dir = s.pane(side).path.clone();
    for name in [&from, &to] {
        s.not_deleting(side, &dir.join(name)?)?;
    }
    let after = After {
        logs: vec![format!("RNFR {from}"), format!("RNTO {to}")],
        select: Some(to.clone()),
        ..Default::default()
    };
    s.fs_op(side, Op::Rename(dir, from, to), after)
}

pub(super) fn file_delete(s: &mut Session, p: &Json) -> Result<Json> {
    let side = side(s, p)?;
    need_side(s, side)?;
    let names = names(s, p, side);
    if names.is_empty() {
        return err(tr("Nothing selected"));
    }
    let dir = s.pane(side).path.clone();
    let real = match side {
        Side::Remote => s.tab.worker.is_some(),
        Side::Local => local_is_real(s),
    };
    if real {
        let id = s.queue_delete(side, vec![(dir, names)])?;
        return Ok(json!({"status": "pending", "id": id}));
    }
    // Demo: in memory, and quick.
    let after = After {
        logs: names.iter().map(|n| format!("DELE {n}")).collect(),
        select: None,
        ..Default::default()
    };
    s.fs_op(side, Op::Remove(dir, names), after)
}

pub(super) fn file_chmod(s: &mut Session, p: &Json) -> Result<Json> {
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
        ..Default::default()
    };
    s.fs_op(side, op, after)
}

/// A recursive permission change as a job in the queue: runs on its own connection (or a
/// local worker), shows progress, can be paused and cancelled. Resuming starts over, which is
/// harmless because setting a mode twice changes nothing.
pub(super) fn queue_chmod(s: &mut Session, side: Side, path: VPath, mode: u32, scope: ChmodScope) -> Result<Json> {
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
        priority: crate::Priority::Normal,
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
        delete: None,
    });
    Ok(json!({"status": "queued", "id": id}))
}
