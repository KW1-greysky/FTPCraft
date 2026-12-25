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

mod chmod_tree;
mod sftp;
mod tabs;

#[test]
fn filezilla_import_adds_servers_and_never_shows_passwords() {
    let Ok(dir) = tempfile::tempdir() else { return };
    let file = dir.path().join("sitemanager.xml");
    let _ = std::fs::write(&file, crate::filezilla::DEMO_XML);
    let path = file.display().to_string();
    let local = ftpcraft_vfs::MemoryFs::new("t", VPath::root(), vec![]);
    let mut s = Session::with(Box::new(local), VPath::root(), vec![], false);

    let preview = s.execute("site.importPreview", &json!({ "path": path }));
    let text = preview.as_ref().map(|v| v.to_string()).unwrap_or_default();
    assert!(text.contains("Shop & Blog") && !text.contains("secret"), "{text}");
    assert!(s.sites.is_empty(), "the preview changes nothing");

    let r = s.execute("site.import", &json!({ "path": path })).unwrap_or_default();
    assert_eq!(r["imported"], 3, "S3 is skipped: {r}");
    assert!(!r.to_string().contains("secret"));
    let shop = s.sites.iter().find(|x| x.host == "shop.example.com");
    assert_eq!(shop.map(|x| x.group.as_str()), Some("Customers"));
    assert_eq!(
        s.secrets.get("deploy@shop.example.com:22").map(String::as_str),
        Some("secret"),
        "the password is there for this session (keychain is off in tests)"
    );
    assert!(s.log.iter().all(|l| !l.text.contains("secret")));
    let ids: BTreeSet<u32> = s.sites.iter().map(|x| x.id).collect();
    assert_eq!(ids.len(), 3, "every server gets its own id");

    // Again: everything is there already, nothing is added twice.
    let again = s.execute("site.import", &json!({ "path": path })).unwrap_or_default();
    assert_eq!(again["imported"], 0);
    assert_eq!(s.sites.len(), 3);

    // Without passwords, only the chosen entry.
    let mut t = Session::with(
        Box::new(ftpcraft_vfs::MemoryFs::new("t", VPath::root(), vec![])),
        VPath::root(),
        vec![],
        false,
    );
    let r = t
        .execute(
            "site.import",
            &json!({ "path": path, "items": [0], "passwords": false }),
        )
        .unwrap_or_default();
    assert_eq!(r["imported"], 1);
    assert!(t.secrets.is_empty());

    assert!(
        s.execute("site.importPreview", &json!({ "path": "/no/such/file.xml" }))
            .is_err()
    );
}

#[test]
fn new_files_are_empty_selected_and_never_overwrite() {
    let mut s = online();
    for side in ["local", "remote"] {
        let r = s.execute("file.create", &json!({"side": side, "name": "neu.txt", "open": true}));
        assert!(r.is_ok(), "{side}: {r:?}");
        let pane = if side == "local" { &s.tab.local } else { &s.tab.remote };
        let e = pane.listing.iter().find(|e| e.name == "neu.txt");
        assert!(e.is_some_and(|e| e.size == 0 && !e.is_dir()), "{side}");
        assert!(pane.selected.contains("neu.txt"), "{side}: selected");
        let again = s.execute("file.create", &json!({"side": side, "name": "neu.txt"}));
        assert!(again.is_err(), "{side}: must not overwrite");
    }
    // Demo: "open afterwards" does nothing (no editor, no real file), and says nothing either.
    assert!(!s.take_events().iter().any(|e| matches!(e, Event::Error { .. })));
    for bad in ["", "a/b", ".."] {
        assert!(s.execute("file.create", &json!({"side": "local", "name": bad})).is_err(), "{bad:?}");
    }
    assert!(s.execute("file.create", &json!({"side": "local", "name": "x", "open": "yes"})).is_err());
}

#[test]
fn open_and_reveal_need_real_local_files() {
    let mut s = online();
    for id in ["file.open", "file.reveal"] {
        let r = s.execute(id, &json!({"side": "local", "name": "robots.txt"}));
        assert!(r.is_err_and(|e| e.0.contains("demo")), "{id} in demo mode");
        let r = s.execute(id, &json!({"side": "remote", "name": "index.html"}));
        assert!(r.is_err(), "{id} on the server");
    }
}

#[test]
fn folder_pairs_are_checked_limited_and_need_a_saved_server() {
    let mut s = online();
    // The demo tab is connected to a saved server.
    let r = s.execute("pair.saveCurrent", &json!({}));
    assert!(r.is_ok(), "{r:?}");
    assert!(s.execute("pair.saveCurrent", &json!({})).is_err(), "same folders twice");
    for bad in [
        json!({"local": "", "remote": "/x"}),
        json!({"local": "/home", "remote": ""}),
        json!({"local": "/home", "remote": "/x", "exclude": "*.log"}),
        json!({"local": "/home", "remote": "/x", "delete": "yes"}),
    ] {
        assert!(s.execute("pair.save", &json!({"pair": bad})).is_err(), "{bad}");
    }
    // Only one pair opens on connect.
    for (i, remote) in ["/a", "/b"].iter().enumerate() {
        let r = s.execute(
            "pair.save",
            &json!({"pair": {"name": format!("p{i}"), "local": "/home", "remote": remote, "openOnConnect": true}}),
        );
        assert!(r.is_ok(), "{r:?}");
    }
    let list = s.execute("pair.list", &json!({})).ok().unwrap_or_default();
    let starts = list["pairs"]
        .as_array()
        .map(|a| a.iter().filter(|p| p["openOnConnect"] == true).count());
    assert_eq!(starts, Some(1));
    // Limit per server.
    for i in 0..crate::pairs::MAX_PAIRS {
        let _ = s.execute("pair.save", &json!({"pair": {"local": "/home", "remote": format!("/n{i}")}}));
    }
    let n = s.execute("pair.list", &json!({})).ok().and_then(|v| v["pairs"].as_array().map(Vec::len));
    assert_eq!(n, Some(crate::pairs::MAX_PAIRS));
    // Publishing needs a real server; deleting works.
    assert!(s.execute("pair.publish", &json!({"id": 1})).is_err_and(|e| e.0.contains("demo")));
    assert!(s.execute("pair.delete", &json!({"id": 1})).is_ok());
    assert!(s.execute("pair.delete", &json!({"id": 1})).is_err());
    // Without a connection there is no "current server".
    let _ = s.execute("site.disconnect", &json!({}));
    assert!(s.execute("pair.list", &json!({})).is_err());
    assert!(s.execute("pair.list", &json!({"site": 1})).is_ok());
}

#[test]
fn synchronized_browsing_follows_and_stops_with_a_reason() {
    let mut s = online();
    let path = |s: &Session, side: Side| s.pane(side).path.to_string();
    assert!(s.execute("browse.sync", &json!({"on": true})).is_ok());
    let _ = s.take_events();

    // Into a subfolder, back up, history: the other side follows.
    let _ = s.execute("pane.enter", &json!({"side": "local", "name": "assets"}));
    assert_eq!(path(&s, Side::Remote), "/var/www/html/assets");
    let _ = s.execute("pane.up", &json!({"side": "remote"}));
    assert_eq!(path(&s, Side::Local), "/home/user/projekte/kundenportal");
    assert!(s.tab.local.selected.contains("assets"), "the folder we came from is selected");
    let _ = s.execute("pane.back", &json!({"side": "local"}));
    assert_eq!(path(&s, Side::Remote), "/var/www/html/assets");
    let _ = s.execute("pane.up", &json!({"side": "local"}));
    assert!(s.tab.sync_browse.is_some());
    assert!(s.take_events().is_empty());

    // Missing on the other side: this side moves, following stops with an error.
    let _ = s.execute("pane.enter", &json!({"side": "remote", "name": "cgi-bin"}));
    assert_eq!(path(&s, Side::Remote), "/var/www/html/cgi-bin");
    assert_eq!(path(&s, Side::Local), "/home/user/projekte/kundenportal");
    assert!(s.tab.sync_browse.is_none());
    assert!(s.take_events().iter().any(|e| matches!(e, Event::Error { .. })));

    // Leaving the linked folder ends it too (a notice, the other side stays).
    let _ = s.execute("pane.up", &json!({"side": "remote"}));
    let _ = s.execute("browse.sync", &json!({}));
    let _ = s.execute("pane.up", &json!({"side": "local"}));
    assert_eq!(path(&s, Side::Remote), "/var/www/html");
    assert!(s.tab.sync_browse.is_none());
    assert!(s.take_events().iter().any(|e| matches!(e, Event::Notice { .. })));

    // Off again after disconnecting; needs a connection to switch on.
    let _ = s.execute("browse.sync", &json!({"on": true}));
    let _ = s.execute("site.disconnect", &json!({}));
    assert!(s.tab.sync_browse.is_none());
    assert!(s.execute("browse.sync", &json!({"on": true})).is_err());
    assert!(s.execute("browse.sync", &json!({"on": false})).is_ok_and(|v| v["on"] == false));
}

/// Issue #10: with `to`, files land in that folder, and only names existing there clash.
#[test]
fn a_transfer_can_go_into_another_folder() {
    let mut s = online();
    let before = s.tab.local.path.clone();
    let folder = s.tab.local.listing.iter().find(|e| e.is_dir()).map(|e| e.name.clone());
    let Some(to) = folder.and_then(|f| before.join(&f).ok()) else { return };
    let p = json!({"names": ["index.html"], "to": to.to_string()});

    // "index.html" exists in the open folder, but not in the target.
    let r = s.execute("transfer.download", &p).unwrap_or_default();
    assert_eq!((&r["queued"], &r["conflicts"]), (&json!(1), &json!([])));
    for _ in 0..50 {
        s.tick(0.1);
    }
    let there = |s: &mut Session| s.fs_mut(Side::Local).and_then(|f| Ok(f.list(&to)?.entries)).unwrap_or_default();
    assert!(there(&mut s).iter().any(|e| e.name == "index.html"));
    assert_eq!(s.tab.local.path, before, "the pane stays where it is");

    // Now it does exist there.
    let r = s.execute("transfer.download", &p).unwrap_or_default();
    assert_eq!((&r["queued"], &r["conflicts"]), (&json!(0), &json!(["index.html"])));
    assert_eq!(r["existing"][0]["name"], "index.html");
    assert_eq!(r["to"], to.to_string());

    // The answer to a question about another source folder is refused.
    let mut answer = json!({"side": "remote", "names": ["index.html"], "choice": "rename", "to": to.to_string()});
    answer["source"] = json!("/somewhere/else");
    let n = s.transfers.len();
    assert!(s.execute("transfer.resolve", &answer).is_err());
    assert_eq!(s.transfers.len(), n);
    answer["source"] = r["source"].clone();
    assert!(s.execute("transfer.resolve", &answer).is_ok());
    let renamed = to.join("index (1).html").map(|p| p.to_string()).ok();
    assert_eq!(s.transfers.last().map(|t| t.to.clone()), renamed);

    // A wrong `to` never falls back to the open folder.
    for bad in [json!(5), json!("/does/not/exist")] {
        let n = s.transfers.len();
        assert!(s.execute("transfer.download", &json!({"names": ["index.html"], "to": bad})).is_err());
        assert_eq!(s.transfers.len(), n);
    }
}

/// Issue #6: waiting transfers start by priority, in their old order within one; a running
/// transfer is not interrupted.
#[test]
fn waiting_transfers_start_by_priority() {
    let mut s = online();
    s.settings.parallel = 1;
    s.queue_paused = true;
    let to = json!("/var/www");
    for name in ["index.html", "robots.txt", "kontakt.html", "sitemap.xml"] {
        assert!(s.execute("transfer.upload", &json!({"names": [name], "to": to})).is_ok());
    }
    let ids: Vec<u64> = s.transfers.iter().map(|t| t.id).collect();
    let [first, low, normal, high] = ids[..] else {
        assert_eq!(ids.len(), 4);
        return;
    };
    s.queue_paused = false;
    s.tick(0.1);
    for (id, p) in [(low, "low"), (high, "high")] {
        assert!(s.execute("queue.setPriority", &json!({"id": id, "priority": p})).is_ok());
    }
    let mut started = Vec::new();
    for _ in 0..400 {
        s.tick(0.1);
        for t in s.transfers.iter().filter(|t| t.state == TState::Running) {
            if !started.contains(&t.id) {
                started.push(t.id);
            }
        }
    }
    assert_eq!(started, [first, high, normal, low]);
    assert!(s.execute("queue.setPriority", &json!({"id": low, "priority": "urgent"})).is_err());
    assert!(s.execute("queue.setPriority", &json!({"id": 999_999, "priority": "low"})).is_err());
}
