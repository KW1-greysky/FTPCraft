//! Folder pairs (#3): saving, publishing (local → server with preview), start folders.

use super::*;

/// A saved server for the SFTP test server, connected with its password.
fn saved_and_connected(local: &std::path::Path, srv: &testing::TestServer) -> (Session, u32) {
    let mut s = real_local(local);
    let _ = s
        .known_hosts
        .trust("127.0.0.1", srv.port, &srv.key_type, &srv.fingerprint);
    let mut x = ftpcraft_core::Site::new(0);
    x.name = "Test".into();
    x.host = "127.0.0.1".into();
    x.port = srv.port;
    x.user = testing::USER.into();
    let r = s.execute("site.save", &json!({ "site": x, "password": testing::PASSWORD }));
    let id = r.ok().and_then(|v| v["id"].as_u64()).unwrap_or(0) as u32;
    let _ = s.execute("site.connect", &json!({ "id": id }));
    wait(&mut s);
    (s, id)
}

fn local_vpath(p: &std::path::Path) -> String {
    ftpcraft_vfs::LocalFs::from_os(p).unwrap_or_default().to_string()
}

/// Publish pair `id`, wait for the plan; returns it.
fn publish(s: &mut Session, id: u32) -> Option<crate::sync::SyncPlan> {
    let r = s.execute("pair.publish", &json!({ "id": id }));
    assert_eq!(crate::tests::status(&r), Some("queued"), "{r:?}");
    wait(s);
    let plan_id = r.ok().and_then(|v| v["id"].as_u64())?;
    assert!(
        s.take_events()
            .iter()
            .any(|e| matches!(e, Event::SyncPlanned { id: x } if *x == plan_id)),
        "the UI shows the preview"
    );
    s.sync_plan(plan_id).cloned()
}

#[test]
fn publish_shows_a_plan_and_uploads_only_after_running_it() {
    use crate::sync::Action;
    let (Ok(local), Ok(remote)) = (tempfile::tempdir(), tempfile::tempdir()) else {
        return;
    };
    let dist = local.path().join("dist");
    let _ = std::fs::create_dir_all(dist.join("css"));
    let _ = std::fs::write(dist.join("index.html"), b"<h1>new</h1>");
    let _ = std::fs::write(dist.join("css/app.css"), b"body{}");
    let _ = std::fs::write(dist.join("debug.log"), b"noise");
    let _ = std::fs::create_dir_all(remote.path().join("www"));
    let _ = std::fs::write(remote.path().join("www/old.php"), b"<?php");
    let Some(srv) = testing::start(remote.path()) else { return };
    let (mut s, site) = saved_and_connected(local.path(), &srv);
    assert!(s.is_online(), "events: {:?}", s.take_events());

    let r = s.execute(
        "pair.save",
        &json!({ "pair": { "local": local_vpath(&dist), "remote": "/www", "exclude": ["*.log"] } }),
    );
    let id = r.as_ref().ok().and_then(|v| v["id"].as_u64()).unwrap_or(0) as u32;
    assert!(id > 0, "{r:?}");
    let listed = s.execute("pair.list", &json!({}));
    let pairs = listed.ok().map(|v| v["pairs"].clone()).unwrap_or_default();
    assert_eq!(pairs[0]["name"], "dist", "named after the local folder");
    assert_eq!(pairs[0]["remote"], "/www");

    // Publishing only compares: nothing on the server yet.
    let Some(plan) = publish(&mut s, id) else { return };
    assert_eq!(plan.pair.as_ref().map(|p| (p.site, p.id)), Some((site, id)));
    let paths: Vec<&str> = plan.body.items.iter().map(|i| i.path.as_str()).collect();
    assert!(paths.contains(&"index.html") && paths.contains(&"css"), "{paths:?}");
    assert!(!paths.contains(&"debug.log"), "excluded by the pair");
    assert!(!plan.body.items.iter().any(|i| i.action == Action::Delete), "delete is off");
    assert!(!remote.path().join("www/index.html").exists());

    let _ = s.execute("sync.run", &json!({ "id": plan.id }));
    wait(&mut s);
    assert_eq!(std::fs::read(remote.path().join("www/index.html")).ok(), Some(b"<h1>new</h1>".to_vec()));
    assert!(remote.path().join("www/css/app.css").exists());
    assert!(remote.path().join("www/old.php").exists(), "nothing deleted");
    let pair = s.site(site).and_then(|x| x.pairs.first().cloned());
    assert!(pair.as_ref().is_some_and(|p| p.last_published.is_some() && p.last_count == 2), "{pair:?}");

    // With "delete" on: planned, but only runs with the second confirmation.
    let mut changed = crate::pairs::pair_json(&pair.unwrap_or_else(|| ftpcraft_core::FolderPair::new(0)));
    changed["delete"] = json!(true);
    assert!(s.execute("pair.save", &json!({ "pair": changed })).is_ok());
    let Some(plan) = publish(&mut s, id) else { return };
    let del = plan.body.items.iter().position(|i| i.path == "old.php" && i.action == Action::Delete);
    assert!(del.is_some(), "{:?}", plan.body.items);
    let idx = del.unwrap_or(0);
    assert!(s.execute("sync.run", &json!({ "id": plan.id, "items": [idx] })).is_err());
    assert!(remote.path().join("www/old.php").exists());
    assert!(s.execute("sync.run", &json!({ "id": plan.id, "items": [idx], "allowDelete": true })).is_ok());
    wait(&mut s);
    assert!(!remote.path().join("www/old.php").exists());
}

#[test]
fn a_missing_local_folder_is_never_published() {
    let (Ok(local), Ok(remote)) = (tempfile::tempdir(), tempfile::tempdir()) else {
        return;
    };
    let gone = local.path().join("gone");
    let _ = std::fs::create_dir_all(&gone);
    let _ = std::fs::write(remote.path().join("keep.html"), b"x");
    let Some(srv) = testing::start(remote.path()) else { return };
    let (mut s, _) = saved_and_connected(local.path(), &srv);
    let r = s.execute(
        "pair.save",
        &json!({ "pair": { "local": local_vpath(&gone), "remote": "/", "delete": true } }),
    );
    let id = r.ok().and_then(|v| v["id"].as_u64()).unwrap_or(0);
    let _ = std::fs::remove_dir(&gone);
    let r = s.execute("pair.publish", &json!({ "id": id }));
    assert!(r.is_err_and(|e| e.0.contains("gone")), "clear message");
    assert!(remote.path().join("keep.html").exists());
}

#[test]
fn the_start_pair_opens_both_folders_on_connect_and_survives_server_edits() {
    let (Ok(local), Ok(remote)) = (tempfile::tempdir(), tempfile::tempdir()) else {
        return;
    };
    let dist = local.path().join("dist");
    let _ = std::fs::create_dir_all(&dist);
    let _ = std::fs::create_dir_all(remote.path().join("www/html"));
    let Some(srv) = testing::start(remote.path()) else { return };
    let (mut s, site) = saved_and_connected(local.path(), &srv);
    let r = s.execute(
        "pair.save",
        &json!({ "pair": { "name": "Live", "local": local_vpath(&dist), "remote": "/www/html", "openOnConnect": true } }),
    );
    assert!(r.is_ok(), "{r:?}");

    // Editing the server (dialog, CLI) keeps its pairs.
    let Some(mut x) = s.site(site).cloned() else { return };
    x.name = "Renamed".into();
    x.pairs.clear();
    let _ = s.execute("site.save", &json!({ "site": x }));
    assert_eq!(s.site(site).map(|x| x.pairs.len()), Some(1));

    let _ = s.execute("site.disconnect", &json!({}));
    let _ = s.execute("site.connect", &json!({ "id": site }));
    wait(&mut s);
    assert!(s.is_online(), "events: {:?}", s.take_events());
    assert_eq!(s.tab.remote.path.to_string(), "/www/html");
    assert_eq!(s.tab.local.path.to_string(), local_vpath(&dist));

    // pair.open (bookmark) after wandering off.
    let _ = s.execute("pane.up", &json!({ "side": "local" }));
    let _ = s.execute("pane.up", &json!({ "side": "remote" }));
    wait(&mut s);
    let _ = s.execute("pair.open", &json!({ "id": 1 }));
    wait(&mut s);
    assert_eq!(s.tab.remote.path.to_string(), "/www/html");
    assert_eq!(s.tab.local.path.to_string(), local_vpath(&dist));
}
