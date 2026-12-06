//! The tools an agent can call. Each one checks the policy, runs engine commands and waits
//! for background work, so the agent gets a final answer.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use ftpcraft_core::{EntryKind, VPath};
use ftpcraft_engine::{Conn, Event, Session, TState};
use ftpcraft_vfs::LocalFs;
use serde_json::{Value as Json, json};

use crate::Server;

/// Longest wait for listings and file operations.
const OP_WAIT: Duration = Duration::from_secs(120);
/// Longest wait for one transfer.
const TRANSFER_WAIT: Duration = Duration::from_secs(6 * 3600);

type R = Result<Json, String>;

fn tool(
    name: &str,
    title: &str,
    description: &str,
    props: Json,
    required: &[&str],
    read_only: bool,
    destructive: bool,
) -> Json {
    json!({
        "name": name,
        "title": title,
        "description": description,
        "inputSchema": {"type": "object", "properties": props, "required": required, "additionalProperties": false},
        "annotations": {"title": title, "readOnlyHint": read_only, "destructiveHint": destructive, "openWorldHint": true},
    })
}

fn s(desc: &str) -> Json {
    json!({"type": "string", "description": desc})
}

fn b(desc: &str) -> Json {
    json!({"type": "boolean", "description": desc})
}

/// Tools the policy allows; the others are not even listed.
pub fn definitions(p: &crate::Policy) -> Vec<Json> {
    let mut v = vec![
        tool(
            "status",
            "Status",
            "Connection, current folders and transfers.",
            json!({}),
            &[],
            true,
            false,
        ),
        tool(
            "list_servers",
            "List servers",
            "Saved servers this agent may use (no passwords).",
            json!({}),
            &[],
            true,
            false,
        ),
        tool(
            "connect",
            "Connect",
            "Connect to a saved server by id or name. Host keys must already be trusted in the FTPCraft app.",
            json!({"server": s("Server id or name from list_servers")}),
            &["server"],
            true,
            false,
        ),
        tool(
            "disconnect",
            "Disconnect",
            "Close the server connection.",
            json!({}),
            &[],
            true,
            false,
        ),
        tool(
            "list_remote",
            "List remote folder",
            "Files and folders in a server folder.",
            json!({"path": s("Absolute path on the server")}),
            &["path"],
            true,
            false,
        ),
        tool(
            "list_local",
            "List local folder",
            "Files and folders in an allowed local folder.",
            json!({"path": s("Local folder")}),
            &["path"],
            true,
            false,
        ),
        tool(
            "download",
            "Download",
            "Copy a server file or folder into an allowed local folder. Waits until done.",
            json!({"remote_path": s("File or folder on the server"), "local_dir": s("Existing local target folder"), "overwrite": b("Replace an existing local file (needs --allow-destructive)")}),
            &["remote_path", "local_dir"],
            false,
            false,
        ),
    ];
    if !p.read_only {
        v.extend([
            tool(
                "upload",
                "Upload",
                "Copy a local file or folder to a server folder. Waits until done.",
                json!({"local_path": s("Local file or folder"), "remote_dir": s("Server folder"), "overwrite": b("Replace an existing server file (needs --allow-destructive)")}),
                &["local_path", "remote_dir"],
                false,
                false,
            ),
            tool("make_remote_dir", "Create folder", "Create a folder on the server.", json!({"path": s("New folder path")}), &["path"], false, false),
            tool(
                "rename_remote",
                "Rename",
                "Rename a file or folder on the server (never overwrites).",
                json!({"path": s("Current path"), "new_name": s("New name, no slashes")}),
                &["path", "new_name"],
                false,
                false,
            ),
            tool(
                "chmod_remote",
                "Change permissions",
                "Set Unix permissions on the server. With recursive=true on a folder, also everything inside it \
                 (symbolic links are skipped, never followed).",
                json!({
                    "path": s("File or folder"),
                    "mode": s("Octal, e.g. 644 or 755"),
                    "recursive": b("Also change everything inside the folder"),
                    "apply": {"type": "string", "enum": ["all", "files", "dirs"], "description": "With recursive: which entries to change (default all)"},
                }),
                &["path", "mode"],
                false,
                false,
            ),
        ]);
        if p.allow_destructive {
            v.push(tool(
                "delete_remote",
                "Delete",
                "Delete a file or folder (with everything inside) on the server. Cannot be undone.",
                json!({"path": s("File or folder to delete")}),
                &["path"],
                false,
                true,
            ));
        }
    }
    v
}

fn arg<'a>(a: &'a Json, k: &str) -> Result<&'a str, String> {
    a.get(k)
        .and_then(Json::as_str)
        .ok_or_else(|| format!("missing argument: {k}"))
}

fn exec(s: &mut Session, id: &str, p: Json) -> R {
    let r = s.execute(id, &p).map_err(|e| e.0);
    s.wait_idle(OP_WAIT);
    let errors: Vec<String> = s
        .take_events()
        .into_iter()
        .filter_map(|e| match e {
            Event::Error { message } => Some(message),
            Event::PasswordRequired { .. } => {
                Some("password needed: save it in the FTPCraft app's keychain or start with --password-env".into())
            }
            Event::HostKeyUnknown { fingerprint, .. } => Some(format!(
                "server identity {fingerprint} is not trusted yet: connect once in the FTPCraft app and confirm it"
            )),
            Event::VaultLocked { .. } => {
                Some("the FTPCraft password vault is locked: start with --vault-password-env".into())
            }
            // MCP never opens files for editing (agents have no editor), so this cannot happen.
            Event::Notice { .. } | Event::EditConflict { .. } => None,
        })
        .collect();
    let v = r?;
    if let Some(e) = errors.into_iter().next() {
        Err(e)
    } else {
        Ok(v)
    }
}

fn need_online(s: &Session) -> Result<(), String> {
    if s.is_online() {
        Ok(())
    } else {
        Err("not connected: call connect first".into())
    }
}

/// Open a remote folder and fail if we didn't get there.
fn remote_cd(s: &mut Session, dir: &VPath) -> Result<(), String> {
    exec(s, "pane.open", json!({"side": "remote", "path": dir.to_string()}))?;
    if s.tab.remote.path == *dir {
        Ok(())
    } else {
        Err(format!("cannot open {dir}"))
    }
}

fn local_cd(s: &mut Session, dir: &std::path::Path) -> Result<(), String> {
    let v = LocalFs::from_os(dir).map_err(|e| e.to_string())?;
    exec(s, "pane.open", json!({"side": "local", "path": v.to_string()}))?;
    if s.tab.local.path == v {
        Ok(())
    } else {
        Err(format!("cannot open {}", dir.display()))
    }
}

fn split(p: &VPath) -> Result<(VPath, String), String> {
    match (p.parent(), p.name()) {
        (Some(parent), Some(name)) => Ok((parent, name.to_string())),
        _ => Err("the root folder itself cannot be used here".into()),
    }
}

fn entries(listing: &[ftpcraft_core::Entry]) -> Json {
    Json::Array(
        listing
            .iter()
            .map(|e| {
                json!({
                    "name": e.name,
                    "type": match e.kind { EntryKind::Dir => "folder", EntryKind::File => "file", EntryKind::Symlink => "link" },
                    "size": e.size,
                    "modified": e.modified.map(|t| t.to_string()),
                    "mode": e.mode.map(|m| format!("{m:o}")),
                })
            })
            .collect(),
    )
}

/// Queue one transfer and wait for its end.
fn transfer(s: &mut Session, upload: bool, name: &str, overwrite: bool, policy: &crate::Policy) -> R {
    let id = if upload { "transfer.upload" } else { "transfer.download" };
    let before = s.transfers.iter().map(|t| t.id).max().unwrap_or(0);
    let r = s.execute(id, &json!({"names": [name]})).map_err(|e| e.0)?;
    let conflict = r["conflicts"].as_array().is_some_and(|c| !c.is_empty());
    if conflict {
        if !overwrite {
            return Err(format!(
                "{name} already exists at the target; pass overwrite=true to replace it"
            ));
        }
        policy.destructive("overwriting").map_err(|d| d.0)?;
        let side = if upload { "local" } else { "remote" };
        s.execute(
            "transfer.resolve",
            &json!({"side": side, "names": [name], "choice": "overwrite"}),
        )
        .map_err(|e| e.0)?;
    }
    let Some(tid) = s.transfers.iter().map(|t| t.id).filter(|t| *t > before).max() else {
        return Err("the transfer was not queued".into());
    };
    let start = Instant::now();
    loop {
        s.tick(0.05);
        let Some(t) = s.transfers.iter().find(|t| t.id == tid) else {
            return Err("the transfer was cancelled".into());
        };
        match &t.state {
            TState::Done => {
                let r = json!({"done": true, "name": t.name, "bytes": t.size, "from": t.from, "to": t.to, "seconds": start.elapsed().as_secs_f64()});
                s.transfers.retain(|x| x.id != tid);
                return Ok(r);
            }
            TState::Failed(e) => {
                let e = e.clone();
                s.transfers.retain(|x| x.id != tid);
                return Err(format!("transfer failed: {e}"));
            }
            _ if start.elapsed() > TRANSFER_WAIT => return Err("transfer timed out".into()),
            _ => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

pub fn call(srv: &mut Server, name: &str, a: &Json) -> R {
    let p = srv.policy.clone();
    let s = &mut srv.session;
    // Tools hidden by the policy are refused even if called directly.
    if !definitions(&p).iter().any(|t| t["name"] == name) {
        return Err(match name {
            "upload" | "make_remote_dir" | "rename_remote" | "chmod_remote" => {
                p.change(name).err().map(|d| d.0).unwrap_or_default()
            }
            "delete_remote" => p.destructive("deleting").err().map(|d| d.0).unwrap_or_default(),
            _ => format!("unknown tool: {name}"),
        });
    }
    match name {
        "status" => {
            let conn = match &s.tab.conn {
                Conn::Off => json!({"state": "disconnected"}),
                Conn::Connecting { site, .. } => json!({"state": "connecting", "server": site.name}),
                Conn::Online { site } => json!({"state": "connected", "server": site.name, "protocol": site.protocol, "host": site.host}),
            };
            Ok(json!({
                "connection": conn,
                "remote_folder": s.is_online().then(|| s.tab.remote.path.to_string()),
                "remote_root": p.remote_root.to_string(),
                "read_only": p.read_only,
                "allow_destructive": p.allow_destructive,
                "read_roots": p.read_roots,
                "write_roots": p.write_roots,
            }))
        }
        "list_servers" => Ok(Json::Array(
            s.sites
                .iter()
                .filter(|x| p.site_allowed(x.id, &x.name))
                .map(|x| json!({"id": x.id, "name": x.name, "group": x.group, "protocol": x.protocol, "host": x.host, "port": x.port, "user": x.user, "folder": x.remote_dir}))
                .collect(),
        )),
        "connect" => {
            let wanted = arg(a, "server")?;
            let site = s
                .sites
                .iter()
                .find(|x| x.id.to_string() == wanted || x.name.eq_ignore_ascii_case(wanted))
                .cloned()
                .ok_or_else(|| format!("unknown server: {wanted}"))?;
            if !p.site_allowed(site.id, &site.name) {
                return Err(format!("server '{}' is not allowed: start with --allow-site {}", site.name, site.id));
            }
            let mut params = json!({"id": site.id});
            if let Some(var) = &p.password_env
                && let Ok(pw) = std::env::var(var)
                && let Some(o) = params.as_object_mut()
            {
                o.insert("password".into(), json!(pw));
            }
            exec(s, "site.connect", params)?;
            need_online(s)?;
            // Start inside the allowed remote area.
            if !s.tab.remote.path.segments().starts_with(p.remote_root.segments()) {
                remote_cd(s, &p.remote_root)?;
            }
            Ok(json!({"connected": site.name, "folder": s.tab.remote.path.to_string()}))
        }
        "disconnect" => exec(s, "site.disconnect", json!({})).map(|_| json!({"disconnected": true})),
        "list_remote" => {
            need_online(s)?;
            let dir = p.remote(arg(a, "path")?).map_err(|d| d.0)?;
            remote_cd(s, &dir)?;
            Ok(json!({"path": dir.to_string(), "entries": entries(&s.tab.remote.listing), "truncated": s.tab.remote.truncated}))
        }
        "list_local" => {
            let dir = p.local_read(&PathBuf::from(arg(a, "path")?)).map_err(|d| d.0)?;
            local_cd(s, &dir)?;
            Ok(json!({"path": dir, "entries": entries(&s.tab.local.listing)}))
        }
        "download" => {
            need_online(s)?;
            let remote = p.remote(arg(a, "remote_path")?).map_err(|d| d.0)?;
            let local_dir = p.local_write(&PathBuf::from(arg(a, "local_dir")?)).map_err(|d| d.0)?;
            if !local_dir.is_dir() {
                return Err(format!("local folder does not exist: {}", local_dir.display()));
            }
            let (parent, name) = split(&remote)?;
            remote_cd(s, &parent)?;
            if !s.tab.remote.listing.iter().any(|e| e.name == name) {
                return Err(format!("not found on the server: {remote}"));
            }
            local_cd(s, &local_dir)?;
            transfer(s, false, &name, a["overwrite"].as_bool() == Some(true), &p)
        }
        "upload" => {
            need_online(s)?;
            let local = p.local_read(&PathBuf::from(arg(a, "local_path")?)).map_err(|d| d.0)?;
            let remote_dir = p.remote(arg(a, "remote_dir")?).map_err(|d| d.0)?;
            let (Some(parent), Some(name)) = (local.parent(), local.file_name()) else {
                return Err("cannot upload this path".into());
            };
            let name = name.to_string_lossy().to_string();
            local_cd(s, parent)?;
            remote_cd(s, &remote_dir)?;
            transfer(s, true, &name, a["overwrite"].as_bool() == Some(true), &p)
        }
        "make_remote_dir" => {
            need_online(s)?;
            let path = p.remote(arg(a, "path")?).map_err(|d| d.0)?;
            let (parent, name) = split(&path)?;
            remote_cd(s, &parent)?;
            exec(s, "file.mkdir", json!({"side": "remote", "name": name}))?;
            Ok(json!({"created": path.to_string()}))
        }
        "rename_remote" => {
            need_online(s)?;
            let path = p.remote(arg(a, "path")?).map_err(|d| d.0)?;
            let new_name = arg(a, "new_name")?;
            let (parent, name) = split(&path)?;
            remote_cd(s, &parent)?;
            exec(s, "file.rename", json!({"side": "remote", "from": name, "to": new_name}))?;
            if !s.tab.remote.listing.iter().any(|e| e.name == new_name) {
                return Err("rename did not take effect".into());
            }
            Ok(json!({"renamed": path.to_string(), "to": new_name}))
        }
        "chmod_remote" => {
            need_online(s)?;
            let path = p.remote(arg(a, "path")?).map_err(|d| d.0)?;
            let mode = arg(a, "mode")?;
            let recursive = a["recursive"].as_bool() == Some(true);
            let apply = a["apply"].as_str().unwrap_or("all");
            let (parent, name) = split(&path)?;
            remote_cd(s, &parent)?;
            if recursive && !s.tab.remote.listing.iter().any(|e| e.name == name && e.kind == EntryKind::Dir) {
                return Err(format!("recursive needs a folder (symbolic links are not followed): {path}"));
            }
            let params = json!({"side": "remote", "name": name, "mode": mode, "recursive": recursive, "apply": apply});
            if !recursive {
                exec(s, "file.chmod", params)?;
                return Ok(json!({"path": path.to_string(), "mode": mode, "recursive": false}));
            }
            // Recursive: a queue job on its own connection; wait for exactly that job.
            let r = s.execute("file.chmod", &params).map_err(|e| e.0)?;
            let id = r["id"].as_u64().ok_or("the permission job was not queued")?;
            let start = Instant::now();
            loop {
                s.tick(0.05);
                let Some(t) = s.transfers.iter().find(|t| t.id == id) else {
                    return Err("the permission job was removed".into());
                };
                match (&t.state, &t.chmod) {
                    (TState::Done, Some(c)) if c.failed > 0 => {
                        return Err(format!(
                            "{} changed, {} could not be changed (see the FTPCraft log)",
                            c.changed, c.failed
                        ));
                    }
                    (TState::Done, Some(c)) => {
                        return Ok(json!({
                            "path": path.to_string(), "mode": mode, "recursive": true, "apply": apply,
                            "changed": c.changed, "skipped_links": c.skipped,
                        }));
                    }
                    (TState::Failed(e), _) => return Err(e.clone()),
                    _ if start.elapsed() > TRANSFER_WAIT => {
                        return Err("the permission change is still running; check the result later".into());
                    }
                    _ => std::thread::sleep(Duration::from_millis(20)),
                }
            }
        }
        "delete_remote" => {
            need_online(s)?;
            p.destructive("deleting").map_err(|d| d.0)?;
            let path = p.remote(arg(a, "path")?).map_err(|d| d.0)?;
            if path == p.remote_root {
                return Err("the allowed root folder itself cannot be deleted".into());
            }
            let (parent, name) = split(&path)?;
            remote_cd(s, &parent)?;
            if !s.tab.remote.listing.iter().any(|e| e.name == name) {
                return Err(format!("not found on the server: {path}"));
            }
            exec(s, "file.delete", json!({"side": "remote", "names": [name]}))?;
            Ok(json!({"deleted": path.to_string()}))
        }
        other => Err(format!("unknown tool: {other}")),
    }
}
