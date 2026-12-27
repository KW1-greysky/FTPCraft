//! Main window: title bar with menus, quick connect, server sidebar, two file panes,
//! transfer queue and status bar.

use egui::{
    Align, Align2, Color32, CornerRadius, FontId, Id, Key, KeyboardShortcut, Layout, Margin, Modifiers, Order, Rect,
    RichText, Sense, Stroke, TextEdit, Ui, UiBuilder, pos2, vec2,
};
use ftpcraft_core::{Entry, EntryKind, Protocol, VPath, mode_string};
use ftpcraft_engine::compare::Cmp;
use ftpcraft_engine::{Conn, Direction, LogKind, Priority, Side, SortCol, TState};
use ftpcraft_i18n::{fmt_datetime, fmt_duration, fmt_size, fmt_time, tr, trf};
use serde_json::json;

use crate::app::{App, BottomTab, Drag, MENUS, command_meta, shortcut_text};
use crate::swipe::Swiped;
use crate::icons::{self, Icon};
use crate::theme::{ThemeMode, Tokens};
use crate::widgets;

/// Height of the tab bar above the file panes.
const TAB_H: f32 = 30.0;

/// How strongly a status colour tints the background of a compare tag (text stays readable,
/// see the contrast test in `theme.rs`).
pub(crate) const TAG_TINT: f32 = 0.15;

impl App {
    pub fn show(&mut self, ui: &mut Ui) {
        let t = Tokens::for_theme(ui.ctx().theme());
        let dt = f64::from(ui.input(|i| i.stable_dt).min(0.1));
        // While something runs, ~20 frames per second are enough for progress and incoming
        // results; input still repaints at once. (Unthrottled, a busy app redrew at the display
        // rate the whole time.)
        if self.s.tick(dt) {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
        }
        if let Some((_, until)) = &self.notice
            && self.s.now > *until
        {
            self.notice = None;
        }
        if self.notice.is_some() {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
        }
        // Edited files are looked at on every tick: keep ticking while there are any, even when
        // nothing else happens in the window.
        if !self.s.edits.is_empty() {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(300));
        }
        // Closing the window (title bar, Alt+F4, Quit): ask first if edits are not uploaded.
        if ui.ctx().input(|i| i.viewport().close_requested()) && !self.may_quit() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        if let Some(text) = self.clipboard.take() {
            ui.ctx().copy_text(text);
        }
        self.follow_tab_switch();
        self.handle_events();
        self.shortcuts(ui);
        self.follow_tab_switch();
        self.swiped = ui.input(|i| self.swipe.update(&i.events));
        self.external_drop(ui);
        if self.custom_frame {
            self.window_frame(ui);
        }

        egui::Panel::top("menubar")
            .frame(egui::Frame::new().fill(t.bg).inner_margin(Margin {
                left: if cfg!(target_os = "macos") { 78 } else { 12 },
                right: 6,
                top: 0,
                bottom: 0,
            }))
            .show_separator_line(false)
            .exact_size(42.0)
            .show(ui, |ui| self.title_bar(ui, &t));
        egui::Panel::top("toolbar")
            .frame(egui::Frame::new().fill(t.bg).inner_margin(Margin {
                left: 12,
                right: 12,
                top: 2,
                bottom: 8,
            }))
            .show_separator_line(false)
            .show(ui, |ui| self.quick_connect_bar(ui, &t));
        egui::Panel::bottom("status")
            .frame(
                egui::Frame::new()
                    .fill(t.surface)
                    .stroke(Stroke::new(1.0, t.border))
                    .inner_margin(Margin::symmetric(12, 0)),
            )
            .show_separator_line(false)
            .exact_size(28.0)
            .show(ui, |ui| self.status_bar(ui, &t));
        if self.sidebar_open {
            egui::Panel::left("sites")
                .frame(egui::Frame::new().fill(t.bg).inner_margin(Margin {
                    left: 12,
                    right: 0,
                    top: 0,
                    bottom: 10,
                }))
                .show_separator_line(false)
                .resizable(true)
                .default_size(250.0)
                .size_range(200.0..=380.0)
                .show(ui, |ui| self.sidebar(ui, &t));
        }
        if self.queue_open {
            egui::Panel::bottom("queue")
                .frame(egui::Frame::new().fill(t.bg).inner_margin(Margin {
                    left: 10,
                    right: 12,
                    top: 0,
                    bottom: 10,
                }))
                .show_separator_line(false)
                .resizable(true)
                .default_size(220.0)
                .size_range(120.0..=480.0)
                .show(ui, |ui| self.queue_panel(ui, &t));
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(t.bg).inner_margin(Margin {
                left: 10,
                right: 12,
                top: 0,
                bottom: 10,
            }))
            .show(ui, |ui| self.panes(ui, &t));

        self.handle_events();
        self.save_ui_prefs();
        self.palette_overlay(ui, &t);
        self.preview_overlay(ui, &t);
        self.dialogs(ui, &t);
        self.drag_ghost(ui, &t);

        if self.quit_requested {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
        ui.ctx().set_theme(self.theme.preference());
    }

    // ---- own window frame -----------------------------------------------------------------

    /// Resize handles along the window edges, needed without the system frame.
    fn window_frame(&mut self, ui: &mut Ui) {
        use egui::{CursorIcon as C, ResizeDirection as R};
        let ctx = ui.ctx().clone();
        let (maximized, fullscreen) = ctx.input(|i| {
            (
                i.viewport().maximized.unwrap_or(false),
                i.viewport().fullscreen.unwrap_or(false),
            )
        });
        if maximized || fullscreen {
            return;
        }
        let screen = ctx.content_rect();
        let Some(p) = ctx.input(|i| i.pointer.hover_pos()) else {
            return;
        };
        let m = 5.0;
        let (l, r, top, b) = (
            p.x - screen.left() < m,
            screen.right() - p.x < m,
            p.y - screen.top() < m,
            screen.bottom() - p.y < m,
        );
        let dir = match (l, r, top, b) {
            (true, _, true, _) => Some((R::NorthWest, C::ResizeNorthWest)),
            (_, true, true, _) => Some((R::NorthEast, C::ResizeNorthEast)),
            (true, _, _, true) => Some((R::SouthWest, C::ResizeSouthWest)),
            (_, true, _, true) => Some((R::SouthEast, C::ResizeSouthEast)),
            (true, ..) => Some((R::West, C::ResizeWest)),
            (_, true, ..) => Some((R::East, C::ResizeEast)),
            (_, _, true, _) => Some((R::North, C::ResizeNorth)),
            (.., true) => Some((R::South, C::ResizeSouth)),
            _ => None,
        };
        if let Some((dir, cursor)) = dir {
            ctx.set_cursor_icon(cursor);
            if ctx.input(|i| i.pointer.primary_pressed()) {
                ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(dir));
            }
        }
    }

    // ---- shortcuts ------------------------------------------------------------------------

    fn shortcuts(&mut self, ui: &mut Ui) {
        let cmd = Modifiers::COMMAND;
        // macOS itself takes Cmd+H ("Hide FTPCraft").
        let hidden = if cfg!(target_os = "macos") {
            cmd | Modifiers::SHIFT
        } else {
            cmd
        };
        let mut table: [(Modifiers, Key, &str); 13] = [
            (cmd | Modifiers::SHIFT, Key::C, "compare.toggle"),
            (cmd, Key::K, "app.palette"),
            (cmd, Key::Comma, "app.settings"),
            (cmd, Key::N, "site.new"),
            (cmd, Key::R, "site.reconnect"),
            (cmd, Key::D, "site.disconnect"),
            (cmd, Key::B, "view.toggleSidebar"),
            (cmd, Key::J, "view.toggleQueue"),
            (hidden, Key::H, "view.toggleHidden"),
            (cmd, Key::Y, "browse.sync"),
            (cmd | Modifiers::SHIFT, Key::N, "file.mkdir"),
            (cmd | Modifiers::SHIFT, Key::P, "pairs.publish"),
            (cmd, Key::Q, "app.quit"),
        ];
        // egui matches Shift loosely: Ctrl+N also matches Ctrl+Shift+N. Shift variants must be
        // tried first, or Ctrl+Shift+N opened "New server" instead of "New folder" (issue #4).
        table.sort_by_key(|(m, ..)| !m.shift);
        let mut fire = Vec::new();
        ui.input_mut(|i| {
            for (m, k, id) in table {
                if i.consume_shortcut(&KeyboardShortcut::new(m, k)) {
                    fire.push(id);
                }
            }
        });
        // Tabs: not while a dialog is open (its action belongs to the tab it was opened in).
        if self.dialog.is_none() && self.palette.is_none() {
            let ctrl = Modifiers::CTRL;
            ui.input_mut(|i| {
                // With Shift first: the plain variant would match it too.
                for (m, k, id) in [
                    (ctrl | Modifiers::SHIFT, Key::PageUp, "tab.moveLeft"),
                    (ctrl | Modifiers::SHIFT, Key::PageDown, "tab.moveRight"),
                    (ctrl | Modifiers::SHIFT, Key::Tab, "tab.previous"),
                    (ctrl, Key::Tab, "tab.next"),
                    (cmd, Key::T, "tab.new"),
                    (cmd, Key::W, "tab.close"),
                ] {
                    if i.consume_shortcut(&KeyboardShortcut::new(m, k)) {
                        fire.push(id);
                    }
                }
            });
        }
        // File keys only when nobody types into a text field. (Any other focused widget,
        // e.g. a clicked row, must not block them.)
        let typing = ui.ctx().text_edit_focused();
        if !typing && self.dialog.is_none() && self.palette.is_none() {
            ui.input_mut(|i| {
                // Mac laptops have no Del key (only fn+Backspace); the Finder deletes with Cmd+Backspace.
                if cfg!(target_os = "macos") && i.consume_key(Modifiers::COMMAND, Key::Backspace) {
                    fire.push("file.delete");
                }
                for (m, k, id) in [
                    (Modifiers::NONE, Key::F5, "pane.refresh"),
                    (Modifiers::NONE, Key::F2, "file.rename"),
                    // Shift first: egui matches Shift loosely, F4 would also take Shift+F4.
                    (Modifiers::SHIFT, Key::F4, "file.create"),
                    (Modifiers::NONE, Key::F4, "file.edit"),
                    (Modifiers::NONE, Key::F7, "file.mkdir"),
                    (Modifiers::NONE, Key::Delete, "file.delete"),
                    (Modifiers::SHIFT, Key::Delete, "file.delete"),
                    (Modifiers::NONE, Key::Backspace, "pane.up"),
                    (Modifiers::ALT, Key::ArrowUp, "pane.up"),
                    (Modifiers::ALT, Key::ArrowLeft, "pane.back"),
                    (Modifiers::ALT, Key::ArrowRight, "pane.forward"),
                    (Modifiers::COMMAND, Key::C, "file.copyPath"),
                ] {
                    if i.consume_key(m, k) {
                        fire.push(id);
                    }
                }
            });
            self.preview_keys(ui);
            self.keyboard_selection(ui);
            self.preview_follow();
        }
        for id in fire {
            if self.enabled(id) {
                self.run(id);
            }
        }
    }

    /// Space opens the quick preview of the file under the cursor; Space or Esc closes it.
    /// While type-ahead is collecting letters, Space belongs to the name being typed.
    fn preview_keys(&mut self, ui: &mut Ui) {
        if self.s.preview.is_some() {
            let close = ui.input_mut(|i| {
                i.consume_key(Modifiers::NONE, Key::Space) | i.consume_key(Modifiers::NONE, Key::Escape)
            });
            if close {
                self.exec("preview.close", json!({}));
            }
            return;
        }
        if !ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Space)) {
            return;
        }
        if !self.type_ahead.0.is_empty() && self.s.now - self.type_ahead.1 <= 1.0 {
            self.type_ahead.0.push(' ');
            self.type_ahead.1 = self.s.now;
            return;
        }
        let side = self.s.tab.focus;
        let pane = self.s.pane(side);
        let params = match self.cursor[side as usize].clone().filter(|c| pane.selected.contains(c)) {
            Some(name) => json!({"side": side, "name": name}),
            None => json!({"side": side}),
        };
        self.exec("file.preview", params);
    }

    /// The preview follows the cursor (arrow keys, type-ahead) to the next single file.
    fn preview_follow(&mut self) {
        let Some(p) = &self.s.preview else { return };
        let side = self.s.tab.focus;
        let pane = self.s.pane(side);
        if pane.selected.len() != 1 {
            return;
        }
        let Some(cur) = pane.anchor.clone().filter(|a| pane.selected.contains(a)) else {
            return;
        };
        if (p.side, p.name.as_str(), &p.dir) != (side, cur.as_str(), &pane.path)
            && self.exec("file.preview", json!({"side": side, "name": cur})).is_none()
        {
            self.exec("preview.close", json!({}));
        }
    }

    /// Arrow/Home/End/Page keys move the cursor (Shift extends the selection), Enter opens
    /// or transfers, Tab switches panes, Esc clears, letters jump to a matching name.
    fn keyboard_selection(&mut self, ui: &mut Ui) {
        const PAGE: isize = 15;
        #[derive(PartialEq)]
        enum Move {
            By(isize),
            Home,
            End,
        }
        // Esc while a tab is dragged cancels the drag, nothing else.
        if let Some(d) = &mut self.tab_drag
            && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            d.cancelled = true;
        }
        let mut mv: Option<(Move, bool)> = None;
        let (mut enter, mut all, mut tab, mut esc) = (false, false, false, false);
        let mut typed = String::new();
        ui.input_mut(|i| {
            for (key, m) in [
                (Key::ArrowDown, Move::By(1)),
                (Key::ArrowUp, Move::By(-1)),
                (Key::PageDown, Move::By(PAGE)),
                (Key::PageUp, Move::By(-PAGE)),
                (Key::Home, Move::Home),
                (Key::End, Move::End),
            ] {
                if i.consume_key(Modifiers::SHIFT, key) {
                    mv = Some((m, true));
                } else if i.consume_key(Modifiers::NONE, key) {
                    mv = Some((m, false));
                }
            }
            enter = i.consume_key(Modifiers::NONE, Key::Enter);
            all = i.consume_key(Modifiers::COMMAND, Key::A);
            tab = i.consume_key(Modifiers::NONE, Key::Tab);
            esc = i.consume_key(Modifiers::NONE, Key::Escape);
            if !i.modifiers.command && !i.modifiers.alt {
                for e in &i.events {
                    if let egui::Event::Text(t) = e {
                        typed.push_str(t);
                    }
                }
            }
        });
        if tab {
            let other = self.s.tab.focus.other();
            if other == Side::Local || self.s.is_online() {
                self.focus(other);
            }
            return;
        }
        let side = self.s.tab.focus;
        if side == Side::Remote && !self.s.is_online() {
            return;
        }
        let si = side as usize;
        let entries = self.s.visible(side);
        if esc {
            self.exec("pane.select", json!({"side": side, "names": []}));
            return;
        }
        if all {
            let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
            self.exec("pane.select", json!({"side": side, "names": names}));
            return;
        }
        if enter {
            let sel: Vec<String> = self.s.pane(side).selected.iter().cloned().collect();
            if let [one] = sel.as_slice()
                && entries.iter().any(|e| &e.name == one && e.is_dir())
            {
                self.exec("pane.enter", json!({"side": side, "name": one}));
            } else if !sel.is_empty() {
                self.transfer(side, sel);
            }
            return;
        }
        if entries.is_empty() {
            return;
        }
        // The cursor is the last row moved to; fall back to the selection anchor.
        let pane = self.s.pane(side);
        let cur_name = self.cursor[si]
            .clone()
            .filter(|c| entries.iter().any(|e| &e.name == c))
            .or(pane.anchor.clone());
        let cur = cur_name
            .as_ref()
            .and_then(|a| entries.iter().position(|e| &e.name == a));

        if !typed.trim().is_empty() {
            // Type-ahead: keep collecting letters for a second.
            if self.s.now - self.type_ahead.1 > 1.0 {
                self.type_ahead.0.clear();
            }
            self.type_ahead.0.push_str(&typed.to_lowercase());
            self.type_ahead.1 = self.s.now;
            let prefix = self.type_ahead.0.clone();
            if let Some(i) = entries.iter().position(|e| e.name.to_lowercase().starts_with(&prefix)) {
                self.move_cursor(side, &entries, i, false);
            }
            return;
        }
        let Some((m, extend)) = mv else { return };
        let last = entries.len() as isize - 1;
        let target = match (m, cur) {
            (Move::Home, _) => 0,
            (Move::End, _) => last,
            (Move::By(_), None) => 0,
            (Move::By(d), Some(i)) => (i as isize + d).clamp(0, last),
        };
        self.move_cursor(side, &entries, target as usize, extend);
    }

    /// Put the cursor on row `i`; select it alone, or the range from the anchor with Shift.
    fn move_cursor(&mut self, side: Side, entries: &[Entry], i: usize, extend: bool) {
        let Some(e) = entries.get(i) else { return };
        let name = e.name.clone();
        self.cursor[side as usize] = Some(name.clone());
        self.scroll_to = Some((side, i));
        let pane = self.s.pane(side);
        if extend {
            let anchor = pane.anchor.clone().unwrap_or_else(|| name.clone());
            let a = entries.iter().position(|x| x.name == anchor).unwrap_or(i);
            let (lo, hi) = (a.min(i), a.max(i));
            let names: Vec<&str> = entries[lo..=hi].iter().map(|x| x.name.as_str()).collect();
            self.exec("pane.select", json!({"side": side, "names": names, "anchor": anchor}));
        } else {
            self.exec("pane.select", json!({"side": side, "names": [name], "anchor": name}));
        }
    }

    /// The back and forward buttons of a mouse, and swipes on a trackpad, go through the
    /// history of the pane under the pointer (issue #7). Without a history, back goes
    /// one level up. Not while something lies over the panes or a drag is going on.
    fn mouse_history(&mut self, ui: &Ui, side: Side, pane: Rect) {
        if self.dialog.is_some() || self.palette.is_some() || self.s.preview.is_some() || self.drag.is_some() {
            return;
        }
        let swiped = self.swiped;
        let command = ui.input(|i| {
            if !i.pointer.interact_pos().is_some_and(|p| pane.contains(p)) {
                None
            } else if i.pointer.button_pressed(egui::PointerButton::Extra1) || swiped == Some(Swiped::Back) {
                Some("pane.back")
            } else if i.pointer.button_pressed(egui::PointerButton::Extra2) || swiped == Some(Swiped::Forward) {
                Some("pane.forward")
            } else {
                None
            }
        });
        if let Some(id) = command {
            self.focus(side);
            self.run(id);
        }
    }

    /// Files dropped from the operating system's file manager.
    fn external_drop(&mut self, ui: &mut Ui) {
        let paths: Vec<String> = ui.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().display().to_string())
                .filter(|p| !p.is_empty())
                .collect()
        });
        if paths.is_empty() {
            return;
        }
        if !self.s.is_online() {
            self.notify(tr("Not connected"));
            return;
        }
        self.exec("transfer.uploadPaths", json!({ "paths": paths }));
    }

    // ---- title bar ------------------------------------------------------------------------

    fn title_bar(&mut self, ui: &mut Ui, t: &Tokens) {
        // The whole bar moves the window; widgets added afterwards take priority over it.
        let bar = ui.max_rect();
        let drag = ui.interact(bar, Id::unique("title_drag"), Sense::click_and_drag());
        if self.custom_frame {
            if drag.drag_started_by(egui::PointerButton::Primary) {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
            }
            if drag.double_clicked() {
                let max = ui.input(|i| i.viewport().maximized.unwrap_or(false));
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!max));
            }
        }
        ui.horizontal_centered(|ui| {
            // Menu titles without frames, like a native menu bar.
            let w = &mut ui.visuals_mut().widgets;
            w.inactive.weak_bg_fill = Color32::TRANSPARENT;
            w.inactive.bg_stroke = Stroke::NONE;
            w.hovered.bg_stroke = Stroke::NONE;
            w.hovered.weak_bg_fill = t.surface_alt;
            w.open.bg_stroke = Stroke::NONE;
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.spacing_mut().button_padding.x = 8.0;
            // With the system menu bar, macOS already shows the app's name there.
            if !self.native_menu {
                logo(ui, t);
                ui.add_space(6.0);
                ui.label(RichText::new("FTPCraft").strong().size(14.0));
                ui.add_space(12.0);
            }
            let in_window = if self.native_menu { &[][..] } else { MENUS };
            for (menu, ids) in in_window {
                ui.menu_button(RichText::new(tr(menu)).color(t.text_muted), |ui| {
                    ui.set_min_width(240.0);
                    for id in *ids {
                        if *id == "-" {
                            ui.separator();
                            continue;
                        }
                        let Some((label, shortcut)) = command_meta(id) else {
                            continue;
                        };
                        let mut b = egui::Button::new(tr(label));
                        if let Some(s) = shortcut {
                            b = b.shortcut_text(shortcut_text(s));
                        }
                        if ui.add_enabled(self.enabled(id), b).clicked() {
                            self.run(id);
                            ui.close();
                        }
                    }
                });
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if self.custom_frame {
                    window_controls(ui, t);
                    ui.add_space(10.0);
                }
                let (icon, next, tip) = match self.theme {
                    ThemeMode::System => (Icon::Gear, ThemeMode::Light, tr("Theme: System (click for Light)")),
                    ThemeMode::Light => (Icon::Sun, ThemeMode::Dark, tr("Theme: Light (click for Dark)")),
                    ThemeMode::Dark => (Icon::Moon, ThemeMode::System, tr("Theme: Dark (click for System)")),
                };
                if icons::button(ui, t, icon, tip).clicked() {
                    self.theme = next;
                }
                // Palette trigger styled like a search field.
                let (rect, resp) = ui.allocate_exact_size(vec2(240.0, 26.0), Sense::click());
                let resp = resp.on_hover_text(tr("Search commands and servers"));
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tr("Search commands…")));
                ui.painter().rect(
                    rect,
                    t.r_small(),
                    if resp.hovered() { t.surface_alt } else { t.surface },
                    Stroke::new(1.0, t.border),
                    egui::StrokeKind::Inside,
                );
                icons::paint(
                    ui,
                    Rect::from_center_size(rect.left_center() + vec2(15.0, 0.0), vec2(14.0, 14.0)),
                    Icon::Search,
                    t.text_muted,
                );
                ui.painter().text(
                    rect.left_center() + vec2(28.0, 0.0),
                    Align2::LEFT_CENTER,
                    tr("Search commands…"),
                    FontId::proportional(12.5),
                    t.text_muted,
                );
                ui.painter().text(
                    rect.right_center() - vec2(8.0, 0.0),
                    Align2::RIGHT_CENTER,
                    shortcut_text("Cmd+K").replace('+', " "),
                    FontId::proportional(11.0),
                    t.text_muted,
                );
                if resp.clicked() {
                    self.run("app.palette");
                }
            });
        });
    }

    fn quick_connect_bar(&mut self, ui: &mut Ui, t: &Tokens) {
        // Three zones: sidebar toggle left, quick connect centred, connection buttons right.
        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::hover());
        let mut left = ui.new_child(
            UiBuilder::new()
                .max_rect(row)
                .layout(Layout::left_to_right(Align::Center)),
        );
        // Same frame as the quick-connect card, so both have the same height.
        egui::Frame::new()
            .fill(t.surface)
            .stroke(Stroke::new(1.0, t.border))
            .corner_radius(t.r())
            .inner_margin(Margin::same(4))
            .show(&mut left, |ui| {
                let tip = format!("{} ({})", tr("Toggle server list"), shortcut_text("Cmd+B"));
                if icons::button_ex(ui, t, Icon::Sidebar, &tip, self.sidebar_open, true).clicked() {
                    self.run("view.toggleSidebar");
                }
            });

        let mut right = ui.new_child(
            UiBuilder::new()
                .max_rect(row)
                .layout(Layout::right_to_left(Align::Center)),
        );
        let online = !matches!(self.s.tab.conn, Conn::Off);
        let tip = format!("{} ({})", tr("Disconnect"), shortcut_text("Cmd+D"));
        if icons::button_ex(&mut right, t, Icon::Close, &tip, false, online).clicked() {
            self.run("site.disconnect");
        }
        let can_reconnect = online || self.s.selected_site.is_some();
        let tip = format!("{} ({})", tr("Reconnect"), shortcut_text("Cmd+R"));
        if icons::button_ex(&mut right, t, Icon::Refresh, &tip, false, can_reconnect).clicked() {
            self.run("site.reconnect");
        }

        // Centre using last frame's width; keep clear of the toggle on narrow windows.
        let w = if self.qc_width > 0.0 { self.qc_width } else { 760.0 };
        let x = (row.center().x - w / 2.0).max(row.left() + 50.0);
        let rect = Rect::from_min_size(pos2(x, row.top()), vec2(w, row.height()));
        let mut center = ui.new_child(
            UiBuilder::new()
                .max_rect(rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        let card = egui::Frame::new()
            .fill(t.surface)
            .stroke(Stroke::new(1.0, t.border))
            .corner_radius(t.r())
            .inner_margin(Margin::symmetric(8, 4))
            .show(&mut center, |ui| {
                ui.horizontal(|ui| {
                    ui.label(widgets::muted(t, tr("Quick connect")));
                    let proto = egui::ComboBox::from_id_salt("qc_proto")
                        .width(70.0)
                        .selected_text(self.quick.protocol.label())
                        .show_ui(ui, |ui| {
                            for p in Protocol::ALL {
                                ui.selectable_value(&mut self.quick.protocol, p, p.label());
                            }
                        });
                    // Screen readers: say what this box is, not only its value.
                    let value = self.quick.protocol.label();
                    proto.response.widget_info(|| {
                        let mut info = egui::WidgetInfo::labeled(egui::Role::ComboBox, true, tr("Protocol"));
                        info.current_text_value = Some(value.to_string());
                        info
                    });
                    let port_hint = self.quick.protocol.default_port().to_string();
                    let enter = |r: &egui::Response| r.lost_focus() && r.ctx.input(|i| i.key_pressed(Key::Enter));
                    let r1 = ui.add(
                        TextEdit::singleline(&mut self.quick.host)
                            .hint_text(tr("Host or sftp://…"))
                            .desired_width(210.0),
                    );
                    let r2 = ui.add(
                        TextEdit::singleline(&mut self.quick.user)
                            .hint_text(tr("User"))
                            .desired_width(120.0),
                    );
                    let r3 = ui.add(
                        TextEdit::singleline(&mut self.quick.password)
                            .password(true)
                            .hint_text(tr("Password"))
                            .desired_width(120.0),
                    );
                    let r4 = ui.add(
                        TextEdit::singleline(&mut self.quick.port)
                            .hint_text(port_hint)
                            .desired_width(46.0),
                    );
                    let go = enter(&r1) || enter(&r2) || enter(&r3) || enter(&r4);
                    if widgets::primary(ui, t, tr("Connect")).clicked() || go {
                        let port: Option<u16> = self.quick.port.trim().parse().ok();
                        let mut params = json!({
                            "host": self.quick.host, "protocol": self.quick.protocol,
                            "user": self.quick.user, "port": port,
                        });
                        if !self.quick.password.is_empty()
                            && let Some(o) = params.as_object_mut()
                        {
                            o.insert("password".into(), json!(self.quick.password));
                        }
                        self.exec("site.quickConnect", params);
                    }
                });
            });
        let measured = card.response.rect.width();
        if (measured - self.qc_width).abs() > 0.5 {
            self.qc_width = measured;
            ui.ctx().request_repaint();
        }
    }

    // ---- sidebar ---------------------------------------------------------------------------

    fn sidebar(&mut self, ui: &mut Ui, t: &Tokens) {
        t.card().inner_margin(Margin::same(10)).show(ui, |ui| {
            ui.set_min_height(ui.available_height());
            ui.horizontal(|ui| {
                ui.label(RichText::new(tr("Servers")).strong());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let tip = format!("{} ({})", tr("New server…"), shortcut_text("Cmd+N"));
                    if icons::button(ui, t, Icon::Plus, &tip).clicked() {
                        self.run("site.new");
                    }
                });
            });
            ui.add(
                TextEdit::singleline(&mut self.site_filter)
                    .hint_text(tr("Search servers"))
                    .desired_width(f32::INFINITY),
            );
            ui.add_space(4.0);

            let filter = self.site_filter.to_lowercase();
            let mut groups: Vec<String> = Vec::new();
            for s in &self.s.sites {
                if !groups.contains(&s.group) {
                    groups.push(s.group.clone());
                }
            }
            // Every tab's connection gets a dot (online wins over connecting).
            let connected = self.s.connected_sites();
            let state_of = |id: u32| {
                connected
                    .iter()
                    .filter(|(s, _)| *s == id)
                    .map(|(_, online)| *online)
                    .max()
            };
            let mut act: Option<(&str, u32)> = None;
            // Free space and group titles: right click offers "New server" and "Import"
            // (issue #5). Registered first, so the server rows on top keep their own menu.
            let background = ui.interact(ui.available_rect_before_wrap(), Id::unique("sites-bg"), Sense::click());
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                if self.s.sites.is_empty() {
                    ui.add_space(20.0);
                    ui.vertical_centered(|ui| {
                        ui.label(widgets::muted(t, tr("No servers yet.")));
                        ui.add_space(6.0);
                        if widgets::secondary(ui, t, tr("New server…")).clicked() {
                            act = Some(("new", 0));
                        }
                    });
                }
                for g in groups {
                    let sites: Vec<_> = self
                        .s
                        .sites
                        .iter()
                        .filter(|s| s.group == g)
                        .filter(|s| {
                            filter.is_empty() || s.name.to_lowercase().contains(&filter) || s.host.contains(&filter)
                        })
                        .cloned()
                        .collect();
                    if sites.is_empty() {
                        continue;
                    }
                    ui.add_space(6.0);
                    let title = if g.is_empty() { tr("Ungrouped") } else { g.as_str() };
                    widgets::section_label(ui, t, title);
                    for s in sites {
                        let selected = self.s.selected_site == Some(s.id);
                        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
                        resp.widget_info(|| {
                            egui::WidgetInfo::selected(egui::Role::ListBoxOption, true, selected, &s.name)
                        });
                        let bg = if selected {
                            t.accent_soft
                        } else if resp.hovered() {
                            t.surface_alt
                        } else {
                            Color32::TRANSPARENT
                        };
                        ui.painter().rect_filled(rect, t.r_small(), bg);
                        icons::paint(
                            ui,
                            Rect::from_center_size(rect.left_center() + vec2(16.0, 0.0), vec2(16.0, 16.0)),
                            Icon::Server,
                            if selected { t.accent } else { t.text_muted },
                        );
                        ui.painter().text(
                            rect.left_top() + vec2(34.0, 5.0),
                            Align2::LEFT_TOP,
                            &s.name,
                            FontId::proportional(13.0),
                            t.text,
                        );
                        ui.painter().text(
                            rect.left_bottom() + vec2(34.0, -5.0),
                            Align2::LEFT_BOTTOM,
                            format!("{} · {}", s.protocol.label(), s.host),
                            FontId::proportional(11.0),
                            t.text_muted,
                        );
                        if let Some(online) = state_of(s.id) {
                            let c = if online { t.success } else { t.warning };
                            ui.painter()
                                .circle_filled(rect.right_center() - vec2(12.0, 0.0), 4.0, c);
                        }
                        if resp.clicked() {
                            act = Some(("select", s.id));
                        }
                        if resp.double_clicked() {
                            // Ctrl/Cmd + double click: in a new tab.
                            let new_tab = ui.input(|i| i.modifiers.command);
                            act = Some((if new_tab { "connectNewTab" } else { "connect" }, s.id));
                        }
                        if resp.middle_clicked() {
                            act = Some(("connectNewTab", s.id));
                        }
                        resp.context_menu(|ui| {
                            for (key, label) in [
                                ("connect", tr("Connect")),
                                ("connectNewTab", tr("Connect in new tab")),
                                ("edit", tr("Edit…")),
                                ("pairs", tr("Folder pairs…")),
                                ("duplicate", tr("Duplicate")),
                            ] {
                                if ui.button(label).clicked() {
                                    act = Some((key, s.id));
                                    ui.close();
                                }
                            }
                            ui.separator();
                            if ui.button(RichText::new(tr("Delete…")).color(t.danger)).clicked() {
                                act = Some(("delete", s.id));
                                ui.close();
                            }
                        });
                    }
                }
            });
            background.context_menu(|ui| {
                ui.set_min_width(200.0);
                for (key, label) in [("new", tr("New server…")), ("import", tr("Import from FileZilla…"))] {
                    if ui.button(label).clicked() {
                        act = Some((key, 0));
                        ui.close();
                    }
                }
            });
            match act {
                Some(("new", _)) => self.run("site.new"),
                Some(("import", _)) => self.run("site.importFileZilla"),
                Some(("select", id)) => {
                    self.exec("site.select", json!({"id": id}));
                }
                Some(("connect", id)) => {
                    self.exec("site.connect", json!({"id": id}));
                }
                Some(("connectNewTab", id)) => {
                    self.exec("tab.new", json!({"site": id}));
                }
                Some(("edit", id)) => {
                    self.exec("site.select", json!({"id": id}));
                    self.run("site.edit");
                }
                Some(("duplicate", id)) => {
                    self.exec("site.duplicate", json!({"id": id}));
                }
                Some(("pairs", id)) => self.dialog = Some(crate::pairs::pairs_dialog(id)),
                Some(("delete", id)) => {
                    let name = self.s.site(id).map(|s| s.name.clone()).unwrap_or_default();
                    self.dialog = Some(crate::app::Dialog::DeleteSite { id, name });
                }
                _ => {}
            }
        });
    }

    // ---- panes -----------------------------------------------------------------------------

    fn panes(&mut self, ui: &mut Ui, t: &Tokens) {
        let all = ui.available_rect_before_wrap();
        let bar = Rect::from_min_size(all.min, vec2(all.width(), TAB_H));
        ui.scope_builder(UiBuilder::new().max_rect(bar), |ui| self.tab_bar(ui, t));
        let full = Rect::from_min_max(pos2(all.min.x, all.min.y + TAB_H + 6.0), all.max);
        let gap = t.gap;
        let w = (full.width() - gap) / 2.0;
        let left = Rect::from_min_size(full.min, vec2(w, full.height()));
        let right = Rect::from_min_size(pos2(full.min.x + w + gap, full.min.y), vec2(w, full.height()));
        ui.scope_builder(UiBuilder::new().max_rect(left), |ui| self.pane_ui(ui, t, Side::Local));
        ui.scope_builder(UiBuilder::new().max_rect(right), |ui| self.pane_ui(ui, t, Side::Remote));
        ui.allocate_rect(all, Sense::hover());
    }

    /// One tab per connection, plus "+". Pressing a tab switches to it, middle click or ×
    /// closes. The state is shown as a dot **and** in the text ("connecting …").
    ///
    /// Tabs can be dragged to a new place, as in a browser: the held tab follows the
    /// pointer, the others slide aside, the order changes on release; Esc puts it back.
    fn tab_bar(&mut self, ui: &mut Ui, t: &Tokens) {
        const GAP: f32 = 4.0;
        struct Item {
            id: u32,
            active: bool,
            state: &'static str,
            label: String,
            galley: std::sync::Arc<egui::Galley>,
            color: Color32,
            w: f32,
        }
        let tabs = self.s.tabs();
        let closable = tabs.len() > 1;
        let mut act: Option<(&str, u32)> = None;
        let mut moved: Option<(u32, usize)> = None;

        // A drag lives as long as the mouse button is held; Esc cancels it.
        let (down, released) = ui.input(|i| (i.pointer.primary_down(), i.pointer.primary_released()));
        if !down && !released {
            self.tab_drag = None;
        }
        if let Some(d) = &mut self.tab_drag
            && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            d.cancelled = true;
        }

        let font = FontId::proportional(12.5);
        let items: Vec<Item> = tabs
            .iter()
            .map(|tab| {
                let label = match tab.state {
                    "connecting" => trf("{name} – connecting …", &[("name", &tab.title)]),
                    "reconnecting" => trf("{name} – reconnecting …", &[("name", &tab.title)]),
                    _ => tab.title.clone(),
                };
                // Long server names are shortened, the state text ("connecting …") is kept.
                let name: String = if tab.title.chars().count() > 24 {
                    format!("{}…", tab.title.chars().take(23).collect::<String>())
                } else {
                    tab.title.clone()
                };
                let shown = match tab.state {
                    "connecting" => trf("{name} – connecting …", &[("name", &name)]),
                    "reconnecting" => trf("{name} – reconnecting …", &[("name", &name)]),
                    _ => name,
                };
                let color = if tab.active { t.text } else { t.text_muted };
                let galley = ui.painter().layout_no_wrap(shown, font.clone(), color);
                let close_w = if closable { 22.0 } else { 0.0 };
                let w = (galley.size().x + 30.0 + close_w).max(96.0);
                Item {
                    id: tab.id,
                    active: tab.active,
                    state: tab.state,
                    label,
                    galley,
                    color,
                    w,
                }
            })
            .collect();
        let total = items.iter().map(|i| i.w).sum::<f32>() + GAP * items.len().saturating_sub(1) as f32;
        let anim = ui.style().animation_time;

        // Many tabs scroll sideways (mouse wheel with Shift, Ctrl+Tab, or dragging to an edge).
        // Dragging never scrolls the bar itself, not even on touch screens: it moves tabs.
        egui::ScrollArea::horizontal()
            .id_salt("tab_bar")
            .scroll_source(egui::scroll_area::ScrollSource {
                drag: egui::scroll_area::DragScroll::Never,
                ..Default::default()
            })
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = GAP;
                    let (strip, _) = ui.allocate_exact_size(vec2(total, TAB_H), Sense::hover());
                    let pointer = ui.input(|i| i.pointer.latest_pos());

                    // The held tab: its index, the slot it would drop into, its drawn left edge.
                    let held = self.tab_drag.filter(|d| !d.cancelled).and_then(|d| {
                        let from = items.iter().position(|i| i.id == d.id)?;
                        let w = items[from].w;
                        let left = (pointer?.x - d.grab - strip.left()).clamp(0.0, (total - w).max(0.0));
                        let centre = left + w / 2.0;
                        let (mut x, mut to) = (0.0, 0);
                        for it in items.iter().filter(|i| i.id != d.id) {
                            // Passed a neighbour once past the middle of its two possible places.
                            if centre > x + it.w / 2.0 + (w + GAP) / 2.0 {
                                to += 1;
                            }
                            x += it.w + GAP;
                        }
                        Some((from, to, left))
                    });
                    if held.is_some()
                        && let Some(p) = pointer
                    {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                        let clip = ui.clip_rect();
                        if p.x < clip.left() + 24.0 {
                            ui.scroll_with_delta(vec2(12.0, 0.0));
                        } else if p.x > clip.right() - 24.0 {
                            ui.scroll_with_delta(vec2(-12.0, 0.0));
                        }
                    }

                    // Where every tab stands: the held one moved to its slot.
                    let mut order: Vec<usize> = (0..items.len()).collect();
                    if let Some((from, to, _)) = held {
                        let k = order.remove(from);
                        order.insert(to.min(order.len()), k);
                    }
                    let mut slot = vec![0.0f32; items.len()];
                    let mut x = 0.0;
                    for &k in &order {
                        slot[k] = x;
                        x += items[k].w + GAP;
                    }
                    let held_k = held.map(|h| h.0);
                    // The held tab comes last: drawn on top and first to get the pointer.
                    let sequence: Vec<usize> = (0..items.len())
                        .filter(|k| Some(*k) != held_k)
                        .chain(held_k)
                        .collect();

                    for k in sequence {
                        let it = &items[k];
                        let lifted = Some(k) == held_k;
                        let (target, time) = match held {
                            Some((_, _, left)) if lifted => (left, 0.0),
                            _ => (slot[k], anim),
                        };
                        let x = ui
                            .ctx()
                            .animate_value_with_time(Id::unique(("tab_x", it.id)), target, time);
                        let rect = Rect::from_min_size(pos2(strip.left() + x, strip.top()), vec2(it.w, TAB_H));
                        let resp = ui.interact(rect, Id::unique(("tab", it.id)), Sense::click_and_drag());
                        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, it.active, &it.label));
                        let cr = Rect::from_center_size(rect.right_center() - vec2(14.0, 0.0), vec2(18.0, 18.0));
                        let on_close = closable && pointer.is_some_and(|p| cr.contains(p));

                        let hovered = resp.hovered() || lifted;
                        let fill = if it.active || lifted {
                            t.surface
                        } else if hovered {
                            t.surface_alt
                        } else {
                            Color32::TRANSPARENT
                        };
                        let stroke = if it.active || lifted {
                            Stroke::new(1.0, t.border)
                        } else {
                            Stroke::NONE
                        };
                        if lifted {
                            let shadow = ui.visuals().popup_shadow;
                            ui.painter().add(shadow.as_shape(rect, t.r_small()));
                        }
                        ui.painter()
                            .rect(rect, t.r_small(), fill, stroke, egui::StrokeKind::Inside);
                        if it.active {
                            let y = rect.bottom() - 1.5;
                            ui.painter().line_segment(
                                [pos2(rect.left() + 8.0, y), pos2(rect.right() - 8.0, y)],
                                Stroke::new(2.0, t.accent),
                            );
                        }
                        let dot = match it.state {
                            "online" => t.success,
                            "connecting" | "reconnecting" => t.warning,
                            _ => t.text_muted,
                        };
                        ui.painter()
                            .circle_filled(rect.left_center() + vec2(13.0, 0.0), 3.5, dot);
                        ui.painter().galley(
                            rect.left_center() + vec2(23.0, -it.galley.size().y / 2.0),
                            it.galley.clone(),
                            it.color,
                        );
                        if closable {
                            let cresp = ui
                                .interact(cr, Id::unique(("tab_close", it.id)), Sense::click())
                                .on_hover_text(format!("{} ({})", tr("Close tab"), shortcut_text("Cmd+W")));
                            cresp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tr("Close tab")));
                            if cresp.hovered() && held.is_none() {
                                ui.painter().rect_filled(cr, t.r_small(), t.surface_alt);
                            }
                            if cresp.hovered() || it.active || hovered {
                                icons::paint(ui, cr.shrink(4.0), Icon::Close, t.text_muted);
                            }
                            if cresp.clicked() {
                                act = Some(("close", it.id));
                            }
                        }

                        // Switch on press, like a browser, not only on release.
                        let pressed = resp.is_pointer_button_down_on() && down;
                        if (pressed || resp.clicked()) && !it.active && !on_close && act.is_none() {
                            act = Some(("select", it.id));
                        }
                        if resp.drag_started() && !on_close {
                            let origin = ui.input(|i| i.pointer.press_origin()).or(pointer);
                            self.tab_drag = Some(crate::app::TabDrag {
                                id: it.id,
                                grab: origin.map_or(it.w / 2.0, |p| p.x - rect.left()),
                                cancelled: false,
                            });
                        }
                        if resp.drag_stopped() {
                            if let Some((from, to, _)) = held
                                && lifted
                                && from != to
                            {
                                moved = Some((it.id, to));
                            }
                            self.tab_drag = None;
                        }
                        if resp.middle_clicked() && closable {
                            act = Some(("close", it.id));
                        }
                        let resp = if held.is_none() {
                            resp.on_hover_text(it.label.clone())
                        } else {
                            resp
                        };
                        let pos = order.iter().position(|o| *o == k).unwrap_or(0);
                        resp.context_menu(|ui| {
                            if ui.button(tr("New tab")).clicked() {
                                act = Some(("new", 0));
                                ui.close();
                            }
                            if ui.add_enabled(pos > 0, egui::Button::new(tr("Move left"))).clicked() {
                                moved = Some((it.id, pos - 1));
                                ui.close();
                            }
                            if ui
                                .add_enabled(pos + 1 < items.len(), egui::Button::new(tr("Move right")))
                                .clicked()
                            {
                                moved = Some((it.id, pos + 1));
                                ui.close();
                            }
                            ui.separator();
                            if ui.add_enabled(closable, egui::Button::new(tr("Close tab"))).clicked() {
                                act = Some(("close", it.id));
                                ui.close();
                            }
                        });
                    }
                    let tip = format!("{} ({})", tr("New tab"), shortcut_text("Cmd+T"));
                    if icons::button(ui, t, Icon::Plus, &tip).clicked() {
                        act = Some(("new", 0));
                    }
                })
            });
        if let Some((id, to)) = moved {
            self.exec("tab.move", json!({"tab": id, "to": to}));
        }
        match act {
            Some(("select", id)) => {
                self.exec("tab.select", json!({"tab": id}));
            }
            Some(("close", id)) => {
                self.exec("tab.close", json!({"tab": id}));
            }
            Some(("new", _)) => {
                self.exec("tab.new", json!({}));
            }
            _ => {}
        }
    }

    fn pane_ui(&mut self, ui: &mut Ui, t: &Tokens, side: Side) {
        let rect = ui.max_rect();
        let focused = self.s.tab.focus == side;
        let drop_target = self.drag.as_ref().is_some_and(|d| d.from != side)
            && ui.input(|i| i.pointer.hover_pos()).is_some_and(|p| rect.contains(p));
        let border = if drop_target {
            Stroke::new(2.0, t.accent)
        } else if focused {
            Stroke::new(1.0, t.accent.gamma_multiply(0.6))
        } else {
            Stroke::new(1.0, t.border)
        };
        ui.painter()
            .rect(rect, t.r(), t.surface, border, egui::StrokeKind::Inside);
        // Clicking anywhere in a pane focuses it.
        if ui.input(|i| i.pointer.primary_pressed() && i.pointer.interact_pos().is_some_and(|p| rect.contains(p))) {
            self.focus(side);
        }

        let inner = rect.shrink(1.0);
        let mut ui = ui.new_child(UiBuilder::new().max_rect(inner).layout(Layout::top_down(Align::Min)));
        ui.set_clip_rect(inner);
        let ui = &mut ui;
        let usable = side == Side::Local || self.s.is_online();
        if usable {
            self.mouse_history(ui, side, rect);
        }

        // Header: title + tools
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.add_space(10.0);
            match side {
                Side::Local => {
                    icons::show(ui, Icon::Home, 16.0, t.text_muted);
                    ui.label(RichText::new(tr("Local")).strong());
                    if self.s.demo {
                        widgets::badge(ui, t, tr("Demo"), t.warning);
                    }
                }
                Side::Remote => {
                    let (name, proto) = match &self.s.tab.conn {
                        Conn::Online { site } => (site.name.clone(), Some(site.protocol)),
                        Conn::Connecting { site, .. } => (trf("{name} – connecting …", &[("name", &site.name)]), None),
                        Conn::Off => (tr("Server").to_string(), None),
                    };
                    icons::show(ui, Icon::Server, 16.0, t.text_muted);
                    ui.label(RichText::new(name).strong());
                    if let Some(p) = proto {
                        widgets::badge(ui, t, p.label(), if p.encrypted() { t.success } else { t.warning });
                    }
                }
            }
            if let Some(linked) = &self.s.tab.sync_browse {
                let tip = trf(
                    "Opening a folder here opens the same folder on the other side.\nLinked: {local} and {remote}\nSwitch off: {key}",
                    &[
                        ("local", &linked.local.to_string()),
                        ("remote", &linked.remote.to_string()),
                        ("key", &shortcut_text("Cmd+Y")),
                    ],
                );
                widgets::badge(ui, t, tr("Synced"), t.accent).on_hover_text(tip);
            }
            if self.s.pane(side).loading {
                ui.add(egui::Spinner::new().size(12.0).color(t.accent));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(6.0);
                if side == Side::Remote {
                    self.publish_button(ui, t);
                }
                let tip = format!("{} ({})", tr("New folder"), shortcut_text("Cmd+Shift+N"));
                if icons::button_ex(ui, t, Icon::NewFolder, &tip, false, usable).clicked() {
                    self.focus(side);
                    self.run("file.mkdir");
                }
                let tip = format!("{} (F5)", tr("Refresh"));
                if icons::button_ex(ui, t, Icon::Refresh, &tip, false, usable).clicked() {
                    self.exec("pane.refresh", json!({"side": side}));
                }
                let mut filter = self.s.pane(side).filter.clone();
                let r = ui.add_enabled(
                    usable,
                    TextEdit::singleline(&mut filter)
                        .hint_text(tr("Filter"))
                        .desired_width(130.0),
                );
                if r.changed() {
                    self.exec("pane.filter", json!({"side": side, "text": filter}));
                }
            });
        });

        if !usable {
            self.remote_empty(ui, t);
            return;
        }

        // Path bar
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            ui.spacing_mut().item_spacing.x = 2.0;
            let pane = self.s.pane(side);
            let (can_back, can_fwd, can_up) = (!pane.back.is_empty(), !pane.fwd.is_empty(), !pane.path.is_root());
            if icons::button_ex(ui, t, Icon::Back, tr("Back"), false, can_back).clicked() {
                self.exec("pane.back", json!({"side": side}));
            }
            if icons::button_ex(ui, t, Icon::Forward, tr("Forward"), false, can_fwd).clicked() {
                self.exec("pane.forward", json!({"side": side}));
            }
            let tip = format!("{} ({})", tr("Parent folder"), shortcut_text("Backspace"));
            if icons::button_ex(ui, t, Icon::Up, &tip, false, can_up).clicked() {
                self.exec("pane.up", json!({"side": side}));
            }
            ui.add_space(6.0);
            self.breadcrumbs(ui, t, side);
        });
        ui.add_space(4.0);

        // Column header
        let entries = self.s.visible(side);
        let cols = Columns::new(inner.width(), side);
        let cmp = self.s.comparison();
        let (hrect, _) = ui.allocate_exact_size(vec2(inner.width(), 24.0), Sense::hover());
        ui.painter().rect_filled(hrect, CornerRadius::ZERO, t.surface_alt);
        ui.painter()
            .hline(hrect.x_range(), hrect.bottom(), Stroke::new(1.0, t.border));
        ui.painter()
            .hline(hrect.x_range(), hrect.top(), Stroke::new(1.0, t.border));
        for (col, label, x, w, right) in cols.headers() {
            let r = Rect::from_min_size(pos2(hrect.left() + x, hrect.top()), vec2(w, hrect.height()));
            let resp = ui.interact(r, Id::unique(("col", side as u8, label)), Sense::click());
            let pane = self.s.pane(side);
            let active = pane.sort == col;
            let asc = pane.asc;
            let col_c = if active || resp.hovered() { t.text } else { t.text_muted };
            let (anchor, px) = if right {
                (Align2::RIGHT_CENTER, r.right() - 10.0)
            } else {
                (Align2::LEFT_CENTER, r.left() + 10.0)
            };
            let tr_rect = ui.painter().text(
                pos2(px, r.center().y),
                anchor,
                tr(label),
                FontId::proportional(11.5),
                col_c,
            );
            if active {
                let ax = if right {
                    tr_rect.left() - 8.0
                } else {
                    tr_rect.right() + 8.0
                };
                let icon = if asc { Icon::ChevronUp } else { Icon::ChevronDown };
                icons::paint(
                    ui,
                    Rect::from_center_size(pos2(ax, r.center().y), vec2(10.0, 10.0)),
                    icon,
                    t.accent,
                );
            }
            if resp.clicked() {
                self.exec("pane.sort", json!({"side": side, "column": col}));
            }
        }

        // Rows
        let footer_h = 26.0;
        let list_h = (ui.available_height() - footer_h).max(40.0);
        let mut open_dir: Option<String> = None;
        let mut transfer: Option<Vec<String>> = None;
        let mut run_cmd: Option<&'static str> = None;
        let mut edit_file: Option<String> = None;
        let mut preview_file: Option<String> = None;
        let mut local_cmd: Option<(&'static str, String)> = None;
        let mut click: Option<(usize, Modifiers, bool)> = None;
        let mut go_up = false;
        let parent_row = usize::from(!self.s.pane(side).path.is_root());
        let row_h = t.row_height;
        // Dragging from the other pane over a folder: the drop goes into it (issue #10).
        let mut drop_into: Option<VPath> = None;
        let drop_over = |ui: &Ui, r: Rect| {
            // Rows are spaced; a drop in the gap between two folders belongs to one of them.
            let r = r.expand2(vec2(0.0, ui.spacing().item_spacing.y / 2.0));
            let r = r.intersect(ui.clip_rect());
            drop_target && ui.input(|i| i.pointer.hover_pos()).is_some_and(|p| r.contains(p))
        };
        let mark_drop = |ui: &Ui, r: Rect| {
            let stroke = Stroke::new(2.0, t.accent);
            ui.painter()
                .rect_stroke(r.shrink2(vec2(4.0, 1.0)), t.r_small(), stroke, egui::StrokeKind::Inside);
        };
        // Keyboard moves: scroll just enough to show the cursor row.
        let si = side as usize;
        let mut forced: Option<f32> = None;
        if let Some((sside, idx)) = self.scroll_to
            && sside == side
        {
            let off = self.scroll_off[si];
            let top = (idx + parent_row) as f32 * row_h;
            if top < off {
                forced = Some(top);
            } else if top + row_h > off + list_h {
                forced = Some(top + row_h - list_h);
            }
            self.scroll_to = None;
        }
        let mut area = egui::ScrollArea::vertical();
        if let Some(off) = forced {
            area = area.vertical_scroll_offset(off);
        }
        // Empty space of the list (issue #2): registered before the rows, so a row always
        // gets its own clicks; whatever no row covers lands here.
        let list_rect = Rect::from_min_size(ui.cursor().min, vec2(inner.width(), list_h));
        let background = ui.interact(list_rect, Id::unique(("list-bg", side as u8)), Sense::click());
        let scroll_out = area
            .id_salt(("rows", side as u8, self.s.active_tab))
            .max_height(list_h)
            .min_scrolled_height(list_h)
            .auto_shrink(false)
            .show_rows(ui, row_h, (entries.len() + parent_row).max(1), |ui, range| {
                for i in range {
                    if i < parent_row {
                        // ".." row: one level up, in addition to the toolbar arrow.
                        let (r, resp) = ui.allocate_exact_size(vec2(inner.width(), row_h), Sense::click());
                        resp.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::ListBoxOption, true, tr("Parent folder"))
                        });
                        if resp.hovered() {
                            ui.painter()
                                .rect_filled(r.shrink2(vec2(4.0, 1.0)), t.r_small(), t.row_hover);
                        }
                        icons::paint(
                            ui,
                            Rect::from_center_size(pos2(r.left() + 20.0, r.center().y), vec2(15.0, 15.0)),
                            Icon::Folder,
                            t.folder,
                        );
                        ui.painter().text(
                            pos2(r.left() + 34.0, r.center().y),
                            Align2::LEFT_CENTER,
                            "..",
                            FontId::proportional(13.0),
                            t.text,
                        );
                        if resp.double_clicked() {
                            go_up = true;
                        }
                        if drop_over(ui, r) {
                            drop_into = self.s.pane(side).path.parent();
                            mark_drop(ui, r);
                        }
                        continue;
                    }
                    let idx = i - parent_row;
                    let Some(n) = entries.get(idx) else { continue };
                    let (r, resp) = ui.allocate_exact_size(vec2(inner.width(), row_h), Sense::click_and_drag());
                    let sel = self.s.pane(side).selected.contains(&n.name);
                    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListBoxOption, true, sel, &n.name));
                    let bg = if sel {
                        t.row_selected
                    } else if resp.hovered() {
                        t.row_hover
                    } else {
                        Color32::TRANSPARENT
                    };
                    ui.painter().rect_filled(r.shrink2(vec2(4.0, 1.0)), t.r_small(), bg);
                    let status = cmp.as_ref().and_then(|c| c.get(side, &n.name));
                    cols.paint_row(ui, t, r, n, status == Some(Cmp::Same));
                    if let Some(c) = status {
                        cols.paint_compare(ui, t, r, side, c);
                    }

                    if n.is_dir() && drop_over(ui, r) {
                        drop_into = self.s.pane(side).path.join(&n.name).ok();
                        mark_drop(ui, r);
                    }

                    if resp.clicked() || resp.secondary_clicked() && !sel {
                        click = Some((idx, ui.input(|i| i.modifiers), resp.secondary_clicked()));
                    }
                    if resp.double_clicked() {
                        if n.is_dir() {
                            open_dir = Some(n.name.clone());
                        } else {
                            transfer = Some(vec![n.name.clone()]);
                        }
                    }
                    if resp.drag_started() {
                        let names: Vec<String> = if sel {
                            self.s.pane(side).selected.iter().cloned().collect()
                        } else {
                            vec![n.name.clone()]
                        };
                        if !sel {
                            click = Some((idx, Modifiers::NONE, false));
                        }
                        self.drag = Some(Drag {
                            from: side,
                            names,
                            into: None,
                        });
                    }
                    resp.context_menu(|ui| {
                        ui.set_min_width(210.0);
                        let n_sel = self.s.pane(side).selected.len().max(1).to_string();
                        let (label, icon) = match side {
                            Side::Local => (trf("Upload ({count})", &[("count", &n_sel)]), Icon::Upload),
                            Side::Remote => (trf("Download ({count})", &[("count", &n_sel)]), Icon::Download),
                        };
                        let online = self.s.is_online();
                        ui.horizontal(|ui| {
                            icons::show(ui, icon, 14.0, t.accent);
                            if ui
                                .add_enabled(online, egui::Button::new(RichText::new(label).strong()).frame(false))
                                .clicked()
                            {
                                transfer = Some(self.s.pane(side).selected.iter().cloned().collect());
                                ui.close();
                            }
                        });
                        if !online {
                            ui.label(widgets::muted(t, tr("Not connected")));
                        }
                        ui.separator();
                        if n.is_dir() && ui.button(tr("Open")).clicked() {
                            open_dir = Some(n.name.clone());
                            ui.close();
                        }
                        if !n.is_dir() {
                            let label = format!("{}    {}", tr("Preview"), shortcut_text("Space"));
                            if ui
                                .add_enabled(side == Side::Local || online, egui::Button::new(label))
                                .clicked()
                            {
                                preview_file = Some(n.name.clone());
                                ui.close();
                            }
                        }
                        if side == Side::Remote && !n.is_dir() {
                            // Issue #3: "Open" is what people look for; it is the edit function.
                            let label = format!("{}    {}", tr("Open / edit"), shortcut_text("F4"));
                            if ui.add_enabled(online, egui::Button::new(label)).clicked() {
                                edit_file = Some(n.name.clone());
                                ui.close();
                            }
                        }
                        if side == Side::Local && !self.s.demo {
                            if !n.is_dir() && ui.button(tr("Open with default program")).clicked() {
                                local_cmd = Some(("file.open", n.name.clone()));
                                ui.close();
                            }
                            if ui.button(tr("Show in file manager")).clicked() {
                                local_cmd = Some(("file.reveal", n.name.clone()));
                                ui.close();
                            }
                        }
                        for (id, label) in [
                            ("file.rename", tr("Rename…")),
                            ("file.chmod", tr("Change permissions…")),
                            ("file.copyPath", tr("Copy path")),
                            ("file.mkdir", tr("New folder…")),
                            ("file.create", tr("New file…")),
                        ] {
                            if ui.button(label).clicked() {
                                run_cmd = Some(id);
                                ui.close();
                            }
                        }
                        ui.separator();
                        if ui.button(RichText::new(tr("Delete…")).color(t.danger)).clicked() {
                            run_cmd = Some("file.delete");
                            ui.close();
                        }
                    });
                }
                if entries.is_empty() {
                    let (r, _) = ui.allocate_exact_size(vec2(inner.width(), row_h * 2.0), Sense::hover());
                    let msg = if self.s.pane(side).filter.is_empty() {
                        tr("Folder is empty")
                    } else {
                        tr("No matches for the filter")
                    };
                    ui.painter().text(
                        r.center(),
                        Align2::CENTER_CENTER,
                        msg,
                        FontId::proportional(12.5),
                        t.text_muted,
                    );
                }
            });

        self.scroll_off[si] = scroll_out.state.clamped_offset().y;
        if let Some((idx, m, right)) = click {
            self.click_row(side, &entries, idx, m, right);
        }
        self.list_background(&background, side, &entries);
        // Drop from the other pane
        if let Some(d) = &mut self.drag
            && d.from != side
        {
            d.into = drop_into;
        }
        if let Some(d) = &self.drag
            && d.from != side
            && ui.input(|i| i.pointer.any_released())
            && ui.input(|i| i.pointer.interact_pos()).is_some_and(|p| rect.contains(p))
        {
            let d = d.clone();
            self.drag = None;
            self.transfer_into(d.from, d.names, d.into);
        }
        if let Some(name) = open_dir {
            self.exec("pane.enter", json!({"side": side, "name": name}));
        }
        if let Some(names) = transfer {
            self.transfer(side, names);
        }
        if let Some(id) = run_cmd {
            self.focus(side);
            self.run(id);
        }
        if let Some(name) = edit_file {
            self.exec("file.edit", json!({ "name": name }));
        }
        if let Some((id, name)) = local_cmd {
            self.focus(side);
            self.exec(id, json!({"side": side, "name": name}));
        }
        if let Some(name) = preview_file {
            self.focus(side);
            self.exec("file.preview", json!({"side": side, "name": name}));
        }
        if go_up {
            self.exec("pane.up", json!({"side": side}));
        }

        // Footer
        let (frect, _) = ui.allocate_exact_size(vec2(inner.width(), footer_h), Sense::hover());
        ui.painter()
            .hline(frect.x_range(), frect.top(), Stroke::new(1.0, t.border));
        let pane = self.s.pane(side);
        let dirs = entries.iter().filter(|e| e.is_dir()).count();
        let files = entries.len() - dirs;
        let mut text = trf(
            "{files} files, {dirs} folders",
            &[("files", &files.to_string()), ("dirs", &dirs.to_string())],
        );
        if !pane.selected.is_empty() {
            let size: u64 = entries
                .iter()
                .filter(|e| pane.selected.contains(&e.name))
                .map(|e| e.size)
                .sum();
            text += " · ";
            text += &trf(
                "{count} selected ({size})",
                &[("count", &pane.selected.len().to_string()), ("size", &fmt_size(size))],
            );
        }
        if pane.truncated {
            text += " · ";
            text += tr("list shortened");
        }
        if let Some(c) = self.s.comparison() {
            text += " · ";
            text += &trf("{count} differ", &[("count", &c.differences(side).to_string())]);
            if c.sizes_only {
                // FTP without MLSD: times have no zone, so only sizes were compared.
                text += " · ";
                text += tr("sizes only (server times without time zone)");
            }
        }
        ui.painter().text(
            frect.left_center() + vec2(12.0, 0.0),
            Align2::LEFT_CENTER,
            text,
            FontId::proportional(11.5),
            t.text_muted,
        );
        if self.s.settings.show_hidden {
            ui.painter().text(
                frect.right_center() - vec2(12.0, 0.0),
                Align2::RIGHT_CENTER,
                tr("hidden files shown"),
                FontId::proportional(11.5),
                t.text_muted,
            );
        }
    }

    /// Empty space in a file list: a click clears the selection, a right click opens the
    /// folder menu (new folder, refresh, select all, copy path, view switches, sync).
    fn list_background(&mut self, bg: &egui::Response, side: Side, entries: &[Entry]) {
        if bg.clicked() {
            self.focus(side);
            self.exec("pane.select", json!({"side": side, "names": []}));
        }
        let online = self.s.is_online();
        let usable = side == Side::Local || online;
        let mut action: Option<&'static str> = None;
        bg.context_menu(|ui| {
            ui.set_min_width(220.0);
            if !usable {
                ui.label(widgets::muted(
                    &Tokens::for_theme(ui.ctx().theme()),
                    tr("Not connected"),
                ));
                return;
            }
            let item = |ui: &mut Ui, id: &'static str, label: &str| {
                let text = match command_meta(id).and_then(|(_, k)| k) {
                    Some(k) => format!("{label}    {}", shortcut_text(k)),
                    None => label.to_string(),
                };
                ui.button(text).clicked().then_some(id)
            };
            let mut chosen = item(ui, "file.mkdir", tr("New folder…"));
            chosen = chosen.or(item(ui, "file.create", tr("New file…")));
            chosen = chosen.or(item(ui, "pane.refresh", tr("Refresh")));
            if !entries.is_empty() {
                chosen = chosen.or(item(ui, "ui.selectAll", tr("Select all")));
            }
            chosen = chosen.or(item(ui, "ui.copyFolderPath", tr("Copy folder path")));
            if side == Side::Local && !self.s.demo {
                chosen = chosen.or(item(ui, "ui.revealFolder", tr("Show in file manager")));
            }
            ui.separator();
            let mut hidden = self.s.settings.show_hidden;
            if ui.checkbox(&mut hidden, tr("Show hidden files")).clicked() {
                chosen = chosen.or(Some("view.toggleHidden"));
            }
            if online {
                let mut cmp = self.s.compare;
                if ui.checkbox(&mut cmp, tr("Compare folders")).clicked() {
                    chosen = chosen.or(Some("compare.toggle"));
                }
                let mut linked = self.s.tab.sync_browse.is_some();
                if ui.checkbox(&mut linked, tr("Synchronized browsing")).clicked() {
                    chosen = chosen.or(Some("browse.sync"));
                }
                if !self.s.demo {
                    ui.separator();
                    chosen = chosen.or(item(ui, "sync.setup", tr("Synchronize…")));
                }
            }
            if chosen.is_some() {
                action = chosen;
                ui.close();
            }
        });
        let Some(id) = action else { return };
        self.focus(side);
        match id {
            "ui.revealFolder" => {
                self.exec("file.reveal", json!({"side": "local", "folder": true}));
            }
            "ui.selectAll" => {
                let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
                self.exec("pane.select", json!({"side": side, "names": names}));
            }
            "ui.copyFolderPath" => {
                let text = self.s.pane(side).path.to_string();
                self.clipboard = Some(text.clone());
                self.notify(trf("Copied: {path}", &[("path", &text)]));
            }
            other => self.run(other),
        }
    }

    fn click_row(&mut self, side: Side, entries: &[Entry], i: usize, m: Modifiers, right: bool) {
        let Some(n) = entries.get(i) else { return };
        let name = n.name.clone();
        let pane = self.s.pane(side);
        let mut sel = pane.selected.clone();
        let mut anchor = name.clone();
        if m.shift && !right {
            let a = pane
                .anchor
                .as_ref()
                .and_then(|a| entries.iter().position(|e| &e.name == a))
                .unwrap_or(i);
            let (lo, hi) = (a.min(i), a.max(i));
            if !m.command {
                sel.clear();
            }
            for e in &entries[lo..=hi] {
                sel.insert(e.name.clone());
            }
            anchor = pane.anchor.clone().unwrap_or(name);
        } else if m.command && !right {
            if !sel.remove(&name) {
                sel.insert(name);
            }
        } else {
            sel.clear();
            sel.insert(name);
        }
        let names: Vec<String> = sel.into_iter().collect();
        self.cursor[side as usize] = Some(n.name.clone());
        self.exec("pane.select", json!({"side": side, "names": names, "anchor": anchor}));
    }

    fn breadcrumbs(&mut self, ui: &mut Ui, t: &Tokens, side: Side) {
        let width = ui.available_width() - 10.0;
        let edit_id = Id::unique(("path_edit_text", side as u8));
        let editing: Option<String> = ui.data(|d| d.get_temp(edit_id));
        if let Some(mut text) = editing {
            let r = ui.add(
                TextEdit::singleline(&mut text)
                    .desired_width(width)
                    .font(egui::TextStyle::Monospace),
            );
            // Only when it opens: asking every frame would take the focus right back after
            // Enter or a click elsewhere.
            if !r.lost_focus() && !ui.memory(|m| m.had_focus_last_frame(r.id)) {
                r.request_focus();
            }
            if r.lost_focus() {
                if ui.input(|i| i.key_pressed(Key::Enter)) {
                    self.exec("pane.open", json!({"side": side, "path": text}));
                }
                ui.data_mut(|d| d.remove::<String>(edit_id));
            } else {
                ui.data_mut(|d| d.insert_temp(edit_id, text));
            }
            return;
        }
        let frame = egui::Frame::new()
            .fill(t.surface_alt)
            .corner_radius(t.r_small())
            .inner_margin(Margin::symmetric(6, 2));
        let path = self.s.pane(side).path.clone();
        let go = frame
            .show(ui, |ui| {
                ui.set_width(width - 12.0);
                ui.spacing_mut().item_spacing.x = 0.0;
                let mut go = None;
                // Windows paths start with the drive (C:), not with "/".
                let drive_root = cfg!(windows) && side == Side::Local && !self.s.demo;
                let root_label = if drive_root { tr("Drives") } else { "/" };
                if ui
                    .add(egui::Button::new(RichText::new(root_label).color(t.text_muted)).frame(false))
                    .clicked()
                {
                    go = Some(0);
                }
                if drive_root && !segs_empty(&path) {
                    icons::show(ui, Icon::ChevronRight, 12.0, t.text_muted);
                }
                let segs = path.segments();
                for (i, seg) in segs.iter().enumerate() {
                    if i > 0 {
                        icons::show(ui, Icon::ChevronRight, 12.0, t.text_muted);
                    }
                    let seg = if drive_root && i == 0 {
                        format!("{seg}\\")
                    } else {
                        seg.clone()
                    };
                    let last = i + 1 == segs.len();
                    let txt = RichText::new(seg).color(if last { t.text } else { t.text_muted });
                    if ui.add(egui::Button::new(txt).frame(false)).clicked() {
                        go = Some(i + 1);
                    }
                }
                // Empty space → edit as text
                let rest = ui.available_rect_before_wrap();
                let r = ui.interact(rest, Id::unique(("path_edit", side as u8)), Sense::click());
                if r.clicked() {
                    ui.data_mut(|d| d.insert_temp(edit_id, path.to_string()));
                }
                r.on_hover_text(tr("Click to type a path"));
                go
            })
            .inner;
        if let Some(n) = go {
            self.exec("pane.open", json!({"side": side, "path": path.prefix(n).to_string()}));
        }
    }

    fn remote_empty(&mut self, ui: &mut Ui, t: &Tokens) {
        let rect = ui.available_rect_before_wrap();
        let mut child = ui.new_child(UiBuilder::new().max_rect(rect).layout(Layout::top_down(Align::Center)));
        let ui = &mut child;
        ui.add_space((rect.height() / 2.0 - 90.0).max(10.0));
        if let Conn::Connecting { site, .. } = &self.s.tab.conn {
            ui.add(egui::Spinner::new().size(28.0).color(t.accent));
            ui.add_space(10.0);
            ui.label(RichText::new(trf("Connecting to {host} …", &[("host", &site.host)])).size(15.0));
            ui.label(widgets::muted(
                t,
                format!("{} · {} {}", site.protocol.label(), tr("Port"), site.port),
            ));
            return;
        }
        if let Some(r) = self.s.tab.waiting_reconnect() {
            // Lost and waiting for the next automatic attempt: say when, offer now or stop.
            let host = r.site.host.clone();
            let status = reconnect_status(&self.s).unwrap_or_default();
            ui.add(egui::Spinner::new().size(28.0).color(t.warning));
            ui.add_space(10.0);
            ui.label(RichText::new(trf("Connection to {host} lost", &[("host", &host)])).size(15.0));
            ui.label(widgets::muted(t, status));
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                // Centre the two buttons.
                ui.add_space((ui.available_width() - 230.0).max(0.0) / 2.0);
                if widgets::primary(ui, t, tr("Reconnect now")).clicked() {
                    self.exec("site.reconnect", json!({}));
                }
                if widgets::secondary(ui, t, tr("Stop trying")).clicked() {
                    self.exec("site.disconnect", json!({}));
                }
            });
            return;
        }
        icons::show(ui, Icon::Plug, 40.0, t.text_muted.gamma_multiply(0.7));
        ui.add_space(10.0);
        ui.label(RichText::new(tr("Not connected")).size(16.0).strong());
        ui.label(widgets::muted(t, tr("Pick a server on the left or use quick connect.")));
        ui.add_space(12.0);
        if let Some(id) = self.s.selected_site
            && let Some(site) = self.s.site(id).cloned()
        {
            if widgets::primary(ui, t, &trf("Connect to “{name}”", &[("name", &site.name)])).clicked() {
                self.exec("site.connect", json!({"id": id}));
            }
        } else if widgets::primary(ui, t, tr("New server…")).clicked() {
            self.run("site.new");
        }
    }

    // ---- queue -----------------------------------------------------------------------------

    fn queue_panel(&mut self, ui: &mut Ui, t: &Tokens) {
        t.card().show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                let tr_ = &self.s.transfers;
                let q = tr_
                    .iter()
                    .filter(|x| matches!(x.state, TState::Queued | TState::Running | TState::Paused))
                    .count();
                let f = tr_.iter().filter(|x| matches!(x.state, TState::Failed(_))).count();
                let d = tr_.iter().filter(|x| x.state == TState::Done).count();
                let e = self.s.edits.len();
                let mut tab = self.tab;
                widgets::segmented(
                    ui,
                    t,
                    &mut tab,
                    &[
                        (BottomTab::Queue, &format!("{}  {q}", tr("Queue"))),
                        (BottomTab::Failed, &format!("{}  {f}", tr("Failed"))),
                        (BottomTab::Done, &format!("{}  {d}", tr("Finished"))),
                        (BottomTab::Edits, &format!("{}  {e}", tr("Editing"))),
                        (BottomTab::Log, tr("Log")),
                    ],
                );
                self.tab = tab;
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_space(6.0);
                    match self.tab {
                        BottomTab::Queue => {
                            let (icon, tip, id) = if self.s.queue_paused {
                                (Icon::Play, tr("Resume all"), "queue.resumeAll")
                            } else {
                                (Icon::Pause, tr("Pause all"), "queue.pauseAll")
                            };
                            if icons::button(ui, t, icon, tip).clicked() {
                                self.run(id);
                            }
                            if self.s.queue_paused {
                                ui.label(RichText::new(tr("paused")).color(t.warning));
                            } else {
                                let speed: f64 = self
                                    .s
                                    .transfers
                                    .iter()
                                    .filter(|x| x.state == TState::Running)
                                    .map(|x| x.speed)
                                    .sum();
                                if speed > 0.0 {
                                    ui.label(widgets::muted(t, format!("{}/s", fmt_size(speed as u64))));
                                }
                            }
                        }
                        BottomTab::Failed => {
                            if icons::button(ui, t, Icon::Retry, tr("Retry all")).clicked() {
                                self.run("queue.retryFailed");
                            }
                        }
                        BottomTab::Done => {
                            if icons::button(ui, t, Icon::Trash, tr("Clear list")).clicked() {
                                self.run("queue.clearDone");
                            }
                        }
                        BottomTab::Log => {
                            if icons::button(ui, t, Icon::Trash, tr("Clear log")).clicked() {
                                self.exec("log.clear", json!({}));
                            }
                        }
                        BottomTab::Edits => {}
                    }
                });
            });
            ui.add_space(4.0);
            let r = ui.available_rect_before_wrap();
            ui.painter().hline(r.x_range(), r.top(), Stroke::new(1.0, t.border));
            match self.tab {
                BottomTab::Log => self.log_view(ui, t),
                BottomTab::Edits => self.edit_list(ui, t),
                _ => self.transfer_list(ui, t),
            }
        });
    }

    /// Server files open in a local editor: state, and what can be done with each.
    fn edit_list(&mut self, ui: &mut Ui, t: &Tokens) {
        use ftpcraft_engine::edit::EditState;
        let items = self.s.edits.clone();
        if items.is_empty() {
            let r = ui.available_rect_before_wrap();
            ui.painter().text(
                r.center(),
                Align2::CENTER_CENTER,
                trf(
                    "No files open for editing. Select a file on the server and press {key}.",
                    &[("key", &shortcut_text("F4"))],
                ),
                FontId::proportional(12.5),
                t.text_muted,
            );
            return;
        }
        let mut action: Option<(&str, serde_json::Value)> = None;
        let area = egui::ScrollArea::vertical().id_salt("edits");
        area.auto_shrink(false).show(ui, |ui| {
            for x in &items {
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
                if resp.hovered() {
                    ui.painter()
                        .rect_filled(r.shrink2(vec2(4.0, 1.0)), t.r_small(), t.row_hover);
                }
                // State as colour, icon and text (never colour alone).
                let (icon, color, status) = match &x.state {
                    EditState::Downloading => (Icon::Download, t.accent, tr("downloading…").to_string()),
                    EditState::Uploading => (Icon::Upload, t.accent, tr("uploading…").to_string()),
                    EditState::Watching if x.dirty => (Icon::Edit, t.warning, tr("changes not uploaded").to_string()),
                    EditState::Watching if x.uploads > 0 => (
                        Icon::Check,
                        t.success,
                        trf("watching · uploaded {count}×", &[("count", &x.uploads.to_string())]),
                    ),
                    EditState::Watching => (Icon::Edit, t.accent, tr("watching for changes").to_string()),
                    EditState::Conflict { deleted: true } => {
                        (Icon::Warning, t.danger, tr("deleted on the server").to_string())
                    }
                    EditState::Conflict { .. } => (Icon::Warning, t.danger, tr("changed on the server").to_string()),
                    EditState::Failed { error } => (Icon::Warning, t.danger, error.clone()),
                };
                icons::paint(
                    ui,
                    Rect::from_center_size(r.left_center() + vec2(20.0, 0.0), vec2(16.0, 16.0)),
                    icon,
                    color,
                );
                ui.painter().text(
                    r.left_top() + vec2(40.0, 5.0),
                    Align2::LEFT_TOP,
                    &x.name,
                    FontId::proportional(13.0),
                    t.text,
                );
                ui.painter().text(
                    r.left_bottom() + vec2(40.0, -5.0),
                    Align2::LEFT_BOTTOM,
                    format!("{} · {}", x.server, x.remote),
                    FontId::proportional(11.0),
                    t.text_muted,
                );
                let right = r.right() - 8.0;
                let info_x = right - 420.0;
                ui.painter().text(
                    pos2(info_x, r.center().y),
                    Align2::LEFT_CENTER,
                    status,
                    FontId::proportional(11.5),
                    // Problems: normal text (status colours are too light for text); the red
                    // warning icon on the left carries the colour.
                    if matches!(x.state, EditState::Conflict { .. } | EditState::Failed { .. }) {
                        t.text
                    } else {
                        t.text_muted
                    },
                );
                let btn = |ui: &mut Ui, x_off: f32, icon: Icon, tip: &str| {
                    let br = Rect::from_center_size(pos2(right - x_off, r.center().y), vec2(28.0, 28.0));
                    let mut child = ui.new_child(UiBuilder::new().max_rect(br));
                    icons::button(&mut child, t, icon, tip).clicked()
                };
                let id = json!({"id": x.id});
                if btn(ui, 14.0, Icon::Close, tr("Stop editing")) {
                    action = Some(("edit.stop", id.clone()));
                }
                let conflict = matches!(x.state, EditState::Conflict { .. });
                let can_upload = x.dirty && matches!(x.state, EditState::Watching | EditState::Failed { .. });
                if conflict && btn(ui, 46.0, Icon::Warning, tr("Decide…")) {
                    action = Some(("ui.editConflict", id.clone()));
                }
                if can_upload && btn(ui, 46.0, Icon::Upload, tr("Upload now")) {
                    action = Some(("edit.upload", id.clone()));
                }
                if !matches!(x.state, EditState::Downloading) && btn(ui, 78.0, Icon::Edit, tr("Open in editor")) {
                    action = Some(("edit.open", id.clone()));
                }
            }
        });
        match action {
            Some(("ui.editConflict", p)) => {
                if let Some(e) = self.s.edits.iter().find(|e| Some(e.id) == p["id"].as_u64()) {
                    self.dialog = Some(crate::app::Dialog::EditConflict {
                        id: e.id,
                        name: e.name.clone(),
                        server: e.server.clone(),
                        deleted: matches!(e.state, EditState::Conflict { deleted: true }),
                    });
                }
            }
            Some((cmd, p)) => {
                self.exec(cmd, p);
            }
            None => {}
        }
    }

    fn transfer_list(&mut self, ui: &mut Ui, t: &Tokens) {
        let tab = self.tab;
        let mut items: Vec<_> = self
            .s
            .transfers
            .iter()
            .filter(|x| match tab {
                BottomTab::Queue => matches!(x.state, TState::Queued | TState::Running | TState::Paused),
                BottomTab::Failed => matches!(x.state, TState::Failed(_)),
                BottomTab::Done => x.state == TState::Done,
                BottomTab::Log | BottomTab::Edits => false,
            })
            .cloned()
            .collect();
        if items.is_empty() {
            let r = ui.available_rect_before_wrap();
            let msg = match tab {
                BottomTab::Queue => tr("No transfers. Drag files between the panes or double-click them."),
                BottomTab::Failed => tr("No failed transfers."),
                _ => tr("Nothing finished yet."),
            };
            ui.painter().text(
                r.center(),
                Align2::CENTER_CENTER,
                msg,
                FontId::proportional(12.5),
                t.text_muted,
            );
            return;
        }
        if tab == BottomTab::Queue {
            // In the order they start.
            items.sort_by_key(|x| Priority::ALL.iter().position(|p| *p == x.priority));
        }
        let queue_paused = self.s.queue_paused;
        let mut action: Option<(u64, &str)> = None;
        let mut set_priority: Option<(u64, Priority)> = None;
        let area = egui::ScrollArea::vertical().id_salt(("transfers", tab as u8));
        area.auto_shrink(false).show(ui, |ui| {
            for x in &items {
                let paused_all = queue_paused && x.delete.is_none();
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
                if resp.hovered() {
                    ui.painter()
                        .rect_filled(r.shrink2(vec2(4.0, 1.0)), t.r_small(), t.row_hover);
                }
                let icon = if x.delete.is_some() {
                    Icon::Trash
                } else if x.chmod.is_some() {
                    Icon::Lock
                } else if x.sync.is_some() {
                    Icon::Refresh
                } else if x.direction == Direction::Upload {
                    Icon::Upload
                } else {
                    Icon::Download
                };
                let ic = match x.state {
                    TState::Failed(_) => t.danger,
                    TState::Done => t.success,
                    _ => t.accent,
                };
                icons::paint(
                    ui,
                    Rect::from_center_size(r.left_center() + vec2(20.0, 0.0), vec2(16.0, 16.0)),
                    icon,
                    ic,
                );
                let name = ui.painter().text(
                    r.left_top() + vec2(40.0, 5.0),
                    Align2::LEFT_TOP,
                    &x.name,
                    FontId::proportional(13.0),
                    t.text,
                );
                if tab == BottomTab::Queue && x.delete.is_none() {
                    let mark = match x.priority {
                        Priority::High => Some((Icon::ChevronUp, tr("High priority"), t.accent)),
                        Priority::Low => Some((Icon::ChevronDown, tr("Low priority"), t.text_muted)),
                        Priority::Normal => None,
                    };
                    if let Some((icon, label, color)) = mark {
                        let at = pos2(name.right() + 16.0, name.center().y);
                        icons::paint(ui, Rect::from_center_size(at, vec2(11.0, 11.0)), icon, color);
                        ui.painter().text(
                            at + vec2(9.0, 0.0),
                            Align2::LEFT_CENTER,
                            label,
                            FontId::proportional(11.0),
                            color,
                        );
                    }
                    resp.widget_info(|| {
                        let label = format!("{} » {}", x.name, x.to);
                        egui::WidgetInfo::labeled(egui::Role::ListBoxOption, true, label)
                    });
                    resp.context_menu(|ui| {
                        ui.set_min_width(140.0);
                        ui.label(widgets::muted(t, tr("Priority")));
                        for (p, label) in [
                            (Priority::High, tr("High")),
                            (Priority::Normal, tr("Normal")),
                            (Priority::Low, tr("Low")),
                        ] {
                            if ui.radio(x.priority == p, label).clicked() {
                                set_priority = Some((x.id, p));
                                ui.close();
                            }
                        }
                    });
                }
                let prefix = if x.delete.is_some() {
                    format!("{} · ", tr("Delete"))
                } else if x.chmod.is_some() {
                    format!("{} · ", tr("Permissions"))
                } else if x.sync.is_some() {
                    String::new()
                } else if x.is_dir {
                    format!("{} · ", tr("Folder"))
                } else {
                    String::new()
                };
                let route = if x.delete.is_some() {
                    format!("{prefix}{}", x.from)
                } else {
                    format!("{prefix}{}  »  {}", x.from, x.to)
                };
                ui.painter().text(
                    r.left_bottom() + vec2(40.0, -5.0),
                    Align2::LEFT_BOTTOM,
                    route,
                    FontId::proportional(11.0),
                    t.text_muted,
                );

                let right = r.right() - 8.0;
                let btn = |ui: &mut Ui, x_off: f32, icon: Icon, tip: &str| {
                    let br = Rect::from_center_size(pos2(right - x_off, r.center().y), vec2(28.0, 28.0));
                    let mut child = ui.new_child(UiBuilder::new().max_rect(br));
                    icons::button(&mut child, t, icon, tip).clicked()
                };
                let frac = x.fraction();
                let info_x = right - 420.0;
                match &x.state {
                    TState::Running | TState::Queued | TState::Paused => {
                        let mut child = ui.new_child(
                            UiBuilder::new()
                                .max_rect(Rect::from_min_size(pos2(info_x, r.center().y - 3.0), vec2(160.0, 6.0))),
                        );
                        let color = if x.state == TState::Running && !paused_all {
                            t.accent
                        } else {
                            t.text_muted
                        };
                        // A permission job has no known total: count instead of percent.
                        let counted = x.chmod.is_some() || x.sync.is_some() || x.delete.is_some();
                        if !counted {
                            widgets::progress(&mut child, t, 160.0, frac, color);
                        }
                        if counted && x.state == TState::Running && !paused_all {
                            let sr = Rect::from_center_size(pos2(info_x + 150.0, r.center().y), vec2(14.0, 14.0));
                            let mut spin = ui.new_child(UiBuilder::new().max_rect(sr));
                            spin.add(egui::Spinner::new().size(12.0).color(t.accent));
                        }
                        let pct = format!("{} %", (frac * 100.0) as u32);
                        let seen = (x.done as u64).to_string();
                        let checked = match &x.delete {
                            Some(_) => trf("{count} deleted", &[("count", &seen)]),
                            None => trf("{count} checked", &[("count", &seen)]),
                        };
                        let status = match x.state {
                            TState::Running if counted && paused_all => format!("{checked}  ·  {}", tr("halted")),
                            TState::Running if counted => checked,
                            TState::Queued if counted => tr("waiting").to_string(),
                            TState::Running if paused_all => format!("{pct}  ·  {}", tr("halted")),
                            TState::Running => {
                                let left = (1.0 - f64::from(frac)) * (x.size as f64 / x.speed.max(1.0)).max(2.5);
                                format!(
                                    "{pct}  ·  {}/s  ·  {}",
                                    fmt_size(x.speed as u64),
                                    trf("{time} left", &[("time", &fmt_duration(left))])
                                )
                            }
                            TState::Paused => tr("paused").to_string(),
                            _ => format!("{} · {}", tr("waiting"), fmt_size(x.size)),
                        };
                        ui.painter().text(
                            pos2(info_x + 170.0, r.center().y),
                            Align2::LEFT_CENTER,
                            status,
                            FontId::proportional(11.5),
                            t.text_muted,
                        );
                        let paused = x.state == TState::Paused;
                        if btn(ui, 14.0, Icon::Close, tr("Cancel")) {
                            action = Some((x.id, "queue.cancel"));
                        }
                        let (pi, pt, pc) = if paused {
                            (Icon::Play, tr("Resume"), "queue.resume")
                        } else {
                            (Icon::Pause, tr("Pause"), "queue.pause")
                        };
                        if x.delete.is_none() && btn(ui, 46.0, pi, pt) {
                            action = Some((x.id, pc));
                        }
                    }
                    TState::Failed(err) => {
                        icons::paint(
                            ui,
                            Rect::from_center_size(pos2(info_x + 8.0, r.center().y), vec2(14.0, 14.0)),
                            Icon::Warning,
                            t.danger,
                        );
                        ui.painter().text(
                            pos2(info_x + 22.0, r.center().y),
                            Align2::LEFT_CENTER,
                            err,
                            FontId::proportional(12.0),
                            t.danger,
                        );
                        if btn(ui, 14.0, Icon::Close, tr("Remove")) {
                            action = Some((x.id, "queue.cancel"));
                        }
                        if x.delete.is_none() && btn(ui, 46.0, Icon::Retry, tr("Retry")) {
                            action = Some((x.id, "queue.retry"));
                        }
                    }
                    TState::Done => {
                        // Permission jobs: how many changed, and (warning, not success) how many not.
                        let (icon, color, text) = match &x.chmod {
                            Some(c) => {
                                let mut text = format!(
                                    "{} · {}",
                                    tr("done"),
                                    trf("{count} changed", &[("count", &c.changed.to_string())])
                                );
                                if c.failed > 0 {
                                    text.push_str(" · ");
                                    text.push_str(&trf("{count} failed", &[("count", &c.failed.to_string())]));
                                    (Icon::Warning, t.warning, text)
                                } else {
                                    (Icon::Check, t.success, text)
                                }
                            }
                            None => {
                                let what = match &x.delete {
                                    Some(d) => trf("{count} deleted", &[("count", &d.deleted.to_string())]),
                                    None => fmt_size(x.size),
                                };
                                (Icon::Check, t.success, format!("{} · {what}", tr("done")))
                            }
                        };
                        icons::paint(
                            ui,
                            Rect::from_center_size(pos2(info_x + 8.0, r.center().y), vec2(14.0, 14.0)),
                            icon,
                            color,
                        );
                        ui.painter().text(
                            pos2(info_x + 22.0, r.center().y),
                            Align2::LEFT_CENTER,
                            text,
                            FontId::proportional(12.0),
                            t.text_muted,
                        );
                    }
                }
            }
        });
        if let Some((id, cmd)) = action {
            self.exec(cmd, json!({"id": id}));
        }
        if let Some((id, priority)) = set_priority {
            self.exec("queue.setPriority", json!({"id": id, "priority": priority}));
        }
    }

    fn log_view(&mut self, ui: &mut Ui, t: &Tokens) {
        // Only the visible lines are laid out (the log keeps up to 5 000; all of them cost
        // ~19 ms per frame).
        const ROW_H: f32 = 18.0;
        // With several tabs, each line says which server it is about.
        let tabs = self.s.tab_order.len() > 1;
        // Its own id: the lists of the other tabs sit in the same place, and a shared scroll
        // position made the log open at the oldest line (issue #9).
        egui::ScrollArea::vertical()
            .id_salt("log")
            .auto_shrink(false)
            .stick_to_bottom(true)
            .show_rows(ui, ROW_H, self.s.log.len(), |ui, range| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.spacing_mut().interact_size.y = ROW_H;
                for line in self.s.log.iter().skip(range.start).take(range.len()) {
                    ui.horizontal(|ui| {
                        ui.set_height(ROW_H);
                        ui.add_space(10.0);
                        let ts = fmt_time(&line.time);
                        ui.label(RichText::new(ts).monospace().color(t.text_muted));
                        if tabs && !line.source.is_empty() {
                            ui.label(
                                RichText::new(format!("[{}]", line.source))
                                    .monospace()
                                    .color(t.text_muted),
                            );
                        }
                        let (prefix, c) = match line.kind {
                            LogKind::Info => ("  ", t.text),
                            LogKind::Command => ("› ", t.accent),
                            LogKind::Reply => ("‹ ", t.success),
                            LogKind::Error => ("! ", t.danger),
                        };
                        ui.label(RichText::new(format!("{prefix}{}", line.text)).monospace().color(c));
                    });
                }
            });
    }

    // ---- status bar ------------------------------------------------------------------------

    fn status_bar(&mut self, ui: &mut Ui, t: &Tokens) {
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            let (dot, text, lock) = match &self.s.tab.conn {
                Conn::Off => match reconnect_status(&self.s) {
                    Some(text) => (t.warning, text, None),
                    None => (t.text_muted, tr("Not connected").to_string(), None),
                },
                Conn::Connecting { site, .. } => {
                    (t.warning, trf("Connecting to {host} …", &[("host", &site.host)]), None)
                }
                Conn::Online { site } => (
                    t.success,
                    trf(
                        "Connected · {user}@{host}",
                        &[("user", &site.user), ("host", &site.host)],
                    ),
                    Some(site.protocol),
                ),
            };
            let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
            ui.painter().circle_filled(r.center(), 4.0, dot);
            ui.label(RichText::new(text).size(12.0));
            if let Some(p) = lock {
                ui.add_space(6.0);
                let (icon, c, label) = if p.encrypted() {
                    (Icon::Lock, t.success, format!("{} · {}", p.label(), tr("encrypted")))
                } else {
                    (Icon::Unlock, t.warning, format!("FTP · {}", tr("unencrypted")))
                };
                icons::show(ui, icon, 13.0, c);
                ui.label(RichText::new(label).size(12.0).color(c));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let running = self.s.transfers.iter().filter(|x| x.state == TState::Running).count();
                let waiting = self.s.transfers.iter().filter(|x| x.state == TState::Queued).count();
                let tip = format!("{} ({})", tr("Toggle transfer queue"), shortcut_text("Cmd+J"));
                if icons::button_ex(ui, t, Icon::Log, &tip, self.queue_open, true).clicked() {
                    self.run("view.toggleQueue");
                }
                let counts = trf(
                    "{running} active · {waiting} waiting",
                    &[("running", &running.to_string()), ("waiting", &waiting.to_string())],
                );
                ui.label(widgets::muted(t, counts).size(12.0));
                if let Some((msg, _)) = &self.notice {
                    ui.add_space(16.0);
                    ui.label(RichText::new(msg).size(12.0).color(t.accent));
                }
            });
        });
    }

    // ---- palette ---------------------------------------------------------------------------

    fn palette_overlay(&mut self, ui: &mut Ui, t: &Tokens) {
        let Some(mut pal) = self.palette.take() else { return };
        let ctx = ui.ctx().clone();
        let screen = ctx.content_rect();
        let bd = egui::Area::new(Id::unique("palette_backdrop"))
            .order(Order::Middle)
            .fixed_pos(screen.min)
            .show(&ctx, |ui| {
                let (r, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter().rect_filled(
                    r,
                    CornerRadius::ZERO,
                    Color32::from_black_alpha(if t.dark { 110 } else { 60 }),
                );
                resp
            });
        let mut close = bd.inner.clicked() || ctx.input(|i| i.key_pressed(Key::Escape));

        // Entries: "connect to" servers, then commands that work without parameters.
        let q = pal.query.to_lowercase();
        let mut items: Vec<PaletteItem> = Vec::new();
        for s in &self.s.sites {
            items.push(PaletteItem {
                label: trf("Connect: {name}", &[("name", &s.name)]),
                hint: Some(s.host.clone()),
                command: None,
                site: Some(s.id),
            });
        }
        let ids = crate::app::UI_COMMANDS
            .iter()
            .map(|c| c.id)
            .chain(ftpcraft_engine::COMMANDS.iter().filter(|c| c.palette).map(|c| c.id))
            .chain(["file.mkdir", "file.create", "file.rename", "file.delete", "file.chmod"]);
        for id in ids {
            if !self.enabled(id) || id == "app.palette" {
                continue;
            }
            if let Some((label, shortcut)) = command_meta(id) {
                items.push(PaletteItem {
                    label: tr(label).to_string(),
                    hint: shortcut.map(shortcut_text),
                    command: Some(id),
                    site: None,
                });
            }
        }
        let items: Vec<_> = items
            .into_iter()
            .filter(|it| {
                q.split_whitespace().all(|w| {
                    it.label.to_lowercase().contains(w)
                        || it.hint.as_ref().is_some_and(|h| h.to_lowercase().contains(w))
                })
            })
            .take(9)
            .collect();
        let (down, up, enter) = ctx.input(|i| {
            (
                i.key_pressed(Key::ArrowDown),
                i.key_pressed(Key::ArrowUp),
                i.key_pressed(Key::Enter),
            )
        });
        if down {
            pal.selected = (pal.selected + 1).min(items.len().saturating_sub(1));
        }
        if up {
            pal.selected = pal.selected.saturating_sub(1);
        }
        pal.selected = pal.selected.min(items.len().saturating_sub(1));

        let mut chosen = None;
        egui::Area::new(Id::unique("palette"))
            .order(Order::Foreground)
            .anchor(Align2::CENTER_TOP, vec2(0.0, 70.0))
            .show(&ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .fill(t.surface)
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::same(8))
                    .show(ui, |ui| {
                        ui.set_width(560.0);
                        ui.horizontal(|ui| {
                            icons::show(ui, Icon::Search, 16.0, t.text_muted);
                            let r = ui.add(
                                TextEdit::singleline(&mut pal.query)
                                    .hint_text(tr("Search for a command or server …"))
                                    .frame(egui::Frame::NONE)
                                    .font(FontId::proportional(15.0))
                                    .desired_width(f32::INFINITY),
                            );
                            r.request_focus();
                            if r.changed() {
                                pal.selected = 0;
                            }
                        });
                        ui.add_space(4.0);
                        ui.separator();
                        if items.is_empty() {
                            ui.add_space(8.0);
                            ui.label(widgets::muted(t, tr("No matches")));
                            ui.add_space(8.0);
                        }
                        for (i, it) in items.iter().enumerate() {
                            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
                            if resp.hovered() && ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO) {
                                pal.selected = i;
                            }
                            if i == pal.selected {
                                ui.painter().rect_filled(r, t.r_small(), t.accent_soft);
                            }
                            let icon = if it.site.is_some() {
                                Icon::Server
                            } else {
                                Icon::ChevronRight
                            };
                            icons::paint(
                                ui,
                                Rect::from_center_size(r.left_center() + vec2(14.0, 0.0), vec2(14.0, 14.0)),
                                icon,
                                t.text_muted,
                            );
                            ui.painter().text(
                                r.left_center() + vec2(30.0, 0.0),
                                Align2::LEFT_CENTER,
                                &it.label,
                                FontId::proportional(13.5),
                                t.text,
                            );
                            if let Some(h) = &it.hint {
                                ui.painter().text(
                                    r.right_center() - vec2(10.0, 0.0),
                                    Align2::RIGHT_CENTER,
                                    h,
                                    FontId::proportional(11.5),
                                    t.text_muted,
                                );
                            }
                            if resp.clicked() {
                                chosen = Some(i);
                            }
                        }
                    });
            });
        if enter && !items.is_empty() {
            chosen = Some(pal.selected);
        }
        if let Some(i) = chosen
            && let Some(it) = items.get(i)
        {
            close = true;
            if let Some(id) = it.command {
                self.run(id);
            } else if let Some(sid) = it.site {
                self.exec("site.connect", json!({"id": sid}));
            }
        }
        if close {
            ctx.memory_mut(|m| {
                if let Some(id) = m.focused() {
                    m.surrender_focus(id);
                }
            });
        } else {
            self.palette = Some(pal);
        }
    }

    fn drag_ghost(&mut self, ui: &mut Ui, t: &Tokens) {
        let Some(d) = &self.drag else { return };
        let ctx = ui.ctx().clone();
        if ctx.input(|i| i.pointer.any_released()) {
            self.drag = None;
            return;
        }
        let Some(p) = ctx.input(|i| i.pointer.hover_pos()) else {
            return;
        };
        let label = match d.names.as_slice() {
            [one] => one.clone(),
            many => trf("{count} items", &[("count", &many.len().to_string())]),
        };
        let verb = if d.from == Side::Local {
            tr("Upload")
        } else {
            tr("Download")
        };
        // Say where it will land, so the frame around the folder is not the only sign.
        let into = match &d.into {
            Some(to) => format!("  »  {}", to.name().unwrap_or("/")),
            None => String::new(),
        };
        let painter = ctx.layer_painter(egui::LayerId::new(Order::Tooltip, Id::unique("drag_ghost")));
        let galley = painter.layout_no_wrap(format!("{verb}: {label}{into}"), FontId::proportional(12.5), t.on_accent);
        let r = Rect::from_min_size(p + vec2(14.0, 10.0), galley.size() + vec2(20.0, 10.0));
        painter.rect_filled(r, t.r_small(), t.accent_fill);
        painter.galley(r.min + vec2(10.0, 5.0), galley, t.on_accent);
        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
    }
}

struct PaletteItem {
    label: String,
    hint: Option<String>,
    command: Option<&'static str>,
    site: Option<u32>,
}

/// "Connection lost · next attempt in 5 s (2 of 5)" while an automatic reconnect is planned
/// for the current tab.
fn reconnect_status(s: &ftpcraft_engine::Session) -> Option<String> {
    let r = s.tab.waiting_reconnect()?;
    let secs = r.wait(s.now).unwrap_or_default().ceil() as u64;
    let n = r.attempt + 1;
    let max = ftpcraft_engine::reconnect::RECONNECT_DELAYS.len();
    Some(trf(
        "Connection lost · next attempt in {seconds} s ({n} of {max})",
        &[
            ("seconds", &secs.to_string()),
            ("n", &n.to_string()),
            ("max", &max.to_string()),
        ],
    ))
}

fn segs_empty(p: &ftpcraft_core::VPath) -> bool {
    p.segments().is_empty()
}

/// Minimise, maximise/restore and close, drawn in our own style.
fn window_controls(ui: &mut Ui, t: &Tokens) {
    ui.spacing_mut().item_spacing.x = 0.0;
    let maximized = ui.input(|i| i.viewport().maximized.unwrap_or(false));
    let ctx = ui.ctx().clone();
    let button = |ui: &mut Ui, icon: Icon, label: &str, close: bool| -> bool {
        let (rect, resp) = ui.allocate_exact_size(vec2(32.0, 28.0), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
        let hovered = resp.hovered();
        let (bg, fg) = match (close, hovered) {
            (true, true) => (Color32::from_rgb(0xd9, 0x3b, 0x30), Color32::WHITE),
            (false, true) => (t.surface_alt, t.text),
            _ => (Color32::TRANSPARENT, t.text_muted),
        };
        ui.painter().rect_filled(rect, t.r_small(), bg);
        icons::paint(ui, Rect::from_center_size(rect.center(), vec2(14.0, 14.0)), icon, fg);
        resp.on_hover_text(label).clicked()
    };
    if button(ui, Icon::Close, tr("Close"), true) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
    let (icon, label) = if maximized {
        (Icon::WinRestore, tr("Restore"))
    } else {
        (Icon::WinMaximize, tr("Maximize"))
    };
    if button(ui, icon, label, false) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
    }
    if button(ui, Icon::WinMinimize, tr("Minimize"), false) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
    }
}

fn logo(ui: &mut Ui, t: &Tokens) {
    let (r, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
    ui.painter().rect_filled(r, CornerRadius::same(6), t.accent);
    icons::paint(ui, r.shrink(4.0), Icon::Upload, t.on_accent);
}

/// Column layout of a file pane.
struct Columns {
    name_w: f32,
    size_w: f32,
    date_w: f32,
    perm_w: f32,
}

impl Columns {
    fn new(width: f32, side: Side) -> Self {
        let size_w = 84.0;
        let date_w = 130.0;
        let perm_w = if (side == Side::Remote || cfg!(unix)) && width > 560.0 {
            96.0
        } else {
            0.0
        };
        let name_w = (width - size_w - date_w - perm_w).max(120.0);
        Self {
            name_w,
            size_w,
            date_w,
            perm_w,
        }
    }

    fn headers(&self) -> Vec<(SortCol, &'static str, f32, f32, bool)> {
        let mut v = vec![
            (SortCol::Name, "Name", 0.0, self.name_w, false),
            (SortCol::Size, "Size", self.name_w, self.size_w, true),
            (
                SortCol::Modified,
                "Modified",
                self.name_w + self.size_w,
                self.date_w,
                false,
            ),
        ];
        if self.perm_w > 0.0 {
            v.push((
                SortCol::Mode,
                "Permissions",
                self.name_w + self.size_w + self.date_w,
                self.perm_w,
                false,
            ));
        }
        v
    }

    /// Compare marker at the end of the name column: a coloured tag with text (colour is never
    /// the only signal), and a thin bar on the left edge of the row.
    fn paint_compare(&self, ui: &Ui, t: &Tokens, r: Rect, side: Side, c: Cmp) {
        if c == Cmp::Same {
            return;
        }
        let color = match c {
            Cmp::Only => t.accent,
            Cmp::Newer => t.success,
            Cmp::Older | Cmp::Size => t.warning,
            Cmp::Kind | Cmp::Same => t.danger,
        };
        let p = ui.painter();
        p.rect_filled(
            Rect::from_min_size(pos2(r.left() + 4.0, r.top() + 3.0), vec2(3.0, r.height() - 6.0)),
            1.5,
            color,
        );
        // Text in the normal text colour (status colours only reach 3:1, enough for shapes but
        // not for text); the colour is in the bar, the tint and the outline.
        let galley = p.layout_no_wrap(c.label(side).to_string(), FontId::proportional(11.0), t.text);
        let right = r.left() + self.name_w - 8.0;
        let pill = Rect::from_min_max(
            pos2(right - galley.size().x - 14.0, r.center().y - 9.0),
            pos2(right, r.center().y + 9.0),
        );
        // Opaque first, so a long name never shows through the tag.
        p.rect_filled(pill, 9.0, t.surface);
        p.rect_filled(pill, 9.0, color.gamma_multiply(TAG_TINT));
        p.rect_stroke(pill, 9.0, Stroke::new(1.0, color), egui::StrokeKind::Inside);
        p.galley(pill.center() - galley.size() / 2.0, galley, t.text);
    }

    fn paint_row(&self, ui: &Ui, t: &Tokens, r: Rect, n: &Entry, dim: bool) {
        let p = ui.painter();
        let y = r.center().y;
        let icon = if n.is_dir() { Icon::Folder } else { Icon::File };
        let ic = if n.is_dir() { t.folder } else { t.text_muted };
        icons::paint(
            ui,
            Rect::from_center_size(pos2(r.left() + 20.0, y), vec2(15.0, 15.0)),
            icon,
            ic,
        );
        let name_rect = Rect::from_min_max(
            pos2(r.left() + 34.0, r.top()),
            pos2(r.left() + self.name_w - 6.0, r.bottom()),
        );
        // Hidden files, and entries that are the same on both sides while comparing.
        let color = if n.is_hidden() || dim { t.text_muted } else { t.text };
        let galley = p.layout(n.name.clone(), FontId::proportional(13.0), color, f32::INFINITY);
        let clipped = p.with_clip_rect(name_rect.intersect(p.clip_rect()));
        clipped.galley(pos2(name_rect.left(), y - galley.size().y / 2.0), galley, color);
        if n.kind == EntryKind::Symlink {
            // Small arrow on the icon marks a link.
            icons::paint(
                ui,
                Rect::from_center_size(pos2(r.left() + 25.0, y + 5.0), vec2(8.0, 8.0)),
                Icon::Forward,
                t.accent,
            );
        }
        let small = FontId::proportional(12.0);
        let size = if n.is_dir() {
            "—".to_string()
        } else {
            fmt_size(n.size)
        };
        p.text(
            pos2(r.left() + self.name_w + self.size_w - 10.0, y),
            Align2::RIGHT_CENTER,
            size,
            small.clone(),
            t.text_muted,
        );
        let date = n.modified.as_ref().map(fmt_datetime).unwrap_or_default();
        p.text(
            pos2(r.left() + self.name_w + self.size_w + 10.0, y),
            Align2::LEFT_CENTER,
            date,
            small,
            t.text_muted,
        );
        if self.perm_w > 0.0 {
            p.text(
                pos2(r.left() + self.name_w + self.size_w + self.date_w + 10.0, y),
                Align2::LEFT_CENTER,
                mode_string(n.kind, n.mode),
                FontId::monospace(11.5),
                t.text_muted,
            );
        }
    }
}
