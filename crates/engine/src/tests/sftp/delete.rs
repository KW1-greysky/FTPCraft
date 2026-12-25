//! Deleting as a queue job (issue #8) against the test servers, and the walk itself against a
//! file system that misbehaves on purpose.

use std::path::Path;

use ftpcraft_vfs::{Listing, LocalFs, MemNode, MemoryFs, Vfs, VfsError};

use super::*;
use crate::delete::{End, run};

fn dirs() -> Option<(tempfile::TempDir, tempfile::TempDir)> {
    Some((tempfile::tempdir().ok()?, tempfile::tempdir().ok()?))
}

fn delete(s: &mut Session, side: &str, names: &[&str]) -> Option<u64> {
    let r = s.execute("file.delete", &json!({"side": side, "names": names}));
    assert!(r.is_ok(), "{r:?}");
    r.ok().and_then(|v| v["id"].as_u64())
}

fn state(s: &Session, id: Option<u64>) -> Option<TState> {
    s.transfers.iter().find(|t| Some(t.id) == id).map(|t| t.state.clone())
}

fn failure(s: &Session, id: Option<u64>) -> String {
    match state(s, id) {
        Some(TState::Failed(e)) => e,
        other => format!("not failed: {other:?}"),
    }
}

/// `site/a.txt`, `site/sub/b.txt`, `site/sub/deep/c.txt`: 5 entries with the folder itself.
fn tree(root: &Path) {
    let _ = std::fs::create_dir_all(root.join("site/sub/deep"));
    for f in ["site/a.txt", "site/sub/b.txt", "site/sub/deep/c.txt", "keep.txt"] {
        let _ = std::fs::write(root.join(f), b"x");
    }
}

#[cfg(unix)]
fn links(root: &Path) {
    use std::os::unix::fs::symlink;
    let _ = std::fs::create_dir_all(root.join("target"));
    let _ = std::fs::write(root.join("target/precious.txt"), b"x");
    let _ = symlink(root.join("target"), root.join("site/dirlink"));
    let _ = symlink(root.join("target/precious.txt"), root.join("site/filelink"));
    let _ = symlink(root.join("target"), root.join("toplink"));
}

#[cfg(unix)]
#[test]
fn links_are_removed_but_never_followed() {
    // SFTP
    let Some((local, remote)) = dirs() else { return };
    for d in [&local, &remote] {
        tree(d.path());
        links(d.path());
    }
    let Some(srv) = testing::start(remote.path()) else {
        return;
    };
    let mut s = online_at(local.path(), &srv);
    for (side, root) in [("remote", remote.path()), ("local", local.path())] {
        let id = delete(&mut s, side, &["site", "toplink"]);
        wait(&mut s);
        assert_eq!(state(&s, id), Some(TState::Done), "{side}");
        assert!(!root.join("site").exists() && root.join("toplink").symlink_metadata().is_err());
        assert!(root.join("target/precious.txt").exists(), "{side}: the target stays");
        assert!(root.join("keep.txt").exists());
    }
    let first = s.transfers.first().and_then(|t| t.delete.as_ref()).map(|d| d.deleted);
    assert_eq!(first, Some(9), "6 entries, 2 links inside and 1 beside");

    // FTP, with and without MLSD
    for mlsd in [true, false] {
        let Some((local, remote)) = dirs() else { return };
        tree(remote.path());
        links(remote.path());
        let Some(srv) = testing::ftp::start(remote.path(), mlsd) else {
            return;
        };
        let mut s = ftp(local.path(), srv.port);
        let id = delete(&mut s, "remote", &["site", "toplink"]);
        wait(&mut s);
        assert_eq!(state(&s, id), Some(TState::Done), "mlsd {mlsd}");
        assert!(!remote.path().join("site").exists());
        assert!(remote.path().join("target/precious.txt").exists(), "mlsd {mlsd}");
    }
}

fn ftp(local: &Path, port: u16) -> Session {
    let mut s = real_local(local);
    let _ = s.execute(
        "site.quickConnect",
        &json!({"host": "ftp://127.0.0.1", "port": port, "user": testing::USER, "password": testing::PASSWORD}),
    );
    wait(&mut s);
    assert!(s.is_online());
    s
}

#[test]
fn ftp_lists_each_folder_once_not_once_per_file() {
    let Some((local, remote)) = dirs() else { return };
    let _ = std::fs::create_dir_all(remote.path().join("many"));
    for i in 0..60 {
        let _ = std::fs::write(remote.path().join(format!("many/{i}.txt")), b"x");
    }
    let Some(srv) = testing::ftp::start(remote.path(), false) else {
        return;
    };
    let mut s = ftp(local.path(), srv.port);
    let before = srv.lists();
    let id = delete(&mut s, "remote", &["many"]);
    wait(&mut s);
    assert_eq!(state(&s, id), Some(TState::Done));
    assert!(!remote.path().join("many").exists());
    // The parent, the folder, and the reload of the pane.
    assert!(srv.lists() - before <= 4, "{} listings", srv.lists() - before);
}

#[test]
fn an_upload_waits_for_the_deletion_it_overlaps_with() {
    let Some((local, remote)) = dirs() else { return };
    tree(remote.path());
    let _ = std::fs::create_dir_all(local.path().join("site"));
    let _ = std::fs::write(local.path().join("site/a.txt"), b"new");
    let Some(srv) = testing::start(remote.path()) else {
        return;
    };
    let mut s = online_at(local.path(), &srv);
    let del = delete(&mut s, "remote", &["site"]);
    let r = s.execute(
        "transfer.resolve",
        &json!({"side": "local", "names": ["site"], "choice": "overwrite"}),
    );
    assert!(r.is_ok(), "{r:?}");
    if let Some(up) = s.transfers.iter_mut().find(|t| t.delete.is_none()) {
        up.priority = Priority::High;
    }
    s.tick(0.01);
    let up = s.transfers.iter().find(|t| t.delete.is_none()).cloned();
    assert!(up.is_some(), "queued: {:?}", s.take_events());
    if state(&s, del) == Some(TState::Running) {
        assert_eq!(up.map(|t| t.state), Some(TState::Queued), "high priority or not");
    }
    // Nothing else may be put there meanwhile either.
    if state(&s, del) == Some(TState::Running) {
        assert!(
            s.execute("file.mkdir", &json!({"side": "remote", "name": "SITE"}))
                .is_err()
        );
    }
    wait(&mut s);
    assert!(s.transfers.iter().all(|t| t.state == TState::Done), "{:?}", s.transfers);
    assert_eq!(
        std::fs::read(remote.path().join("site/a.txt")).ok(),
        Some(b"new".to_vec())
    );
    assert!(!remote.path().join("site/sub").exists(), "the old folder went first");
}

#[test]
fn what_a_waiting_transfer_uses_is_not_deleted() {
    let Some((local, remote)) = dirs() else { return };
    tree(local.path());
    tree(remote.path());
    let Some(srv) = testing::start(remote.path()) else {
        return;
    };
    let mut s = online_at(local.path(), &srv);
    let _ = s.execute("queue.pauseAll", &json!({}));
    let _ = s.execute("pane.enter", &json!({"side": "remote", "name": "site"}));
    wait(&mut s);
    let r = s.execute("transfer.upload", &json!({"names": ["keep.txt"]}));
    assert!(r.is_ok(), "{r:?}");
    let _ = s.execute("pane.up", &json!({"side": "remote"}));
    wait(&mut s);
    // The target's parent, and the source.
    for (side, name) in [("remote", "site"), ("local", "keep.txt")] {
        let r = s.execute("file.delete", &json!({"side": side, "names": [name]}));
        assert!(r.is_err_and(|e| e.0.contains("keep.txt")), "{side}");
    }
    // Something else goes at once, although the queue is paused.
    let id = delete(&mut s, "remote", &["keep.txt"]);
    wait(&mut s);
    assert_eq!(state(&s, id), Some(TState::Done));
    assert!(!remote.path().join("keep.txt").exists() && remote.path().join("site").exists());
}

#[test]
fn sync_deletes_before_it_copies_a_name_in_other_case() {
    let Some((local, remote)) = dirs() else { return };
    let _ = std::fs::write(local.path().join("README"), b"new content");
    let _ = std::fs::write(remote.path().join("Readme"), b"old");
    let Some(srv) = testing::start(remote.path()) else {
        return;
    };
    let mut s = online_at(local.path(), &srv);
    let r = s.execute(
        "sync.plan",
        &json!({"direction": "upload", "mode": "size", "delete": true}),
    );
    wait(&mut s);
    let id = r.ok().and_then(|v| v["id"].as_u64());
    let r = s.execute("sync.run", &json!({"id": id, "allowDelete": true}));
    assert!(r.is_ok(), "{r:?}");
    wait(&mut s);
    assert!(s.transfers.iter().all(|t| t.state == TState::Done), "{:?}", s.transfers);
    assert_eq!(
        std::fs::read(remote.path().join("README")).ok(),
        Some(b"new content".to_vec())
    );
}

#[test]
fn a_cut_off_deletion_never_starts_again() {
    let Some((local, remote)) = dirs() else { return };
    tree(remote.path());
    let Some(srv) = testing::start(remote.path()) else {
        return;
    };
    let mut s = online_at(local.path(), &srv);
    let id = delete(&mut s, "remote", &["site"]);
    s.drop_connection(); // before the worker heard of it
    assert!(failure(&s, id).contains("at least 0"), "{}", failure(&s, id));

    let r = s.execute("queue.retry", &json!({"id": id}));
    assert!(r.is_err(), "names could stand for something new");
    let _ = s.execute("queue.retryFailed", &json!({}));
    let _ = s.execute(
        "site.quickConnect",
        &quick(srv.port, json!({"password": testing::PASSWORD})),
    );
    wait(&mut s);
    assert!(s.is_online());
    assert!(failure(&s, id).contains("at least 0"));
    assert!(remote.path().join("site/sub/deep/c.txt").exists());
}

#[test]
fn cancelling_keeps_the_row_and_says_how_far_it_got() {
    let Some((local, remote)) = dirs() else { return };
    let _ = std::fs::create_dir_all(remote.path().join("many"));
    for i in 0..400 {
        let _ = std::fs::write(remote.path().join(format!("many/{i}.txt")), b"x");
    }
    let Some(srv) = testing::start(remote.path()) else {
        return;
    };
    let mut s = online_at(local.path(), &srv);
    let id = delete(&mut s, "remote", &["many"]);
    s.tick(0.01);
    assert!(
        s.execute("queue.pause", &json!({"id": id})).is_err(),
        "cannot be paused"
    );
    let _ = s.execute("queue.cancel", &json!({"id": id}));
    wait(&mut s);
    let left = std::fs::read_dir(remote.path().join("many")).map_or(0, |d| d.count());
    let message = failure(&s, id);
    assert!(message.contains("Cancelled"), "{message}");
    assert!(message.contains(&format!(" {} ", 400 - left)), "{message}, {left} left");
    // Now the row can go.
    let _ = s.execute("queue.cancel", &json!({"id": id}));
    assert_eq!(state(&s, id), None);
}

#[test]
fn quick_pause_and_resume_runs_only_once() {
    let Some((local, remote)) = dirs() else { return };
    let data = vec![7u8; 4_000_000];
    let _ = std::fs::write(local.path().join("big.bin"), &data);
    let Some(srv) = testing::start_slow(remote.path(), Duration::from_millis(2)) else {
        return;
    };
    let mut s = online_at(local.path(), &srv);
    let _ = s.execute("transfer.upload", &json!({"names": ["big.bin"]}));
    let id = s.transfers.first().map(|t| t.id);
    s.tick(0.01);
    let first = s.transfers.first().and_then(|t| t.ctl.clone());
    assert!(first.is_some());
    let _ = s.execute("queue.pause", &json!({"id": id}));
    let _ = s.execute("queue.resume", &json!({"id": id}));
    s.start_deletes();
    s.run_transfers(0.0);
    if let (Some(a), Some(b)) = (&first, s.transfers.first().and_then(|t| t.ctl.clone())) {
        let stopped = s.transfers.first().is_some_and(|t| t.state == TState::Queued);
        assert!(
            std::sync::Arc::ptr_eq(a, &b) == stopped,
            "no second worker beside the first"
        );
    }
    wait(&mut s);
    assert_eq!(state(&s, id), Some(TState::Done));
    assert_eq!(std::fs::read(remote.path().join("big.bin")).ok(), Some(data));
}

/// In-memory files with the faults servers have.
struct Faulty {
    fs: MemoryFs,
    /// Names that cannot be removed.
    stuck: &'static str,
    /// Entries per listing before it is cut short.
    page: usize,
    /// Puts a new file into the folder after it was listed.
    late: bool,
    /// Stops answering after so many removals.
    dies_after: usize,
    calls: usize,
}

impl Vfs for Faulty {
    fn label(&self) -> &str {
        "faulty"
    }
    fn home(&self) -> VPath {
        VPath::root()
    }
    fn list(&mut self, dir: &VPath) -> ftpcraft_vfs::Result<Listing> {
        let mut l = self.fs.list(dir)?;
        if l.entries.len() > self.page {
            l.entries.truncate(self.page);
            l.truncated = true;
        }
        if self.late && !dir.is_root() {
            self.late = false;
            self.fs.create_file(dir, "late.txt")?;
        }
        Ok(l)
    }
    fn mkdir(&mut self, dir: &VPath, name: &str) -> ftpcraft_vfs::Result<()> {
        self.fs.mkdir(dir, name)
    }
    fn rename(&mut self, dir: &VPath, from: &str, to: &str) -> ftpcraft_vfs::Result<()> {
        self.fs.rename(dir, from, to)
    }
    fn remove(&mut self, _: &VPath, _: &str) -> ftpcraft_vfs::Result<()> {
        Err(VfsError::Unsupported("never remove unseen files"))
    }
    fn remove_one(&mut self, dir: &VPath, name: &str, is_dir: bool) -> ftpcraft_vfs::Result<()> {
        self.calls += 1;
        if self.calls > self.dies_after {
            return Err(VfsError::Io("gone".into()));
        }
        if name == self.stuck {
            return Err(VfsError::PermissionDenied(name.into()));
        }
        self.fs.remove_one(dir, name, is_dir)
    }
    fn set_mode(&mut self, dir: &VPath, name: &str, mode: u32) -> ftpcraft_vfs::Result<()> {
        self.fs.set_mode(dir, name, mode)
    }
    fn stat(&mut self, path: &VPath) -> ftpcraft_vfs::Result<Entry> {
        self.fs.stat(path)
    }
    fn keepalive(&mut self) -> ftpcraft_vfs::Result<()> {
        if self.calls > self.dies_after {
            return Err(VfsError::Io("gone".into()));
        }
        Ok(())
    }
}

/// `/top` with files `0`…`9` and the folder `sub` with one file.
fn faulty() -> Faulty {
    let mut files: Vec<MemNode> = (0..10).map(|i| MemNode::file(&i.to_string(), 1, None)).collect();
    files.push(MemNode::dir("sub", None, vec![MemNode::file("inner", 1, None)]));
    Faulty {
        fs: MemoryFs::new("t", VPath::root(), vec![MemNode::dir("top", None, files)]),
        stuck: "",
        page: usize::MAX,
        late: false,
        dies_after: usize::MAX,
        calls: 0,
    }
}

fn top() -> crate::delete::Items {
    vec![(VPath::root(), vec!["top".to_string()])]
}

#[test]
fn the_walk_copes_with_servers_that_misbehave() {
    let left = |f: &mut Faulty| -> Vec<String> {
        let dir = VPath::parse("/top").unwrap_or_default();
        f.fs.list(&dir)
            .map(|l| l.entries.into_iter().map(|e| e.name).collect())
            .unwrap_or_default()
    };
    let go = |f: &mut Faulty| run(f, Side::Remote, &top(), &mut |_| true);

    let mut f = faulty();
    let out = go(&mut f);
    assert_eq!((out.deleted, out.failed, out.end), (13, 0, End::Finished));

    // One entry cannot go: it is counted once, and the folders above it are not tried.
    let mut f = faulty();
    f.stuck = "inner";
    let out = go(&mut f);
    assert_eq!((out.deleted, out.failed), (10, 1), "{:?}", out.errors);
    assert_eq!(left(&mut f), ["sub"]);

    // A file that appears meanwhile was never confirmed: it stays, and so does its folder.
    let mut f = faulty();
    f.late = true;
    let out = go(&mut f);
    assert_eq!((out.deleted, out.failed), (12, 1), "{:?}", out.errors);
    assert_eq!(left(&mut f), ["late.txt"]);

    // Listings cut short: again, as long as it gets anywhere.
    let mut f = faulty();
    f.page = 3;
    let out = go(&mut f);
    assert_eq!((out.deleted, out.failed), (13, 0), "{:?}", out.errors);
    let mut f = faulty();
    f.page = 0;
    let out = go(&mut f);
    assert_eq!((out.deleted, out.failed), (0, 1), "ends instead of asking forever");

    // The server is gone: stop at once instead of waiting for every single file.
    let mut f = faulty();
    f.dies_after = 4;
    let out = go(&mut f);
    assert_eq!((out.deleted, out.failed, out.end), (4, 1, End::Lost));

    // Cancelled after three.
    let mut f = faulty();
    let out = run(&mut f, Side::Remote, &top(), &mut |n| n < 3);
    assert_eq!((out.deleted, out.end), (3, End::Cancelled));
}

#[test]
fn a_missing_name_is_an_error_not_a_success() {
    let Ok(dir) = tempfile::tempdir() else { return };
    let Ok(at) = LocalFs::from_os(dir.path()) else { return };
    for side in [Side::Local, Side::Remote] {
        let items = vec![(at.clone(), vec!["gone.txt".to_string()])];
        let out = run(&mut LocalFs::new(), side, &items, &mut |_| true);
        assert_eq!((out.deleted, out.failed), (0, 1), "{side:?}");
    }
}
