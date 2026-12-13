use ftpcraft_core::{EntryKind, VPath};
use ftpcraft_vfs::{MemNode, MemoryFs, Vfs};

use crate::remote::{CHMOD_MAX_DEPTH, ChmodScope, OpOut, chmod_tree};

fn tree() -> MemoryFs {
    let mut link = MemNode::file("link", 0, None);
    link.entry.kind = EntryKind::Symlink;
    link.entry.mode = Some(0o777);
    let site = MemNode::dir(
        "site",
        None,
        vec![
            MemNode::file("index.html", 1, None),
            MemNode::dir("css", None, vec![MemNode::file("a.css", 1, None)]),
            link,
        ],
    );
    MemoryFs::new("t", VPath::root(), vec![site])
}

fn modes(fs: &mut MemoryFs, dir: &str) -> Vec<(String, Option<u32>)> {
    let Ok(p) = VPath::parse(dir) else { return vec![] };
    let mut v: Vec<_> = fs
        .list(&p)
        .map(|l| l.entries.into_iter().map(|e| (e.name, e.mode)).collect())
        .unwrap_or_default();
    v.sort();
    v
}

#[test]
fn only_files_leaves_folders_alone() {
    let mut fs = tree();
    let r = chmod_tree(&mut fs, &VPath::root(), "site", 0o600, ChmodScope::Files);
    assert!(
        matches!(
            r,
            Ok(OpOut::Changed {
                changed: 2,
                failed: 0,
                skipped: 1,
                ..
            })
        ),
        "{r:?}"
    );
    assert_eq!(modes(&mut fs, "/"), vec![("site".into(), Some(0o755))]);
    assert_eq!(
        modes(&mut fs, "/site"),
        vec![
            ("css".into(), Some(0o755)),
            ("index.html".into(), Some(0o600)),
            ("link".into(), Some(0o777)),
        ]
    );
    assert_eq!(modes(&mut fs, "/site/css"), vec![("a.css".into(), Some(0o600))]);
}

#[test]
fn only_folders_and_all() {
    let mut fs = tree();
    let r = chmod_tree(&mut fs, &VPath::root(), "site", 0o750, ChmodScope::Dirs);
    assert!(matches!(r, Ok(OpOut::Changed { changed: 2, .. })), "{r:?}");
    assert_eq!(modes(&mut fs, "/"), vec![("site".into(), Some(0o750))]);
    assert_eq!(modes(&mut fs, "/site/css"), vec![("a.css".into(), Some(0o644))]);

    let r = chmod_tree(&mut fs, &VPath::root(), "site", 0o700, ChmodScope::All);
    assert!(matches!(r, Ok(OpOut::Changed { changed: 4, .. })), "{r:?}");
    assert_eq!(modes(&mut fs, "/site/css"), vec![("a.css".into(), Some(0o700))]);
}

#[test]
fn stopping_midway_reports_aborted() {
    let files: Vec<MemNode> = (0..50).map(|i| MemNode::file(&format!("f{i}"), 1, None)).collect();
    let mut fs = MemoryFs::new("t", VPath::root(), vec![MemNode::dir("d", None, files)]);
    let r = crate::remote::chmod_tree_with(&mut fs, &VPath::root(), "d", 0o600, ChmodScope::Files, &mut |seen| {
        seen < 10
    });
    assert!(matches!(r, Err(ftpcraft_vfs::VfsError::Aborted)), "{r:?}");
    let Ok(d) = VPath::parse("/d") else { return };
    let changed = fs
        .list(&d)
        .map(|l| l.entries.iter().filter(|e| e.mode == Some(0o600)).count())
        .unwrap_or(0);
    assert_eq!(changed, 10, "what was done before the stop stays done");
}

#[test]
fn deep_trees_stop_at_the_limit() {
    let mut node = MemNode::dir("d", None, vec![]);
    for _ in 0..CHMOD_MAX_DEPTH + 5 {
        node = MemNode::dir("d", None, vec![node]);
    }
    let mut fs = MemoryFs::new("t", VPath::root(), vec![node]);
    let r = chmod_tree(&mut fs, &VPath::root(), "d", 0o700, ChmodScope::All);
    assert!(
        matches!(
            r,
            Ok(OpOut::Changed {
                changed: CHMOD_MAX_DEPTH,
                failed: 1,
                ..
            })
        ),
        "{r:?}"
    );
}
