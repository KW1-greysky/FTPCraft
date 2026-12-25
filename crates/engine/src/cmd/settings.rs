//! Commands for settings, the password vault, the log and the session state.

use super::*;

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

pub(super) fn toggle_hidden(s: &mut Session, _: &Json) -> Result<Json> {
    s.settings.show_hidden = !s.settings.show_hidden;
    persist_settings(s);
    Ok(json!({"showHidden": s.settings.show_hidden}))
}

pub(super) fn settings_set(s: &mut Session, p: &Json) -> Result<Json> {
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
    if let Some(b) = p.get("autoReconnect").and_then(Json::as_bool) {
        s.settings.auto_reconnect = b;
        if !b {
            // Stop planned attempts in every tab; server and folder stay known for Ctrl+R.
            s.for_each_tab(|s| {
                if let Some(r) = s.tab.reconnect.as_mut() {
                    r.at = None;
                }
            });
        }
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

pub(super) fn update_check(s: &mut Session, _: &Json) -> Result<Json> {
    s.update_start(true);
    update_status(s, &Json::Null)
}

pub(super) fn update_status(s: &mut Session, _: &Json) -> Result<Json> {
    Ok(json!({"current": Session::VERSION, "status": s.update.status, "automatic": s.update.prefs.consent}))
}

pub(super) fn update_skip(s: &mut Session, _: &Json) -> Result<Json> {
    if let crate::UpdateStatus::Available { version, .. } = &s.update.status {
        s.update.prefs.skipped = Some(version.clone());
        s.save_update_prefs();
    }
    Ok(json!({}))
}

pub(super) fn vault_status(s: &mut Session, _: &Json) -> Result<Json> {
    let (exists, unlocked) = s
        .vault
        .as_ref()
        .map(|v| (v.exists(), v.unlocked()))
        .unwrap_or((false, false));
    Ok(
        json!({"store": s.settings.password_store, "available": s.vault.is_some(), "exists": exists, "unlocked": unlocked}),
    )
}

pub(super) fn vault_mut(s: &mut Session) -> Result<&mut crate::vault::Vault> {
    s.vault
        .as_mut()
        .ok_or_else(|| EngineError(tr("The password vault is not available (no config folder)").into()))
}

pub(super) fn vault_create(s: &mut Session, p: &Json) -> Result<Json> {
    let pw = req_str(p, "password")?.to_string();
    vault_mut(s)?.create(&pw).map_err(|e| EngineError(e.to_string()))?;
    s.settings.password_store = "vault".into();
    persist_settings(s);
    s.flush_vault_queue();
    Ok(json!({"created": true}))
}

pub(super) fn vault_unlock(s: &mut Session, p: &Json) -> Result<Json> {
    let pw = req_str(p, "password")?.to_string();
    vault_mut(s)?.unlock(&pw).map_err(|e| EngineError(e.to_string()))?;
    s.flush_vault_queue();
    Ok(json!({"unlocked": true}))
}

pub(super) fn vault_lock(s: &mut Session, _: &Json) -> Result<Json> {
    vault_mut(s)?.lock();
    Ok(json!({"unlocked": false}))
}

pub(super) fn vault_change(s: &mut Session, p: &Json) -> Result<Json> {
    let pw = req_str(p, "password")?.to_string();
    vault_mut(s)?
        .change_master(&pw)
        .map_err(|e| EngineError(e.to_string()))?;
    Ok(json!({"changed": true}))
}

pub(super) fn log_clear(s: &mut Session, _: &Json) -> Result<Json> {
    s.log.clear();
    Ok(json!({}))
}

pub(super) fn session_state(s: &mut Session, _: &Json) -> Result<Json> {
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
