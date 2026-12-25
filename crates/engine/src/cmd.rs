//! Command registry. Ids are `area.action`; params and results are JSON so the GUI, the CLI
//! and the MCP server share one interface. `ftpcraft-cli commands` prints this table.

use ftpcraft_core::{AuthKind, Entry, Protocol, Site, VPath, validate_name};
use ftpcraft_i18n::{tr, trf};
use ftpcraft_protocol::{Auth, ConnectSpec};
use serde::Serialize;
use serde_json::{Value as Json, json};

use crate::remote::{ChmodScope, Op, Worker};
use crate::{
    After, ConflictChoice, Conn, ConnectCtx, Copy, Direction, EngineError, Event, Hist, LogKind, Pending, Priority,
    Result, Session, Side, SortCol, TState, Transfer, demo, err,
};
use ftpcraft_vfs::LocalFs;

pub type Run = fn(&mut Session, &Json) -> Result<Json>;
pub type Enabled = fn(&Session) -> std::result::Result<(), String>;

pub struct CommandSpec {
    pub id: &'static str,
    /// English label; translate with `tr` for display.
    pub label: &'static str,
    /// Portable shortcut notation; `Cmd` is ⌘ on macOS and Ctrl elsewhere.
    pub shortcut: Option<&'static str>,
    /// Parameters, for humans and agents.
    pub params: &'static str,
    /// Shown in the command palette (only commands that work without params).
    pub palette: bool,
    pub enabled: Enabled,
    pub run: Run,
}

#[derive(Clone, Debug, Serialize)]
pub struct CommandInfo {
    pub id: &'static str,
    pub label: &'static str,
    pub shortcut: Option<&'static str>,
    pub params: &'static str,
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disabled_reason: Option<String>,
}

impl CommandSpec {
    pub fn info(&self, s: &Session) -> CommandInfo {
        let e = (self.enabled)(s);
        CommandInfo {
            id: self.id,
            label: self.label,
            shortcut: self.shortcut,
            params: self.params,
            enabled: e.is_ok(),
            disabled_reason: e.err(),
        }
    }
}

pub fn find(id: &str) -> Option<&'static CommandSpec> {
    COMMANDS.iter().find(|c| c.id == id)
}

// ---- enabled checks ----------------------------------------------------------------------

fn always(_: &Session) -> std::result::Result<(), String> {
    Ok(())
}

fn online(s: &Session) -> std::result::Result<(), String> {
    if s.is_online() {
        Ok(())
    } else {
        Err(tr("Not connected").into())
    }
}

/// Also while an automatic reconnect is planned (disconnecting cancels it).
fn connected_or_connecting(s: &Session) -> std::result::Result<(), String> {
    if matches!(s.tab.conn, Conn::Off) && s.tab.waiting_reconnect().is_none() {
        Err(tr("Not connected").into())
    } else {
        Ok(())
    }
}

/// Nothing is asked from GitHub before the user answered the question in the window.
fn can_check_updates(s: &Session) -> std::result::Result<(), String> {
    if s.demo {
        Err(tr("Not available in the demo").into())
    } else if s.update.prefs.consent.is_none() {
        Err(tr("First answer the update question in the FTPCraft window").into())
    } else if s.update_running() {
        Err(tr("Already checking").into())
    } else if s.update_installing() {
        Err(tr("An update is being installed").into())
    } else {
        Ok(())
    }
}

fn update_found(s: &Session) -> std::result::Result<(), String> {
    match s.update.status {
        crate::UpdateStatus::Available { .. } => Ok(()),
        _ => Err(tr("No update was found").into()),
    }
}

// ---- param helpers -----------------------------------------------------------------------

pub(crate) fn side(s: &Session, p: &Json) -> Result<Side> {
    match p.get("side") {
        None | Some(Json::Null) => Ok(s.tab.focus),
        Some(v) => serde_json::from_value(v.clone())
            .map_err(|_| crate::EngineError(tr("side must be \"local\" or \"remote\"").into())),
    }
}

pub(crate) fn req_str<'a>(p: &'a Json, key: &str) -> Result<&'a str> {
    p.get(key)
        .and_then(Json::as_str)
        .ok_or_else(|| crate::EngineError(trf("Missing parameter: {name}", &[("name", key)])))
}

pub(crate) fn req_u64(p: &Json, key: &str) -> Result<u64> {
    p.get(key)
        .and_then(Json::as_u64)
        .ok_or_else(|| crate::EngineError(trf("Missing parameter: {name}", &[("name", key)])))
}

/// `names` param, or the pane's selection.
fn names(s: &Session, p: &Json, side: Side) -> Vec<String> {
    match p.get("names").and_then(Json::as_array) {
        Some(a) => a.iter().filter_map(|v| v.as_str().map(String::from)).collect(),
        None => s.pane(side).selected.iter().cloned().collect(),
    }
}

fn need_side(s: &Session, side: Side) -> Result<()> {
    if side == Side::Remote && !s.is_online() {
        err(tr("Not connected"))
    } else {
        Ok(())
    }
}

fn log_remote(s: &mut Session, side: Side, line: String) {
    if side == Side::Remote {
        s.log(LogKind::Command, line);
    }
}

// ---- handlers, one file per area -----------------------------------------------------------

mod files;
mod pane;
mod queue;
mod settings;
mod site;
mod tabs;

pub(crate) use site::{connect_site, persist_sites, secret_key};

use files::*;
use pane::*;
pub(crate) use queue::finish_copy;
use queue::*;
use settings::*;
use site::*;
use tabs::*;

macro_rules! spec {
    ($id:literal, $label:literal, $shortcut:expr, $params:literal, $palette:literal, $enabled:path, $run:path) => {
        CommandSpec {
            id: $id,
            label: $label,
            shortcut: $shortcut,
            params: $params,
            palette: $palette,
            enabled: $enabled,
            run: $run,
        }
    };
}

pub static COMMANDS: &[CommandSpec] = &[
    spec!(
        "site.connect",
        "Connect",
        None,
        "{id, trust?: \"once\"|\"remember\"}",
        false,
        always,
        site_connect
    ),
    spec!(
        "site.quickConnect",
        "Quick connect",
        None,
        "{host, protocol?, user?, port?, trust?}",
        false,
        always,
        site_quick_connect
    ),
    spec!(
        "site.disconnect",
        "Disconnect",
        Some("Cmd+D"),
        "{}",
        true,
        connected_or_connecting,
        disconnect
    ),
    spec!(
        "site.reconnect",
        "Reconnect",
        Some("Cmd+R"),
        "{}",
        true,
        always,
        reconnect
    ),
    spec!(
        "tab.new",
        "New tab",
        Some("Cmd+T"),
        "{site?: id to connect}",
        true,
        always,
        tab_new
    ),
    spec!(
        "tab.close",
        "Close tab",
        Some("Cmd+W"),
        "{tab?}",
        true,
        always,
        tab_close
    ),
    spec!("tab.select", "Switch to tab", None, "{tab}", false, always, tab_select),
    spec!(
        "tab.next",
        "Next tab",
        Some("Ctrl+Tab"),
        "{}",
        true,
        several_tabs,
        tab_next
    ),
    spec!(
        "tab.previous",
        "Previous tab",
        Some("Ctrl+Shift+Tab"),
        "{}",
        true,
        several_tabs,
        tab_prev
    ),
    spec!(
        "tab.move",
        "Move tab",
        None,
        "{tab?, to?: index, by?: steps}",
        false,
        always,
        tab_move
    ),
    spec!(
        "tab.moveLeft",
        "Move tab left",
        Some("Ctrl+Shift+PageUp"),
        "{}",
        true,
        several_tabs,
        tab_move_left
    ),
    spec!(
        "tab.moveRight",
        "Move tab right",
        Some("Ctrl+Shift+PageDown"),
        "{}",
        true,
        several_tabs,
        tab_move_right
    ),
    spec!("tab.list", "List tabs", None, "{}", false, always, tab_list),
    spec!("site.save", "Save server", None, "{site}", false, always, site_save),
    spec!("site.delete", "Delete server", None, "{id}", false, always, site_delete),
    spec!(
        "site.duplicate",
        "Duplicate server",
        None,
        "{id}",
        false,
        always,
        site_duplicate
    ),
    spec!("site.select", "Select server", None, "{id}", false, always, site_select),
    spec!("site.list", "List servers", None, "{}", false, always, site_list),
    spec!(
        "site.importFind",
        "Find FileZilla server lists",
        None,
        "{}",
        false,
        always,
        crate::filezilla::import_find
    ),
    spec!(
        "site.importPreview",
        "Preview FileZilla import",
        None,
        "{path}",
        false,
        always,
        crate::filezilla::import_preview
    ),
    spec!(
        "site.import",
        "Import servers from FileZilla",
        None,
        "{path, items?: [index], passwords?: bool}",
        false,
        always,
        crate::filezilla::import
    ),
    spec!(
        "pane.open",
        "Open folder",
        None,
        "{side?, path}",
        false,
        always,
        pane_open
    ),
    spec!(
        "pane.enter",
        "Open subfolder",
        None,
        "{side?, name}",
        false,
        always,
        pane_enter
    ),
    spec!(
        "pane.up",
        "Parent folder",
        Some("Backspace"),
        "{side?}",
        true,
        always,
        pane_up
    ),
    spec!(
        "pane.back",
        "Back",
        Some("Alt+Left"),
        "{side?, orUp?: one level up if there is no history}",
        true,
        always,
        pane_back
    ),
    spec!(
        "pane.forward",
        "Forward",
        Some("Alt+Right"),
        "{side?}",
        true,
        always,
        pane_forward
    ),
    spec!(
        "pane.refresh",
        "Refresh",
        Some("F5"),
        "{side?}",
        true,
        always,
        pane_refresh
    ),
    spec!("pane.list", "List folder", None, "{side?}", false, always, pane_list),
    spec!(
        "pane.select",
        "Select",
        None,
        "{side?, names, anchor?}",
        false,
        always,
        pane_select
    ),
    spec!("pane.focus", "Focus pane", None, "{side}", false, always, pane_focus),
    spec!(
        "pane.sort",
        "Sort",
        None,
        "{side?, column, ascending?}",
        false,
        always,
        pane_sort
    ),
    spec!(
        "pane.filter",
        "Filter",
        None,
        "{side?, text}",
        false,
        always,
        pane_filter
    ),
    spec!(
        "file.mkdir",
        "New folder",
        Some("Cmd+Shift+N"),
        "{side?, name}",
        false,
        always,
        file_mkdir
    ),
    spec!(
        "pair.list",
        "List folder pairs",
        None,
        "{site?}",
        false,
        always,
        crate::pairs::pair_list
    ),
    spec!(
        "pair.save",
        "Save folder pair",
        None,
        "{site?, pair: {id?, name?, local, remote, exclude?, sizesOnly?, delete?, openOnConnect?}}",
        false,
        always,
        crate::pairs::pair_save
    ),
    spec!(
        "pair.saveCurrent",
        "Save current folders as folder pair",
        None,
        "{name?, exclude?, sizesOnly?, delete?, openOnConnect?}",
        false,
        online,
        crate::pairs::pair_save_current
    ),
    spec!(
        "pair.delete",
        "Delete folder pair",
        None,
        "{site?, id}",
        false,
        always,
        crate::pairs::pair_delete
    ),
    spec!(
        "pair.open",
        "Open folder pair",
        None,
        "{id}",
        false,
        online,
        crate::pairs::pair_open
    ),
    spec!(
        "pair.publish",
        "Publish folder pair",
        None,
        "{id}",
        false,
        online,
        crate::pairs::pair_publish
    ),
    spec!(
        "file.create",
        "New file",
        Some("Shift+F4"),
        "{side?, name, open?}",
        false,
        always,
        file_create
    ),
    spec!(
        "file.open",
        "Open with default program",
        None,
        "{side?: local, name?}",
        true,
        always,
        file_open
    ),
    spec!(
        "file.reveal",
        "Show in file manager",
        None,
        "{side?: local, name?, folder?}",
        true,
        always,
        file_reveal
    ),
    spec!(
        "file.rename",
        "Rename",
        Some("F2"),
        "{side?, from, to}",
        false,
        always,
        file_rename
    ),
    spec!(
        "file.delete",
        "Delete",
        Some("Del"),
        "{side?, names?}",
        false,
        always,
        file_delete
    ),
    spec!(
        "file.chmod",
        "Change permissions",
        None,
        "{side?, name, mode, recursive?, apply?: all|files|dirs}",
        false,
        always,
        file_chmod
    ),
    spec!(
        "compare.toggle",
        "Compare folders",
        Some("Cmd+Shift+C"),
        "{on?}",
        true,
        always,
        crate::compare::compare_toggle
    ),
    spec!(
        "compare.onlyDifferences",
        "Show only differences",
        None,
        "{on?}",
        true,
        always,
        crate::compare::compare_only_differences
    ),
    spec!(
        "browse.sync",
        "Synchronized browsing",
        Some("Cmd+Y"),
        "{on?}",
        true,
        always,
        crate::browse::browse_sync
    ),
    spec!(
        "compare.list",
        "List folder differences",
        None,
        "{}",
        false,
        online,
        crate::compare::compare_list
    ),
    spec!(
        "sync.plan",
        "Compare for sync",
        None,
        "{direction: upload|download, mode?: time|size, delete?, exclude?: [names]}",
        false,
        online,
        crate::sync::sync_plan
    ),
    spec!(
        "sync.show",
        "Show sync plan",
        None,
        "{id}",
        false,
        always,
        crate::sync::sync_show
    ),
    spec!(
        "sync.run",
        "Run sync plan",
        None,
        "{id, items?: [index], allowDelete?}",
        false,
        online,
        crate::sync::sync_run
    ),
    spec!(
        "file.edit",
        "Edit file",
        Some("F4"),
        "{name?}",
        true,
        online,
        crate::edit::file_edit
    ),
    spec!(
        "file.preview",
        "Preview",
        Some("Space"),
        "{side?, name?}",
        true,
        always,
        crate::preview::file_preview
    ),
    spec!(
        "preview.show",
        "Show preview content",
        None,
        "{}",
        false,
        always,
        crate::preview::preview_show
    ),
    spec!(
        "preview.close",
        "Close preview",
        None,
        "{}",
        false,
        always,
        crate::preview::preview_close
    ),
    spec!(
        "edit.open",
        "Open edited file again",
        None,
        "{id}",
        false,
        always,
        crate::edit::edit_open
    ),
    spec!(
        "edit.upload",
        "Upload edited file now",
        None,
        "{id}",
        false,
        always,
        crate::edit::edit_upload
    ),
    spec!(
        "edit.resolve",
        "Resolve edit conflict",
        None,
        "{id, choice: overwrite|reload}",
        false,
        always,
        crate::edit::edit_resolve
    ),
    spec!(
        "edit.stop",
        "Stop editing",
        None,
        "{id, force?}",
        false,
        always,
        crate::edit::edit_stop
    ),
    spec!(
        "edit.list",
        "List edited files",
        None,
        "{}",
        false,
        always,
        crate::edit::edit_list
    ),
    spec!(
        "transfer.upload",
        "Upload selection",
        None,
        "{names?, to?: folder}",
        true,
        online,
        transfer_upload
    ),
    spec!(
        "transfer.download",
        "Download selection",
        None,
        "{names?, to?: folder}",
        true,
        online,
        transfer_download
    ),
    spec!(
        "vault.status",
        "Password vault status",
        None,
        "{}",
        false,
        always,
        vault_status
    ),
    spec!(
        "vault.create",
        "Create password vault",
        None,
        "{password}",
        false,
        always,
        vault_create
    ),
    spec!(
        "vault.unlock",
        "Unlock password vault",
        None,
        "{password}",
        false,
        always,
        vault_unlock
    ),
    spec!(
        "vault.lock",
        "Lock password vault",
        None,
        "{}",
        true,
        always,
        vault_lock
    ),
    spec!(
        "vault.changePassword",
        "Change master password",
        None,
        "{password}",
        false,
        always,
        vault_change
    ),
    spec!(
        "transfer.uploadPaths",
        "Upload files from the computer",
        None,
        "{paths}",
        false,
        online,
        transfer_upload_paths
    ),
    spec!(
        "transfer.resolve",
        "Resolve conflicts",
        None,
        "{side, names, choice, to?: folder, source?: folder}",
        false,
        online,
        transfer_resolve
    ),
    spec!("queue.pauseAll", "Pause all", None, "{}", true, always, queue_pause_all),
    spec!(
        "queue.resumeAll",
        "Resume all",
        None,
        "{}",
        true,
        always,
        queue_resume_all
    ),
    spec!(
        "queue.retryFailed",
        "Retry failed",
        None,
        "{}",
        true,
        always,
        queue_retry_failed
    ),
    spec!(
        "queue.clearDone",
        "Clear finished",
        None,
        "{}",
        true,
        always,
        queue_clear_done
    ),
    spec!(
        "queue.pause",
        "Pause transfer",
        None,
        "{id}",
        false,
        always,
        queue_pause
    ),
    spec!(
        "queue.resume",
        "Resume transfer",
        None,
        "{id}",
        false,
        always,
        queue_resume
    ),
    spec!(
        "queue.retry",
        "Retry transfer",
        None,
        "{id}",
        false,
        always,
        queue_retry
    ),
    spec!(
        "queue.cancel",
        "Cancel transfer",
        None,
        "{id}",
        false,
        always,
        queue_cancel
    ),
    spec!(
        "queue.setPriority",
        "Set priority",
        None,
        "{id, priority: high|normal|low}",
        false,
        always,
        queue_set_priority
    ),
    spec!("queue.list", "List transfers", None, "{}", false, always, queue_list),
    spec!(
        "view.toggleHidden",
        "Show hidden files",
        // macOS itself takes Cmd+H ("Hide FTPCraft").
        Some(if cfg!(target_os = "macos") {
            "Cmd+Shift+H"
        } else {
            "Cmd+H"
        }),
        "{}",
        true,
        always,
        toggle_hidden
    ),
    spec!(
        "settings.set",
        "Change settings",
        None,
        "{parallel?, showHidden?, confirmDelete?, conflictDefault?, passwordStore?, editor?, editMaxMb?, syncExclude?, mcpSyncRun?}",
        false,
        always,
        settings_set
    ),
    spec!(
        "update.check",
        "Check for updates",
        None,
        "{}",
        true,
        can_check_updates,
        update_check
    ),
    spec!(
        "update.status",
        "Update status",
        None,
        "{}",
        false,
        always,
        update_status
    ),
    spec!(
        "update.skip",
        "Skip this version",
        None,
        "{}",
        false,
        update_found,
        update_skip
    ),
    spec!("log.clear", "Clear log", None, "{}", false, always, log_clear),
    spec!(
        "session.state",
        "Session state",
        None,
        "{}",
        false,
        always,
        session_state
    ),
];
