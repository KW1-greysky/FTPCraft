//! Synchronized browsing (#4) with a real server: the server side answers later.

use super::*;

#[test]
fn synchronized_browsing_follows_both_ways_and_stops_on_a_missing_folder() {
    let (Ok(local), Ok(remote)) = (tempfile::tempdir(), tempfile::tempdir()) else {
        return;
    };
    for d in ["site/a", "site/b"] {
        let _ = std::fs::create_dir_all(local.path().join(d));
    }
    let _ = std::fs::create_dir_all(remote.path().join("www/a"));
    let Some(srv) = testing::start(remote.path()) else { return };
    let mut s = online_at(&local.path().join("site"), &srv);
    assert!(s.is_online(), "events: {:?}", s.take_events());
    let _ = s.execute("pane.open", &json!({"side": "remote", "path": "/www"}));
    wait(&mut s);
    let site = s.tab.local.path.clone();
    let path = |s: &Session, side: Side| s.pane(side).path.to_string();

    assert!(s.execute("browse.sync", &json!({"on": true})).is_ok());
    let _ = s.take_events();

    // Local first: the server follows once its listing arrives.
    let _ = s.execute("pane.enter", &json!({"side": "local", "name": "a"}));
    wait(&mut s);
    assert_eq!(path(&s, Side::Remote), "/www/a");

    // Server first: the local side follows when the server's listing arrives.
    let _ = s.execute("pane.up", &json!({"side": "remote"}));
    assert_eq!(s.tab.local.path, site.join("a").unwrap_or_default(), "not before the answer");
    wait(&mut s);
    assert_eq!(s.tab.local.path, site);

    // Quick clicks: late server answers do not pull the local side back.
    let _ = s.execute("pane.enter", &json!({"side": "local", "name": "a"}));
    let _ = s.execute("pane.up", &json!({"side": "local"}));
    wait(&mut s);
    assert_eq!((s.tab.local.path.clone(), path(&s, Side::Remote)), (site.clone(), "/www".into()));
    assert!(s.tab.sync_browse.is_some());
    assert!(s.take_events().is_empty());

    // Missing on the server: following stops with an error, the server stays where it was.
    let _ = s.execute("pane.enter", &json!({"side": "local", "name": "b"}));
    wait(&mut s);
    assert_eq!(s.tab.local.path, site.join("b").unwrap_or_default());
    assert_eq!(path(&s, Side::Remote), "/www");
    assert!(!s.tab.remote.loading);
    assert!(s.tab.sync_browse.is_none());
    assert!(s.take_events().iter().any(|e| matches!(e, Event::Error { .. })));
}
