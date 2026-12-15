//! Folder pairs (#3): a local folder and a server folder saved with a server. "Publish"
//! compares them (local → server) with the sync logic and shows the plan; nothing is uploaded
//! before the user runs it. A pair can also open both folders (a bookmark) and be the
//! folders a connection starts in.

use ftpcraft_core::{FolderPair, Site, VPath};
use ftpcraft_i18n::{tr, trf};
use serde_json::{Value as Json, json};

use crate::cmd::req_u64;
use crate::sync::{PairRef, SyncOptions};
use crate::{Conn, Direction, EngineError, Result, Session, Side, err};

/// Most pairs per server.
pub const MAX_PAIRS: usize = 50;
/// Longest pair name.
const MAX_NAME: usize = 200;

/// The saved server of the active tab (not a quick connection).
fn tab_site(s: &Session) -> Option<u32> {
    match &s.tab.conn {
        Conn::Online { site } | Conn::Connecting { site, .. } => {
            s.sites.iter().any(|x| x.id == site.id && site.id != 0).then_some(site.id)
        }
        Conn::Off => None,
    }
}

/// `site` from the parameters, else the server of the active tab.
fn site_param(s: &Session, p: &Json) -> Result<u32> {
    match p.get("site").and_then(Json::as_u64) {
        Some(id) => u32::try_from(id)
            .ok()
            .filter(|id| s.site(*id).is_some())
            .ok_or_else(|| EngineError(tr("Unknown server").into())),
        None => tab_site(s).ok_or_else(|| {
            EngineError(tr("Save the server first: folder pairs belong to a saved server").into())
        }),
    }
}

fn site_mut(s: &mut Session, id: u32) -> Result<&mut Site> {
    s.sites
        .iter_mut()
        .find(|x| x.id == id)
        .ok_or_else(|| EngineError(tr("Unknown server").into()))
}

fn find_pair(s: &Session, site: u32, id: u32) -> Result<FolderPair> {
    s.site(site)
        .and_then(|x| x.pairs.iter().find(|p| p.id == id))
        .cloned()
        .ok_or_else(|| EngineError(tr("Unknown folder pair").into()))
}

pub fn pair_json(p: &FolderPair) -> Json {
    json!({
        "id": p.id,
        "name": p.name,
        "local": p.local,
        "remote": p.remote,
        "exclude": p.exclude,
        "sizesOnly": p.sizes_only,
        "delete": p.delete,
        "openOnConnect": p.open_on_connect,
        "lastPublished": p.last_published.map(|t| t.to_string()),
        "lastCount": p.last_count,
    })
}

pub(crate) fn pair_list(s: &mut Session, p: &Json) -> Result<Json> {
    let site = site_param(s, p)?;
    let pairs: Vec<Json> = s
        .site(site)
        .map(|x| x.pairs.iter().map(pair_json).collect())
        .unwrap_or_default();
    Ok(json!({ "site": site, "pairs": pairs }))
}

/// Check and clean a pair from outside (UI, CLI): names, paths, exclusions, limits.
fn checked(v: &Json, id: u32, demo: bool) -> Result<FolderPair> {
    let text = |key: &str| v.get(key).and_then(Json::as_str).map(str::trim).unwrap_or_default();
    let flag = |key: &str| -> Result<bool> {
        match v.get(key) {
            None | Some(Json::Null) => Ok(false),
            Some(b) => b
                .as_bool()
                .ok_or_else(|| EngineError(trf("{name} must be true or false", &[("name", key)]))),
        }
    };
    if text("local").is_empty() {
        return err(tr("Choose a local folder"));
    }
    if text("remote").is_empty() {
        return err(tr("Choose a server folder"));
    }
    let local = VPath::parse(text("local"))?;
    // A path this system can use (the demo's made-up paths are not on Windows).
    if !demo {
        ftpcraft_vfs::LocalFs::os_checked(&local).map_err(EngineError::from)?;
    }
    let remote = VPath::parse(text("remote"))?;
    let mut name: String = text("name").chars().take(MAX_NAME).collect();
    if name.is_empty() {
        name = local.name().unwrap_or("/").to_string();
    }
    let exclude = match v.get("exclude") {
        None | Some(Json::Null) => None,
        Some(list) => Some(crate::sync::parse_excludes(list)?),
    };
    Ok(FolderPair {
        id,
        name,
        local: local.to_string(),
        remote: remote.to_string(),
        exclude,
        sizes_only: flag("sizesOnly")?,
        delete: flag("delete")?,
        open_on_connect: flag("openOnConnect")?,
        last_published: None,
        last_count: 0,
    })
}

/// Add a pair (`pair.id` missing or 0) or change one; the publish history stays.
pub(crate) fn pair_save(s: &mut Session, p: &Json) -> Result<Json> {
    let site = site_param(s, p)?;
    let v = p.get("pair").cloned().unwrap_or(Json::Null);
    if !v.is_object() {
        return err(trf("Missing parameter: {name}", &[("name", "pair")]));
    }
    let wanted = v.get("id").and_then(Json::as_u64).and_then(|i| u32::try_from(i).ok()).unwrap_or(0);
    let existing = s.site(site).map(|x| x.pairs.clone()).unwrap_or_default();
    let old = existing.iter().find(|x| x.id == wanted && wanted != 0).cloned();
    if old.is_none() && existing.len() >= MAX_PAIRS {
        return err(trf(
            "A server can have at most {count} folder pairs",
            &[("count", &MAX_PAIRS.to_string())],
        ));
    }
    let id = match &old {
        Some(o) => o.id,
        None => existing.iter().map(|x| x.id).max().unwrap_or(0) + 1,
    };
    let mut pair = checked(&v, id, s.demo)?;
    if let Some(o) = &old {
        pair.last_published = o.last_published;
        pair.last_count = o.last_count;
    }
    if let Some(dup) = existing
        .iter()
        .find(|x| x.id != id && x.local == pair.local && x.remote == pair.remote)
    {
        return err(trf(
            "These folders are already saved as “{name}”",
            &[("name", &dup.name)],
        ));
    }
    let x = site_mut(s, site)?;
    if pair.open_on_connect {
        x.pairs.iter_mut().for_each(|q| q.open_on_connect = false);
    }
    match x.pairs.iter_mut().find(|q| q.id == id) {
        Some(q) => *q = pair.clone(),
        None => x.pairs.push(pair.clone()),
    }
    crate::cmd::persist_sites(s);
    Ok(json!({ "site": site, "id": id, "pair": pair_json(&pair) }))
}

/// Save the folders the two panes show now as a pair of the tab's server.
pub(crate) fn pair_save_current(s: &mut Session, p: &Json) -> Result<Json> {
    if !s.is_online() {
        return err(tr("Not connected"));
    }
    let site = tab_site(s).ok_or_else(|| {
        EngineError(tr("Save the server first: folder pairs belong to a saved server").into())
    })?;
    let mut pair = json!({
        "local": s.tab.local.path.to_string(),
        "remote": s.tab.remote.path.to_string(),
    });
    if let (Some(o), Some(extra)) = (pair.as_object_mut(), p.as_object()) {
        for key in ["name", "exclude", "sizesOnly", "delete", "openOnConnect"] {
            if let Some(v) = extra.get(key) {
                o.insert(key.into(), v.clone());
            }
        }
    }
    pair_save(s, &json!({ "site": site, "pair": pair }))
}

pub(crate) fn pair_delete(s: &mut Session, p: &Json) -> Result<Json> {
    let site = site_param(s, p)?;
    let id = req_u64(p, "id")?;
    let x = site_mut(s, site)?;
    let before = x.pairs.len();
    x.pairs.retain(|q| u64::from(q.id) != id);
    if x.pairs.len() == before {
        return err(tr("Unknown folder pair"));
    }
    crate::cmd::persist_sites(s);
    Ok(json!({}))
}

/// The pair `id` of the tab's server, for commands that need the connection.
fn online_pair(s: &Session, p: &Json) -> Result<(u32, FolderPair)> {
    if !s.is_online() {
        return err(tr("Not connected"));
    }
    let site = tab_site(s).ok_or_else(|| EngineError(tr("Unknown folder pair").into()))?;
    if let Some(other) = p.get("site").and_then(Json::as_u64)
        && other != u64::from(site)
    {
        return err(tr("Connect this tab to the server of the folder pair first"));
    }
    let id = u32::try_from(req_u64(p, "id")?).map_err(|_| EngineError(tr("Unknown folder pair").into()))?;
    Ok((site, find_pair(s, site, id)?))
}

/// Open both folders of a pair (a bookmark).
pub(crate) fn pair_open(s: &mut Session, p: &Json) -> Result<Json> {
    let (_, pair) = online_pair(s, p)?;
    let local = VPath::parse(&pair.local)?;
    let remote = VPath::parse(&pair.remote)?;
    // Synchronized browsing stays on, now linking the pair's two folders.
    let linked = s.tab.sync_browse.take();
    let opened = s
        .navigate(Side::Local, local.clone())
        .and_then(|()| s.navigate(Side::Remote, remote.clone()));
    s.tab.sync_browse = match (linked, &opened) {
        (Some(_), Ok(())) => Some(crate::browse::Linked { local, remote }),
        (linked, _) => linked,
    };
    opened?;
    Ok(json!({ "local": pair.local, "remote": pair.remote }))
}

/// Compare the pair (local → server) and show the plan; uploading starts only with `sync.run`.
pub(crate) fn pair_publish(s: &mut Session, p: &Json) -> Result<Json> {
    if s.demo {
        return err(tr("Synchronising works with real servers only, not in demo mode."));
    }
    let (site, pair) = online_pair(s, p)?;
    let local = VPath::parse(&pair.local)?;
    let remote = VPath::parse(&pair.remote)?;
    // A missing local folder would look like "delete everything on the server".
    let os = ftpcraft_vfs::LocalFs::os_checked(&local).map_err(EngineError::from)?;
    if !os.is_dir() {
        return err(trf("Local folder not found: {path}", &[("path", &pair.local)]));
    }
    let options = SyncOptions {
        direction: Direction::Upload,
        sizes_only: pair.sizes_only,
        delete: pair.delete,
        exclude: pair.exclude.clone().unwrap_or_else(|| s.settings.sync_exclude.clone()),
    };
    let r = crate::sync::queue_plan(
        s,
        options,
        local,
        remote,
        Some(PairRef {
            site,
            id: pair.id,
            name: pair.name.clone(),
        }),
    )?;
    s.log(
        crate::LogKind::Info,
        trf("Publishing “{name}”: comparing …", &[("name", &pair.name)]),
    );
    Ok(r)
}

/// Remember when a pair was last published (called when its plan runs).
pub(crate) fn published(s: &mut Session, pair: &PairRef, count: u64) {
    if let Some(q) = s
        .sites
        .iter_mut()
        .find(|x| x.id == pair.site)
        .and_then(|x| x.pairs.iter_mut().find(|q| q.id == pair.id))
    {
        q.last_published = Some(jiff::Timestamp::now());
        q.last_count = count;
        crate::cmd::persist_sites(s);
    }
}

/// Folders a fresh connection to `site` starts in: the pair marked "open on connect", else
/// the server's own start folders. `None` for a side means "as before".
pub(crate) fn start_folders(site: &Site) -> (Option<VPath>, Option<VPath>) {
    if let Some(pair) = site.pairs.iter().find(|q| q.open_on_connect) {
        return (VPath::parse(&pair.local).ok(), VPath::parse(&pair.remote).ok());
    }
    let local = Some(site.local_dir.trim())
        .filter(|d| !d.is_empty())
        .and_then(|d| ftpcraft_vfs::LocalFs::from_os(std::path::Path::new(d)).ok());
    let remote = Some(site.remote_dir.trim())
        .filter(|d| !d.is_empty())
        .and_then(|d| VPath::parse(d).ok());
    (local, remote)
}

/// Demo/screenshots: two pairs on the server of the active tab; the first opens on connect
/// and was published before.
pub fn demo_pairs(s: &mut Session) {
    let Some(site) = tab_site(s) else { return };
    let local = s.tab.local.path.to_string();
    let remote = s.tab.remote.path.to_string();
    let Ok(x) = site_mut(s, site) else { return };
    let mut live = FolderPair::new(1);
    live.name = "Kundenportal Live".into();
    live.local = local;
    live.remote = remote;
    live.open_on_connect = true;
    live.last_published = jiff::Timestamp::from_second(1_797_078_600).ok();
    live.last_count = 12;
    let mut assets = FolderPair::new(2);
    assets.name = "Assets".into();
    assets.local = "/home/user/projekte/kundenportal/assets".into();
    assets.remote = "/var/www/html/assets".into();
    assets.exclude = Some(vec!["*.psd".into(), "*.map".into()]);
    assets.delete = true;
    x.pairs = vec![live, assets];
}

/// Demo/screenshots: a sync plan that publishes the first demo pair.
pub fn demo_publish_plan(s: &mut Session) -> Option<u64> {
    demo_pairs(s);
    let site = tab_site(s)?;
    let id = crate::sync::demo_plan(s)?;
    let pair = s.site(site)?.pairs.first()?.clone();
    if let Some(plan) = s.sync_plans.iter_mut().find(|p| p.id == id) {
        if !pair.delete {
            plan.body.items.retain(|i| i.action != crate::sync::Action::Delete);
        }
        plan.pair = Some(PairRef {
            site,
            id: pair.id,
            name: pair.name,
        });
    }
    Some(id)
}
