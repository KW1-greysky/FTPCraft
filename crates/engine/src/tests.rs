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
    assert!(s.tab.remote.listing.iter().any(|e| e.name == "robots.txt"));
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
    assert!(matches!(s.tab.conn, Conn::Off));
    let r = s.execute("site.connect", &json!({"id": 2, "trust": "remember"}));
    assert_eq!(status(&r), Some("connecting"));
    assert!(s.site(2).is_some_and(|x| x.host_key_known));
}

#[test]
fn failed_navigation_keeps_the_old_folder() {
    let mut s = demo::session();
    let before = s.tab.local.path.clone();
    assert!(
        s.execute("pane.open", &json!({"side": "local", "path": "/does/not/exist"}))
            .is_err()
    );
    assert_eq!(s.tab.local.path, before);
}

#[test]
fn up_selects_the_folder_we_came_from() {
    let mut s = demo::session();
    let _ = s.execute("pane.enter", &json!({"side": "local", "name": "assets"}));
    let _ = s.execute("pane.up", &json!({"side": "local"}));
    assert!(s.tab.local.selected.contains("assets"));
}

#[test]
fn comparing_marks_both_folders_and_can_hide_what_is_equal() {
    use crate::compare::Cmp;
    let mut s = online();
    assert!(s.comparison().is_none(), "off until switched on");
    let r = s.execute("compare.toggle", &json!({}));
    assert_eq!(r.ok().and_then(|v| v["on"].as_bool()), Some(true));
    let c = s.comparison();
    assert!(c.is_some(), "comparison expected while online");
    let Some(c) = c else { return };
    assert!(!c.sizes_only, "the demo has real timestamps");
    // Demo: local has robots.txt and sitemap.xml, the server cgi-bin and favicon.ico.
    assert_eq!(c.get(Side::Local, "robots.txt"), Some(Cmp::Only));
    assert_eq!(c.get(Side::Remote, "favicon.ico"), Some(Cmp::Only));
    assert_eq!(c.get(Side::Remote, "cgi-bin"), Some(Cmp::Only));
    assert_eq!(c.get(Side::Local, "index.html"), Some(Cmp::Newer));
    assert_eq!(c.get(Side::Remote, "index.html"), Some(Cmp::Older));
    assert_eq!(c.get(Side::Local, "assets"), Some(Cmp::Same));

    // Cached until a listing changes.
    assert!(s.comparison().is_some_and(|again| std::sync::Arc::ptr_eq(&again, &c)));

    // Only differences: equal folders disappear from the rows, the listing stays whole.
    let all = s.visible(Side::Local).len();
    let _ = s.execute("compare.onlyDifferences", &json!({"on": true}));
    let rows = s.visible(Side::Local);
    assert!(rows.len() < all);
    assert!(rows.iter().all(|e| c.get(Side::Local, &e.name) != Some(Cmp::Same)));
    assert!(rows.iter().any(|e| e.name == "robots.txt"));
    let _ = s.execute("compare.toggle", &json!({"on": false}));
    let _ = s.execute("compare.onlyDifferences", &json!({"on": false}));
    assert_eq!(s.visible(Side::Local).len(), all);

    // The list command works without the view switched on.
    let r = s.execute("compare.list", &json!({}));
    let v = r.unwrap_or_default();
    assert!(
        v["localEntries"]
            .as_array()
            .is_some_and(|a| a.iter().any(|e| e["name"] == "sitemap.xml" && e["status"] == "only"))
    );
    assert!(!s.compare, "listing does not switch the view on");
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
fn visible_rows_are_cached_until_something_changes() {
    let mut s = demo::session();
    let a = s.visible(Side::Local);
    assert!(
        std::sync::Arc::ptr_eq(&a, &s.visible(Side::Local)),
        "no change: same rows"
    );
    let names = |s: &Session| -> Vec<String> { s.visible(Side::Local).iter().map(|e| e.name.clone()).collect() };
    assert_eq!(names(&s).first().map(String::as_str), Some("assets"), "folders first");

    let _ = s.execute("pane.filter", &json!({"side": "local", "text": "HTML"}));
    assert_eq!(names(&s), ["index.html", "kontakt.html"], "filter ignores case");
    let _ = s.execute("pane.filter", &json!({"side": "local", "text": ""}));

    let _ = s.execute(
        "pane.sort",
        &json!({"side": "local", "column": "size", "ascending": false}),
    );
    let v = names(&s);
    assert_eq!(
        v.get(2).map(String::as_str),
        Some("index.html"),
        "largest file after folders: {v:?}"
    );

    assert!(!names(&s).contains(&".htaccess".to_string()));
    let _ = s.execute("view.toggleHidden", &json!({}));
    assert!(
        names(&s).contains(&".htaccess".to_string()),
        "hidden setting is part of the key"
    );

    let before = s.visible(Side::Local);
    let _ = s.execute("file.mkdir", &json!({"side": "local", "name": "zzz-new"}));
    assert!(
        !std::sync::Arc::ptr_eq(&before, &s.visible(Side::Local)),
        "new listing, new rows"
    );
    assert!(names(&s).contains(&"zzz-new".to_string()));
}

#[test]
fn command_ids_are_unique() {
    let mut seen = std::collections::HashSet::new();
    for c in COMMANDS {
        assert!(seen.insert(c.id), "duplicate {}", c.id);
    }
}

// ---- real SFTP against the in-process test server ----------------------------------------

mod tabs {
    use serde_json::json;

    use super::super::*;

    fn connect(s: &mut Session, site: u32) {
        let _ = s.execute("site.connect", &json!({"id": site, "trust": "once"}));
        for _ in 0..20 {
            s.tick(0.1);
        }
    }

    #[test]
    fn tabs_have_their_own_connection_and_folders() {
        let mut s = demo::session();
        connect(&mut s, 1);
        let first = s.active_tab;
        let _ = s.execute("pane.enter", &json!({"side": "remote", "name": "assets"}));
        let r = s.execute("tab.new", &json!({}));
        let second = r.ok().and_then(|v| v["tab"].as_u64()).unwrap_or(0) as u32;
        assert_ne!(first, second);
        assert_eq!(s.active_tab, second);
        assert!(!s.is_online(), "a new tab starts disconnected");
        connect(&mut s, 3);
        assert_eq!(s.online_site().map(|x| x.id), Some(3));
        assert_eq!(s.tab.remote.path.to_string(), "/var/www/html");

        let _ = s.execute("tab.select", &json!({"tab": first}));
        assert_eq!(s.online_site().map(|x| x.id), Some(1));
        assert_eq!(s.tab.remote.path.to_string(), "/var/www/html/assets");
        let titles: Vec<String> = s.tabs().into_iter().map(|t| t.title).collect();
        assert_eq!(titles, vec!["Kundenportal Live", "Bäckerei Webspace"]);

        // A command for a background tab runs there and leaves the active tab alone.
        let _ = s.execute(
            "pane.enter",
            &json!({"tab": second, "side": "remote", "name": "images"}),
        );
        assert_eq!(s.tab.remote.path.to_string(), "/var/www/html/assets");
        let _ = s.execute("tab.next", &json!({}));
        assert_eq!(s.active_tab, second);
        assert_eq!(s.tab.remote.path.to_string(), "/var/www/html/images");

        // Closing activates the neighbour; the last tab only disconnects.
        let _ = s.execute("tab.close", &json!({}));
        assert_eq!(s.tabs().len(), 1);
        assert_eq!(s.active_tab, first);
        let _ = s.execute("tab.close", &json!({}));
        assert_eq!(s.tabs().len(), 1);
        assert!(!s.is_online());
        assert!(s.execute("tab.select", &json!({"tab": 99})).is_err());
    }

    #[test]
    fn questions_remember_their_tab() {
        let mut s = demo::session();
        let _ = s.execute("tab.new", &json!({}));
        let asking = s.active_tab;
        let _ = s.execute("site.connect", &json!({"id": 2}));
        let events = s.take_events();
        let found = events.iter().find_map(|e| match e {
            Event::HostKeyUnknown {
                command,
                params,
                fingerprint,
                ..
            } => Some((command.clone(), params.clone(), fingerprint.clone())),
            _ => None,
        });
        assert!(found.is_some(), "expected host key question: {events:?}");
        let Some((command, params, fingerprint)) = found else {
            return;
        };
        assert_eq!(params["tab"], json!(asking));
        // The user switches tabs before answering: the answer still goes to the asking tab.
        let _ = s.execute("tab.previous", &json!({}));
        let mut retry = params.clone();
        if let Some(o) = retry.as_object_mut() {
            o.insert("trust".into(), json!("once"));
            o.insert("fingerprint".into(), json!(fingerprint));
        }
        let _ = s.execute(&command, &retry);
        for _ in 0..20 {
            s.tick(0.1);
        }
        assert!(!s.is_online(), "the active tab was not asked");
        let _ = s.execute("tab.select", &json!({"tab": asking}));
        assert_eq!(s.online_site().map(|x| x.id), Some(2));
    }

    #[test]
    fn demo_transfers_of_a_closed_tab_fail_honestly() {
        let mut s = demo::session();
        let _ = s.execute("tab.new", &json!({}));
        connect(&mut s, 1);
        let _ = s.execute("queue.pauseAll", &json!({}));
        let _ = s.execute("transfer.upload", &json!({"names": ["robots.txt"]}));
        assert_eq!(s.transfers.len(), 1);
        let _ = s.execute("tab.close", &json!({}));
        assert!(matches!(s.transfers.first().map(|t| &t.state), Some(TState::Failed(_))));
    }

    #[test]
    fn tab_limit() {
        let mut s = demo::session();
        for _ in 1..MAX_TABS {
            assert!(s.execute("tab.new", &json!({})).is_ok());
        }
        assert!(s.execute("tab.new", &json!({})).is_err());
        assert_eq!(s.tabs().len(), MAX_TABS);
    }
}

mod chmod_tree {
    use ftpcraft_core::{EntryKind, VPath};
    use ftpcraft_vfs::{MemNode, MemoryFs, Vfs};

    use crate::remote::{CHMOD_MAX_DEPTH, ChmodScope, OpOut, chmod_tree};

    fn tree() -> MemoryFs {
        let mut link = MemNode::file("link", 0, None);
        link.entry.kind = EntryKind::Symlink;
        link.entry.mode = Some(0o777);
        let site = MemNode::dir(
            "site",
            None,
            vec![
                MemNode::file("index.html", 1, None),
                MemNode::dir("css", None, vec![MemNode::file("a.css", 1, None)]),
                link,
            ],
        );
        MemoryFs::new("t", VPath::root(), vec![site])
    }

    fn modes(fs: &mut MemoryFs, dir: &str) -> Vec<(String, Option<u32>)> {
        let Ok(p) = VPath::parse(dir) else { return vec![] };
        let mut v: Vec<_> = fs
            .list(&p)
            .map(|l| l.entries.into_iter().map(|e| (e.name, e.mode)).collect())
            .unwrap_or_default();
        v.sort();
        v
    }

    #[test]
    fn only_files_leaves_folders_alone() {
        let mut fs = tree();
        let r = chmod_tree(&mut fs, &VPath::root(), "site", 0o600, ChmodScope::Files);
        assert!(
            matches!(
                r,
                Ok(OpOut::Changed {
                    changed: 2,
                    failed: 0,
                    skipped: 1,
                    ..
                })
            ),
            "{r:?}"
        );
        assert_eq!(modes(&mut fs, "/"), vec![("site".into(), Some(0o755))]);
        assert_eq!(
            modes(&mut fs, "/site"),
            vec![
                ("css".into(), Some(0o755)),
                ("index.html".into(), Some(0o600)),
                ("link".into(), Some(0o777)),
            ]
        );
        assert_eq!(modes(&mut fs, "/site/css"), vec![("a.css".into(), Some(0o600))]);
    }

    #[test]
    fn only_folders_and_all() {
        let mut fs = tree();
        let r = chmod_tree(&mut fs, &VPath::root(), "site", 0o750, ChmodScope::Dirs);
        assert!(matches!(r, Ok(OpOut::Changed { changed: 2, .. })), "{r:?}");
        assert_eq!(modes(&mut fs, "/"), vec![("site".into(), Some(0o750))]);
        assert_eq!(modes(&mut fs, "/site/css"), vec![("a.css".into(), Some(0o644))]);

        let r = chmod_tree(&mut fs, &VPath::root(), "site", 0o700, ChmodScope::All);
        assert!(matches!(r, Ok(OpOut::Changed { changed: 4, .. })), "{r:?}");
        assert_eq!(modes(&mut fs, "/site/css"), vec![("a.css".into(), Some(0o700))]);
    }

    #[test]
    fn stopping_midway_reports_aborted() {
        let files: Vec<MemNode> = (0..50).map(|i| MemNode::file(&format!("f{i}"), 1, None)).collect();
        let mut fs = MemoryFs::new("t", VPath::root(), vec![MemNode::dir("d", None, files)]);
        let r = crate::remote::chmod_tree_with(&mut fs, &VPath::root(), "d", 0o600, ChmodScope::Files, &mut |seen| {
            seen < 10
        });
        assert!(matches!(r, Err(ftpcraft_vfs::VfsError::Aborted)), "{r:?}");
        let Ok(d) = VPath::parse("/d") else { return };
        let changed = fs
            .list(&d)
            .map(|l| l.entries.iter().filter(|e| e.mode == Some(0o600)).count())
            .unwrap_or(0);
        assert_eq!(changed, 10, "what was done before the stop stays done");
    }

    #[test]
    fn deep_trees_stop_at_the_limit() {
        let mut node = MemNode::dir("d", None, vec![]);
        for _ in 0..CHMOD_MAX_DEPTH + 5 {
            node = MemNode::dir("d", None, vec![node]);
        }
        let mut fs = MemoryFs::new("t", VPath::root(), vec![node]);
        let r = chmod_tree(&mut fs, &VPath::root(), "d", 0o700, ChmodScope::All);
        assert!(
            matches!(
                r,
                Ok(OpOut::Changed {
                    changed: CHMOD_MAX_DEPTH,
                    failed: 1,
                    ..
                })
            ),
            "{r:?}"
        );
    }
}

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

    // ---- editing server files (M8) ----------------------------------------------------------

    use crate::edit::EditState;

    /// Open a server file for editing and wait for the download. Returns the edit id.
    fn start_edit(s: &mut Session, name: &str) -> u64 {
        let r = s.execute("file.edit", &json!({"name": name}));
        assert_eq!(crate::tests::status(&r), Some("downloading"), "{r:?}");
        wait(s);
        r.ok().and_then(|v| v["id"].as_u64()).unwrap_or(0)
    }

    /// Let the poller notice a save and, once it settled, send it.
    fn settle(s: &mut Session) {
        s.tick(0.3);
        s.tick(crate::edit::SETTLE_SECS + 0.3);
        wait(s);
    }

    fn edit_state(s: &Session) -> Option<EditState> {
        s.edits.first().map(|e| e.state.clone())
    }

    fn server_file(dir: &std::path::Path) -> Option<Vec<u8>> {
        std::fs::read(dir.join("index.html")).ok()
    }

    #[test]
    fn edited_file_is_uploaded_after_saving_but_never_over_someone_elses_change() {
        let (Ok(local), Ok(remote)) = (tempfile::tempdir(), tempfile::tempdir()) else {
            return;
        };
        let _ = std::fs::write(remote.path().join("index.html"), b"<h1>v1</h1>");
        let Some(srv) = testing::start(remote.path()) else {
            return;
        };
        let mut s = online_at(local.path(), &srv);
        assert!(s.is_online());

        let id = start_edit(&mut s, "index.html");
        let copy = s.edits.first().map(|e| e.local.clone()).unwrap_or_default();
        assert_eq!(edit_state(&s), Some(EditState::Watching));
        assert_eq!(std::fs::read(&copy).ok(), Some(b"<h1>v1</h1>".to_vec()));
        assert!(!copy.starts_with(local.path()), "the copy lives in a temporary folder");
        assert!(
            !s.tab.local.listing.iter().any(|e| e.name == "index.html"),
            "nothing lands in the local pane"
        );

        // Opening it again does not download a second copy.
        let r = s.execute("file.edit", &json!({"name": "index.html"}));
        assert_eq!(crate::tests::status(&r), Some("open"));
        assert_eq!(s.edits.len(), 1);

        // Nothing changed: nothing is sent.
        settle(&mut s);
        assert_eq!(s.edits.first().map(|e| e.uploads), Some(0));

        // Saved: uploaded once it settled.
        let _ = std::fs::write(&copy, b"<h1>version two</h1>");
        settle(&mut s);
        assert_eq!(server_file(remote.path()), Some(b"<h1>version two</h1>".to_vec()));
        assert_eq!(
            s.edits.first().map(|e| (e.uploads, e.dirty, e.state.clone())),
            Some((1, false, EditState::Watching))
        );
        let _ = s.take_events();

        // Someone else changes the file on the server; our next save must not overwrite it.
        let theirs = b"<h1>their change, a bit longer</h1>".to_vec();
        let _ = std::fs::write(remote.path().join("index.html"), &theirs);
        let _ = std::fs::write(&copy, b"<h1>my third</h1>");
        settle(&mut s);
        assert_eq!(server_file(remote.path()), Some(theirs.clone()), "their change survives");
        assert_eq!(edit_state(&s), Some(EditState::Conflict { deleted: false }));
        assert!(
            s.take_events().iter().any(|e| matches!(e, Event::EditConflict { id: x, .. } if *x == id)),
            "the user is asked"
        );
        assert!(
            !s.transfers
                .iter()
                .any(|t| t.edit.is_some() && t.state != TState::Done),
            "no edit upload is left waiting"
        );

        // While in conflict, saving again sends nothing either.
        let _ = std::fs::write(&copy, b"<h1>my fourth!</h1>");
        settle(&mut s);
        assert_eq!(server_file(remote.path()), Some(theirs));

        // Stopping now would lose the changes: answered with "unsaved", nothing removed.
        let r = s.execute("edit.stop", &json!({"id": id}));
        assert_eq!(crate::tests::status(&r), Some("unsaved"));
        assert!(copy.exists());

        // Overwrite on purpose.
        let r = s.execute("edit.resolve", &json!({"id": id, "choice": "overwrite"}));
        assert!(r.is_ok(), "{r:?}");
        wait(&mut s);
        assert_eq!(server_file(remote.path()), Some(b"<h1>my fourth!</h1>".to_vec()));
        assert_eq!(edit_state(&s), Some(EditState::Watching));

        // Now it can stop; the temporary copy goes away.
        let r = s.execute("edit.stop", &json!({"id": id}));
        assert_eq!(crate::tests::status(&r), Some("stopped"));
        assert!(!copy.exists());
        assert!(s.edits.is_empty());
    }

    #[test]
    fn reloading_after_a_conflict_keeps_my_version() {
        let (Ok(local), Ok(remote)) = (tempfile::tempdir(), tempfile::tempdir()) else {
            return;
        };
        let _ = std::fs::write(remote.path().join("index.html"), b"v1");
        let Some(srv) = testing::start(remote.path()) else {
            return;
        };
        let mut s = online_at(local.path(), &srv);
        let id = start_edit(&mut s, "index.html");
        let copy = s.edits.first().map(|e| e.local.clone()).unwrap_or_default();

        let _ = std::fs::write(remote.path().join("index.html"), b"theirs, longer");
        let _ = std::fs::write(&copy, b"mine!");
        settle(&mut s);
        assert_eq!(edit_state(&s), Some(EditState::Conflict { deleted: false }));

        let r = s.execute("edit.resolve", &json!({"id": id, "choice": "reload"}));
        assert!(r.is_ok(), "{r:?}");
        wait(&mut s);
        assert_eq!(std::fs::read(&copy).ok(), Some(b"theirs, longer".to_vec()));
        let kept = copy.parent().map(|d| d.join("backup/index.html")).unwrap_or_default();
        assert_eq!(std::fs::read(kept).ok(), Some(b"mine!".to_vec()));
        assert_eq!(
            s.edits.first().map(|e| (e.dirty, e.state.clone())),
            Some((false, EditState::Watching))
        );

        // Later saves upload normally again (checked against the reloaded version).
        let _ = std::fs::write(&copy, b"merged by hand");
        settle(&mut s);
        assert_eq!(server_file(remote.path()), Some(b"merged by hand".to_vec()));
    }

    #[test]
    fn only_small_files_can_be_edited_and_the_temp_folder_is_cleaned_up() {
        let (Ok(local), Ok(remote)) = (tempfile::tempdir(), tempfile::tempdir()) else {
            return;
        };
        let _ = std::fs::write(remote.path().join("big.bin"), vec![0u8; 1_500_000]);
        let _ = std::fs::write(remote.path().join("index.html"), b"hi");
        let _ = std::fs::create_dir(remote.path().join("css"));
        let Some(srv) = testing::start(remote.path()) else {
            return;
        };
        let mut s = online_at(local.path(), &srv);
        let _ = s.execute("settings.set", &json!({"editMaxMb": 1}));
        assert!(s.execute("file.edit", &json!({"name": "big.bin"})).is_err());
        assert!(s.execute("file.edit", &json!({"name": "css"})).is_err());
        assert!(s.execute("file.edit", &json!({"name": "missing.txt"})).is_err());
        assert!(s.edits.is_empty());
        assert!(
            s.execute("settings.set", &json!({"editor": "code\n--evil"})).is_err(),
            "control characters are refused"
        );

        // Closing the session removes copies without unsaved changes.
        start_edit(&mut s, "index.html");
        let root = s.edit_root.clone().unwrap_or_default();
        assert!(root.exists());
        drop(s);
        assert!(!root.exists());
    }

    /// The owner works with FTP: the same flow, with and without MLST on the server.
    #[test]
    fn editing_over_ftp_uploads_and_detects_conflicts() {
        for mlst in [true, false] {
            let (Ok(local), Ok(remote)) = (tempfile::tempdir(), tempfile::tempdir()) else {
                return;
            };
            let _ = std::fs::write(remote.path().join("index.html"), b"v1");
            let Some(srv) = testing::ftp::start(remote.path(), mlst) else {
                return;
            };
            let mut s = real_local(local.path());
            let _ = s.execute(
                "site.quickConnect",
                &json!({"host": "ftp://127.0.0.1", "port": srv.port, "user": testing::USER, "password": testing::PASSWORD}),
            );
            wait(&mut s);
            assert!(s.is_online(), "mlst={mlst}: {:?}", s.take_events());

            start_edit(&mut s, "index.html");
            let copy = s.edits.first().map(|e| e.local.clone()).unwrap_or_default();
            let _ = std::fs::write(&copy, b"version two");
            settle(&mut s);
            assert_eq!(server_file(remote.path()), Some(b"version two".to_vec()), "mlst={mlst}");

            let _ = std::fs::write(remote.path().join("index.html"), b"theirs, much longer");
            let _ = std::fs::write(&copy, b"mine");
            settle(&mut s);
            assert_eq!(
                server_file(remote.path()),
                Some(b"theirs, much longer".to_vec()),
                "mlst={mlst}: not overwritten"
            );
            assert_eq!(edit_state(&s), Some(EditState::Conflict { deleted: false }), "mlst={mlst}");
        }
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
            s.take_events().iter().any(|e| matches!(e, Event::Error { .. })),
            "and the user is told"
        );
        assert!(s.log.iter().any(|l| l.kind == LogKind::Error && l.source == "127.0.0.1"));
    }

    /// Compare, look at the plan, run it; returns the plan's id.
    fn plan_sync(s: &mut Session, params: Json) -> Option<crate::sync::SyncPlan> {
        let r = s.execute("sync.plan", &params);
        assert_eq!(crate::tests::status(&r), Some("queued"), "{r:?}");
        wait(s);
        let id = r.ok().and_then(|v| v["id"].as_u64())?;
        assert!(
            s.take_events()
                .iter()
                .any(|e| matches!(e, Event::SyncPlanned { id: x } if *x == id)),
            "the UI is told"
        );
        s.sync_plan(id).cloned()
    }

    #[test]
    fn sync_up_with_preview_then_back_down() {
        use crate::sync::{Action, Reason};
        let (Ok(local), Ok(remote)) = (tempfile::tempdir(), tempfile::tempdir()) else {
            return;
        };
        let (l, r) = (local.path().join("site"), remote.path().join("site"));
        for d in [&l, &r] {
            let _ = std::fs::create_dir_all(d.join("css"));
            let _ = std::fs::write(d.join("same.txt"), b"same");
        }
        let _ = std::fs::write(l.join("index.html"), b"<h1>new version</h1>");
        let _ = std::fs::write(r.join("index.html"), b"<h1>old</h1>");
        let _ = std::fs::write(l.join("css/app.css"), b"body{}");
        let _ = std::fs::create_dir_all(l.join("img"));
        let _ = std::fs::write(l.join("img/logo.png"), b"png");
        let _ = std::fs::write(r.join("old.php"), b"<?php");
        let _ = std::fs::create_dir_all(l.join(".git"));
        let _ = std::fs::write(l.join(".git/HEAD"), b"ref");
        let Some(srv) = testing::start(remote.path()) else {
            return;
        };
        let mut s = online_at(local.path(), &srv);
        let _ = s.execute("pane.enter", &json!({"side": "local", "name": "site"}));
        let _ = s.execute("pane.enter", &json!({"side": "remote", "name": "site"}));
        wait(&mut s);

        let Some(plan) = plan_sync(&mut s, json!({"direction": "upload", "mode": "size", "delete": true})) else {
            return;
        };
        let item = |p: &str| plan.body.items.iter().find(|i| i.path == p).map(|i| (i.action, i.reason));
        assert_eq!(item("index.html"), Some((Action::Copy, Reason::Size)));
        assert_eq!(item("css/app.css"), Some((Action::Copy, Reason::Missing)));
        assert_eq!(item("img"), Some((Action::Copy, Reason::Missing)), "whole folder");
        assert_eq!(item("old.php"), Some((Action::Delete, Reason::Extra)));
        assert_eq!(item("same.txt"), None);
        assert!(item(".git").is_none(), "excluded by default");
        assert!(!r.join("css/app.css").exists(), "nothing happens before running");

        // Deleting needs an explicit yes.
        assert!(s.execute("sync.run", &json!({"id": plan.id})).is_err());
        let r2 = s.execute("sync.run", &json!({"id": plan.id, "allowDelete": true}));
        assert!(r2.is_ok(), "{r2:?}");
        wait(&mut s);
        assert_eq!(std::fs::read(r.join("index.html")).ok(), Some(b"<h1>new version</h1>".to_vec()));
        assert_eq!(std::fs::read(r.join("css/app.css")).ok(), Some(b"body{}".to_vec()));
        assert_eq!(std::fs::read(r.join("img/logo.png")).ok(), Some(b"png".to_vec()));
        assert!(!r.join("old.php").exists(), "extra file deleted");
        assert!(!r.join(".git").exists());
        assert!(
            s.execute("sync.run", &json!({"id": plan.id})).is_err(),
            "a plan runs once"
        );

        // Now the server has something new; download it without deleting local extras.
        let _ = std::fs::write(r.join("from-server.txt"), b"hello");
        let Some(back) = plan_sync(&mut s, json!({"direction": "download", "mode": "size"})) else {
            return;
        };
        assert!(back.body.items.iter().all(|i| i.action == Action::Copy));
        assert!(back.body.items.iter().any(|i| i.path == "from-server.txt"));
        let _ = s.execute("sync.run", &json!({"id": back.id}));
        wait(&mut s);
        assert_eq!(std::fs::read(l.join("from-server.txt")).ok(), Some(b"hello".to_vec()));
        assert!(l.join(".git/HEAD").exists(), "local extras stay");
    }

    #[test]
    fn sync_needs_the_plans_server() {
        let (Ok(local), Ok(remote)) = (tempfile::tempdir(), tempfile::tempdir()) else {
            return;
        };
        let _ = std::fs::write(local.path().join("a.txt"), b"a");
        let Some(srv) = testing::start(remote.path()) else {
            return;
        };
        let mut s = online_at(local.path(), &srv);
        let Some(plan) = plan_sync(&mut s, json!({"direction": "upload"})) else {
            return;
        };
        assert!(s.execute("sync.plan", &json!({"direction": "sideways"})).is_err());
        // Another tab without a connection cannot run it.
        let _ = s.execute("tab.new", &json!({}));
        assert!(s.execute("sync.run", &json!({"id": plan.id})).is_err());
        let _ = s.execute("tab.close", &json!({}));
        assert!(s.execute("sync.run", &json!({"id": plan.id})).is_ok());
        wait(&mut s);
        assert!(remote.path().join("a.txt").exists());
    }

    /// FTP `LIST` times have no zone: comparing then looks at sizes only, and says so.
    #[test]
    fn comparing_over_ftp_without_mlsd_uses_sizes_only() {
        for mlst in [true, false] {
            let (Ok(local), Ok(remote)) = (tempfile::tempdir(), tempfile::tempdir()) else {
                return;
            };
            for dir in [local.path(), remote.path()] {
                let _ = std::fs::write(dir.join("same.txt"), b"12345");
            }
            let _ = std::fs::write(local.path().join("size.txt"), b"1");
            let _ = std::fs::write(remote.path().join("size.txt"), b"22");
            let Some(srv) = testing::ftp::start(remote.path(), mlst) else {
                return;
            };
            let mut s = real_local(local.path());
            let _ = s.execute(
                "site.quickConnect",
                &json!({"host": "ftp://127.0.0.1", "port": srv.port, "user": testing::USER, "password": testing::PASSWORD}),
            );
            wait(&mut s);
            assert!(s.is_online());
            let _ = s.execute("compare.toggle", &json!({"on": true}));
            let c = s.comparison();
            assert_eq!(c.as_ref().map(|c| c.sizes_only), Some(!mlst), "mlst={mlst}");
            assert_eq!(
                c.as_ref().and_then(|c| c.get(Side::Local, "same.txt")),
                Some(crate::compare::Cmp::Same),
                "mlst={mlst}"
            );
            assert_eq!(
                c.as_ref().and_then(|c| c.get(Side::Remote, "size.txt")),
                Some(crate::compare::Cmp::Size),
                "mlst={mlst}"
            );
        }
    }

    #[test]
    fn editing_needs_a_real_server() {
        let mut demo = crate::tests::online();
        let _ = demo.execute("pane.focus", &json!({"side": "remote"}));
        assert!(demo.execute("file.edit", &json!({"name": "index.html"})).is_err());
        assert!(real().execute("file.edit", &json!({"name": "x"})).is_err());
    }
}
