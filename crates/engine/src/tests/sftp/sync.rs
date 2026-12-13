//! Folder sync and compare (M9) against the test servers.

use super::*;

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
    let item = |p: &str| {
        plan.body
            .items
            .iter()
            .find(|i| i.path == p)
            .map(|i| (i.action, i.reason))
    };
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
    assert_eq!(
        std::fs::read(r.join("index.html")).ok(),
        Some(b"<h1>new version</h1>".to_vec())
    );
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
