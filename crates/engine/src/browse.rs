//! Synchronized browsing (#4): while it is on, opening a folder on one side opens the folder
//! with the same relative path on the other side.
//!
//! Switching it on links the two folders shown at that moment. Leaving the linked folder on
//! either side, or a missing counterpart, switches it off again with a message; nothing is
//! ever created to make the sides match.

use ftpcraft_core::VPath;
use ftpcraft_i18n::{tr, trf};
use serde_json::{Value as Json, json};

use crate::{Event, Hist, LogKind, Result, Session, Side, err};

/// The two folders that were linked when synchronized browsing was switched on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Linked {
    pub local: VPath,
    pub remote: VPath,
}

impl Linked {
    pub fn base(&self, side: Side) -> &VPath {
        match side {
            Side::Local => &self.local,
            Side::Remote => &self.remote,
        }
    }

    /// Where `path` on `side` leads on the other side; `None` outside the linked folder.
    pub fn counterpart(&self, side: Side, path: &VPath) -> Option<VPath> {
        let base = self.base(side).segments();
        let segs = path.segments();
        if segs.len() < base.len() || !base.iter().zip(segs).all(|(a, b)| same_name(side, a, b)) {
            return None;
        }
        let mut out = self.base(side.other()).clone();
        for seg in &segs[base.len()..] {
            out = out.join(seg).ok()?;
        }
        Some(out)
    }

    pub fn to_json(&self) -> Json {
        json!({"local": self.local.to_string(), "remote": self.remote.to_string()})
    }
}

/// Windows folder names ignore case; servers and other systems do not.
fn same_name(side: Side, a: &str, b: &str) -> bool {
    if side == Side::Local && cfg!(windows) {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

impl Session {
    /// `side` arrived in a new folder on the user's request: follow on the other side.
    pub(crate) fn follow(&mut self, side: Side, select: Option<String>) {
        let Some(linked) = self.tab.sync_browse.clone() else {
            return;
        };
        let path = self.pane(side).path.clone();
        let Some(target) = linked.counterpart(side, &path) else {
            self.tab.sync_browse = None;
            let message = trf(
                "Synchronized browsing is off: {path} is outside the linked folder {base}",
                &[("path", &path.to_string()), ("base", &linked.base(side).to_string())],
            );
            self.log(LogKind::Info, message.clone());
            self.events.push(Event::Notice { message });
            return;
        };
        let other = side.other();
        // Already there, unless a listing for somewhere else is still on its way.
        if self.pane(other).path == target && !self.pane(other).loading {
            return;
        }
        if let Err(e) = self.navigate_inner(other, target.clone(), Hist::Push, select, true) {
            self.log(LogKind::Error, e.0);
            self.counterpart_failed(other, &target);
        }
    }

    /// Opening the folder on the following side failed: stop following.
    pub(crate) fn counterpart_failed(&mut self, side: Side, target: &VPath) {
        if self.tab.sync_browse.take().is_none() {
            return;
        }
        let path = target.to_string();
        let message = match side {
            Side::Local => trf(
                "Synchronized browsing is off: the local folder {path} could not be opened",
                &[("path", &path)],
            ),
            Side::Remote => trf(
                "Synchronized browsing is off: the server folder {path} could not be opened",
                &[("path", &path)],
            ),
        };
        self.log(LogKind::Info, message.clone());
        self.events.push(Event::Error { message });
    }
}

// ---- commands ----------------------------------------------------------------------------

/// `{on?}`: switch synchronized browsing on (linking the folders shown now) or off.
pub(crate) fn browse_sync(s: &mut Session, p: &Json) -> Result<Json> {
    let on = p
        .get("on")
        .and_then(Json::as_bool)
        .unwrap_or(s.tab.sync_browse.is_none());
    if !on {
        s.tab.sync_browse = None;
        return Ok(json!({"on": false}));
    }
    if !s.is_online() {
        return err(tr("Not connected"));
    }
    let linked = Linked {
        local: s.tab.local.path.clone(),
        remote: s.tab.remote.path.clone(),
    };
    let out = json!({"on": true, "linked": linked.to_json()});
    s.tab.sync_browse = Some(linked);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> VPath {
        VPath::parse(s).unwrap_or_default()
    }

    #[test]
    fn counterpart_keeps_the_relative_path() {
        let l = Linked {
            local: p("/home/user/site"),
            remote: p("/var/www/html"),
        };
        assert_eq!(
            l.counterpart(Side::Local, &p("/home/user/site/assets/img")),
            Some(p("/var/www/html/assets/img"))
        );
        assert_eq!(l.counterpart(Side::Remote, &p("/var/www/html")), Some(p("/home/user/site")));
        assert_eq!(l.counterpart(Side::Remote, &p("/var/www")), None, "above the link");
        assert_eq!(l.counterpart(Side::Local, &p("/home/user/other")), None, "beside it");
        assert_eq!(
            l.counterpart(Side::Remote, &p("/var/www/html/Assets")),
            Some(p("/home/user/site/Assets")),
            "names are taken over as they are"
        );
    }

    #[test]
    fn server_names_are_case_sensitive() {
        let l = Linked {
            local: p("/a"),
            remote: p("/srv/Site"),
        };
        assert_eq!(l.counterpart(Side::Remote, &p("/srv/site/x")), None);
    }
}
