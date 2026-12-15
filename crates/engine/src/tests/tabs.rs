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

#[test]
fn tabs_can_be_reordered_without_switching() {
    let mut s = demo::session();
    let a = s.active_tab;
    let id = |r: Result<Json>| r.ok().and_then(|v| v["tab"].as_u64()).unwrap_or(0) as u32;
    let b = id(s.execute("tab.new", &json!({})));
    let c = id(s.execute("tab.new", &json!({})));
    assert_eq!(s.tab_order, vec![a, b, c]);

    // Drag the first tab to the end: the active tab stays active.
    assert!(s.execute("tab.move", &json!({"tab": a, "to": 2})).is_ok());
    assert_eq!(s.tab_order, vec![b, c, a]);
    assert_eq!(s.active_tab, c);
    let shown: Vec<u32> = s.tabs().iter().map(|t| t.id).collect();
    assert_eq!(shown, vec![b, c, a], "the tab bar follows");

    // Keyboard: the active tab one step; at the ends nothing happens.
    let _ = s.execute("tab.moveLeft", &json!({}));
    assert_eq!(s.tab_order, vec![c, b, a]);
    let _ = s.execute("tab.moveLeft", &json!({}));
    assert_eq!(s.tab_order, vec![c, b, a]);
    let _ = s.execute("tab.move", &json!({"by": 99}));
    assert_eq!(s.tab_order, vec![b, a, c]);

    assert!(s.execute("tab.move", &json!({})).is_err(), "needs to or by");
    assert!(s.execute("tab.move", &json!({"tab": 999, "to": 0})).is_err());
    // Ctrl+Tab goes by the new order.
    let _ = s.execute("tab.next", &json!({}));
    assert_eq!(s.active_tab, b);
}
