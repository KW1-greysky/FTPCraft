//! Automatic reconnect after the server dropped the connection.

use super::*;
use crate::reconnect::RECONNECT_DELAYS;

/// Online with a short keepalive (so a dead server is noticed quickly), local folder `local`.
fn live(local: &std::path::Path, srv: &testing::TestServer) -> Session {
    let mut s = real_local(local);
    s.keepalive = Duration::from_millis(200);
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

/// Tick (advancing `dt` seconds of session time each round) until `done` or 60 s passed.
/// Generous: on Windows a connection attempt to a closed port takes about 2 s.
fn tick_until(s: &mut Session, dt: f64, done: impl Fn(&Session) -> bool) -> bool {
    let end = std::time::Instant::now() + Duration::from_secs(60);
    while std::time::Instant::now() < end {
        s.tick(dt);
        if done(s) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    false
}

fn tab_state(s: &Session) -> &'static str {
    s.tab.state()
}

fn open_remote(s: &mut Session, path: &str) {
    let _ = s.execute("pane.open", &json!({"side": "remote", "path": path}));
    wait(s);
}

#[test]
fn lost_connection_comes_back_in_the_same_folder_and_the_upload_continues() {
    let (Ok(local), Ok(remote)) = (tempfile::tempdir(), tempfile::tempdir()) else {
        return;
    };
    let _ = std::fs::create_dir_all(remote.path().join("site/www"));
    let data: Vec<u8> = (0..6_000_000u32).map(|i| (i % 251) as u8).collect();
    let _ = std::fs::write(local.path().join("big.bin"), &data);
    // Slow writes, so the connection drops in the middle of the upload.
    let Some(srv) = testing::start_slow(remote.path(), Duration::from_millis(2)) else {
        return;
    };
    let port = srv.port;
    let mut s = live(local.path(), &srv);
    assert!(s.is_online());
    open_remote(&mut s, "/site/www");
    assert_eq!(s.tab.remote.path.to_string(), "/site/www");

    let _ = s.execute("transfer.upload", &json!({"names": ["big.bin"]}));
    assert!(tick_until(&mut s, 0.01, |s| s
        .transfers
        .first()
        .is_some_and(|t| t.done > 0.0)));

    drop(srv); // the server closes every connection
    let partial = std::fs::metadata(remote.path().join("site/www/big.bin"))
        .map(|m| m.len())
        .unwrap_or(0);
    assert!(partial < data.len() as u64, "the upload is cut off in the middle");
    assert!(s.transfers.first().is_some_and(|t| t.state != TState::Done));
    assert!(
        tick_until(&mut s, 0.05, |s| tab_state(s) == "reconnecting"),
        "the tab plans a reconnect"
    );
    let events = s.take_events();
    assert!(
        events.iter().any(|e| matches!(e, Event::Notice { .. })),
        "the user is told"
    );
    assert!(
        !events.iter().any(|e| matches!(e, Event::Error { .. })),
        "no error while it is still trying"
    );
    assert_eq!(s.tabs().first().map(|t| t.title.as_str()), Some("127.0.0.1"));

    // The server is back (same port, same host key).
    let Some(_srv) = testing::start_on(remote.path(), port) else {
        return;
    };
    assert!(
        tick_until(&mut s, 0.5, |s| s.is_online() && !s.tab.remote.loading),
        "connected again"
    );
    assert_eq!(s.tab.remote.path.to_string(), "/site/www", "in the same folder");
    assert!(s.log.iter().any(|l| l.text == tr("Reconnected")));

    assert!(
        tick_until(&mut s, 0.05, |s| s
            .transfers
            .first()
            .is_some_and(|t| t.state == TState::Done)),
        "the interrupted upload finished: {:?}",
        s.transfers.first().map(|t| t.state.clone())
    );
    assert_eq!(std::fs::read(remote.path().join("site/www/big.bin")).ok(), Some(data));
}

#[test]
fn reconnecting_gives_up_after_the_last_attempt() {
    let (Ok(local), Ok(remote)) = (tempfile::tempdir(), tempfile::tempdir()) else {
        return;
    };
    let Some(srv) = testing::start(remote.path()) else {
        return;
    };
    let mut s = live(local.path(), &srv);
    assert!(s.is_online());
    drop(srv);
    assert!(tick_until(&mut s, 0.05, |s| tab_state(s) == "reconnecting"));
    let _ = s.take_events();

    // Big steps in session time: every planned attempt comes due and fails at once.
    assert!(tick_until(&mut s, 30.0, |s| tab_state(s) == "off"), "stops trying");
    let attempts = s.log.iter().filter(|l| l.text.starts_with("Reconnect attempt")).count();
    assert_eq!(attempts, RECONNECT_DELAYS.len());
    assert!(
        s.take_events().iter().any(|e| matches!(e, Event::Error { .. })),
        "and says so once it gave up"
    );
    assert!(
        s.tab.reconnect.as_ref().is_some_and(|r| r.at.is_none()),
        "server and folder stay known for Ctrl+R"
    );
}

#[test]
fn without_automatic_reconnect_ctrl_r_returns_to_the_folder() {
    let (Ok(local), Ok(remote)) = (tempfile::tempdir(), tempfile::tempdir()) else {
        return;
    };
    let _ = std::fs::create_dir_all(remote.path().join("docs"));
    let Some(srv) = testing::start(remote.path()) else {
        return;
    };
    let port = srv.port;
    let mut s = live(local.path(), &srv);
    let _ = s.execute("settings.set", &json!({"autoReconnect": false}));
    open_remote(&mut s, "/docs");
    drop(srv);
    assert!(tick_until(&mut s, 0.05, |s| !s.is_online()));
    assert_eq!(tab_state(&s), "off", "no automatic attempt");
    assert!(s.take_events().iter().any(|e| matches!(e, Event::Error { .. })));

    let Some(_srv) = testing::start_on(remote.path(), port) else {
        return;
    };
    for _ in 0..20 {
        s.tick(5.0);
    }
    assert!(!s.is_online(), "still waits for the user");

    let _ = s.execute("site.reconnect", &json!({}));
    wait(&mut s);
    assert!(s.is_online());
    assert_eq!(s.tab.remote.path.to_string(), "/docs");
}

#[test]
fn disconnecting_by_hand_cancels_the_planned_reconnect() {
    let (Ok(local), Ok(remote)) = (tempfile::tempdir(), tempfile::tempdir()) else {
        return;
    };
    let Some(srv) = testing::start(remote.path()) else {
        return;
    };
    let mut s = live(local.path(), &srv);
    drop(srv);
    assert!(tick_until(&mut s, 0.05, |s| tab_state(s) == "reconnecting"));
    let _ = s.execute("site.disconnect", &json!({}));
    assert_eq!(tab_state(&s), "off");
    assert!(s.tab.reconnect.is_none());
}
