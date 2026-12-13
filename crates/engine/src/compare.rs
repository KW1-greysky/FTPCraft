//! Comparing the local folder with the server folder (milestone M9, part 1).
//!
//! Only a view: it marks every entry of both panes and changes nothing. Times count only when
//! both sides have real timestamps; FTP `LIST` times have no zone (see
//! [`ftpcraft_vfs::Listing::zoneless_times`]), so then only sizes are compared.

use std::collections::HashMap;
use std::sync::Arc;

use ftpcraft_core::Entry;
use ftpcraft_i18n::tr;
use serde::Serialize;
use serde_json::{Value as Json, json};

use crate::{Result, Session, Side, err};

/// Times closer than this count as equal (FAT and many servers store two-second steps).
pub const TIME_TOLERANCE_SECS: i64 = 2;

/// How an entry relates to the same name on the other side.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Cmp {
    /// Not on the other side.
    Only,
    /// Changed more recently than the other side's file.
    Newer,
    Older,
    /// Same time (or no usable time), but a different size.
    Size,
    /// A folder here, a file there (or the other way round).
    Kind,
    Same,
}

impl Cmp {
    pub fn label(self, side: Side) -> &'static str {
        match (self, side) {
            (Self::Only, Side::Local) => tr("only local"),
            (Self::Only, Side::Remote) => tr("only on server"),
            (Self::Newer, _) => tr("newer"),
            (Self::Older, _) => tr("older"),
            (Self::Size, _) => tr("different size"),
            (Self::Kind, _) => tr("folder vs. file"),
            (Self::Same, _) => tr("same"),
        }
    }
}

/// A comparison with the generations of the two listings it was made from.
pub(crate) type Cached = ((u64, u64), Arc<Comparison>);

#[derive(Debug, Default)]
pub struct Comparison {
    pub local: HashMap<String, Cmp>,
    pub remote: HashMap<String, Cmp>,
    /// Times were not usable (FTP without MLSD): only sizes were compared.
    pub sizes_only: bool,
}

impl Comparison {
    pub fn get(&self, side: Side, name: &str) -> Option<Cmp> {
        match side {
            Side::Local => self.local.get(name).copied(),
            Side::Remote => self.remote.get(name).copied(),
        }
    }

    /// Entries that differ (anything but [`Cmp::Same`]) on one side.
    pub fn differences(&self, side: Side) -> usize {
        let m = match side {
            Side::Local => &self.local,
            Side::Remote => &self.remote,
        };
        m.values().filter(|c| **c != Cmp::Same).count()
    }
}

/// Compare two folder listings. `times`: timestamps on both sides are comparable.
pub fn compare(here: &[Entry], there: &[Entry], times: bool) -> (HashMap<String, Cmp>, HashMap<String, Cmp>) {
    let other: HashMap<&str, &Entry> = there.iter().map(|e| (e.name.as_str(), e)).collect();
    let mut a = HashMap::with_capacity(here.len());
    let mut b = HashMap::with_capacity(there.len());
    for e in here {
        let Some(o) = other.get(e.name.as_str()) else {
            a.insert(e.name.clone(), Cmp::Only);
            continue;
        };
        let (x, y) = pair(e, o, times);
        a.insert(e.name.clone(), x);
        b.insert(o.name.clone(), y);
    }
    for e in there {
        b.entry(e.name.clone()).or_insert(Cmp::Only);
    }
    (a, b)
}

/// Status of `a` and of `b` (same name on both sides).
fn pair(a: &Entry, b: &Entry, times: bool) -> (Cmp, Cmp) {
    match (a.is_dir(), b.is_dir()) {
        (true, true) => return (Cmp::Same, Cmp::Same),
        (true, false) | (false, true) => return (Cmp::Kind, Cmp::Kind),
        _ => {}
    }
    if times && let (Some(ta), Some(tb)) = (a.modified, b.modified) {
        let diff = ta.as_second() - tb.as_second();
        if diff > TIME_TOLERANCE_SECS {
            return (Cmp::Newer, Cmp::Older);
        }
        if diff < -TIME_TOLERANCE_SECS {
            return (Cmp::Older, Cmp::Newer);
        }
    }
    if a.size == b.size {
        (Cmp::Same, Cmp::Same)
    } else {
        (Cmp::Size, Cmp::Size)
    }
}

impl Session {
    /// The comparison of the current tab's two folders, while comparing is switched on and
    /// the tab is connected. Cached until either listing changes.
    pub fn comparison(&self) -> Option<Arc<Comparison>> {
        if !self.compare || !self.is_online() {
            return None;
        }
        let key = (self.tab.local.generation, self.tab.remote.generation);
        if let Ok(cache) = self.tab.compare_cache.try_borrow()
            && let Some((k, c)) = cache.as_ref()
            && *k == key
        {
            return Some(c.clone());
        }
        let sizes_only = self.tab.local.zoneless_times || self.tab.remote.zoneless_times;
        let (local, remote) = compare(&self.tab.local.listing, &self.tab.remote.listing, !sizes_only);
        let c = Arc::new(Comparison {
            local,
            remote,
            sizes_only,
        });
        if let Ok(mut cache) = self.tab.compare_cache.try_borrow_mut() {
            *cache = Some((key, c.clone()));
        }
        Some(c)
    }
}

// ---- commands ----------------------------------------------------------------------------

pub(crate) fn compare_toggle(s: &mut Session, p: &Json) -> Result<Json> {
    s.compare = p.get("on").and_then(Json::as_bool).unwrap_or(!s.compare);
    Ok(json!({"on": s.compare}))
}

pub(crate) fn compare_only_differences(s: &mut Session, p: &Json) -> Result<Json> {
    s.compare_only_diff = p.get("on").and_then(Json::as_bool).unwrap_or(!s.compare_only_diff);
    if s.compare_only_diff {
        s.compare = true;
    }
    Ok(json!({"on": s.compare_only_diff}))
}

/// Every entry of both folders with its status (CLI, control port, MCP).
pub(crate) fn compare_list(s: &mut Session, _: &Json) -> Result<Json> {
    if !s.is_online() {
        return err(tr("Not connected"));
    }
    let was = s.compare;
    s.compare = true;
    let c = s.comparison();
    s.compare = was;
    let Some(c) = c else {
        return err(tr("Not connected"));
    };
    let side = |m: &HashMap<String, Cmp>| {
        let mut v: Vec<_> = m.iter().map(|(n, c)| json!({"name": n, "status": c})).collect();
        v.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
        v
    };
    Ok(json!({
        "local": s.tab.local.path.to_string(),
        "remote": s.tab.remote.path.to_string(),
        "sizesOnly": c.sizes_only,
        "localEntries": side(&c.local),
        "remoteEntries": side(&c.remote),
    }))
}

#[cfg(test)]
mod tests {
    use ftpcraft_core::EntryKind;

    use super::*;

    fn file(name: &str, size: u64, secs: Option<i64>) -> Entry {
        Entry {
            name: name.into(),
            kind: EntryKind::File,
            size,
            modified: secs.and_then(|s| jiff::Timestamp::from_second(s).ok()),
            mode: None,
            link_to_dir: false,
            hidden: false,
        }
    }

    fn dir(name: &str) -> Entry {
        Entry {
            kind: EntryKind::Dir,
            ..file(name, 0, None)
        }
    }

    #[test]
    fn every_case_on_both_sides() {
        let local = vec![
            file("same.html", 10, Some(1_000)),
            file("close.html", 10, Some(1_002)),
            file("newer.css", 5, Some(2_000)),
            file("older.js", 5, Some(1_000)),
            file("size.txt", 7, Some(1_000)),
            file("only-local.md", 1, None),
            dir("assets"),
            dir("clash"),
        ];
        let remote = vec![
            file("same.html", 10, Some(1_000)),
            file("close.html", 10, Some(1_000)),
            file("newer.css", 5, Some(1_000)),
            file("older.js", 5, Some(2_000)),
            file("size.txt", 9, Some(1_000)),
            file("only-remote.php", 1, None),
            dir("assets"),
            file("clash", 3, None),
        ];
        let (l, r) = compare(&local, &remote, true);
        let get = |m: &HashMap<String, Cmp>, n: &str| m.get(n).copied();
        assert_eq!(get(&l, "same.html"), Some(Cmp::Same));
        assert_eq!(get(&l, "close.html"), Some(Cmp::Same), "within the tolerance");
        assert_eq!(
            (get(&l, "newer.css"), get(&r, "newer.css")),
            (Some(Cmp::Newer), Some(Cmp::Older))
        );
        assert_eq!(
            (get(&l, "older.js"), get(&r, "older.js")),
            (Some(Cmp::Older), Some(Cmp::Newer))
        );
        assert_eq!(get(&r, "size.txt"), Some(Cmp::Size));
        assert_eq!(get(&l, "only-local.md"), Some(Cmp::Only));
        assert_eq!(get(&r, "only-remote.php"), Some(Cmp::Only));
        assert_eq!(get(&l, "assets"), Some(Cmp::Same));
        assert_eq!((get(&l, "clash"), get(&r, "clash")), (Some(Cmp::Kind), Some(Cmp::Kind)));
        assert_eq!((l.len(), r.len()), (local.len(), remote.len()));
    }

    #[test]
    fn without_usable_times_only_sizes_count() {
        let local = vec![file("a", 10, Some(5_000)), file("b", 10, None)];
        let remote = vec![file("a", 10, Some(1_000)), file("b", 11, Some(1_000))];
        let (l, _) = compare(&local, &remote, false);
        assert_eq!(
            l.get("a"),
            Some(&Cmp::Same),
            "an hour apart, but times are not comparable"
        );
        assert_eq!(l.get("b"), Some(&Cmp::Size));
        // With times but one side missing one: sizes decide.
        let (l, _) = compare(&local, &remote, true);
        assert_eq!(l.get("b"), Some(&Cmp::Size));
    }
}
