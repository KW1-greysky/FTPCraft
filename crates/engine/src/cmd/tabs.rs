//! Commands for tabs: open, close, switch, list.

use super::*;

pub(super) fn tab_new(s: &mut Session, p: &Json) -> Result<Json> {
    let id = s.open_tab()?;
    // Optionally connect right away (e.g. middle click in the server list).
    if let Some(site_id) = p.get("site").and_then(Json::as_u64) {
        let Some(site) = u32::try_from(site_id).ok().and_then(|i| s.site(i).cloned()) else {
            return err(tr("Unknown server"));
        };
        let mut params = p.clone();
        if let Some(o) = params.as_object_mut() {
            o.remove("site");
            o.insert("id".into(), json!(site.id));
        }
        let r = connect_site(s, site, &params, "site.connect")?;
        return Ok(json!({"tab": id, "connect": r}));
    }
    Ok(json!({"tab": id}))
}

pub(super) fn tab_close(s: &mut Session, _: &Json) -> Result<Json> {
    let id = s.tab.id;
    s.close_tab();
    Ok(json!({"closed": id, "active": s.active_tab}))
}

pub(super) fn tab_select(s: &mut Session, _: &Json) -> Result<Json> {
    // `execute` already switched to the tab given in `params.tab`.
    activate(s, s.tab.id);
    Ok(json!({"active": s.active_tab}))
}

/// Make `id` the active tab; the server list selection follows its connection.
pub(super) fn activate(s: &mut Session, id: u32) {
    if !s.enter_tab(id) {
        return;
    }
    s.active_tab = id;
    if let Conn::Online { site } | Conn::Connecting { site, .. } = &s.tab.conn
        && site.id != 0
    {
        s.selected_site = Some(site.id);
    }
}

pub(super) fn tab_step(s: &mut Session, delta: isize) -> Result<Json> {
    let n = s.tab_order.len() as isize;
    let pos = s.tab_order.iter().position(|t| *t == s.active_tab).unwrap_or(0) as isize;
    if let Some(id) = s.tab_order.get((pos + delta).rem_euclid(n.max(1)) as usize).copied() {
        activate(s, id);
    }
    Ok(json!({"active": s.active_tab}))
}

pub(super) fn tab_next(s: &mut Session, _: &Json) -> Result<Json> {
    tab_step(s, 1)
}

pub(super) fn tab_prev(s: &mut Session, _: &Json) -> Result<Json> {
    tab_step(s, -1)
}

/// `{tab?, to?: index, by?: steps}`: move a tab (default: the active one) in the tab bar.
/// `to` is its new position counted without it; out-of-range values go to the ends.
pub(super) fn tab_move(s: &mut Session, p: &Json) -> Result<Json> {
    let id = s.tab.id;
    let Some(from) = s.tab_order.iter().position(|t| *t == id) else {
        return err(trf("Unknown tab: {id}", &[("id", &id.to_string())]));
    };
    let last = s.tab_order.len().saturating_sub(1) as i64;
    let to = match (p.get("to").and_then(Json::as_i64), p.get("by").and_then(Json::as_i64)) {
        (Some(to), None) => to,
        (None, Some(by)) => from as i64 + by,
        _ => return err(tr("Give either to or by")),
    };
    let to = to.clamp(0, last) as usize;
    if to != from {
        s.tab_order.remove(from);
        s.tab_order.insert(to, id);
    }
    Ok(json!({"order": s.tab_order}))
}

pub(super) fn tab_move_left(s: &mut Session, _: &Json) -> Result<Json> {
    tab_move(s, &json!({"by": -1}))
}

pub(super) fn tab_move_right(s: &mut Session, _: &Json) -> Result<Json> {
    tab_move(s, &json!({"by": 1}))
}

pub(super) fn tab_list(s: &mut Session, _: &Json) -> Result<Json> {
    Ok(serde_json::to_value(s.tabs()).unwrap_or(Json::Null))
}

pub(super) fn several_tabs(s: &Session) -> std::result::Result<(), String> {
    if s.tab_order.len() > 1 {
        Ok(())
    } else {
        Err(tr("Only one tab is open").into())
    }
}
