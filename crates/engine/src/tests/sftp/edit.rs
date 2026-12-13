//! Editing server files (M8) against the test servers.

use super::*;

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
    assert_eq!(
        server_file(remote.path()),
        Some(theirs.clone()),
        "their change survives"
    );
    assert_eq!(edit_state(&s), Some(EditState::Conflict { deleted: false }));
    assert!(
        s.take_events()
            .iter()
            .any(|e| matches!(e, Event::EditConflict { id: x, .. } if *x == id)),
        "the user is asked"
    );
    assert!(
        !s.transfers.iter().any(|t| t.edit.is_some() && t.state != TState::Done),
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
        assert_eq!(
            edit_state(&s),
            Some(EditState::Conflict { deleted: false }),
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
