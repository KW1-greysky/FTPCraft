//! Keyboard behaviour, driven through egui_kittest (real key events, no window).

use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use ftpcraft_engine::Side;
use ftpcraft_i18n::Lang;
use serde_json::json;

use crate::app::{App, Dialog};
use crate::theme::ThemeMode;

fn harness() -> Harness<'static, App> {
    let mut app = App::new(ftpcraft_engine::demo::session(), ThemeMode::Dark, Lang::En);
    app.apply_scene("live");
    app.custom_frame = false;
    Harness::builder()
        .with_size((1440.0, 900.0))
        .build_ui_state(|ui, app: &mut App| app.show(ui), app)
}

fn steps(h: &mut Harness<'static, App>, n: usize) {
    for _ in 0..n {
        h.step();
    }
}

fn select(h: &mut Harness<'static, App>, side: Side, names: &[&str]) {
    let app = h.state_mut();
    app.s.tab.focus = side;
    app.exec(
        "pane.select",
        json!({"side": side, "names": names, "anchor": names.first()}),
    );
    app.cursor[side as usize] = names.first().map(|s| s.to_string());
}

fn selected(h: &Harness<'static, App>, side: Side) -> Vec<String> {
    h.state().s.pane(side).selected.iter().cloned().collect()
}

#[test]
fn delete_key_opens_the_delete_dialog_even_when_a_row_has_focus() {
    let mut h = harness();
    steps(&mut h, 2);
    select(&mut h, Side::Local, &["robots.txt"]);
    // A clicked row keeps egui focus; that must not block the file keys.
    h.ctx.memory_mut(|m| m.request_focus(egui::Id::unique("some row")));
    steps(&mut h, 1);
    h.key_press(Key::Delete);
    steps(&mut h, 2);
    assert!(matches!(h.state().dialog, Some(Dialog::Delete { ref names, .. }) if names == &["robots.txt".to_string()]));
    // Enter confirms the dialog.
    h.key_press(Key::Enter);
    steps(&mut h, 2);
    assert!(h.state().dialog.is_none());
    assert!(!h.state().s.tab.local.listing.iter().any(|e| e.name == "robots.txt"));
}

/// Like the Finder. Plain Backspace still goes one folder up.
#[cfg(target_os = "macos")]
#[test]
fn cmd_backspace_opens_the_delete_dialog() {
    let mut h = harness();
    steps(&mut h, 2);
    select(&mut h, Side::Local, &["robots.txt"]);
    let folder = h.state().s.tab.local.path.clone();
    h.key_press_modifiers(Modifiers::COMMAND, Key::Backspace);
    steps(&mut h, 2);
    assert!(matches!(h.state().dialog, Some(Dialog::Delete { ref names, .. }) if names == &["robots.txt".to_string()]));
    assert_eq!(h.state().s.tab.local.path, folder, "must not also go up");
}

#[test]
fn hidden_files_shortcut_matches_its_label() {
    let mut h = harness();
    steps(&mut h, 2);
    let before = h.state().s.settings.show_hidden;
    let m = if cfg!(target_os = "macos") {
        Modifiers::COMMAND | Modifiers::SHIFT
    } else {
        Modifiers::COMMAND
    };
    h.key_press_modifiers(m, Key::H);
    steps(&mut h, 2);
    assert_ne!(h.state().s.settings.show_hidden, before);
    let label = ftpcraft_engine::cmd::find("view.toggleHidden").and_then(|c| c.shortcut);
    assert_eq!(label.is_some_and(|l| l.contains("Shift")), m.shift);
}

/// egui_kittest checks that every widget has an accessible name when the UI settles
/// (it panics otherwise). Found the unnamed protocol box in the quick-connect bar.
#[test]
fn every_widget_has_an_accessible_name() {
    for scene in ["empty", "main", "preview", "newfile", "pairs", "paireditor", "publish", "syncbrowse"] {
        let mut app = App::new(ftpcraft_engine::demo::session(), ThemeMode::Dark, Lang::En);
        app.apply_scene(scene);
        app.s.transfers.clear();
        app.custom_frame = false;
        let mut h = Harness::builder()
            .with_size((1440.0, 900.0))
            .build_ui_state(|ui, app: &mut App| app.show(ui), app);
        assert!(h.try_run().is_ok(), "{scene}: the UI should settle");
    }
}

/// Issue #5: a right click on the free space of the server list has a menu too; the server
/// rows keep their own.
#[test]
fn server_list_has_a_menu_on_free_space_and_on_rows() {
    let mut h = harness();
    steps(&mut h, 2);
    let pos = egui::pos2(130.0, 780.0);
    h.event(egui::Event::PointerMoved(pos));
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        });
    }
    steps(&mut h, 3);
    assert!(h.query_by_label("New server…").is_some(), "menu on the free space");
    assert!(h.query_by_label("Connect in new tab").is_none());
    h.get_by_label("Import from FileZilla…").click();
    steps(&mut h, 3);
    assert!(
        matches!(h.state().dialog, Some(Dialog::Import(_))),
        "{:?}",
        h.state().dialog.is_some()
    );
    h.state_mut().dialog = None;
    steps(&mut h, 2);

    h.get_by_role_and_label(egui::accesskit::Role::ListBoxOption, "Kundenportal Live")
        .click_secondary();
    steps(&mut h, 3);
    assert!(h.query_by_label("Connect in new tab").is_some(), "the row's own menu");
    assert!(h.query_by_label("Import from FileZilla…").is_none());
}

/// Three tabs (one per server) with the first one active.
fn three_tabs() -> (Harness<'static, App>, Vec<u32>) {
    let mut h = harness();
    h.state_mut().exec("tab.new", json!({"site": 3}));
    h.state_mut().exec("tab.new", json!({"site": 4}));
    let order = h.state().s.tab_order.clone();
    h.state_mut().exec("tab.select", json!({"tab": order[0]}));
    // Let the slide animations of the new tabs settle.
    for _ in 0..20 {
        h.step();
    }
    (h, order)
}

/// Screen rectangles of the tabs, left to right.
fn tab_rects(h: &Harness<'static, App>) -> Vec<egui::Rect> {
    let mut r: Vec<egui::Rect> = h.get_all_by_role(egui::accesskit::Role::Tab).map(|n| n.rect()).collect();
    r.sort_by(|a, b| a.left().total_cmp(&b.left()));
    r
}

/// Press on `from`, move in small steps to `to` (a frame each), then release unless `hold`.
fn drag_pointer(h: &mut Harness<'static, App>, from: egui::Pos2, to: egui::Pos2, hold: bool) {
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    h.event(egui::Event::PointerMoved(from));
    h.step();
    h.event(button(from, true));
    h.step();
    for i in 1..=12 {
        h.event(egui::Event::PointerMoved(from + (to - from) * (i as f32 / 12.0)));
        h.step();
    }
    if !hold {
        h.event(button(to, false));
        h.step();
    }
}

/// Tabs are reordered by dragging: the first tab dropped behind the last ends up last.
#[test]
fn dragging_a_tab_reorders_the_tabs() {
    let (mut h, order) = three_tabs();
    let r = tab_rects(&h);
    assert_eq!(r.len(), 3);
    drag_pointer(&mut h, r[0].center(), r[2].right_center() + egui::vec2(-4.0, 0.0), false);
    assert_eq!(h.state().s.tab_order, vec![order[1], order[2], order[0]]);
    assert_eq!(h.state().s.active_tab, order[0], "the dragged tab stays active");
    assert!(h.state().tab_drag.is_none());

    // Only a little to the right: not past the neighbour's middle, nothing changes.
    for _ in 0..20 {
        h.step();
    }
    let r = tab_rects(&h);
    drag_pointer(&mut h, r[0].center(), r[0].center() + egui::vec2(20.0, 0.0), false);
    assert_eq!(h.state().s.tab_order, vec![order[1], order[2], order[0]]);
}

/// Pressing a tab switches to it at once; dragging it past a neighbour and pressing Esc
/// puts it back.
#[test]
fn pressing_switches_and_esc_cancels_a_tab_drag() {
    let (mut h, order) = three_tabs();
    let r = tab_rects(&h);
    drag_pointer(&mut h, r[2].center(), r[0].left_center() + egui::vec2(6.0, 0.0), true);
    assert_eq!(h.state().s.active_tab, order[2], "switched on press, before release");
    h.key_press(Key::Escape);
    h.step();
    h.event(egui::Event::PointerButton {
        pos: r[0].left_center(),
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    h.step();
    assert_eq!(h.state().s.tab_order, order, "Esc cancelled the move");
    assert!(h.state().tab_drag.is_none());
}

/// Ctrl+Shift+Page Up/Down move the active tab without the mouse.
#[test]
fn keyboard_moves_the_active_tab() {
    let (mut h, order) = three_tabs();
    select(&mut h, Side::Local, &["index.html"]);
    h.key_press_modifiers(Modifiers::CTRL | Modifiers::SHIFT, Key::PageDown);
    steps(&mut h, 2);
    assert_eq!(h.state().s.tab_order, vec![order[1], order[0], order[2]]);
    h.key_press_modifiers(Modifiers::CTRL | Modifiers::SHIFT, Key::PageUp);
    steps(&mut h, 2);
    assert_eq!(h.state().s.tab_order, order);
    assert_eq!(selected(&h, Side::Local), vec!["index.html"], "the file cursor did not page");
}

/// Ctrl+Y links the two folders; opening one then opens the other, Ctrl+Y again unlinks.
#[test]
fn ctrl_y_switches_synchronized_browsing() {
    let mut h = harness();
    steps(&mut h, 2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Y);
    steps(&mut h, 2);
    assert!(h.state().s.tab.sync_browse.is_some());
    h.state_mut()
        .exec("pane.enter", json!({"side": "local", "name": "images"}));
    steps(&mut h, 2);
    assert_eq!(h.state().s.tab.remote.path.to_string(), "/var/www/html/images");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Y);
    steps(&mut h, 2);
    assert!(h.state().s.tab.sync_browse.is_none());
}

/// Space opens the quick preview, arrow keys move it to the next file, Space and Esc close it.
#[test]
fn space_previews_and_the_preview_follows_the_cursor() {
    let mut h = harness();
    steps(&mut h, 2);
    let preview = |h: &Harness<'static, App>| h.state().s.preview.as_ref().map(|p| p.name.clone());
    select(&mut h, Side::Local, &["kontakt.html"]);
    h.key_press(Key::Space);
    steps(&mut h, 2);
    assert_eq!(preview(&h).as_deref(), Some("kontakt.html"));

    h.key_press(Key::ArrowDown);
    steps(&mut h, 2);
    let next = h.state().s.tab.local.anchor.clone();
    assert_ne!(next.as_deref(), Some("kontakt.html"));
    assert_eq!(preview(&h), next, "the preview follows the cursor");

    h.key_press(Key::Space);
    steps(&mut h, 2);
    assert_eq!(preview(&h), None);
    assert_eq!(
        selected(&h, Side::Local),
        next.into_iter().collect::<Vec<_>>(),
        "selection stays"
    );

    h.key_press(Key::Space);
    steps(&mut h, 2);
    assert!(preview(&h).is_some());
    h.key_press(Key::Escape);
    steps(&mut h, 2);
    assert_eq!(preview(&h), None);
    assert_eq!(
        selected(&h, Side::Local).len(),
        1,
        "Esc closed the preview, not the selection"
    );
}

/// Issue #4: Ctrl+Shift+N is "New folder", Ctrl+N "New server"; Ctrl+Shift+C compares
/// (and does not copy a path).
#[test]
fn shift_shortcuts_are_not_taken_by_their_plain_variant() {
    let mut h = harness();
    steps(&mut h, 2);
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::N);
    steps(&mut h, 2);
    assert!(
        matches!(h.state().dialog, Some(Dialog::NewFolder { .. })),
        "{:?}",
        h.state().dialog
    );
    h.state_mut().dialog = None;
    steps(&mut h, 1);

    h.key_press_modifiers(Modifiers::COMMAND, Key::N);
    steps(&mut h, 2);
    assert!(
        matches!(h.state().dialog, Some(Dialog::SiteEditor(_))),
        "{:?}",
        h.state().dialog
    );
    h.state_mut().dialog = None;
    steps(&mut h, 1);

    select(&mut h, Side::Local, &["robots.txt"]);
    h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::C);
    steps(&mut h, 2);
    assert!(h.state().s.compare, "Ctrl+Shift+C switches comparing on");
    assert!(
        !h.state().notice.as_ref().is_some_and(|(n, _)| n.starts_with("Copied")),
        "and copies no path"
    );
}

/// A pointer click at `pos` (real events, so egui decides which widget gets it).
fn click_at(h: &mut Harness<'static, App>, pos: egui::Pos2, button: egui::PointerButton) {
    h.event(egui::Event::PointerMoved(pos));
    steps(h, 1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: Modifiers::NONE,
        });
        steps(h, 1);
    }
    steps(h, 2);
}

/// Issue #2: right click on empty space in a file list opens the folder menu; right click on
/// a file keeps the file menu; a left click on empty space clears the selection.
#[test]
fn right_click_on_empty_space_opens_the_folder_menu() {
    let mut h = harness();
    steps(&mut h, 3);
    let row = h.get_by_label("robots.txt").rect();
    let list_bottom = row.bottom() + 150.0; // well below the last local file
    let empty = egui::pos2(row.center().x, list_bottom);

    click_at(&mut h, empty, egui::PointerButton::Secondary);
    assert!(h.query_by_label_contains("Copy folder path").is_some(), "folder menu");
    assert!(h.query_by_label_contains("Rename…").is_none(), "not the file menu");
    h.key_press(Key::Escape);
    steps(&mut h, 2);

    click_at(&mut h, row.center(), egui::PointerButton::Secondary);
    assert!(
        h.query_by_label_contains("Rename…").is_some(),
        "a file keeps its own menu"
    );
    assert!(h.query_by_label_contains("Copy folder path").is_none());
    // As in any desktop app, a click outside closes an open menu (and does nothing else).
    click_at(&mut h, empty, egui::PointerButton::Primary);
    assert!(h.query_by_label_contains("Rename…").is_none(), "menu closed");

    select(&mut h, Side::Local, &["robots.txt"]);
    steps(&mut h, 1);
    click_at(&mut h, empty, egui::PointerButton::Primary);
    assert!(
        selected(&h, Side::Local).is_empty(),
        "a click on empty space clears the selection"
    );
}

/// Issue #3: a server file's menu offers "Open".
#[test]
fn server_files_can_be_opened_from_the_menu() {
    let mut h = harness();
    steps(&mut h, 3);
    let row = h
        .get_all_by_label("index.html")
        .map(|n| n.rect())
        .fold(None, |a: Option<egui::Rect>, r| {
            Some(a.map_or(r, |a| if r.left() > a.left() { r } else { a }))
        });
    let Some(row) = row else { return };
    click_at(&mut h, row.center(), egui::PointerButton::Secondary);
    assert!(h.query_by_label_contains("Open / edit").is_some());
}

#[test]
fn tab_keys_open_switch_and_close_tabs() {
    let mut h = harness();
    steps(&mut h, 2);
    let first = h.state().s.active_tab;
    h.key_press_modifiers(Modifiers::COMMAND, Key::T);
    steps(&mut h, 2);
    assert_eq!(h.state().s.tabs().len(), 2);
    let second = h.state().s.active_tab;
    assert_ne!(first, second);
    assert!(!h.state().s.is_online(), "new tab starts disconnected");

    h.key_press_modifiers(Modifiers::CTRL, Key::Tab);
    steps(&mut h, 2);
    assert_eq!(h.state().s.active_tab, first);
    assert!(h.state().s.is_online());
    h.key_press_modifiers(Modifiers::CTRL | Modifiers::SHIFT, Key::Tab);
    steps(&mut h, 2);
    assert_eq!(h.state().s.active_tab, second);

    // Not while a dialog is open: its action belongs to the tab it was opened in.
    h.state_mut().run("app.settings");
    h.key_press_modifiers(Modifiers::COMMAND, Key::W);
    steps(&mut h, 2);
    assert_eq!(h.state().s.tabs().len(), 2);
    h.state_mut().dialog = None;

    h.key_press_modifiers(Modifiers::COMMAND, Key::W);
    steps(&mut h, 2);
    assert_eq!(h.state().s.tabs().len(), 1);
    assert_eq!(h.state().s.active_tab, first);
}

#[test]
fn arrows_move_and_shift_extends_the_selection() {
    let mut h = harness();
    steps(&mut h, 2);
    select(&mut h, Side::Local, &["assets"]);
    h.key_press(Key::ArrowDown);
    steps(&mut h, 1);
    assert_eq!(selected(&h, Side::Local), ["images"]);
    h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowDown);
    h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowDown);
    steps(&mut h, 1);
    assert_eq!(selected(&h, Side::Local).len(), 3, "images + two more");
    h.key_press(Key::End);
    steps(&mut h, 1);
    assert_eq!(selected(&h, Side::Local).len(), 1);
    h.key_press(Key::Escape);
    steps(&mut h, 1);
    assert!(selected(&h, Side::Local).is_empty());
}

#[test]
fn enter_opens_folders_and_backspace_goes_back_up() {
    let mut h = harness();
    steps(&mut h, 2);
    select(&mut h, Side::Local, &["assets"]);
    h.key_press(Key::Enter);
    steps(&mut h, 1);
    assert!(h.state().s.tab.local.path.to_string().ends_with("/assets"));
    h.key_press(Key::Backspace);
    steps(&mut h, 1);
    assert!(h.state().s.tab.local.path.to_string().ends_with("/kundenportal"));
    assert_eq!(
        selected(&h, Side::Local),
        ["assets"],
        "the folder we came from is selected"
    );
}

#[test]
fn tab_switches_panes_and_letters_jump_to_names() {
    let mut h = harness();
    steps(&mut h, 2);
    h.state_mut().s.tab.focus = Side::Local;
    h.key_press(Key::Tab);
    steps(&mut h, 1);
    assert_eq!(h.state().s.tab.focus, Side::Remote);
    h.event(egui::Event::Text("fav".into()));
    steps(&mut h, 1);
    assert_eq!(selected(&h, Side::Remote), ["favicon.ico"]);
}

#[test]
fn f2_and_f7_open_their_dialogs() {
    let mut h = harness();
    steps(&mut h, 2);
    select(&mut h, Side::Local, &["robots.txt"]);
    h.key_press(Key::F2);
    steps(&mut h, 1);
    assert!(matches!(h.state().dialog, Some(Dialog::Rename { .. })));
    h.key_press(Key::Escape);
    steps(&mut h, 2);
    assert!(h.state().dialog.is_none(), "Esc closes the dialog");
    h.key_press(Key::F7);
    steps(&mut h, 1);
    assert!(matches!(h.state().dialog, Some(Dialog::NewFolder { .. })));
}

#[test]
fn shift_f4_opens_new_file_and_creates_it() {
    let mut h = harness();
    steps(&mut h, 2);
    h.key_press_modifiers(Modifiers::SHIFT, Key::F4);
    steps(&mut h, 2);
    assert!(
        matches!(h.state().dialog, Some(Dialog::NewFile { .. })),
        "Shift+F4 is New file, not Edit: {:?}",
        h.state().dialog
    );
    h.key_press(Key::Enter);
    steps(&mut h, 2);
    assert!(h.state().dialog.is_none(), "Enter creates and closes");
    let local = &h.state().s.tab.local;
    let name = ftpcraft_i18n::tr("new.txt");
    assert!(local.listing.iter().any(|e| e.name == name && e.size == 0));
    // The same name again: the dialog says so and creating is not possible.
    h.key_press_modifiers(Modifiers::SHIFT, Key::F4);
    steps(&mut h, 2);
    h.key_press(Key::Enter);
    steps(&mut h, 2);
    assert!(matches!(h.state().dialog, Some(Dialog::NewFile { .. })), "still open");
}

#[test]
fn pair_editor_saves_and_goes_back_to_the_list() {
    let mut app = App::new(ftpcraft_engine::demo::session(), ThemeMode::Dark, Lang::En);
    app.apply_scene("paireditor");
    app.custom_frame = false;
    let mut h = Harness::builder()
        .with_size((1440.0, 900.0))
        .build_ui_state(|ui, app: &mut App| app.show(ui), app);
    steps(&mut h, 2);
    if let Some(Dialog::PairEditor(d)) = &mut h.state_mut().dialog {
        d.name = "Images".into();
        d.exclude = "*.psd, *.tmp".into();
    }
    steps(&mut h, 1);
    h.get_by_label("Save").click();
    steps(&mut h, 3);
    assert!(
        matches!(h.state().dialog, Some(Dialog::Pairs { .. })),
        "{:?}",
        h.state().dialog
    );
    let site = h.state().tab_site_id().unwrap_or(0);
    let pair = h.state().pairs_of(site).into_iter().find(|p| p.id == 2);
    assert_eq!(pair.as_ref().map(|p| p.name.as_str()), Some("Images"));
    assert_eq!(
        pair.and_then(|p| p.exclude),
        Some(vec!["*.psd".to_string(), "*.tmp".to_string()])
    );
}

/// Issue #9: the log shows the newest line, also after another list was open in its place and
/// while new lines arrive. Someone who scrolled up to read stays there.
#[test]
fn the_log_shows_the_newest_line() {
    use crate::app::BottomTab;
    fn add(h: &mut Harness<'static, App>, range: std::ops::Range<usize>) {
        for i in range {
            h.state_mut()
                .s
                .log(ftpcraft_engine::LogKind::Info, format!("line-{i:04}"));
        }
        steps(h, 4);
    }
    fn shows(h: &Harness<'static, App>, i: usize) -> bool {
        h.query_by_label_contains(&format!("line-{i:04}")).is_some()
    }
    let mut h = harness();
    // A queue long enough to scroll, resting at its top.
    let app = h.state_mut();
    app.s.queue_paused = true;
    let first = app.s.transfers.first().cloned();
    assert!(first.is_some(), "the scene has transfers");
    let Some(first) = first else { return };
    app.s.transfers = (0..60)
        .map(|i| ftpcraft_engine::Transfer {
            id: 9_000 + i,
            state: ftpcraft_engine::TState::Queued,
            ..first.clone()
        })
        .collect();
    app.s.log.clear();
    app.tab = BottomTab::Queue;
    add(&mut h, 0..300);

    h.state_mut().tab = BottomTab::Log;
    steps(&mut h, 4);
    assert!(shows(&h, 299) && !shows(&h, 0), "opens at the newest line");
    add(&mut h, 300..320);
    assert!(shows(&h, 319), "follows new lines");

    h.state_mut().tab = BottomTab::Queue;
    add(&mut h, 320..400);
    h.state_mut().tab = BottomTab::Log;
    steps(&mut h, 4);
    assert!(shows(&h, 399), "still at the newest line after switching tabs");

    let line = h.get_by_label_contains("line-0399").rect().center();
    h.event(egui::Event::PointerMoved(line));
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, 1_000.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Trackpad,
        modifiers: Modifiers::NONE,
    });
    steps(&mut h, 30);
    assert!(!shows(&h, 399), "scrolled up");
    add(&mut h, 400..420);
    assert!(!shows(&h, 419), "new lines do not pull the reader down");
}

/// Issue #10: a drop on a folder row goes into that folder, on ".." into the parent folder,
/// anywhere else into the open folder. Names that exist in the folder are asked about.
#[test]
fn dropping_on_a_folder_transfers_into_it() {
    let mut h = harness();
    steps(&mut h, 4);
    h.state_mut().s.queue_paused = true;
    let local = h.state().s.visible(Side::Local);
    let remote = h.state().s.visible(Side::Remote);
    let folder = local.iter().find(|e| e.is_dir()).map(|e| e.name.clone());
    let only_remote = |e: &&ftpcraft_core::Entry| !e.is_dir() && !local.iter().any(|l| l.name == e.name);
    let file = remote.iter().find(only_remote).map(|e| e.name.clone());
    assert!(folder.is_some() && file.is_some());
    let (Some(folder), Some(file)) = (folder, file) else { return };
    // List rows are wide; the same name elsewhere (sidebar, breadcrumbs) is not.
    let row = |h: &Harness<'static, App>, side: Side, name: &str| {
        let all = h.query_all_by_label(name).map(|n| n.rect());
        let mut r: Vec<egui::Rect> = all.filter(|r| r.width() > 200.0).collect();
        r.sort_by(|a, b| a.left().total_cmp(&b.left()));
        let r = if side == Side::Local { r.first() } else { r.last() };
        r.map(|r| r.center()).unwrap_or_default()
    };
    let open = h.state().s.tab.local.path.clone();
    let last = |h: &Harness<'static, App>| h.state().s.transfers.last().map(|t| t.to_dir.to_string());
    let from = row(&h, Side::Remote, &file);

    let to = row(&h, Side::Local, &folder);
    drag_pointer(&mut h, from, to, false);
    steps(&mut h, 2);
    let into = open.join(&folder).map(|p| p.to_string()).ok();
    assert_eq!(last(&h), into);

    let to = row(&h, Side::Local, "Parent folder");
    drag_pointer(&mut h, from, to, false);
    steps(&mut h, 2);
    assert_eq!(last(&h), open.parent().map(|p| p.to_string()));

    let to = row(&h, Side::Local, "robots.txt");
    drag_pointer(&mut h, from, to, false);
    steps(&mut h, 2);
    assert_eq!(last(&h), Some(open.to_string()));

    // Let the first one arrive, then drop the same file on the folder again.
    h.state_mut().s.queue_paused = false;
    for _ in 0..80 {
        h.state_mut().s.tick(0.1);
    }
    steps(&mut h, 2);
    let to = row(&h, Side::Local, &folder);
    let n = h.state().s.transfers.len();
    drag_pointer(&mut h, from, to, false);
    steps(&mut h, 2);
    assert_eq!(h.state().s.transfers.len(), n, "nothing is replaced unasked");
    let place = match &h.state().dialog {
        Some(Dialog::Conflict { place: Some(p), .. }) => Some((p.to.clone(), p.existing.len())),
        _ => None,
    };
    assert_eq!(place, into.clone().map(|p| (p, 1)));
    h.key_press(Key::Enter);
    steps(&mut h, 2);
    assert!(h.state().dialog.is_none());
    assert_eq!((h.state().s.transfers.len(), last(&h)), (n + 1, into));
}

/// Issue #7: the extra mouse buttons go back and forward in the pane under the pointer, and
/// do nothing while a dialog is open.
#[test]
fn mouse_buttons_go_back_and_forward() {
    use egui::PointerButton::{Extra1, Extra2};
    let mut h = harness();
    steps(&mut h, 3);
    let path = |h: &Harness<'static, App>, side: Side| h.state().s.pane(side).path.to_string();
    let start = [path(&h, Side::Local), path(&h, Side::Remote)];
    let at = |h: &Harness<'static, App>, side: Side| {
        let all = h.get_all_by_label("Parent folder").map(|n| n.rect().center());
        let mut all: Vec<egui::Pos2> = all.collect();
        all.sort_by(|a, b| a.x.total_cmp(&b.x));
        let pos = if side == Side::Local { all.first() } else { all.last() };
        pos.copied().unwrap_or_default()
    };
    let points = [at(&h, Side::Local), at(&h, Side::Remote)];
    for side in [Side::Local, Side::Remote] {
        h.state_mut().exec("pane.enter", json!({"side": side, "name": "assets"}));
    }
    steps(&mut h, 2);
    let inside = [path(&h, Side::Local), path(&h, Side::Remote)];
    assert!(inside[0] != start[0] && inside[1] != start[1]);

    // The focus is on the left; the pointer decides.
    h.state_mut().focus(Side::Local);
    click_at(&mut h, points[1], Extra1);
    assert_eq!([path(&h, Side::Local), path(&h, Side::Remote)], [inside[0].clone(), start[1].clone()]);
    click_at(&mut h, points[1], Extra2);
    assert_eq!(path(&h, Side::Remote), inside[1]);

    h.state_mut().dialog = Some(Dialog::About);
    click_at(&mut h, points[0], Extra1);
    assert_eq!(path(&h, Side::Local), inside[0], "blocked by the dialog");
    h.state_mut().dialog = None;
    click_at(&mut h, points[0], Extra1);
    assert_eq!(path(&h, Side::Local), start[0]);
    // Nothing further back: one level up, and forward returns. The same with the keyboard.
    let above = |p: &str| start[0].starts_with(p) && start[0] != p;
    click_at(&mut h, points[0], Extra1);
    assert!(above(&path(&h, Side::Local)));
    click_at(&mut h, points[0], Extra2);
    assert_eq!(path(&h, Side::Local), start[0]);

    // The same with two fingers on a trackpad: left is forward, right is back.
    let swipe = |h: &mut Harness<'static, App>, x: f32| {
        use egui::TouchPhase::{End, Move, Start};
        for (x, phase) in [(0.0, Start), (x, Move), (x, Move), (x, Move), (0.0, End)] {
            h.event(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(x, 0.0),
                phase,
                source: egui::MouseWheelSource::Trackpad,
                modifiers: Modifiers::NONE,
            });
            h.step();
        }
    };
    swipe(&mut h, -40.0);
    assert_eq!(path(&h, Side::Local), inside[0]);
    h.state_mut().dialog = Some(Dialog::About);
    swipe(&mut h, 40.0);
    assert_eq!(path(&h, Side::Local), inside[0], "blocked by the dialog");
    h.state_mut().dialog = None;
    swipe(&mut h, 40.0);
    assert_eq!(path(&h, Side::Local), start[0]);

    // No history left: swiping back climbs up to the root and stays there, forward returns.
    let mut folders = vec![start[0].clone()];
    while path(&h, Side::Local) != "/" && folders.len() < 20 {
        swipe(&mut h, 40.0);
        let now = path(&h, Side::Local);
        assert!(folders.last().is_some_and(|f| f.starts_with(&now) && *f != now), "{now}");
        folders.push(now);
    }
    assert!(folders.len() > 2);
    swipe(&mut h, 40.0);
    assert_eq!(path(&h, Side::Local), "/");
    folders.pop();
    for f in folders.iter().rev() {
        swipe(&mut h, -40.0);
        assert_eq!(&path(&h, Side::Local), f);
    }

    // Nothing done yet: forward does nothing, back goes up.
    let mut h = harness();
    steps(&mut h, 3);
    click_at(&mut h, points[0], Extra2);
    swipe(&mut h, -40.0);
    assert_eq!(path(&h, Side::Local), start[0]);
    swipe(&mut h, 40.0);
    assert!(above(&path(&h, Side::Local)));

    let mut h = harness();
    steps(&mut h, 3);
    h.state_mut().focus(Side::Local);
    h.key_press_modifiers(Modifiers::ALT, Key::ArrowRight);
    steps(&mut h, 2);
    assert_eq!(path(&h, Side::Local), start[0]);
    h.key_press_modifiers(Modifiers::ALT, Key::ArrowLeft);
    steps(&mut h, 2);
    assert!(above(&path(&h, Side::Local)));
}

/// Issue #6: right click on a waiting transfer sets its priority; the list shows the order in
/// which transfers start, and the buttons in the row still work.
#[test]
fn queue_rows_offer_a_priority() {
    let mut h = harness();
    h.state_mut().s.queue_paused = true;
    steps(&mut h, 3);
    let row = |h: &Harness<'static, App>| h.get_by_label_contains("robots.txt » ").rect();
    let before = row(&h);
    click_at(&mut h, before.center(), egui::PointerButton::Secondary);
    h.get_by_label("High").click();
    steps(&mut h, 3);
    let robots = |h: &Harness<'static, App>| {
        let mut all = h.state().s.transfers.iter();
        all.find(|t| t.name == "robots.txt").cloned()
    };
    assert_eq!(robots(&h).map(|t| t.priority), Some(ftpcraft_engine::Priority::High));
    let after = row(&h);
    assert!(after.top() < before.top(), "moved up in the list");

    click_at(&mut h, after.right_center() - egui::vec2(22.0, 0.0), egui::PointerButton::Primary);
    assert!(robots(&h).is_none(), "cancelled with its button");
}

/// Issue #13: the typed path field closes on Enter (and opens the path), on a click elsewhere
/// and on Escape.
#[test]
fn path_field_lets_go_of_focus() {
    let mut h = harness();
    steps(&mut h, 3);
    let id = egui::Id::unique(("path_edit_text", Side::Local as u8));
    let start = h.state().s.tab.local.path.clone();
    let assets = start.join("assets").map(|p| p.to_string()).unwrap_or_default();
    let open = |h: &mut Harness<'static, App>, text: &str| {
        h.ctx.data_mut(|d| d.insert_temp(id, text.to_string()));
        steps(h, 3);
        assert!(h.ctx.memory(|m| m.focused()).is_some(), "the field takes focus");
    };
    let editing = |h: &Harness<'static, App>| h.ctx.data(|d| d.get_temp::<String>(id)).is_some();

    open(&mut h, &assets);
    h.key_press(Key::Enter);
    steps(&mut h, 3);
    assert!(!editing(&h), "Enter closes the field");
    assert_eq!(h.state().s.tab.local.path.to_string(), assets);

    open(&mut h, &start.to_string());
    let outside = h
        .get_all_by_label("Parent folder")
        .map(|n| n.rect().center())
        .min_by(|a, b| a.x.total_cmp(&b.x))
        .unwrap_or_default();
    click_at(&mut h, outside, egui::PointerButton::Primary);
    steps(&mut h, 3);
    assert!(!editing(&h), "a click elsewhere closes the field");
    assert_eq!(h.state().s.tab.local.path.to_string(), assets, "without opening the text");

    open(&mut h, &start.to_string());
    h.key_press(Key::Escape);
    steps(&mut h, 3);
    assert!(!editing(&h), "Escape closes the field");
    assert_eq!(h.state().s.tab.local.path.to_string(), assets);
}
