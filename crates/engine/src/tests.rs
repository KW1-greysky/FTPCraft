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
fn real_session_says_connections_are_not_there_yet() {
    let mut s = Session::with(
        Box::new(ftpcraft_vfs::MemoryFs::new("t", VPath::root(), vec![])),
        VPath::root(),
        vec![],
        false,
    );
    let r = s.execute("site.quickConnect", &json!({"host": "example.com"}));
    assert!(r.is_err());
    assert!(matches!(s.conn, Conn::Off));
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
