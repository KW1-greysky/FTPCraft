//! Commands that change files: new folder, rename, delete, permissions (also recursive as a queue job).

use super::*;

pub(super) fn file_mkdir(s: &mut Session, p: &Json) -> Result<Json> {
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
    let after = After {
        logs: vec![format!("RNFR {from}"), format!("RNTO {to}")],
        select: Some(to.clone()),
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
    let after = After {
        logs: names.iter().map(|n| format!("DELE {n}")).collect(),
        select: None,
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
