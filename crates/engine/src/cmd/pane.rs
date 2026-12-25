//! Commands for the two file panes: navigate, history, refresh, selection, focus, sort, filter.

use super::*;

/// Path after navigating, or `pending` while a server listing is on its way.
pub(super) fn nav_result(s: &Session, side: Side) -> Json {
    if s.pane(side).loading {
        json!({"status": "pending"})
    } else {
        json!({"path": s.pane(side).path.to_string()})
    }
}

pub(super) fn pane_open(s: &mut Session, p: &Json) -> Result<Json> {
    let side = side(s, p)?;
    need_side(s, side)?;
    let path = VPath::parse(req_str(p, "path")?)?;
    s.navigate(side, path)?;
    Ok(nav_result(s, side))
}

pub(super) fn pane_enter(s: &mut Session, p: &Json) -> Result<Json> {
    let side = side(s, p)?;
    need_side(s, side)?;
    let name = req_str(p, "name")?;
    let path = s.pane(side).path.join(name)?;
    s.navigate(side, path)?;
    Ok(nav_result(s, side))
}

pub(super) fn pane_up(s: &mut Session, p: &Json) -> Result<Json> {
    let side = side(s, p)?;
    need_side(s, side)?;
    if let Some(parent) = s.pane(side).path.parent() {
        // Select the folder we came from, like file managers do.
        let from = s.pane(side).path.name().map(String::from);
        s.navigate_with(side, parent, Hist::Push, from)?;
    }
    Ok(nav_result(s, side))
}

pub(super) fn pane_history(s: &mut Session, p: &Json, back: bool) -> Result<Json> {
    let side = side(s, p)?;
    need_side(s, side)?;
    let pane = s.pane_mut(side);
    let target = if back { pane.back.pop() } else { pane.fwd.pop() };
    let Some(target) = target else { return Ok(json!({})) };
    let hist = if back { Hist::Back } else { Hist::Forward };
    if let Err(e) = s.navigate_with(side, target.clone(), hist, None) {
        let pane = s.pane_mut(side);
        if back {
            pane.back.push(target)
        } else {
            pane.fwd.push(target)
        }
        return Err(e);
    }
    Ok(nav_result(s, side))
}

/// With `orUp`, back goes one level up when there is no history. That counts as a step back:
/// repeating it climbs on to the root, and forward returns into the folders left this way.
pub(super) fn pane_back(s: &mut Session, p: &Json) -> Result<Json> {
    let side = side(s, p)?;
    if p.get("orUp").and_then(Json::as_bool) == Some(true) && s.pane(side).back.is_empty() {
        need_side(s, side)?;
        if let Some(parent) = s.pane(side).path.parent() {
            let from = s.pane(side).path.name().map(String::from);
            s.navigate_with(side, parent, Hist::Back, from)?;
        }
        return Ok(nav_result(s, side));
    }
    pane_history(s, p, true)
}

pub(super) fn pane_forward(s: &mut Session, p: &Json) -> Result<Json> {
    pane_history(s, p, false)
}

pub(super) fn pane_refresh(s: &mut Session, p: &Json) -> Result<Json> {
    let side = side(s, p)?;
    need_side(s, side)?;
    let path = s.pane(side).path.to_string();
    log_remote(s, side, format!("LIST {path}"));
    s.reload(side)?;
    Ok(json!({}))
}

pub(super) fn pane_list(s: &mut Session, p: &Json) -> Result<Json> {
    let side = side(s, p)?;
    need_side(s, side)?;
    Ok(json!({
        "path": s.pane(side).path.to_string(),
        "entries": s.visible(side).as_slice(),
        "truncated": s.pane(side).truncated,
    }))
}

pub(super) fn pane_select(s: &mut Session, p: &Json) -> Result<Json> {
    let side = side(s, p)?;
    let names = names(s, p, side);
    let pane = s.pane_mut(side);
    pane.selected = names
        .into_iter()
        .filter(|n| pane.listing.iter().any(|e| &e.name == n))
        .collect();
    pane.anchor = match p.get("anchor").and_then(Json::as_str) {
        Some(a) => Some(a.to_string()),
        None => pane.selected.iter().next().cloned(),
    };
    s.tab.focus = side;
    Ok(json!({"selected": s.pane(side).selected}))
}

pub(super) fn pane_focus(s: &mut Session, p: &Json) -> Result<Json> {
    s.tab.focus = side(s, p)?;
    Ok(json!({}))
}

pub(super) fn pane_sort(s: &mut Session, p: &Json) -> Result<Json> {
    let side = side(s, p)?;
    let col: SortCol = serde_json::from_value(p.get("column").cloned().unwrap_or(Json::Null))
        .map_err(|_| crate::EngineError(tr("column must be name, size, modified or mode").into()))?;
    let pane = s.pane_mut(side);
    match p.get("ascending").and_then(Json::as_bool) {
        Some(asc) => pane.asc = asc,
        None if pane.sort == col => pane.asc = !pane.asc,
        None => pane.asc = true,
    }
    pane.sort = col;
    Ok(json!({}))
}

pub(super) fn pane_filter(s: &mut Session, p: &Json) -> Result<Json> {
    let side = side(s, p)?;
    s.pane_mut(side).filter = p
        .get("text")
        .and_then(Json::as_str)
        .unwrap_or("")
        .chars()
        .take(256)
        .collect();
    Ok(json!({}))
}
