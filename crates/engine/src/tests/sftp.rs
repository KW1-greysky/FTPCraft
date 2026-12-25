//! Real SFTP and FTP against the in-process test servers.

use std::time::Duration;

use ftpcraft_protocol::testing;
use serde_json::json;

use super::super::*;

fn real() -> Session {
    let local = ftpcraft_vfs::MemoryFs::new("t", VPath::root(), vec![]);
    Session::with(Box::new(local), VPath::root(), vec![], false)
}

fn quick(port: u16, extra: Json) -> Json {
    let mut p = json!({"host": "127.0.0.1", "port": port, "user": testing::USER});
    if let (Some(o), Some(e)) = (p.as_object_mut(), extra.as_object()) {
        o.extend(e.clone());
    }
    p
}

fn wait(s: &mut Session) {
    s.wait_idle(Duration::from_secs(10));
}

#[test]
fn connect_asks_for_password_then_host_key_then_lists_home() {
    let Ok(dir) = tempfile::tempdir() else { return };
    let _ = std::fs::write(dir.path().join("hello.txt"), b"hi");
    let Some(srv) = testing::start(dir.path()) else { return };
    let mut s = real();

    // No password yet: ask for it, don't connect.
    let r = s.execute("site.quickConnect", &quick(srv.port, json!({})));
    assert_eq!(
        r.ok().and_then(|v| v["status"].as_str().map(String::from)).as_deref(),
        Some("passwordRequired")
    );
    assert!(matches!(
        s.take_events().as_slice(),
        [Event::PasswordRequired { failed: false, .. }]
    ));

    // With password: the unknown host key comes back as a question.
    let _ = s.execute(
        "site.quickConnect",
        &quick(srv.port, json!({"password": testing::PASSWORD})),
    );
    wait(&mut s);
    let events = s.take_events();
    assert!(
        matches!(events.first(), Some(Event::HostKeyUnknown { .. })),
        "expected host key question, got {events:?}"
    );
    let Some(Event::HostKeyUnknown {
        fingerprint, params, ..
    }) = events.first()
    else {
        return;
    };
    assert_eq!(fingerprint, &srv.fingerprint);
    assert!(params.get("password").is_none(), "secrets must not travel in events");
    assert!(matches!(s.tab.conn, Conn::Off));

    // Trusting exactly that key connects (the password was kept for the session).
    let mut retry = params.clone();
    if let Some(o) = retry.as_object_mut() {
        o.insert("trust".into(), json!("once"));
        o.insert("fingerprint".into(), json!(fingerprint));
    }
    let _ = s.execute("site.quickConnect", &retry);
    wait(&mut s);
    assert!(s.is_online(), "events: {:?}", s.take_events());
    assert!(s.tab.remote.listing.iter().any(|e| e.name == "hello.txt"));
}

#[test]
fn wrong_password_asks_again() {
    let Ok(dir) = tempfile::tempdir() else { return };
    let Some(srv) = testing::start(dir.path()) else { return };
    let mut s = real();
    let _ = s
        .known_hosts
        .trust("127.0.0.1", srv.port, &srv.key_type, &srv.fingerprint);
    let _ = s.execute("site.quickConnect", &quick(srv.port, json!({"password": "wrong"})));
    wait(&mut s);
    assert!(matches!(s.tab.conn, Conn::Off));
    assert!(
        s.take_events()
            .iter()
            .any(|e| matches!(e, Event::PasswordRequired { failed: true, .. }))
    );
}

#[test]
fn remote_file_operations_run_in_the_background() {
    let Ok(dir) = tempfile::tempdir() else { return };
    let _ = std::fs::create_dir_all(dir.path().join("site/old"));
    let Some(srv) = testing::start(dir.path()) else { return };
    let mut s = real();
    let _ = s
        .known_hosts
        .trust("127.0.0.1", srv.port, &srv.key_type, &srv.fingerprint);
    let _ = s.execute(
        "site.quickConnect",
        &quick(srv.port, json!({"password": testing::PASSWORD})),
    );
    wait(&mut s);
    assert!(s.is_online());

    let _ = s.execute("pane.enter", &json!({"side": "remote", "name": "site"}));
    wait(&mut s);
    assert_eq!(s.tab.remote.path.to_string(), "/site");

    let r = s.execute("file.mkdir", &json!({"side": "remote", "name": "new"}));
    assert_eq!(
        r.ok().and_then(|v| v["status"].as_str().map(String::from)).as_deref(),
        Some("pending")
    );
    wait(&mut s);
    assert!(s.tab.remote.listing.iter().any(|e| e.name == "new"));
    assert!(s.tab.remote.selected.contains("new"));

    let _ = s.execute("file.delete", &json!({"side": "remote", "names": ["old"]}));
    wait(&mut s);
    assert!(!s.tab.remote.listing.iter().any(|e| e.name == "old"));
    assert!(!dir.path().join("site/old").exists());

    let _ = s.execute("pane.up", &json!({"side": "remote"}));
    wait(&mut s);
    assert!(s.tab.remote.path.is_root() && s.tab.remote.selected.contains("site"));

    let _ = s.execute("pane.open", &json!({"side": "remote", "path": "/missing"}));
    wait(&mut s);
    assert!(s.tab.remote.path.is_root(), "failed navigation must keep the folder");
    assert!(s.take_events().iter().any(|e| matches!(e, Event::Error { .. })));
}

#[cfg(unix)]
#[test]
fn recursive_chmod_on_the_server() {
    use std::os::unix::fs::PermissionsExt;
    let mode = |p: &std::path::Path| {
        std::fs::metadata(p)
            .map(|m| m.permissions().mode() & 0o777)
            .unwrap_or(0)
    };
    let Ok(dir) = tempfile::tempdir() else { return };
    let root = dir.path();
    let _ = std::fs::create_dir_all(root.join("site/css"));
    let _ = std::fs::write(root.join("site/index.html"), b"x");
    let _ = std::fs::write(root.join("site/css/a.css"), b"x");
    let Some(srv) = testing::start(root) else { return };
    let mut s = real();
    let _ = s
        .known_hosts
        .trust("127.0.0.1", srv.port, &srv.key_type, &srv.fingerprint);
    let _ = s.execute(
        "site.quickConnect",
        &quick(srv.port, json!({"password": testing::PASSWORD})),
    );
    wait(&mut s);
    assert!(s.is_online());

    // Files only.
    let r = s.execute(
        "file.chmod",
        &json!({"side": "remote", "name": "site", "mode": "600", "recursive": true, "apply": "files"}),
    );
    assert!(r.is_ok(), "{r:?}");
    wait(&mut s);
    assert_eq!(mode(&root.join("site/index.html")), 0o600);
    assert_eq!(mode(&root.join("site/css/a.css")), 0o600);
    assert_eq!(mode(&root.join("site/css")), 0o755);
    // It ran as a queue job on the transfer connection, not on the browsing one.
    let job = s.transfers.first().and_then(|t| t.chmod.clone());
    assert_eq!(job.map(|j| (j.side, j.changed)), Some((Side::Remote, 2)));

    // Everything, with a mode that would lock us out of the folders if they were changed
    // first: folders are changed after their contents, so nothing is missed.
    let _ = s.take_events();
    let _ = s.execute(
        "file.chmod",
        &json!({"side": "remote", "name": "site", "mode": "640", "recursive": true}),
    );
    wait(&mut s);
    let events = s.take_events();
    assert!(!events.iter().any(|e| matches!(e, Event::Error { .. })), "{events:?}");
    assert_eq!(mode(&root.join("site")), 0o640);
    for p in ["site", "site/css"] {
        let _ = std::fs::set_permissions(root.join(p), std::fs::Permissions::from_mode(0o755));
    }
    assert_eq!(mode(&root.join("site/css")), 0o755, "reset above");
    assert_eq!(mode(&root.join("site/css/a.css")), 0o640);
    assert_eq!(mode(&root.join("site/index.html")), 0o640);

    // Bad parameters are refused before anything is sent.
    for bad in [json!({"recursive": "yes"}), json!({"recursive": true, "apply": "some"})] {
        let mut p = json!({"side": "remote", "name": "site", "mode": "644"});
        if let (Some(o), Some(b)) = (p.as_object_mut(), bad.as_object()) {
            o.extend(b.clone());
        }
        assert!(s.execute("file.chmod", &p).is_err());
    }
}

/// Real local disk on the left, test server on the right.
fn real_local(local: &std::path::Path) -> Session {
    let lp = ftpcraft_vfs::LocalFs::from_os(local).unwrap_or_default();
    Session::with(Box::new(ftpcraft_vfs::LocalFs::new()), lp, vec![], false)
}

fn online_at(local: &std::path::Path, srv: &testing::TestServer) -> Session {
    let mut s = real_local(local);
    let _ = s
        .known_hosts
        .trust("127.0.0.1", srv.port, &srv.key_type, &srv.fingerprint);
    let _ = s.execute(
        "site.quickConnect",
        &quick(srv.port, json!({"password": testing::PASSWORD})),
    );
    wait(&mut s);
    s
}

#[cfg(unix)]
#[test]
fn local_recursive_chmod_is_a_queue_job() {
    use std::os::unix::fs::PermissionsExt;
    let mode = |p: &std::path::Path| {
        std::fs::metadata(p)
            .map(|m| m.permissions().mode() & 0o777)
            .unwrap_or(0)
    };
    let Ok(dir) = tempfile::tempdir() else { return };
    let root = dir.path();
    let _ = std::fs::create_dir_all(root.join("site/css"));
    for f in ["site/a.html", "site/css/b.css"] {
        let _ = std::fs::write(root.join(f), b"x");
    }
    let mut s = real_local(root);

    // Held queue: the job waits and nothing is changed yet.
    let _ = s.execute("queue.pauseAll", &json!({}));
    let r = s.execute(
        "file.chmod",
        &json!({"side": "local", "name": "site", "mode": "600", "recursive": true, "apply": "files"}),
    );
    assert_eq!(
        r.as_ref().ok().and_then(|v| v["status"].as_str()),
        Some("queued"),
        "{r:?}"
    );
    assert_eq!(s.transfers.len(), 1);
    s.tick(0.1);
    assert_eq!(s.transfers.first().map(|t| &t.state), Some(&TState::Queued));
    assert_eq!(mode(&root.join("site/a.html")), 0o644);

    let _ = s.execute("queue.resumeAll", &json!({}));
    wait(&mut s);
    let job = s.transfers.first().and_then(|t| t.chmod.clone());
    assert_eq!(s.transfers.first().map(|t| &t.state), Some(&TState::Done));
    assert_eq!(job.map(|j| (j.changed, j.failed)), Some((2, 0)));
    assert_eq!(mode(&root.join("site/a.html")), 0o600);
    assert_eq!(mode(&root.join("site/css/b.css")), 0o600);
    assert_eq!(mode(&root.join("site/css")), 0o755);
    assert!(
        s.take_events().iter().any(|e| matches!(e, Event::Notice { .. })),
        "the user hears how it went"
    );
    assert!(s.pools.is_empty(), "the local worker goes away when idle");

    // Files cannot be changed recursively.
    let r = s.execute(
        "file.chmod",
        &json!({"side": "local", "name": "site", "mode": "600", "recursive": true, "tab": s.active_tab}),
    );
    assert!(r.is_ok());
    let _ = s.execute("pane.enter", &json!({"side": "local", "name": "site"}));
    assert!(
        s.execute(
            "file.chmod",
            &json!({"side": "local", "name": "a.html", "mode": "600", "recursive": true})
        )
        .is_err()
    );
}

#[test]
fn transfers_survive_closing_their_tab() {
    let (Ok(local), Ok(remote)) = (tempfile::tempdir(), tempfile::tempdir()) else {
        return;
    };
    let _ = std::fs::write(local.path().join("a.bin"), vec![1u8; 200_000]);
    let Some(srv) = testing::start(remote.path()) else {
        return;
    };
    let mut s = real_local(local.path());
    let _ = s
        .known_hosts
        .trust("127.0.0.1", srv.port, &srv.key_type, &srv.fingerprint);
    let _ = s.execute("tab.new", &json!({}));
    let _ = s.execute(
        "site.quickConnect",
        &quick(srv.port, json!({"password": testing::PASSWORD})),
    );
    wait(&mut s);
    assert!(s.is_online());

    // Queue held, upload queued, tab closed: the transfer must still go to that server.
    let _ = s.execute("queue.pauseAll", &json!({}));
    let r = s.execute("transfer.upload", &json!({"names": ["a.bin"]}));
    assert!(r.is_ok(), "{r:?}");
    let _ = s.execute("tab.close", &json!({}));
    assert!(!s.is_online(), "the remaining tab was never connected");
    let _ = s.execute("queue.resumeAll", &json!({}));
    wait(&mut s);
    assert!(
        s.transfers.iter().all(|t| t.state == TState::Done),
        "{:?}",
        s.transfers.iter().map(|t| &t.state).collect::<Vec<_>>()
    );
    assert_eq!(
        std::fs::metadata(remote.path().join("a.bin")).map(|m| m.len()).ok(),
        Some(200_000)
    );
    assert!(s.pools.is_empty(), "the pool goes away when nothing needs it");
}

#[test]
fn queued_transfers_never_go_to_another_server() {
    let (Ok(local), Ok(a), Ok(b)) = (tempfile::tempdir(), tempfile::tempdir(), tempfile::tempdir()) else {
        return;
    };
    let _ = std::fs::write(local.path().join("a.bin"), vec![1u8; 1000]);
    let (Some(srv_a), Some(srv_b)) = (testing::start(a.path()), testing::start(b.path())) else {
        return;
    };
    let mut s = online_at(local.path(), &srv_a);
    assert!(s.is_online());
    let _ = s.execute("queue.pauseAll", &json!({}));
    let _ = s.execute("transfer.upload", &json!({"names": ["a.bin"]}));
    let _ = s.execute("site.disconnect", &json!({}));

    // Same tab, other server: the queued upload must wait for server A.
    let _ = s
        .known_hosts
        .trust("127.0.0.1", srv_b.port, &srv_b.key_type, &srv_b.fingerprint);
    let _ = s.execute(
        "site.quickConnect",
        &quick(srv_b.port, json!({"password": testing::PASSWORD})),
    );
    wait(&mut s);
    assert!(s.is_online());
    let _ = s.execute("queue.resumeAll", &json!({}));
    wait(&mut s);
    assert!(!b.path().join("a.bin").exists(), "uploaded to the wrong server");
    assert_eq!(s.transfers.first().map(|t| &t.state), Some(&TState::Queued));

    // Back on server A it runs.
    let _ = s.execute("site.disconnect", &json!({}));
    let _ = s.execute(
        "site.quickConnect",
        &quick(srv_a.port, json!({"password": testing::PASSWORD})),
    );
    wait(&mut s);
    assert_eq!(s.transfers.first().map(|t| &t.state), Some(&TState::Done));
    assert!(a.path().join("a.bin").exists());
}

#[test]
fn upload_and_download_a_folder() {
    let (Ok(local), Ok(remote)) = (tempfile::tempdir(), tempfile::tempdir()) else {
        return;
    };
    let _ = std::fs::create_dir_all(local.path().join("site/css"));
    let _ = std::fs::write(local.path().join("site/index.html"), b"<h1>hi</h1>");
    let _ = std::fs::write(local.path().join("site/css/app.css"), vec![7u8; 300_000]);
    let Some(srv) = testing::start(remote.path()) else {
        return;
    };
    let mut s = online_at(local.path(), &srv);
    assert!(s.is_online());

    let r = s.execute("transfer.upload", &json!({"names": ["site"]}));
    assert!(r.is_ok(), "{r:?}");
    wait(&mut s);
    assert!(
        s.transfers.iter().all(|t| t.state == TState::Done),
        "{:?}",
        s.transfers.iter().map(|t| &t.state).collect::<Vec<_>>()
    );
    assert_eq!(
        std::fs::read(remote.path().join("site/css/app.css"))
            .map(|v| v.len())
            .ok(),
        Some(300_000)
    );
    assert!(
        s.tab.remote.listing.iter().any(|e| e.name == "site"),
        "target pane refreshed"
    );

    // And back into another local folder.
    let _ = std::fs::create_dir_all(local.path().join("back"));
    let _ = s.execute("pane.enter", &json!({"side": "local", "name": "back"}));
    let r = s.execute("transfer.download", &json!({"names": ["site"]}));
    assert!(r.is_ok(), "{r:?}");
    wait(&mut s);
    assert_eq!(
        std::fs::read(local.path().join("back/site/index.html")).ok(),
        Some(b"<h1>hi</h1>".to_vec())
    );
}

/// Issue #6 with a real server: the last file goes first when it has a high priority.
#[test]
fn a_high_priority_upload_goes_first() {
    let (Ok(local), Ok(remote)) = (tempfile::tempdir(), tempfile::tempdir()) else {
        return;
    };
    let names = ["a.txt", "b.txt", "c.txt"];
    for n in names {
        let _ = std::fs::write(local.path().join(n), n);
    }
    let Some(srv) = testing::start(remote.path()) else {
        return;
    };
    let mut s = online_at(local.path(), &srv);
    s.settings.parallel = 1;
    s.queue_paused = true;
    assert!(s.execute("transfer.upload", &json!({"names": names})).is_ok());
    let id = s.transfers.iter().find(|t| t.name == "c.txt").map(|t| t.id);
    assert!(s.execute("queue.setPriority", &json!({"id": id, "priority": "high"})).is_ok());
    s.queue_paused = false;
    wait(&mut s);
    let lines = s.log.iter().map(|l| l.text.as_str());
    let done: Vec<&str> = lines.filter(|l| l.starts_with("Uploaded")).collect();
    assert_eq!(done.len(), 3, "{done:?}");
    let order = names.map(|n| done.iter().position(|l| l.contains(n)));
    assert_eq!(order, [Some(1), Some(2), Some(0)]);
}

/// Issue #10, with real files in both directions: nothing in the target folder is replaced
/// unasked, although that folder is not open.
#[test]
fn transfers_into_a_folder_that_is_not_open() {
    let (Ok(local), Ok(remote)) = (tempfile::tempdir(), tempfile::tempdir()) else {
        return;
    };
    let write = |p: std::path::PathBuf, text: &str| {
        let _ = p.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(p, text);
    };
    let read = |p: std::path::PathBuf| std::fs::read_to_string(p).unwrap_or_default();
    write(local.path().join("in/old.txt"), "local old");
    write(local.path().join("up.txt"), "up");
    write(local.path().join("clash.txt"), "from local");
    write(remote.path().join("old.txt"), "server old");
    write(remote.path().join("new.txt"), "new");
    write(remote.path().join("in/clash.txt"), "on server");
    let Some(srv) = testing::start(remote.path()) else {
        return;
    };
    let mut s = online_at(local.path(), &srv);
    assert!(s.is_online());
    let to_local = s.tab.local.path.join("in").map(|p| p.to_string()).unwrap_or_default();
    let to_remote = s.tab.remote.path.join("in").map(|p| p.to_string()).unwrap_or_default();

    let r = s.execute("transfer.download", &json!({"names": ["old.txt", "new.txt"], "to": to_local}));
    assert_eq!(r.map(|v| v["conflicts"].clone()).ok(), Some(json!(["old.txt"])));
    wait(&mut s);
    assert_eq!(read(local.path().join("in/new.txt")), "new");
    assert_eq!(read(local.path().join("in/old.txt")), "local old");
    assert!(!local.path().join("new.txt").exists(), "not next to the folder");

    // The server folder is read in the background; the clash comes as an event.
    s.take_events();
    let p = json!({"names": ["up.txt", "clash.txt"], "to": to_remote});
    let r = s.execute("transfer.upload", &p);
    assert_eq!(r.map(|v| v["status"].clone()).ok(), Some(json!("pending")));
    wait(&mut s);
    let asked = s.take_events().into_iter().find_map(|e| match e {
        Event::TransferPrepared { result, .. } => Some(result),
        _ => None,
    });
    let asked = asked.unwrap_or_default();
    assert_eq!((&asked["queued"], &asked["conflicts"]), (&json!(1), &json!(["clash.txt"])));
    assert_eq!(read(remote.path().join("in/up.txt")), "up");
    assert_eq!(read(remote.path().join("in/clash.txt")), "on server");
    assert!(!remote.path().join("up.txt").exists());

    let answer = json!({"side": "local", "names": ["clash.txt"], "choice": "overwrite",
        "source": asked["source"], "to": asked["to"]});
    assert!(s.execute("transfer.resolve", &answer).is_ok());
    wait(&mut s);
    assert_eq!(read(remote.path().join("in/clash.txt")), "from local");

    // A server folder that is gone: an error, and nothing is queued.
    let n = s.transfers.len();
    s.take_events();
    let _ = s.execute("transfer.upload", &json!({"names": ["up.txt"], "to": "/gone"}));
    wait(&mut s);
    assert!(s.take_events().iter().any(|e| matches!(e, Event::Error { .. })));
    assert_eq!(s.transfers.len(), n);
}

#[test]
fn paused_upload_resumes_without_starting_over() {
    let (Ok(local), Ok(remote)) = (tempfile::tempdir(), tempfile::tempdir()) else {
        return;
    };
    let data: Vec<u8> = (0..6_000_000u32).map(|i| (i % 249) as u8).collect();
    let _ = std::fs::write(local.path().join("big.bin"), &data);
    // Slow server writes, so the pause always lands in the middle.
    let Some(srv) = testing::start_slow(remote.path(), Duration::from_millis(2)) else {
        return;
    };
    let mut s = online_at(local.path(), &srv);
    let _ = s.execute("transfer.upload", &json!({"names": ["big.bin"]}));
    let id = s.transfers.first().map(|t| t.id).unwrap_or(0);
    // Let it start, then pause.
    for _ in 0..200 {
        s.tick(0.01);
        if s.transfers.first().is_some_and(|t| t.done > 0.0) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let _ = s.execute("queue.pause", &json!({"id": id}));
    wait(&mut s);
    std::thread::sleep(Duration::from_millis(200));
    s.tick(0.05);
    let partial = std::fs::metadata(remote.path().join("big.bin"))
        .map(|m| m.len())
        .unwrap_or(0);
    assert!(s.transfers.first().is_some_and(|t| t.state == TState::Paused));
    assert!(partial < data.len() as u64, "paused before the end");

    let _ = s.execute("queue.resume", &json!({"id": id}));
    wait(&mut s);
    assert!(s.transfers.first().is_some_and(|t| t.state == TState::Done));
    assert_eq!(std::fs::read(remote.path().join("big.bin")).ok(), Some(data));
}

#[test]
fn ftp_connect_browse_and_transfer() {
    let (Ok(local), Ok(remote)) = (tempfile::tempdir(), tempfile::tempdir()) else {
        return;
    };
    let _ = std::fs::write(local.path().join("hello.txt"), b"hello ftp");
    let _ = std::fs::write(remote.path().join("server.txt"), b"from server");
    let Some(srv) = testing::ftp::start(remote.path(), true) else {
        return;
    };
    let mut s = real_local(local.path());
    let _ = s.execute(
        "site.quickConnect",
        &json!({"host": "ftp://127.0.0.1", "port": srv.port, "user": testing::USER, "password": testing::PASSWORD}),
    );
    wait(&mut s);
    assert!(s.is_online(), "events: {:?}", s.take_events());
    assert!(s.tab.remote.listing.iter().any(|e| e.name == "server.txt"));
    assert!(
        s.log.iter().any(|l| l.kind == LogKind::Error && l.text.contains("FTP")),
        "plain FTP warns"
    );

    let _ = s.execute("transfer.upload", &json!({"names": ["hello.txt"]}));
    let _ = s.execute("transfer.download", &json!({"names": ["server.txt"]}));
    wait(&mut s);
    assert_eq!(
        std::fs::read(remote.path().join("hello.txt")).ok(),
        Some(b"hello ftp".to_vec())
    );
    assert_eq!(
        std::fs::read(local.path().join("server.txt")).ok(),
        Some(b"from server".to_vec())
    );
}

#[test]
fn dropped_files_upload_and_existing_names_are_skipped() {
    let (Ok(local), Ok(remote), Ok(outside)) = (tempfile::tempdir(), tempfile::tempdir(), tempfile::tempdir()) else {
        return;
    };
    let _ = std::fs::write(outside.path().join("new.txt"), b"x");
    let _ = std::fs::write(outside.path().join("taken.txt"), b"y");
    let _ = std::fs::write(remote.path().join("taken.txt"), b"keep");
    let Some(srv) = testing::start(remote.path()) else {
        return;
    };
    let mut s = online_at(local.path(), &srv);
    let paths = [outside.path().join("new.txt"), outside.path().join("taken.txt")];
    let paths: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
    let r = s.execute("transfer.uploadPaths", &json!({"paths": paths}));
    assert_eq!(r.ok().and_then(|v| v["queued"].as_u64()), Some(1));
    wait(&mut s);
    assert!(remote.path().join("new.txt").exists());
    assert_eq!(
        std::fs::read(remote.path().join("taken.txt")).ok(),
        Some(b"keep".to_vec())
    );
}

#[test]
fn vault_password_is_used_after_unlock_across_restarts() {
    let (Ok(cfg), Ok(remote)) = (tempfile::tempdir(), tempfile::tempdir()) else {
        return;
    };
    let Some(srv) = testing::start(remote.path()) else {
        return;
    };
    let vault_path = cfg.path().join("vault.json");
    let site = {
        let mut x = ftpcraft_core::Site::new(0);
        x.name = "T".into();
        x.host = "127.0.0.1".into();
        x.port = srv.port;
        x.user = testing::USER.into();
        x
    };
    // First run: create the vault, save the server with its password.
    let mut s = real();
    s.vault = crate::vault::Vault::load(&vault_path).ok();
    assert!(s.execute("vault.create", &json!({"password": "master-pass-1"})).is_ok());
    let r = s.execute(
        "site.save",
        &json!({"site": site, "password": testing::PASSWORD, "savePassword": true}),
    );
    let id = r.ok().and_then(|v| v["id"].as_u64()).unwrap_or(0);
    let sites = s.sites.clone();
    assert!(
        !std::fs::read_to_string(&vault_path)
            .unwrap_or_default()
            .contains(testing::PASSWORD)
    );

    // "Restart": vault locked, no session secrets.
    let mut s = real();
    s.sites = sites;
    s.settings.password_store = "vault".into();
    s.vault = crate::vault::Vault::load(&vault_path).ok();
    let _ = s
        .known_hosts
        .trust("127.0.0.1", srv.port, &srv.key_type, &srv.fingerprint);
    let r = s.execute("site.connect", &json!({"id": id}));
    assert_eq!(crate::tests::status(&r), Some("vaultLocked"));
    let ev = s.take_events();
    assert!(
        matches!(ev.as_slice(), [Event::VaultLocked { command: Some(c), .. }] if c == "site.connect"),
        "{ev:?}"
    );
    assert!(s.execute("vault.unlock", &json!({"password": "wrong-pass"})).is_err());
    assert!(s.execute("vault.unlock", &json!({"password": "master-pass-1"})).is_ok());
    let _ = s.execute("site.connect", &json!({"id": id}));
    wait(&mut s);
    assert!(s.is_online(), "events: {:?}", s.take_events());
}

/// Issue #1: the server goes away while the tab is idle; the tab must not stay "connected".
#[test]
fn a_connection_the_server_closed_does_not_stay_green() {
    let (Ok(local), Ok(remote)) = (tempfile::tempdir(), tempfile::tempdir()) else {
        return;
    };
    let Some(srv) = testing::start(remote.path()) else {
        return;
    };
    let mut s = real_local(local.path());
    s.keepalive = Duration::from_millis(200);
    let _ = s
        .known_hosts
        .trust("127.0.0.1", srv.port, &srv.key_type, &srv.fingerprint);
    let _ = s.execute(
        "site.quickConnect",
        &quick(srv.port, json!({"password": testing::PASSWORD})),
    );
    wait(&mut s);
    assert!(s.is_online());

    // Idle and alive: still connected after several checks.
    for _ in 0..10 {
        s.tick(0.05);
        std::thread::sleep(Duration::from_millis(60));
    }
    assert!(s.is_online(), "keepalive must not disturb a live connection");

    drop(srv); // the server closes every connection
    for _ in 0..200 {
        s.tick(0.05);
        if !s.is_online() {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(!s.is_online(), "the tab notices that the server is gone");
    assert!(
        s.take_events().iter().any(|e| matches!(e, Event::Notice { .. })),
        "and the user is told (it reconnects on its own: reconnect.rs)"
    );
    assert!(
        s.log
            .iter()
            .any(|l| l.kind == LogKind::Error && l.source == "127.0.0.1")
    );
}

mod browse;
mod delete;
mod edit;
mod preview;
mod reconnect;
mod pairs;
mod sync;

#[test]
fn putty_key_asks_for_its_passphrase_and_a_missing_file_is_an_error() {
    let Ok(dir) = tempfile::tempdir() else { return };
    let Some(srv) = testing::start(dir.path()) else { return };
    let mut s = real();
    let _ = s
        .known_hosts
        .trust("127.0.0.1", srv.port, &srv.key_type, &srv.fingerprint);
    let save = |s: &mut Session, key: &str| {
        let mut x = ftpcraft_core::Site::new(0);
        x.name = key.into();
        x.host = "127.0.0.1".into();
        x.port = srv.port;
        x.user = testing::USER.into();
        x.auth = ftpcraft_core::AuthKind::KeyFile;
        x.key_file = testing::key_path(key).display().to_string();
        let r = s.execute("site.save", &json!({ "site": x }));
        r.ok().and_then(|v| v["id"].as_u64()).unwrap_or(0)
    };

    // Encrypted .ppk: first a plain question (not "wrong"), then wrong, then right.
    let id = save(&mut s, "client_pp_ed25519.ppk");
    let _ = s.execute("site.connect", &json!({ "id": id }));
    wait(&mut s);
    let ev = s.take_events();
    assert!(
        matches!(ev.as_slice(), [Event::PasswordRequired { passphrase: true, failed: false, .. }]),
        "{ev:?}"
    );
    let _ = s.execute("site.connect", &json!({ "id": id, "password": "nope" }));
    wait(&mut s);
    let ev = s.take_events();
    assert!(
        matches!(ev.as_slice(), [Event::PasswordRequired { passphrase: true, failed: true, .. }]),
        "{ev:?}"
    );
    let _ = s.execute("site.connect", &json!({ "id": id, "password": "geheim" }));
    wait(&mut s);
    assert!(s.is_online(), "events: {:?}", s.take_events());
    let _ = s.execute("site.disconnect", &json!({}));
    let _ = s.take_events();

    // Unencrypted .ppk: connects straight away.
    let id = save(&mut s, "client_ed25519.ppk");
    let _ = s.execute("site.connect", &json!({ "id": id }));
    wait(&mut s);
    assert!(s.is_online(), "events: {:?}", s.take_events());
    let _ = s.execute("site.disconnect", &json!({}));
    let _ = s.take_events();

    // Missing file: an error, no pointless passphrase question.
    let id = save(&mut s, "no-such-key.ppk");
    let _ = s.execute("site.connect", &json!({ "id": id }));
    wait(&mut s);
    let ev = s.take_events();
    assert!(matches!(ev.as_slice(), [Event::Error { .. }]), "{ev:?}");
    assert!(!s.is_online());
}

#[test]
fn new_local_file_and_open_reveal_targets() {
    let Ok(local) = tempfile::tempdir() else { return };
    let _ = std::fs::write(local.path().join("keep.txt"), b"content");
    let _ = std::fs::create_dir(local.path().join("sub"));
    let mut s = real_local(local.path());
    assert!(s.execute("file.create", &json!({"side": "local", "name": "new.txt", "open": true})).is_ok());
    assert_eq!(std::fs::read(local.path().join("new.txt")).ok(), Some(Vec::new()));
    // Never overwrites, the content stays.
    assert!(s.execute("file.create", &json!({"side": "local", "name": "keep.txt"})).is_err());
    assert_eq!(std::fs::read(local.path().join("keep.txt")).ok(), Some(b"content".to_vec()));
    // "Open afterwards" ran file.open (no program is started in tests).
    assert!(!s.take_events().iter().any(|e| matches!(e, Event::Error { .. })));

    let shown = |r: Result<Json>, key: &str| r.ok().and_then(|v| v[key].as_str().map(String::from));
    let file = local.path().join("keep.txt").display().to_string();
    assert_eq!(shown(s.execute("file.open", &json!({"name": "keep.txt"})), "opened"), Some(file.clone()));
    assert_eq!(shown(s.execute("file.reveal", &json!({"name": "keep.txt"})), "shown"), Some(file));
    // Folder itself, also while something is selected.
    let _ = s.execute("pane.select", &json!({"side": "local", "names": ["keep.txt"]}));
    let here = shown(s.execute("file.reveal", &json!({"folder": true})), "shown");
    assert!(here.is_some_and(|h| !h.ends_with("keep.txt")));
    // Selection is used without a name; two selected is not one.
    assert!(s.execute("file.open", &json!({})).is_ok());
    let _ = s.execute("pane.select", &json!({"side": "local", "names": ["keep.txt", "new.txt"]}));
    assert!(s.execute("file.open", &json!({})).is_err());
    assert!(s.execute("file.open", &json!({"name": "missing.txt"})).is_err());
    assert!(s.execute("file.open", &json!({"name": "../keep.txt"})).is_err());
}

#[test]
fn new_server_file_over_sftp_and_ftp_never_overwrites() {
    let (Ok(local), Ok(remote)) = (tempfile::tempdir(), tempfile::tempdir()) else {
        return;
    };
    let _ = std::fs::write(remote.path().join("keep.txt"), b"server content");
    // SFTP
    let Some(srv) = testing::start(remote.path()) else { return };
    let mut s = online_at(local.path(), &srv);
    assert!(s.is_online());
    let _ = s.execute("file.create", &json!({"side": "remote", "name": ".htaccess"}));
    wait(&mut s);
    assert_eq!(std::fs::read(remote.path().join(".htaccess")).ok(), Some(Vec::new()));
    assert!(s.tab.remote.selected.contains(".htaccess"));
    let _ = s.take_events();
    let _ = s.execute("file.create", &json!({"side": "remote", "name": "keep.txt"}));
    wait(&mut s);
    assert!(s.take_events().iter().any(|e| matches!(e, Event::Error { .. })));
    assert_eq!(std::fs::read(remote.path().join("keep.txt")).ok(), Some(b"server content".to_vec()));
    // "Open for editing afterwards" starts the edit once the folder is reloaded.
    let _ = s.execute("file.create", &json!({"side": "remote", "name": "edit-me.txt", "open": true}));
    wait(&mut s);
    assert!(s.edits.iter().any(|e| e.remote.to_string().ends_with("edit-me.txt")), "edit started");
    let _ = s.execute("site.disconnect", &json!({}));

    // FTP: no exclusive create, the listing is checked first.
    let Some(ftp) = testing::ftp::start(remote.path(), true) else { return };
    let mut s = real_local(local.path());
    let _ = s.execute(
        "site.quickConnect",
        &json!({"host": "ftp://127.0.0.1", "port": ftp.port, "user": testing::USER, "password": testing::PASSWORD}),
    );
    wait(&mut s);
    assert!(s.is_online(), "events: {:?}", s.take_events());
    let _ = s.take_events();
    let _ = s.execute("file.create", &json!({"side": "remote", "name": "robots.txt"}));
    wait(&mut s);
    assert_eq!(std::fs::read(remote.path().join("robots.txt")).ok(), Some(Vec::new()));
    let _ = s.execute("file.create", &json!({"side": "remote", "name": "keep.txt"}));
    wait(&mut s);
    assert!(s.take_events().iter().any(|e| matches!(e, Event::Error { .. })));
    assert_eq!(std::fs::read(remote.path().join("keep.txt")).ok(), Some(b"server content".to_vec()));
}
