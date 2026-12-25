use std::path::Path;

use ftpcraft_core::{Protocol, Site, VPath};
use ftpcraft_engine::Session;
use ftpcraft_protocol::testing;
use serde_json::{Value as Json, json};

use super::*;

struct Env {
    srv: testing::TestServer,
    server: Server,
    read: tempfile::TempDir,
    write: tempfile::TempDir,
    remote: tempfile::TempDir,
}

fn env(policy: impl FnOnce(Policy) -> Policy) -> Option<Env> {
    let (read, write, remote) = (
        tempfile::tempdir().ok()?,
        tempfile::tempdir().ok()?,
        tempfile::tempdir().ok()?,
    );
    std::fs::create_dir_all(remote.path().join("www/html")).ok()?;
    std::fs::write(remote.path().join("www/html/index.html"), b"<h1>hi</h1>").ok()?;
    std::fs::write(remote.path().join("secret.txt"), b"outside").ok()?;
    std::fs::write(read.path().join("upload.txt"), b"from agent").ok()?;
    let srv = testing::start(remote.path())?;
    let local = ftpcraft_vfs::LocalFs::new();
    let start = ftpcraft_vfs::LocalFs::from_os(read.path()).ok()?;
    let mut session = Session::with(Box::new(local), start, vec![], false);
    let _ = session
        .known_hosts
        .trust("127.0.0.1", srv.port, &srv.key_type, &srv.fingerprint);
    let mut site = Site::new(0);
    site.name = "Test".into();
    site.protocol = Protocol::Sftp;
    site.host = "127.0.0.1".into();
    site.port = srv.port;
    site.user = testing::USER.into();
    let r = session.execute("site.save", &json!({"site": site, "password": testing::PASSWORD}));
    r.ok()?;
    let base = Policy {
        allowed_sites: vec!["Test".into()],
        remote_root: VPath::parse("/www").ok()?,
        ..Default::default()
    };
    let p = policy(base)
        .with_roots(&[read.path().to_path_buf()], &[write.path().to_path_buf()])
        .ok()?;
    Some(Env {
        srv,
        server: Server::new(session, p),
        read,
        write,
        remote,
    })
}

fn call(srv: &mut Server, name: &str, args: Json) -> (bool, Json) {
    let req = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": args}});
    let r = srv.handle_line(&req.to_string()).unwrap_or_default();
    let res = &r["result"];
    let ok = res["isError"] == json!(false);
    let body = if ok {
        res["structuredContent"].clone()
    } else {
        res["content"][0]["text"].clone()
    };
    (ok, body)
}

fn tool_names(srv: &mut Server) -> Vec<String> {
    let r = srv
        .handle_line(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#)
        .unwrap_or_default();
    r["result"]["tools"]
        .as_array()
        .map(|a| a.iter().filter_map(|t| t["name"].as_str().map(String::from)).collect())
        .unwrap_or_default()
}

#[test]
fn handshake_and_notifications() {
    let Some(mut e) = env(|p| p) else { return };
    let r = e
        .server
        .handle_line(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#);
    assert_eq!(
        r.as_ref().map(|v| v["result"]["protocolVersion"].clone()),
        Some(json!("2025-06-18"))
    );
    assert!(
        e.server
            .handle_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
            .is_none()
    );
    let bad = e.server.handle_line("{nope").unwrap_or_default();
    assert_eq!(bad["error"]["code"], json!(-32700));
    let _ = (&e.srv, &e.remote);
}

#[cfg(unix)]
#[test]
fn recursive_chmod_waits_for_its_job_and_reports_counts() {
    use std::os::unix::fs::PermissionsExt;
    let Some(mut e) = env(|p| p) else { return };
    let s = &mut e.server;
    let (ok, v) = call(s, "connect", json!({"server": "Test"}));
    assert!(ok, "{v}");
    let (ok, v) = call(
        s,
        "chmod_remote",
        json!({"path": "/www/html", "mode": "600", "recursive": true, "apply": "files"}),
    );
    assert!(ok, "{v}");
    assert_eq!(v["changed"], json!(1));
    let mode = std::fs::metadata(e.remote.path().join("www/html/index.html")).map(|m| m.permissions().mode() & 0o777);
    assert_eq!(mode.ok(), Some(0o600));
    // A file is not a folder: refused, nothing queued.
    let (ok, _) = call(
        s,
        "chmod_remote",
        json!({"path": "/www/html/index.html", "mode": "644", "recursive": true}),
    );
    assert!(!ok);
    let _ = (&e.srv, &e.read, &e.write);
}

#[test]
fn sync_preview_always_running_only_when_the_user_allows_it() {
    let Some(mut e) = env(|p| p) else { return };
    let remote_file = |n: &str| e.remote.path().join("www/html").join(n);
    let s = &mut e.server;
    let names = tool_names(s);
    assert!(names.iter().any(|n| n == "sync_preview"));
    assert!(!names.iter().any(|n| n == "sync_run"), "off until the user allows it");
    let (ok, v) = call(s, "connect", json!({"server": "Test"}));
    assert!(ok, "{v}");

    let preview = |s: &mut Server| {
        call(
            s,
            "sync_preview",
            json!({"local_dir": e.read.path(), "remote_dir": "/www/html", "direction": "upload"}),
        )
    };
    let (ok, v) = preview(s);
    assert!(ok, "{v}");
    let paths: Vec<&str> = v["items"]
        .as_array()
        .map(|a| a.iter().filter_map(|i| i["path"].as_str()).collect())
        .unwrap_or_default();
    assert_eq!(
        paths,
        vec!["upload.txt"],
        "index.html is only on the server: never planned for deletion"
    );
    assert_eq!(v["can_run"], json!(false));
    let id = v["plan_id"].as_u64().unwrap_or(0);

    let (ok, msg) = call(s, "sync_run", json!({"plan_id": id}));
    assert!(!ok && msg.as_str().is_some_and(|m| m.contains("settings")), "{msg}");
    assert!(!remote_file("upload.txt").exists());

    // Outside the allowed areas: refused.
    let (ok, _) = call(
        s,
        "sync_preview",
        json!({"local_dir": e.read.path(), "remote_dir": "/", "direction": "upload"}),
    );
    assert!(!ok);
    let (ok, _) = call(
        s,
        "sync_preview",
        json!({"local_dir": e.read.path(), "remote_dir": "/www/html", "direction": "download"}),
    );
    assert!(!ok, "downloads need a write root");

    // The user allows it in the settings.
    s.session.settings.mcp_sync_run = true;
    assert!(tool_names(s).iter().any(|n| n == "sync_run"));
    let (ok, v) = call(s, "sync_run", json!({"plan_id": id}));
    assert!(ok, "{v}");
    assert_eq!(v["copied"], json!(1));
    assert_eq!(
        std::fs::read(remote_file("upload.txt")).ok(),
        Some(b"from agent".to_vec())
    );
    assert!(remote_file("index.html").exists());

    // A changed file would replace the server's: not without --allow-destructive.
    let _ = std::fs::write(e.read.path().join("upload.txt"), b"changed by agent");
    let (ok, v) = preview(s);
    assert!(ok, "{v}");
    let (ok, v) = call(s, "sync_run", json!({"plan_id": v["plan_id"]}));
    assert!(ok, "{v}");
    assert_eq!(
        (v["copied"].clone(), v["skipped_overwrites"].clone()),
        (json!(0), json!(1))
    );
    assert_eq!(
        std::fs::read(remote_file("upload.txt")).ok(),
        Some(b"from agent".to_vec())
    );
    let _ = (&e.srv, &e.write);
}

#[test]
fn read_only_agents_never_run_syncs() {
    let Some(mut e) = env(|p| Policy { read_only: true, ..p }) else {
        return;
    };
    let s = &mut e.server;
    s.session.settings.mcp_sync_run = true;
    assert!(!tool_names(s).iter().any(|n| n == "sync_run"));
    let (ok, msg) = call(s, "sync_run", json!({"plan_id": 1}));
    assert!(!ok && msg.as_str().is_some_and(|m| m.contains("read-only")), "{msg}");
    let _ = (&e.srv, &e.read, &e.write, &e.remote);
}

#[test]
fn agent_connects_lists_and_transfers_inside_the_limits() {
    let Some(mut e) = env(|p| p) else { return };
    let s = &mut e.server;
    let (ok, v) = call(s, "list_servers", json!({}));
    assert!(ok && v.as_array().is_some_and(|a| a.len() == 1));
    let (ok, v) = call(s, "connect", json!({"server": "Test"}));
    assert!(ok, "{v}");
    assert_eq!(v["folder"], json!("/www"), "starts inside the remote root");

    let (ok, v) = call(s, "list_remote", json!({"path": "/www/html"}));
    assert!(ok && v["entries"][0]["name"] == json!("index.html"), "{v}");
    let (ok, _) = call(s, "list_remote", json!({"path": "/"}));
    assert!(!ok, "outside the remote root");

    let target = e.write.path().display().to_string();
    let (ok, v) = call(
        s,
        "download",
        json!({"remote_path": "/www/html/index.html", "local_dir": target}),
    );
    assert!(ok, "{v}");
    assert!(e.write.path().join("index.html").exists());
    let (ok, v) = call(
        s,
        "download",
        json!({"remote_path": "/www/html/index.html", "local_dir": target}),
    );
    assert!(
        !ok && v.as_str().is_some_and(|t| t.contains("overwrite")),
        "no silent overwrite: {v}"
    );
    let (ok, _) = call(
        s,
        "download",
        json!({"remote_path": "/www/html/index.html", "local_dir": e.read.path().display().to_string()}),
    );
    assert!(!ok, "read root is not a download target");

    let src = e.read.path().join("upload.txt").display().to_string();
    let (ok, v) = call(s, "upload", json!({"local_path": src, "remote_dir": "/www"}));
    assert!(ok, "{v}");
    assert_eq!(
        std::fs::read(e.remote.path().join("www/upload.txt")).ok(),
        Some(b"from agent".to_vec())
    );
    let outside = std::env::temp_dir().display().to_string();
    let (ok, _) = call(s, "upload", json!({"local_path": outside, "remote_dir": "/www"}));
    assert!(!ok, "local files outside the roots stay private");

    let (ok, _) = call(s, "make_remote_dir", json!({"path": "/www/new"}));
    assert!(ok && e.remote.path().join("www/new").is_dir());
    let (ok, v) = call(s, "delete_remote", json!({"path": "/www/new"}));
    assert!(
        !ok && v.as_str().is_some_and(|t| t.contains("allow-destructive")),
        "{v}"
    );
    assert!(!tool_names(s).contains(&"delete_remote".to_string()));
}

#[test]
fn read_only_hides_and_refuses_changes() {
    let Some(mut e) = env(|p| Policy {
        read_only: true,
        allow_destructive: true,
        ..p
    }) else {
        return;
    };
    let s = &mut e.server;
    let names = tool_names(s);
    assert!(names.contains(&"download".to_string()) && !names.contains(&"upload".to_string()));
    let _ = call(s, "connect", json!({"server": "Test"}));
    let (ok, v) = call(s, "make_remote_dir", json!({"path": "/www/x"}));
    assert!(!ok && v.as_str().is_some_and(|t| t.contains("read-only")), "{v}");
    assert!(!e.remote.path().join("www/x").exists());
}

#[test]
fn destructive_mode_deletes_but_not_the_root() {
    let Some(mut e) = env(|p| Policy {
        allow_destructive: true,
        ..p
    }) else {
        return;
    };
    let s = &mut e.server;
    let _ = call(s, "connect", json!({"server": "Test"}));
    let (ok, v) = call(s, "delete_remote", json!({"path": "/www/html"}));
    assert!(ok, "{v}");
    assert!(!e.remote.path().join("www/html").exists());
    let (ok, _) = call(s, "delete_remote", json!({"path": "/www"}));
    assert!(!ok);
    assert!(Path::new(&e.remote.path().join("secret.txt")).exists());
}

#[test]
fn servers_must_be_allowed() {
    let Some(mut e) = env(|p| Policy {
        allowed_sites: vec![],
        ..p
    }) else {
        return;
    };
    let (ok, v) = call(&mut e.server, "connect", json!({"server": "Test"}));
    assert!(!ok && v.as_str().is_some_and(|t| t.contains("--allow-site")), "{v}");
    let (_, list) = call(&mut e.server, "list_servers", json!({}));
    assert_eq!(list, json!([]));
}

#[cfg(unix)]
#[test]
fn a_deletion_that_fails_in_part_is_not_a_success() {
    use std::os::unix::fs::PermissionsExt;
    let Some(mut e) = env(|p| Policy {
        allow_destructive: true,
        ..p
    }) else {
        return;
    };
    let locked = e.remote.path().join("www/html/locked");
    let _ = std::fs::create_dir_all(&locked);
    let _ = std::fs::write(locked.join("stays.txt"), b"x");
    let mode = |m| std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(m));
    let _ = mode(0o555);
    // Root may delete everything; then there is nothing to test.
    if std::fs::write(locked.join("probe"), b"x").is_ok() {
        return;
    }
    let _ = call(&mut e.server, "connect", json!({"server": "Test"}));
    let (ok, v) = call(&mut e.server, "delete_remote", json!({"path": "/www/html"}));
    let _ = mode(0o755);
    assert!(!ok, "{v}");
    assert!(v.as_str().is_some_and(|t| t.contains("1 failed")), "{v}");
    assert!(locked.join("stays.txt").exists());
}
