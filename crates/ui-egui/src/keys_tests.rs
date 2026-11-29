//! Keyboard behaviour, driven through egui_kittest (real key events, no window).

use egui::{Key, Modifiers};
use egui_kittest::Harness;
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

/// egui_kittest checks that every widget has an accessible name when the UI settles
/// (it panics otherwise). Found the unnamed protocol box in the quick-connect bar.
#[test]
fn every_widget_has_an_accessible_name() {
    for scene in ["empty", "main"] {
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
