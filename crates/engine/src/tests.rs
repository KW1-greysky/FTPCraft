use serde_json::json;

use super::*;

fn online() -> Session {
    let mut s = demo::session();
    demo::scene(&mut s, "live");
    s.transfers.clear();
    s
}

fn status(r: &Result<Json>) -> Option<&str> {
    r.as_ref().ok().and_then(|v| v.get("status")).and_then(Json::as_str)
}

#[test]
fn upload_without_clash_lands_on_server() {
    let mut s = online();
    let r = s.execute("transfer.upload", &json!({"names": ["robots.txt"]}));
    assert!(r.is_ok());
    for _ in 0..50 {
        s.tick(0.1);
    }
    assert!(s.remote.listing.iter().any(|e| e.name == "robots.txt"));
    assert!(s.transfers.iter().all(|t| t.state == TState::Done));
}

#[test]
fn clashing_names_are_reported_not_queued() {
    let mut s = online();
    let r = s.execute("transfer.upload", &json!({"names": ["index.html", "robots.txt"]}));
    let conflicts = r.as_ref().ok().and_then(|v| v["conflicts"].as_array().map(Vec::len));
    assert_eq!(conflicts, Some(1));
    assert_eq!(s.transfers.len(), 1);
}

#[test]
fn rename_resolution_keeps_both_files() {
    let mut s = online();
    let r = s.execute(
        "transfer.resolve",
        &json!({"side": "local", "names": ["index.html"], "choice": "rename"}),
    );
    assert!(r.is_ok());
    assert!(s.transfers.iter().any(|t| t.name == "index (1).html"));
}

#[test]
fn transfers_need_a_connection() {
    let mut s = demo::session();
    assert!(s.execute("transfer.upload", &json!({"names": ["robots.txt"]})).is_err());
    assert!(s.transfers.is_empty());
}

#[test]
fn unknown_sftp_host_asks_before_connecting() {
    let mut s = demo::session();
    let r = s.execute("site.connect", &json!({"id": 2}));
    assert_eq!(status(&r), Some("hostKeyUnknown"));
    assert!(matches!(s.conn, Conn::Off));
    let r = s.execute("site.connect", &json!({"id": 2, "trust": "remember"}));
    assert_eq!(status(&r), Some("connecting"));
    assert!(s.site(2).is_some_and(|x| x.host_key_known));
}

#[test]
fn failed_navigation_keeps_the_old_folder() {
    let mut s = demo::session();
    let before = s.local.path.clone();
    assert!(
        s.execute("pane.open", &json!({"side": "local", "path": "/does/not/exist"}))
            .is_err()
    );
    assert_eq!(s.local.path, before);
}

#[test]
fn up_selects_the_folder_we_came_from() {
    let mut s = demo::session();
    let _ = s.execute("pane.enter", &json!({"side": "local", "name": "assets"}));
    let _ = s.execute("pane.up", &json!({"side": "local"}));
    assert!(s.local.selected.contains("assets"));
}

#[test]
fn every_palette_command_runs_without_params() {
    let mut s = online();
    for c in COMMANDS.iter().filter(|c| c.palette) {
        if (c.enabled)(&s).is_ok() {
            let r = s.execute(c.id, &json!({}));
            // Some may fail for lack of a selection, but never as "unknown command".
            if let Err(e) = r {
                assert!(!e.0.contains(c.id), "{} not registered", c.id);
            }
        }
    }
}

#[test]
fn command_ids_are_unique() {
    let mut seen = std::collections::HashSet::new();
    for c in COMMANDS {
        assert!(seen.insert(c.id), "duplicate {}", c.id);
    }
}

// ---- real SFTP against the in-process test server ----------------------------------------

mod sftp {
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
        assert!(matches!(s.conn, Conn::Off));

        // Trusting exactly that key connects (the password was kept for the session).
        let mut retry = params.clone();
        if let Some(o) = retry.as_object_mut() {
            o.insert("trust".into(), json!("once"));
            o.insert("fingerprint".into(), json!(fingerprint));
        }
        let _ = s.execute("site.quickConnect", &retry);
        wait(&mut s);
        assert!(s.is_online(), "events: {:?}", s.take_events());
        assert!(s.remote.listing.iter().any(|e| e.name == "hello.txt"));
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
        assert!(matches!(s.conn, Conn::Off));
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
        assert_eq!(s.remote.path.to_string(), "/site");

        let r = s.execute("file.mkdir", &json!({"side": "remote", "name": "new"}));
        assert_eq!(
            r.ok().and_then(|v| v["status"].as_str().map(String::from)).as_deref(),
            Some("pending")
        );
        wait(&mut s);
        assert!(s.remote.listing.iter().any(|e| e.name == "new"));
        assert!(s.remote.selected.contains("new"));

        let _ = s.execute("file.delete", &json!({"side": "remote", "names": ["old"]}));
        wait(&mut s);
        assert!(!s.remote.listing.iter().any(|e| e.name == "old"));
        assert!(!dir.path().join("site/old").exists());

        let _ = s.execute("pane.up", &json!({"side": "remote"}));
        wait(&mut s);
        assert!(s.remote.path.is_root() && s.remote.selected.contains("site"));

        let _ = s.execute("pane.open", &json!({"side": "remote", "path": "/missing"}));
        wait(&mut s);
        assert!(s.remote.path.is_root(), "failed navigation must keep the folder");
        assert!(s.take_events().iter().any(|e| matches!(e, Event::Error { .. })));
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
            s.remote.listing.iter().any(|e| e.name == "site"),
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
        assert!(s.remote.listing.iter().any(|e| e.name == "server.txt"));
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
        let (Ok(local), Ok(remote), Ok(outside)) = (tempfile::tempdir(), tempfile::tempdir(), tempfile::tempdir())
        else {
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
}
