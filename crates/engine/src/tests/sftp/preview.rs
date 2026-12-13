//! Quick preview (`file.preview`) of local and server files.

use super::*;

use crate::preview::{Body, TEXT_MAX};

fn body(s: &Session) -> Option<Body> {
    s.preview.as_ref().map(|p| p.body.clone())
}

fn text(s: &Session) -> Option<(String, bool)> {
    match body(s) {
        Some(Body::Text { text, truncated }) => Some((text.to_string(), truncated)),
        _ => None,
    }
}

#[test]
fn local_files_folders_and_binary_data() {
    let Ok(local) = tempfile::tempdir() else { return };
    let _ = std::fs::write(local.path().join("readme.txt"), "Grüße\n");
    let _ = std::fs::write(local.path().join("data.bin"), [0u8, 1, 2, 3]);
    let _ = std::fs::create_dir(local.path().join("sub"));
    let mut s = real_local(local.path());

    let r = s.execute("file.preview", &json!({"name": "readme.txt"}));
    assert_eq!(r.ok().map(|v| v["kind"].clone()), Some(json!("text")));
    assert_eq!(text(&s), Some(("Grüße\n".into(), false)));
    let shown = s.execute("preview.show", &json!({})).ok().unwrap_or_default();
    assert_eq!(shown["text"], "Grüße\n");

    let _ = s.execute("file.preview", &json!({"name": "data.bin"}));
    assert!(matches!(body(&s), Some(Body::Binary)));
    let _ = s.execute("file.preview", &json!({"name": "sub"}));
    assert!(matches!(body(&s), Some(Body::Folder)));

    // Without a name: the selected file.
    let _ = s.execute("pane.select", &json!({"names": ["readme.txt"], "anchor": "readme.txt"}));
    let _ = s.execute("file.preview", &json!({}));
    assert_eq!(s.preview.as_ref().map(|p| p.name.as_str()), Some("readme.txt"));

    assert!(s.execute("file.preview", &json!({"name": "missing"})).is_err());
    let _ = s.execute("preview.close", &json!({}));
    assert!(s.preview.is_none());
}

#[test]
fn server_text_is_read_in_the_background_and_cut_after_the_limit() {
    let (Ok(local), Ok(remote)) = (tempfile::tempdir(), tempfile::tempdir()) else {
        return;
    };
    let big = "x".repeat(TEXT_MAX as usize + 10_000);
    let _ = std::fs::write(remote.path().join("big.log"), &big);
    let _ = std::fs::write(remote.path().join("style.css"), "body { color: red; }");
    let Some(srv) = testing::start(remote.path()) else {
        return;
    };
    let mut s = online_at(local.path(), &srv);
    assert!(s.is_online());

    let r = s.execute("file.preview", &json!({"side": "remote", "name": "style.css"}));
    assert_eq!(r.ok().map(|v| v["kind"].clone()), Some(json!("loading")));
    wait(&mut s);
    assert_eq!(text(&s), Some(("body { color: red; }".into(), false)));

    let _ = s.execute("file.preview", &json!({"side": "remote", "name": "big.log"}));
    wait(&mut s);
    let (t, truncated) = text(&s).unwrap_or_default();
    assert!(truncated);
    assert_eq!(t.len(), TEXT_MAX as usize);
}

#[test]
fn an_answer_for_an_older_preview_is_dropped() {
    let (Ok(local), Ok(remote)) = (tempfile::tempdir(), tempfile::tempdir()) else {
        return;
    };
    let _ = std::fs::write(remote.path().join("a.txt"), "first");
    let _ = std::fs::write(local.path().join("b.txt"), "second");
    let Some(srv) = testing::start(remote.path()) else {
        return;
    };
    let mut s = online_at(local.path(), &srv);
    // The server file is still on its way when the local one is shown.
    let _ = s.execute("file.preview", &json!({"side": "remote", "name": "a.txt"}));
    let _ = s.execute("file.preview", &json!({"side": "local", "name": "b.txt"}));
    wait(&mut s);
    assert_eq!(text(&s), Some(("second".into(), false)));
}

#[test]
fn ftp_preview_of_a_long_file_keeps_the_connection_usable() {
    let (Ok(local), Ok(remote)) = (tempfile::tempdir(), tempfile::tempdir()) else {
        return;
    };
    let _ = std::fs::write(remote.path().join("big.log"), "y".repeat(TEXT_MAX as usize * 3));
    let _ = std::fs::write(remote.path().join("small.txt"), "small");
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

    let _ = s.execute("file.preview", &json!({"side": "remote", "name": "big.log"}));
    wait(&mut s);
    assert_eq!(text(&s).map(|(t, cut)| (t.len(), cut)), Some((TEXT_MAX as usize, true)));

    // The browsing connection still works after the cut-off read.
    let _ = s.execute("file.preview", &json!({"side": "remote", "name": "small.txt"}));
    wait(&mut s);
    assert_eq!(text(&s), Some(("small".into(), false)), "{:?}", body(&s));
    let _ = s.execute("pane.refresh", &json!({"side": "remote"}));
    wait(&mut s);
    assert!(s.is_online());
    assert!(s.tab.remote.listing.iter().any(|e| e.name == "small.txt"));
}

#[test]
fn images_arrive_as_bytes_and_huge_ones_are_not_downloaded() {
    let (Ok(local), Ok(remote)) = (tempfile::tempdir(), tempfile::tempdir()) else {
        return;
    };
    let _ = std::fs::write(remote.path().join("logo.png"), b"\x89PNG not really");
    if let Ok(f) = std::fs::File::create(remote.path().join("huge.jpg")) {
        let _ = f.set_len(crate::preview::IMAGE_MAX + 1);
    }
    let Some(srv) = testing::start(remote.path()) else {
        return;
    };
    let mut s = online_at(local.path(), &srv);

    let _ = s.execute("file.preview", &json!({"side": "remote", "name": "logo.png"}));
    wait(&mut s);
    assert!(matches!(body(&s), Some(Body::Image(d)) if d.0.as_slice() == b"\x89PNG not really"));

    let _ = s.execute("file.preview", &json!({"side": "remote", "name": "huge.jpg"}));
    assert!(matches!(body(&s), Some(Body::TooLarge)));
    assert!(s.tab.pending.is_empty(), "nothing was requested");
}
