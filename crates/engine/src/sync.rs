//! Synchronising a local folder with a server folder (milestone M9, part 2).
//!
//! Always one way: the source side wins. `sync.plan` walks both trees in the transfer pool (a
//! job in the queue, its own connection) and produces a [`SyncPlan`]; nothing changes until
//! `sync.run` queues the chosen items as ordinary transfers (and deletions). A plan that was
//! cut short at the limits never deletes anything: what it did not see is not "extra".

use std::collections::HashMap;

use ftpcraft_core::{Entry, EntryKind, VPath, validate_local_name};
use ftpcraft_i18n::{tr, trf};
use ftpcraft_vfs::{Vfs, VfsError};
use serde::Serialize;
use serde_json::{Value as Json, json};

use crate::cmd::req_u64;
use crate::compare::TIME_TOLERANCE_SECS;
use crate::{Direction, EngineError, Event, LogKind, Result, Session, Side, TState, Transfer, err};

/// Deepest folder level walked.
pub const MAX_DEPTH: usize = 64;
/// Most entries (both sides together) looked at.
pub const MAX_ENTRIES: usize = 100_000;
/// Most plans kept (older ones are dropped).
const MAX_PLANS: usize = 5;
/// Exclusion patterns: at most this many, each at most this long.
pub const MAX_EXCLUDES: usize = 100;
pub const MAX_EXCLUDE_LEN: usize = 200;

pub fn default_excludes() -> Vec<String> {
    [".git", "node_modules", ".DS_Store", "Thumbs.db"]
        .into_iter()
        .map(String::from)
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncOptions {
    /// `Upload`: local → server. `Download`: server → local.
    pub direction: Direction,
    /// Compare sizes only (times are ignored).
    pub sizes_only: bool,
    /// Plan deleting what the target has and the source has not.
    pub delete: bool,
    /// Names (with `*` and `?`) skipped on every level.
    pub exclude: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    /// Copy from source to target (a folder with everything inside).
    Copy,
    /// Delete on the target.
    Delete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Reason {
    /// Not on the target.
    Missing,
    /// The source is newer.
    Newer,
    /// The target is newer: copying would replace a newer file (not chosen by default).
    TargetNewer,
    /// Different size (same time, or times not compared).
    Size,
    /// On the target only.
    Extra,
}

impl Reason {
    pub fn label(self) -> &'static str {
        match self {
            Self::Missing => tr("missing on the target"),
            Self::Newer => tr("newer"),
            Self::TargetNewer => tr("target is newer"),
            Self::Size => tr("different size"),
            Self::Extra => tr("not in the source"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncItem {
    /// Path below both roots, with `/`.
    pub path: String,
    pub is_dir: bool,
    pub action: Action,
    pub reason: Reason,
    /// Bytes to copy (files only).
    pub size: u64,
    /// Chosen by default.
    pub selected: bool,
}

/// What the walk found (made in the worker thread).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlanBody {
    pub items: Vec<SyncItem>,
    /// Same name, but a folder on one side and a file on the other: left alone.
    pub kind_conflicts: Vec<String>,
    /// Server names that cannot exist on this computer: left alone.
    pub bad_names: Vec<String>,
    /// Stopped at a limit: some entries were not looked at; deleting is not offered.
    pub incomplete: bool,
    /// Times were not compared (asked for, or the server gives times without a zone).
    pub sizes_only: bool,
    /// Entries looked at.
    pub seen: usize,
}

#[derive(Clone, Debug)]
pub struct SyncPlan {
    pub id: u64,
    pub direction: Direction,
    pub local_root: VPath,
    pub remote_root: VPath,
    pub server: String,
    pub body: PlanBody,
    pub(crate) pool_key: Option<String>,
    /// Already run (a plan runs once).
    pub done: bool,
    /// The folder pair this plan publishes, if any.
    pub pair: Option<PairRef>,
}

/// Which folder pair a sync plan belongs to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PairRef {
    pub site: u32,
    pub id: u32,
    pub name: String,
}

impl SyncPlan {
    pub fn to_json(&self) -> Json {
        json!({
            "id": self.id,
            "direction": self.direction,
            "local": self.local_root.to_string(),
            "remote": self.remote_root.to_string(),
            "server": self.server,
            "items": self.body.items,
            "kindConflicts": self.body.kind_conflicts,
            "badNames": self.body.bad_names,
            "incomplete": self.body.incomplete,
            "sizesOnly": self.body.sizes_only,
            "pair": self.pair,
            "seen": self.body.seen,
            "done": self.done,
        })
    }
}

/// Marks the queue row of a running comparison.
#[derive(Clone, Debug)]
pub struct SyncJob {
    pub options: SyncOptions,
    pub local_root: VPath,
    pub remote_root: VPath,
    pub pair: Option<PairRef>,
}

/// `*` (any run) and `?` (one character), matched against a whole name.
pub fn glob(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let n: Vec<char> = name.chars().collect();
    // Iterative matcher with backtracking to the last `*` (linear in practice, no recursion).
    let (mut i, mut j) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while j < n.len() {
        match p.get(i) {
            Some('*') => {
                star = Some((i, j));
                i += 1;
            }
            Some(c) if *c == '?' || Some(c) == n.get(j) => {
                i += 1;
                j += 1;
            }
            _ => match star {
                Some((si, sj)) => {
                    i = si + 1;
                    j = sj + 1;
                    star = Some((si, sj + 1));
                }
                None => return false,
            },
        }
    }
    p.get(i..).is_some_and(|rest| rest.iter().all(|c| *c == '*'))
}

fn excluded(name: &str, exclude: &[String]) -> bool {
    exclude.iter().any(|p| glob(p, name))
}

/// Should `src` replace `dst`? `None` = they are the same.
fn file_reason(src: &Entry, dst: &Entry, times: bool) -> Option<Reason> {
    if times && let (Some(a), Some(b)) = (src.modified, dst.modified) {
        let diff = a.as_second() - b.as_second();
        if diff > TIME_TOLERANCE_SECS {
            return Some(Reason::Newer);
        }
        if diff < -TIME_TOLERANCE_SECS {
            return Some(Reason::TargetNewer);
        }
    }
    (src.size != dst.size).then_some(Reason::Size)
}

/// Walk both trees from their roots and plan what makes the target like the source.
/// `progress(entries seen)` returns false to stop (→ [`VfsError::Aborted`]).
pub fn build_plan(
    local: &mut dyn Vfs,
    remote: &mut dyn Vfs,
    local_root: &VPath,
    remote_root: &VPath,
    opt: &SyncOptions,
    progress: &mut dyn FnMut(usize) -> bool,
) -> std::result::Result<PlanBody, VfsError> {
    let mut body = PlanBody {
        sizes_only: opt.sizes_only,
        ..PlanBody::default()
    };
    // (path below the roots, depth)
    let mut stack: Vec<(Vec<String>, usize)> = vec![(Vec::new(), 0)];
    while let Some((rel, depth)) = stack.pop() {
        if !progress(body.seen) {
            return Err(VfsError::Aborted);
        }
        let join = |root: &VPath| -> std::result::Result<VPath, VfsError> {
            rel.iter()
                .try_fold(root.clone(), |p, n| p.join(n).map_err(VfsError::from))
        };
        let l = local.list(&join(local_root)?)?;
        let r = remote.list(&join(remote_root)?)?;
        if l.truncated || r.truncated {
            body.incomplete = true;
        }
        // FTP `LIST` times have no zone: they cannot be compared with the local clock.
        if r.zoneless_times {
            body.sizes_only = true;
        }
        let (src, dst) = match opt.direction {
            Direction::Upload => (l.entries, r.entries),
            Direction::Download => (r.entries, l.entries),
        };
        body.seen += src.len() + dst.len();
        let keep = |e: &Entry| e.kind != EntryKind::Symlink && !excluded(&e.name, &opt.exclude);
        let dst_by_name: HashMap<&str, &Entry> = dst.iter().filter(|e| keep(e)).map(|e| (e.name.as_str(), e)).collect();
        let path_of = |name: &str| {
            let mut v = rel.clone();
            v.push(name.to_string());
            v.join("/")
        };
        for s in src.iter().filter(|e| keep(e)) {
            // Server names become local names when downloading: never path syntax here.
            if opt.direction == Direction::Download && validate_local_name(&s.name).is_err() {
                body.bad_names.push(path_of(&s.name));
                continue;
            }
            match dst_by_name.get(s.name.as_str()) {
                None => body.items.push(SyncItem {
                    path: path_of(&s.name),
                    is_dir: s.is_dir(),
                    action: Action::Copy,
                    reason: Reason::Missing,
                    size: if s.is_dir() { 0 } else { s.size },
                    selected: true,
                }),
                Some(d) if s.is_dir() != d.is_dir() => body.kind_conflicts.push(path_of(&s.name)),
                Some(_) if s.is_dir() => {
                    if depth + 1 >= MAX_DEPTH {
                        body.incomplete = true;
                    } else {
                        let mut next = rel.clone();
                        next.push(s.name.clone());
                        stack.push((next, depth + 1));
                    }
                }
                Some(d) => {
                    if let Some(reason) = file_reason(s, d, !body.sizes_only) {
                        body.items.push(SyncItem {
                            path: path_of(&s.name),
                            is_dir: false,
                            action: Action::Copy,
                            reason,
                            size: s.size,
                            // Never replace a newer file without the user ticking it.
                            selected: reason != Reason::TargetNewer,
                        });
                    }
                }
            }
        }
        if opt.delete {
            let src_names: std::collections::HashSet<&str> = src.iter().map(|e| e.name.as_str()).collect();
            for d in dst.iter().filter(|e| keep(e) && !src_names.contains(e.name.as_str())) {
                body.items.push(SyncItem {
                    path: path_of(&d.name),
                    is_dir: d.is_dir(),
                    action: Action::Delete,
                    reason: Reason::Extra,
                    size: 0,
                    selected: true,
                });
            }
        }
        if body.seen > MAX_ENTRIES {
            body.incomplete = true;
            break;
        }
    }
    // Something was not looked at: it might exist in the source, so nothing is deleted.
    if body.incomplete {
        body.items.retain(|i| i.action != Action::Delete);
    }
    body.items.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(body)
}

// ---- session ------------------------------------------------------------------------------

impl Session {
    pub fn sync_plan(&self, id: u64) -> Option<&SyncPlan> {
        self.sync_plans.iter().find(|p| p.id == id)
    }

    /// A comparison job finished in the worker.
    pub(crate) fn on_sync_planned(&mut self, tid: u64, body: PlanBody) {
        let Some(t) = self.transfers.iter().find(|t| t.id == tid) else {
            return;
        };
        let Some(job) = &t.sync else { return };
        let server = self
            .all_tabs()
            .find(|x| x.pool_key.is_some() && x.pool_key == t.pool_key)
            .map(|x| x.title())
            .unwrap_or_default();
        let plan = SyncPlan {
            id: tid,
            direction: job.options.direction,
            local_root: job.local_root.clone(),
            remote_root: job.remote_root.clone(),
            server,
            body,
            pool_key: t.pool_key.clone(),
            done: false,
            pair: job.pair.clone(),
        };
        let n = plan.body.items.len().to_string();
        self.log(
            LogKind::Info,
            trf("Comparison finished: {count} differences", &[("count", &n)]),
        );
        self.sync_plans.push(plan);
        if self.sync_plans.len() > MAX_PLANS {
            self.sync_plans.remove(0);
        }
        self.events.push(Event::SyncPlanned { id: tid });
    }
}

/// Demo scenes: a real plan from the demo's in-memory folders (upload, with deleting), so
/// the preview can be shown without a server. Returns its id.
pub fn demo_plan(s: &mut Session) -> Option<u64> {
    let local_root = s.tab.local.path.clone();
    let remote_root = s.tab.remote.path.clone();
    let options = SyncOptions {
        direction: Direction::Upload,
        sizes_only: false,
        delete: true,
        exclude: s.settings.sync_exclude.clone(),
    };
    let remote = s.tab.remote_fs.as_mut()?;
    let body = build_plan(
        s.local_fs.as_mut(),
        remote.as_mut(),
        &local_root,
        &remote_root,
        &options,
        &mut |_| true,
    )
    .ok()?;
    let id = s.next_id;
    s.next_id += 1;
    let server = s.tab.title();
    s.sync_plans.push(SyncPlan {
        id,
        direction: Direction::Upload,
        local_root,
        remote_root,
        server,
        body,
        pool_key: None,
        done: false,
        pair: None,
    });
    Some(id)
}

// ---- commands ----------------------------------------------------------------------------

fn options(s: &Session, p: &Json) -> Result<SyncOptions> {
    let direction = match p.get("direction").and_then(Json::as_str) {
        Some("upload") => Direction::Upload,
        Some("download") => Direction::Download,
        _ => return err(tr("direction must be \"upload\" or \"download\"")),
    };
    let sizes_only = match p.get("mode").and_then(Json::as_str) {
        None | Some("time") => false,
        Some("size") => true,
        Some(_) => return err(tr("mode must be \"time\" or \"size\"")),
    };
    let delete = p.get("delete").and_then(Json::as_bool) == Some(true);
    let exclude = match p.get("exclude") {
        None | Some(Json::Null) => s.settings.sync_exclude.clone(),
        Some(v) => parse_excludes(v)?,
    };
    Ok(SyncOptions {
        direction,
        sizes_only,
        delete,
        exclude,
    })
}

/// A JSON list of exclusion patterns, checked against the limits.
pub(crate) fn parse_excludes(v: &Json) -> Result<Vec<String>> {
    let Some(a) = v.as_array() else {
        return err(tr("exclude must be a list of names"));
    };
    let list: Vec<String> = a
        .iter()
        .filter_map(Json::as_str)
        .map(str::trim)
        .filter(|x| !x.is_empty())
        .map(String::from)
        .collect();
    if list.len() > MAX_EXCLUDES
        || list
            .iter()
            .any(|x| x.len() > MAX_EXCLUDE_LEN || x.contains(['/', '\\']) || x.chars().any(char::is_control))
    {
        return err(tr("Exclusions: at most 100 names without / or \\"));
    }
    Ok(list)
}

/// Compare the current tab's two folders recursively (a job in the queue).
pub(crate) fn sync_plan(s: &mut Session, p: &Json) -> Result<Json> {
    if s.demo {
        return err(tr("Synchronising works with real servers only, not in demo mode."));
    }
    let options = options(s, p)?;
    let local_root = s.tab.local.path.clone();
    let remote_root = s.tab.remote.path.clone();
    queue_plan(s, options, local_root, remote_root, None)
}

/// Queue the comparison of `local_root` and `remote_root` (a job on its own connection);
/// the plan arrives as [`Event::SyncPlanned`].
pub(crate) fn queue_plan(
    s: &mut Session,
    options: SyncOptions,
    local_root: VPath,
    remote_root: VPath,
    pair: Option<PairRef>,
) -> Result<Json> {
    if s.demo {
        return err(tr("Synchronising works with real servers only, not in demo mode."));
    }
    let Some(pool_key) = s.tab.pool_key.clone() else {
        return err(tr("Not connected"));
    };
    let id = s.next_id;
    s.next_id += 1;
    let (from, to) = match options.direction {
        Direction::Upload => (local_root.to_string(), remote_root.to_string()),
        Direction::Download => (remote_root.to_string(), local_root.to_string()),
    };
    s.log(
        LogKind::Command,
        trf("Comparing {from} with {to}", &[("from", &from), ("to", &to)]),
    );
    s.transfers.push(Transfer {
        id,
        direction: options.direction,
        name: tr("Compare for sync").into(),
        is_dir: true,
        from,
        to,
        to_dir: remote_root.clone(),
        size: 0,
        done: 0.0,
        speed: 0.0,
        state: TState::Queued,
        payload: None,
        local_path: None,
        remote_path: None,
        resume: false,
        ctl: None,
        priority: crate::Priority::Normal,
        tab: s.tab.id,
        pool_key: Some(pool_key),
        chmod: None,
        edit: None,
        delete: None,
        sync: Some(SyncJob {
            options,
            local_root,
            remote_root,
            pair,
        }),
    });
    Ok(json!({"status": "queued", "id": id}))
}

pub(crate) fn sync_show(s: &mut Session, p: &Json) -> Result<Json> {
    let id = req_u64(p, "id")?;
    s.sync_plan(id)
        .map(SyncPlan::to_json)
        .ok_or_else(|| EngineError(tr("Unknown sync plan").into()))
}

/// Run a plan: the chosen items (`items`: indices; default = those selected in the plan).
/// Copies go into the queue; deletions run now (`allowDelete` must be set for them).
pub(crate) fn sync_run(s: &mut Session, p: &Json) -> Result<Json> {
    let id = req_u64(p, "id")?;
    let Some(plan) = s.sync_plan(id).cloned() else {
        return err(tr("Unknown sync plan"));
    };
    if plan.done {
        return err(tr("This plan has already run; compare again for a fresh one"));
    }
    if s.tab.pool_key.is_none() || s.tab.pool_key != plan.pool_key {
        return err(tr("Connect this tab to the server of the plan first"));
    }
    let chosen: Vec<&SyncItem> = match p.get("items").and_then(Json::as_array) {
        Some(a) => a
            .iter()
            .filter_map(|v| v.as_u64().and_then(|i| usize::try_from(i).ok()))
            .filter_map(|i| plan.body.items.get(i))
            .collect(),
        None => plan.body.items.iter().filter(|i| i.selected).collect(),
    };
    let deletes: Vec<&SyncItem> = chosen.iter().copied().filter(|i| i.action == Action::Delete).collect();
    if !deletes.is_empty() {
        if plan.body.incomplete {
            return err(tr("The comparison was cut short, so nothing may be deleted"));
        }
        if p.get("allowDelete").and_then(Json::as_bool) != Some(true) {
            return err(tr("Deleting needs allowDelete: true"));
        }
    }
    let target_side = match plan.direction {
        Direction::Upload => Side::Remote,
        Direction::Download => Side::Local,
    };
    // Deletions first, as one job grouped by folder: copies that overlap wait for it. (A file
    // renamed from `Readme` to `README` is both; on some systems those are the same file.)
    let mut by_dir: std::collections::BTreeMap<VPath, Vec<String>> = std::collections::BTreeMap::new();
    let root = match target_side {
        Side::Remote => &plan.remote_root,
        Side::Local => &plan.local_root,
    };
    for item in &deletes {
        let rel: Vec<&str> = item.path.split('/').collect();
        let Some((name, dirs)) = rel.split_last() else { continue };
        let dir = dirs
            .iter()
            .try_fold(root.clone(), |p, n| p.join(n))
            .map_err(EngineError::from)?;
        by_dir.entry(dir).or_default().push((*name).to_string());
    }
    // Nothing may be deleted if the copies cannot even be queued.
    for item in chosen.iter().filter(|i| i.action == Action::Copy) {
        let mut rel = item.path.split('/');
        let local = rel
            .try_fold(plan.local_root.clone(), |p, n| p.join(n))
            .map_err(EngineError::from)?;
        ftpcraft_vfs::LocalFs::os_checked(&local).map_err(EngineError::from)?;
    }
    let deleted = deletes.len();
    if deleted > 0 {
        s.queue_delete(target_side, by_dir.into_iter().collect())?;
    }
    let mut queued = 0;
    for item in chosen.iter().filter(|i| i.action == Action::Copy) {
        let rel: Vec<&str> = item.path.split('/').collect();
        let local = rel
            .iter()
            .try_fold(plan.local_root.clone(), |p, n| p.join(n))
            .map_err(EngineError::from)?;
        let remote = rel
            .iter()
            .try_fold(plan.remote_root.clone(), |p, n| p.join(n))
            .map_err(EngineError::from)?;
        let local_os = ftpcraft_vfs::LocalFs::os_checked(&local).map_err(EngineError::from)?;
        let name = rel.last().copied().unwrap_or_default().to_string();
        let (from, to, to_dir) = match plan.direction {
            Direction::Upload => (
                local.to_string(),
                remote.to_string(),
                remote.parent().unwrap_or_default(),
            ),
            Direction::Download => (
                remote.to_string(),
                local.to_string(),
                local.parent().unwrap_or_default(),
            ),
        };
        let tid = s.next_id;
        s.next_id += 1;
        s.transfers.push(Transfer {
            id: tid,
            direction: plan.direction,
            name,
            is_dir: item.is_dir,
            from,
            to,
            to_dir,
            size: item.size.max(1),
            done: 0.0,
            speed: 0.0,
            state: TState::Queued,
            payload: None,
            local_path: Some(local_os),
            remote_path: Some(remote),
            resume: false,
            ctl: None,
            priority: crate::Priority::Normal,
            tab: s.tab.id,
            pool_key: plan.pool_key.clone(),
            chmod: None,
            edit: None,
            sync: None,
            delete: None,
        });
        queued += 1;
    }
    if let Some(x) = s.sync_plans.iter_mut().find(|x| x.id == id) {
        x.done = true;
    }
    if let Some(pair) = &plan.pair {
        crate::pairs::published(s, pair, (queued + deleted) as u64);
    }
    s.log(
        LogKind::Info,
        trf(
            "Sync started: {copies} to copy, {deletes} to delete",
            &[("copies", &queued.to_string()), ("deletes", &deleted.to_string())],
        ),
    );
    Ok(json!({"queued": queued, "deleting": deleted}))
}

#[cfg(test)]
mod tests {
    use ftpcraft_vfs::{MemNode, MemoryFs};

    use super::*;

    fn t(s: i64) -> Option<jiff::Timestamp> {
        jiff::Timestamp::from_second(s).ok()
    }

    fn fs(nodes: Vec<MemNode>) -> MemoryFs {
        MemoryFs::new("t", VPath::root(), vec![MemNode::dir("site", None, nodes)])
    }

    fn plan(local: &mut MemoryFs, remote: &mut MemoryFs, opt: &SyncOptions) -> PlanBody {
        let root = VPath::parse("/site").unwrap_or_default();
        build_plan(local, remote, &root, &root, opt, &mut |_| true).unwrap_or_default()
    }

    fn opts(direction: Direction, delete: bool) -> SyncOptions {
        SyncOptions {
            direction,
            sizes_only: false,
            delete,
            exclude: default_excludes(),
        }
    }

    fn find<'a>(b: &'a PlanBody, path: &str) -> Option<&'a SyncItem> {
        b.items.iter().find(|i| i.path == path)
    }

    fn trees() -> (MemoryFs, MemoryFs) {
        let local = fs(vec![
            MemNode::file("index.html", 10, t(2_000)),
            MemNode::file("same.css", 5, t(1_000)),
            MemNode::file("old.js", 5, t(1_000)),
            MemNode::file("new.txt", 3, t(1_000)),
            MemNode::dir(
                "img",
                None,
                vec![MemNode::file("a.png", 7, t(1_000)), MemNode::file("b.png", 8, t(3_000))],
            ),
            MemNode::dir("docs", None, vec![MemNode::file("x.md", 1, None)]),
            MemNode::dir(".git", None, vec![MemNode::file("HEAD", 1, None)]),
            MemNode::dir("clash", None, vec![]),
        ]);
        let remote = fs(vec![
            MemNode::file("index.html", 10, t(1_000)),
            MemNode::file("same.css", 5, t(1_001)),
            MemNode::file("old.js", 5, t(5_000)),
            MemNode::file("extra.php", 2, None),
            MemNode::dir(
                "img",
                None,
                vec![MemNode::file("a.png", 7, t(1_000)), MemNode::file("c.png", 9, None)],
            ),
            MemNode::file("clash", 1, None),
        ]);
        (local, remote)
    }

    #[test]
    fn upload_plan_copies_what_changed_and_keeps_newer_targets_unchosen() {
        let (mut local, mut remote) = trees();
        let b = plan(&mut local, &mut remote, &opts(Direction::Upload, false));
        let reason = |p| find(&b, p).map(|i| (i.action, i.reason, i.selected));
        assert_eq!(reason("index.html"), Some((Action::Copy, Reason::Newer, true)));
        assert_eq!(reason("same.css"), None, "within the tolerance");
        assert_eq!(reason("old.js"), Some((Action::Copy, Reason::TargetNewer, false)));
        assert_eq!(reason("new.txt"), Some((Action::Copy, Reason::Missing, true)));
        assert_eq!(reason("img/b.png"), Some((Action::Copy, Reason::Missing, true)));
        assert_eq!(reason("img/a.png"), None);
        assert_eq!(
            find(&b, "docs").map(|i| (i.is_dir, i.reason)),
            Some((true, Reason::Missing)),
            "a missing folder is copied whole"
        );
        assert!(find(&b, ".git").is_none(), "excluded");
        assert_eq!(b.kind_conflicts, vec!["clash".to_string()]);
        assert!(
            b.items.iter().all(|i| i.action != Action::Delete),
            "deleting was not asked for"
        );
        assert!(!b.incomplete);
    }

    #[test]
    fn delete_only_when_asked_and_only_extras() {
        let (mut local, mut remote) = trees();
        let b = plan(&mut local, &mut remote, &opts(Direction::Upload, true));
        let deletes: Vec<&str> = b
            .items
            .iter()
            .filter(|i| i.action == Action::Delete)
            .map(|i| i.path.as_str())
            .collect();
        assert_eq!(deletes, vec!["extra.php", "img/c.png"]);
    }

    #[test]
    fn download_plan_mirrors_the_other_way() {
        let (mut local, mut remote) = trees();
        let b = plan(&mut local, &mut remote, &opts(Direction::Download, true));
        let reason = |p| find(&b, p).map(|i| (i.action, i.reason));
        assert_eq!(reason("extra.php"), Some((Action::Copy, Reason::Missing)));
        assert_eq!(reason("old.js"), Some((Action::Copy, Reason::Newer)));
        assert_eq!(reason("index.html"), Some((Action::Copy, Reason::TargetNewer)));
        assert_eq!(reason("new.txt"), Some((Action::Delete, Reason::Extra)));
        assert_eq!(reason("img/b.png"), Some((Action::Delete, Reason::Extra)));
        assert!(find(&b, ".git").is_none(), "excluded folders are never deleted either");
    }

    #[test]
    fn sizes_only_ignores_times() {
        let (mut local, mut remote) = trees();
        let o = SyncOptions {
            sizes_only: true,
            ..opts(Direction::Upload, false)
        };
        let b = plan(&mut local, &mut remote, &o);
        assert!(find(&b, "index.html").is_none(), "same size");
        assert!(find(&b, "old.js").is_none());
        assert!(b.sizes_only);
    }

    #[test]
    fn a_plan_cut_short_never_deletes() {
        // Deeper than the limit: the walk stops and deletions are dropped.
        let mut node = MemNode::file("leaf", 1, None);
        for i in 0..(MAX_DEPTH + 2) {
            node = MemNode::dir(&format!("d{i}"), None, vec![node]);
        }
        let mut local = fs(vec![node.clone()]);
        let mut remote = fs(vec![node, MemNode::file("extra.php", 1, None)]);
        let b = plan(&mut local, &mut remote, &opts(Direction::Upload, true));
        assert!(b.incomplete);
        assert!(b.items.iter().all(|i| i.action != Action::Delete));
    }

    #[test]
    fn stopping_the_walk_reports_aborted() {
        let (mut local, mut remote) = trees();
        let root = VPath::parse("/site").unwrap_or_default();
        let r = build_plan(
            &mut local,
            &mut remote,
            &root,
            &root,
            &opts(Direction::Upload, false),
            &mut |_| false,
        );
        assert!(matches!(r, Err(VfsError::Aborted)));
    }

    #[test]
    fn globs() {
        assert!(glob("*.log", "error.log"));
        assert!(glob("*.log", ".log"));
        assert!(!glob("*.log", "error.log.1"));
        assert!(glob("node_modules", "node_modules"));
        assert!(!glob("node_modules", "node_modules2"));
        assert!(glob("a?c", "abc"));
        assert!(glob("*", ""));
        assert!(glob("a*b*c", "a-x-b-y-c"));
        assert!(!glob("a*b*c", "a-x-c"));
        assert!(glob("Thumbs.db", "Thumbs.db"));
    }

    #[test]
    fn exclusion_lists_are_checked() {
        assert!(parse_excludes(&json!(["*.log", " tmp "])).is_ok_and(|v| v == ["*.log", "tmp"]));
        assert!(parse_excludes(&json!(["a/b"])).is_err());
        assert!(parse_excludes(&json!("x")).is_err());
        let many: Vec<String> = (0..=MAX_EXCLUDES).map(|i| i.to_string()).collect();
        assert!(parse_excludes(&json!(many)).is_err());
    }
}
