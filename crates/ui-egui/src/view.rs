//! Main window layout: menu bar, quick connect, server sidebar, two file panes,
//! transfer queue and status bar.

use egui::{
    Align, Align2, Color32, CornerRadius, FontId, Id, Key, KeyboardShortcut, Layout, Margin, Modifiers, Order, Rect,
    RichText, Sense, Stroke, TextEdit, Ui, UiBuilder, pos2, vec2,
};

use crate::app::{App, BottomTab, Conn, Dir, Drag, LogKind, Side, SortCol, TState};
use crate::commands::{self, COMMANDS, MENUS};
use crate::icons::{self, Icon};
use crate::mock::{self, Node};
use crate::theme::{ThemeMode, Tokens};
use crate::widgets;

impl App {
    pub fn show(&mut self, ui: &mut Ui) {
        let t = Tokens::for_theme(ui.ctx().theme());
        let dt = f64::from(ui.input(|i| i.stable_dt).min(0.1));
        if self.tick(dt) {
            ui.ctx().request_repaint();
        }
        self.shortcuts(ui);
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
            .show(ui, |ui| self.menu_bar(ui, &t));
        egui::Panel::top("toolbar")
            .frame(egui::Frame::new().fill(t.bg).inner_margin(Margin {
                left: 12,
                right: 12,
                top: 6,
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

        self.palette_overlay(ui, &t);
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
        let table: [(Modifiers, Key, &str); 10] = [
            (cmd, Key::K, "app.palette"),
            (cmd, Key::Comma, "app.settings"),
            (cmd, Key::N, "site.new"),
            (cmd, Key::R, "site.reconnect"),
            (cmd, Key::D, "site.disconnect"),
            (cmd, Key::B, "view.toggleSidebar"),
            (cmd, Key::J, "view.toggleQueue"),
            (cmd, Key::H, "view.toggleHidden"),
            (cmd | Modifiers::SHIFT, Key::N, "pane.newFolder"),
            (cmd, Key::Q, "app.quit"),
        ];
        let mut fire = Vec::new();
        ui.input_mut(|i| {
            for (m, k, id) in table {
                if i.consume_shortcut(&KeyboardShortcut::new(m, k)) {
                    fire.push(id);
                }
            }
        });
        let typing = ui.ctx().egui_wants_keyboard_input();
        if !typing && self.dialog.is_none() && self.palette.is_none() {
            ui.input_mut(|i| {
                for (k, id) in [
                    (Key::F5, "pane.refresh"),
                    (Key::F2, "file.rename"),
                    (Key::Delete, "file.delete"),
                    (Key::Backspace, "pane.up"),
                ] {
                    if i.consume_key(Modifiers::NONE, k) {
                        fire.push(id);
                    }
                }
            });
            self.keyboard_selection(ui);
        }
        for id in fire {
            if self.enabled(id) {
                self.run(id);
            }
        }
    }

    /// Arrow keys move the selection in the focused pane, Enter opens.
    fn keyboard_selection(&mut self, ui: &mut Ui) {
        let (down, up, enter, all) = ui.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::ArrowDown),
                i.consume_key(Modifiers::NONE, Key::ArrowUp),
                i.consume_key(Modifiers::NONE, Key::Enter),
                i.consume_key(Modifiers::COMMAND, Key::A),
            )
        });
        if !(down || up || enter || all) {
            return;
        }
        let side = self.focus;
        if side == Side::Remote && !self.is_online() {
            return;
        }
        let entries = self.entries(side);
        if all {
            self.pane_mut(side).selected = entries.iter().map(|n| n.name.clone()).collect();
            return;
        }
        if enter {
            let sel: Vec<String> = self.pane(side).selected.iter().cloned().collect();
            if let [one] = sel.as_slice()
                && let Some(n) = entries.iter().find(|n| &n.name == one)
                && n.dir
            {
                let mut p = self.pane(side).path.clone();
                p.push(n.name.clone());
                self.pane_mut(side).go(p);
            } else if !sel.is_empty() {
                self.request_transfer(side, sel);
            }
            return;
        }
        let pane = self.pane(side);
        let cur = pane
            .anchor
            .as_ref()
            .and_then(|a| entries.iter().position(|n| &n.name == a));
        let next = match (cur, down) {
            (None, _) => 0,
            (Some(i), true) => (i + 1).min(entries.len().saturating_sub(1)),
            (Some(i), false) => i.saturating_sub(1),
        };
        if let Some(n) = entries.get(next) {
            let pane = self.pane_mut(side);
            pane.selected.clear();
            pane.selected.insert(n.name.clone());
            pane.anchor = Some(n.name.clone());
        }
    }

    /// Files dropped from the operating system's file manager.
    fn external_drop(&mut self, ui: &mut Ui) {
        let dropped = ui.input(|i| i.raw.dropped_files.clone());
        if dropped.is_empty() {
            return;
        }
        if !self.is_online() {
            self.notify("Nicht verbunden – Dateien können erst nach dem Verbinden hochgeladen werden");
            return;
        }
        for f in dropped {
            let path = f.path().to_path_buf();
            let name = path
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            if name.is_empty() {
                continue;
            }
            let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            self.enqueue(Side::Local, Node::file(&name, size, "28.11.2026 09:41"));
        }
    }

    // ---- top ------------------------------------------------------------------------------

    fn menu_bar(&mut self, ui: &mut Ui, t: &Tokens) {
        // The whole bar moves the window; widgets added afterwards take priority over it.
        let bar = ui.max_rect();
        let drag = ui.interact(bar, Id::unique("title_drag"), Sense::click_and_drag());
        if drag.drag_started_by(egui::PointerButton::Primary) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if drag.double_clicked() {
            let max = ui.input(|i| i.viewport().maximized.unwrap_or(false));
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!max));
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
            logo(ui, t);
            ui.add_space(6.0);
            ui.label(RichText::new("FTPCraft").strong().size(14.0));
            ui.add_space(12.0);
            for menu in MENUS {
                ui.menu_button(RichText::new(menu).color(t.text_muted), |ui| {
                    ui.set_min_width(230.0);
                    for spec in COMMANDS.iter().filter(|c| c.menu == menu) {
                        let mut b = egui::Button::new(spec.label);
                        if let Some(s) = commands::shortcut_text(spec) {
                            b = b.shortcut_text(s);
                        }
                        if ui.add_enabled(self.enabled(spec.id), b).clicked() {
                            self.run(spec.id);
                            ui.close();
                        }
                        if matches!(
                            spec.id,
                            "file.copyPath"
                                | "site.edit"
                                | "transfer.download"
                                | "queue.clearDone"
                                | "view.toggleHidden"
                        ) {
                            ui.separator();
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
                    ThemeMode::System => (Icon::Gear, ThemeMode::Light, "Design: System (klicken für Hell)"),
                    ThemeMode::Light => (Icon::Sun, ThemeMode::Dark, "Design: Hell (klicken für Dunkel)"),
                    ThemeMode::Dark => (Icon::Moon, ThemeMode::System, "Design: Dunkel (klicken für System)"),
                };
                if icons::button(ui, t, icon, tip).clicked() {
                    self.theme = next;
                }
                // Palette trigger styled like a search field.
                let (rect, resp) = ui.allocate_exact_size(vec2(240.0, 26.0), Sense::click());
                let resp = resp.on_hover_text("Befehle und Server durchsuchen");
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Befehle durchsuchen"));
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
                    "Befehle durchsuchen …",
                    FontId::proportional(12.5),
                    t.text_muted,
                );
                let key = if cfg!(target_os = "macos") { "⌘K" } else { "Strg K" };
                ui.painter().text(
                    rect.right_center() - vec2(8.0, 0.0),
                    Align2::RIGHT_CENTER,
                    key,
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
                if icons::button_ex(
                    ui,
                    t,
                    Icon::Sidebar,
                    "Serverliste ein-/ausblenden (Strg+B)",
                    self.sidebar_open,
                    true,
                )
                .clicked()
                {
                    self.run("view.toggleSidebar");
                }
            });

        let mut right = ui.new_child(
            UiBuilder::new()
                .max_rect(row)
                .layout(Layout::right_to_left(Align::Center)),
        );
        let online = !matches!(self.conn, Conn::Off);
        if icons::button_ex(&mut right, t, Icon::Close, "Trennen (Strg+D)", false, online).clicked() {
            self.run("site.disconnect");
        }
        let can_reconnect = online || self.selected_site.is_some();
        if icons::button_ex(
            &mut right,
            t,
            Icon::Refresh,
            "Erneut verbinden (Strg+R)",
            false,
            can_reconnect,
        )
        .clicked()
        {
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
                    ui.label(widgets::muted(t, "Schnellverbindung"));
                    egui::ComboBox::from_id_salt("qc_proto")
                        .width(70.0)
                        .selected_text(self.quick.protocol.label())
                        .show_ui(ui, |ui| {
                            for p in mock::Protocol::ALL {
                                ui.selectable_value(&mut self.quick.protocol, p, p.label());
                            }
                        });
                    let port_hint = self.quick.protocol.default_port().to_string();
                    let enter = |r: &egui::Response| r.lost_focus() && r.ctx.input(|i| i.key_pressed(Key::Enter));
                    let r1 = ui.add(
                        TextEdit::singleline(&mut self.quick.host)
                            .hint_text("Host oder sftp://…")
                            .desired_width(210.0),
                    );
                    let r2 = ui.add(
                        TextEdit::singleline(&mut self.quick.user)
                            .hint_text("Benutzer")
                            .desired_width(120.0),
                    );
                    let r3 = ui.add(
                        TextEdit::singleline(&mut self.quick.password)
                            .password(true)
                            .hint_text("Passwort")
                            .desired_width(120.0),
                    );
                    let r4 = ui.add(
                        TextEdit::singleline(&mut self.quick.port)
                            .hint_text(port_hint)
                            .desired_width(46.0),
                    );
                    let go = enter(&r1) || enter(&r2) || enter(&r3) || enter(&r4);
                    if widgets::primary(ui, t, "Verbinden").clicked() || go {
                        self.quick_connect();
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
                ui.label(RichText::new("Server").strong());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if icons::button(ui, t, Icon::Plus, "Neuer Server (Strg+N)").clicked() {
                        self.run("site.new");
                    }
                });
            });
            ui.add(
                TextEdit::singleline(&mut self.site_filter)
                    .hint_text("Server suchen")
                    .desired_width(f32::INFINITY),
            );
            ui.add_space(4.0);

            let filter = self.site_filter.to_lowercase();
            let mut groups: Vec<String> = Vec::new();
            for s in &self.sites {
                if !groups.contains(&s.group) {
                    groups.push(s.group.clone());
                }
            }
            let online_id = match &self.conn {
                Conn::Online { site } => Some((site.id, true)),
                Conn::Connecting { site, .. } => Some((site.id, false)),
                Conn::Off => None,
            };
            let mut connect = None;
            let mut edit = None;
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                for g in groups {
                    let sites: Vec<_> = self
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
                    widgets::section_label(ui, t, &g);
                    for s in sites {
                        let selected = self.selected_site == Some(s.id);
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
                        if let Some((id, done)) = online_id
                            && id == s.id
                        {
                            let c = if done { t.success } else { t.warning };
                            ui.painter()
                                .circle_filled(rect.right_center() - vec2(12.0, 0.0), 4.0, c);
                        }
                        if resp.clicked() {
                            self.selected_site = Some(s.id);
                        }
                        if resp.double_clicked() {
                            connect = Some(s.clone());
                        }
                        let sc = s.clone();
                        resp.context_menu(|ui| {
                            if ui.button("Verbinden").clicked() {
                                connect = Some(sc.clone());
                                ui.close();
                            }
                            if ui.button("Bearbeiten …").clicked() {
                                edit = Some(sc.id);
                                ui.close();
                            }
                            if ui.button("Duplizieren").clicked() {
                                ui.close();
                            }
                            ui.separator();
                            if ui.button(RichText::new("Löschen …").color(t.danger)).clicked() {
                                ui.close();
                            }
                        });
                    }
                }
            });
            if let Some(s) = connect {
                self.connect(s);
            }
            if let Some(id) = edit {
                self.selected_site = Some(id);
                self.run("site.edit");
            }
        });
    }

    // ---- panes -----------------------------------------------------------------------------

    fn panes(&mut self, ui: &mut Ui, t: &Tokens) {
        let full = ui.available_rect_before_wrap();
        let gap = t.gap;
        let w = (full.width() - gap) / 2.0;
        let left = Rect::from_min_size(full.min, vec2(w, full.height()));
        let right = Rect::from_min_size(pos2(full.min.x + w + gap, full.min.y), vec2(w, full.height()));
        ui.scope_builder(UiBuilder::new().max_rect(left), |ui| self.pane_ui(ui, t, Side::Local));
        ui.scope_builder(UiBuilder::new().max_rect(right), |ui| self.pane_ui(ui, t, Side::Remote));
        ui.allocate_rect(full, Sense::hover());
    }

    fn pane_ui(&mut self, ui: &mut Ui, t: &Tokens, side: Side) {
        let rect = ui.max_rect();
        let focused = self.focus == side;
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
            self.focus = side;
        }

        let inner = rect.shrink(1.0);
        let mut ui = ui.new_child(UiBuilder::new().max_rect(inner).layout(Layout::top_down(Align::Min)));
        ui.set_clip_rect(inner);
        let ui = &mut ui;

        // Header: title + tools
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.add_space(10.0);
            match side {
                Side::Local => {
                    icons::show(ui, Icon::Home, 16.0, t.text_muted);
                    ui.label(RichText::new("Lokal").strong());
                }
                Side::Remote => {
                    let (name, enc) = match &self.conn {
                        Conn::Online { site } => (site.name.clone(), Some(site.protocol)),
                        Conn::Connecting { site, .. } => (format!("{} – verbinde …", site.name), None),
                        Conn::Off => ("Server".into(), None),
                    };
                    icons::show(ui, Icon::Server, 16.0, t.text_muted);
                    ui.label(RichText::new(name).strong());
                    if let Some(p) = enc {
                        widgets::badge(ui, t, p.label(), if p.encrypted() { t.success } else { t.warning });
                    }
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(6.0);
                let enabled = side == Side::Local || self.is_online();
                if icons::button_ex(ui, t, Icon::NewFolder, "Neuer Ordner (Strg+Umschalt+N)", false, enabled).clicked()
                {
                    self.focus = side;
                    self.run("pane.newFolder");
                }
                if icons::button_ex(ui, t, Icon::Refresh, "Aktualisieren (F5)", false, enabled).clicked() {
                    self.focus = side;
                    self.run("pane.refresh");
                }
                let pane = self.pane_mut(side);
                ui.add_enabled(
                    enabled,
                    TextEdit::singleline(&mut pane.filter)
                        .hint_text("Filtern")
                        .desired_width(130.0),
                );
            });
        });

        if side == Side::Remote && !self.is_online() {
            self.remote_empty(ui, t);
            return;
        }

        // Path bar
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            ui.spacing_mut().item_spacing.x = 2.0;
            let pane = self.pane(side);
            let (can_back, can_fwd, can_up) = (!pane.back.is_empty(), !pane.fwd.is_empty(), !pane.path.is_empty());
            if icons::button_ex(ui, t, Icon::Back, "Zurück", false, can_back).clicked() {
                let pane = self.pane_mut(side);
                if let Some(p) = pane.back.pop() {
                    pane.fwd.push(std::mem::replace(&mut pane.path, p));
                    pane.selected.clear();
                }
            }
            if icons::button_ex(ui, t, Icon::Forward, "Vor", false, can_fwd).clicked() {
                let pane = self.pane_mut(side);
                if let Some(p) = pane.fwd.pop() {
                    pane.back.push(std::mem::replace(&mut pane.path, p));
                    pane.selected.clear();
                }
            }
            if icons::button_ex(ui, t, Icon::Up, "Übergeordneter Ordner (Rücktaste)", false, can_up).clicked() {
                self.focus = side;
                self.run("pane.up");
            }
            ui.add_space(6.0);
            self.breadcrumbs(ui, t, side);
        });
        ui.add_space(4.0);

        // Column header
        let entries = self.entries(side);
        let cols = Columns::new(inner.width(), side);
        let (hrect, _) = ui.allocate_exact_size(vec2(inner.width(), 24.0), Sense::hover());
        ui.painter().rect_filled(hrect, CornerRadius::ZERO, t.surface_alt);
        ui.painter()
            .hline(hrect.x_range(), hrect.bottom(), Stroke::new(1.0, t.border));
        ui.painter()
            .hline(hrect.x_range(), hrect.top(), Stroke::new(1.0, t.border));
        for (col, label, x, w, right) in cols.headers() {
            let r = Rect::from_min_size(pos2(hrect.left() + x, hrect.top()), vec2(w, hrect.height()));
            let resp = ui.interact(r, egui::Id::unique(("col", side as u8, label)), Sense::click());
            let pane = self.pane(side);
            let active = pane.sort == col;
            let asc = pane.asc;
            let col_c = if active || resp.hovered() { t.text } else { t.text_muted };
            let (anchor, px) = if right {
                (Align2::RIGHT_CENTER, r.right() - 10.0)
            } else {
                (Align2::LEFT_CENTER, r.left() + 10.0)
            };
            let tr = ui
                .painter()
                .text(pos2(px, r.center().y), anchor, label, FontId::proportional(11.5), col_c);
            if active {
                let ax = if right { tr.left() - 8.0 } else { tr.right() + 8.0 };
                let icon = if asc { Icon::ChevronUp } else { Icon::ChevronDown };
                icons::paint(
                    ui,
                    Rect::from_center_size(pos2(ax, r.center().y), vec2(10.0, 10.0)),
                    icon,
                    t.accent,
                );
            }
            if resp.clicked() {
                let pane = self.pane_mut(side);
                if pane.sort == col {
                    pane.asc = !pane.asc;
                } else {
                    pane.sort = col;
                    pane.asc = true;
                }
            }
        }

        // Rows
        let footer_h = 26.0;
        let list_h = (ui.available_height() - footer_h).max(40.0);
        let mut open_dir: Option<String> = None;
        let mut transfer: Option<Vec<String>> = None;
        let mut run_cmd: Option<&'static str> = None;
        let mut go_up = false;
        let parent_row = usize::from(!self.pane(side).path.is_empty());
        let selected_size: u64;
        {
            let row_h = t.row_height;
            egui::ScrollArea::vertical()
                .id_salt(("rows", side as u8))
                .max_height(list_h)
                .min_scrolled_height(list_h)
                .auto_shrink(false)
                .show_rows(ui, row_h, (entries.len() + parent_row).max(1), |ui, range| {
                    for i in range {
                        if i < parent_row {
                            // ".." row: one level up, in addition to the toolbar arrow.
                            let (r, resp) = ui.allocate_exact_size(vec2(inner.width(), row_h), Sense::click());
                            resp.widget_info(|| {
                                egui::WidgetInfo::labeled(egui::Role::ListBoxOption, true, "Übergeordneter Ordner")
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
                            continue;
                        }
                        let idx = i - parent_row;
                        let Some(n) = entries.get(idx) else { continue };
                        let (r, resp) = ui.allocate_exact_size(vec2(inner.width(), row_h), Sense::click_and_drag());
                        let sel = self.pane(side).selected.contains(&n.name);
                        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListBoxOption, true, sel, &n.name));
                        let bg = if sel {
                            t.row_selected
                        } else if resp.hovered() {
                            t.row_hover
                        } else {
                            Color32::TRANSPARENT
                        };
                        ui.painter().rect_filled(r.shrink2(vec2(4.0, 1.0)), t.r_small(), bg);
                        cols.paint_row(ui, t, r, n, side);

                        if resp.clicked() || resp.secondary_clicked() && !sel {
                            let m = ui.input(|i| i.modifiers);
                            self.click_row(side, &entries, idx, m, resp.secondary_clicked());
                        }
                        if resp.double_clicked() {
                            if n.dir {
                                open_dir = Some(n.name.clone());
                            } else {
                                transfer = Some(vec![n.name.clone()]);
                            }
                        }
                        if resp.drag_started() {
                            if !sel {
                                let pane = self.pane_mut(side);
                                pane.selected.clear();
                                pane.selected.insert(n.name.clone());
                            }
                            self.drag = Some(Drag {
                                from: side,
                                names: self.pane(side).selected.iter().cloned().collect(),
                            });
                        }
                        resp.context_menu(|ui| {
                            ui.set_min_width(200.0);
                            let n_sel = self.pane(side).selected.len();
                            let (label, icon) = match side {
                                Side::Local => (format!("Hochladen ({n_sel})"), Icon::Upload),
                                Side::Remote => (format!("Herunterladen ({n_sel})"), Icon::Download),
                            };
                            let online = self.is_online();
                            ui.horizontal(|ui| {
                                icons::show(ui, icon, 14.0, t.accent);
                                if ui
                                    .add_enabled(online, egui::Button::new(RichText::new(label).strong()).frame(false))
                                    .clicked()
                                {
                                    transfer = Some(self.pane(side).selected.iter().cloned().collect());
                                    ui.close();
                                }
                            });
                            if !online {
                                ui.label(widgets::muted(t, "Nicht verbunden"));
                            }
                            ui.separator();
                            if n.dir && ui.button("Öffnen").clicked() {
                                open_dir = Some(n.name.clone());
                                ui.close();
                            }
                            for (id, label) in [
                                ("file.rename", "Umbenennen …"),
                                ("file.permissions", "Rechte ändern …"),
                                ("file.copyPath", "Pfad kopieren"),
                                ("pane.newFolder", "Neuer Ordner …"),
                            ] {
                                if ui.button(label).clicked() {
                                    run_cmd = Some(id);
                                    ui.close();
                                }
                            }
                            ui.separator();
                            if ui.button(RichText::new("Löschen …").color(t.danger)).clicked() {
                                run_cmd = Some("file.delete");
                                ui.close();
                            }
                        });
                    }
                    if entries.is_empty() {
                        let (r, _) = ui.allocate_exact_size(vec2(inner.width(), row_h * 2.0), Sense::hover());
                        let msg = if self.pane(side).filter.is_empty() {
                            "Ordner ist leer"
                        } else {
                            "Keine Treffer für den Filter"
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
            let pane = self.pane(side);
            selected_size = entries
                .iter()
                .filter(|n| pane.selected.contains(&n.name))
                .map(Node::total_size)
                .sum();
        }

        // Drop from the other pane
        if let Some(d) = &self.drag
            && d.from != side
            && ui.input(|i| i.pointer.any_released())
            && ui.input(|i| i.pointer.interact_pos()).is_some_and(|p| rect.contains(p))
        {
            let d = d.clone();
            self.drag = None;
            self.request_transfer(d.from, d.names);
        }

        if let Some(name) = open_dir {
            let pane = self.pane_mut(side);
            let mut p = pane.path.clone();
            p.push(name);
            pane.go(p);
        }
        if let Some(names) = transfer {
            self.request_transfer(side, names);
        }
        if let Some(id) = run_cmd {
            self.focus = side;
            self.run(id);
        }
        if go_up {
            self.focus = side;
            self.run("pane.up");
        }

        // Footer
        let (frect, _) = ui.allocate_exact_size(vec2(inner.width(), footer_h), Sense::hover());
        ui.painter()
            .hline(frect.x_range(), frect.top(), Stroke::new(1.0, t.border));
        let pane = self.pane(side);
        let dirs = entries.iter().filter(|n| n.dir).count();
        let files = entries.len() - dirs;
        let mut text = format!("{files} Dateien, {dirs} Ordner");
        if !pane.selected.is_empty() {
            text += &format!(
                " · {} ausgewählt ({})",
                pane.selected.len(),
                mock::human_size(selected_size)
            );
        }
        ui.painter().text(
            frect.left_center() + vec2(12.0, 0.0),
            Align2::LEFT_CENTER,
            text,
            FontId::proportional(11.5),
            t.text_muted,
        );
        if self.show_hidden {
            ui.painter().text(
                frect.right_center() - vec2(12.0, 0.0),
                Align2::RIGHT_CENTER,
                "versteckte Dateien sichtbar",
                FontId::proportional(11.5),
                t.text_muted,
            );
        }
    }

    fn click_row(&mut self, side: Side, entries: &[Node], i: usize, m: Modifiers, right: bool) {
        let Some(n) = entries.get(i) else { return };
        let name = n.name.clone();
        let pane = self.pane_mut(side);
        if m.shift && !right {
            let a = pane
                .anchor
                .as_ref()
                .and_then(|a| entries.iter().position(|e| &e.name == a))
                .unwrap_or(i);
            let (lo, hi) = (a.min(i), a.max(i));
            if !m.command {
                pane.selected.clear();
            }
            for e in &entries[lo..=hi] {
                pane.selected.insert(e.name.clone());
            }
        } else if m.command && !right {
            if !pane.selected.remove(&name) {
                pane.selected.insert(name.clone());
            }
            pane.anchor = Some(name);
        } else {
            pane.selected.clear();
            pane.selected.insert(name.clone());
            pane.anchor = Some(name);
        }
        self.focus = side;
    }

    fn breadcrumbs(&mut self, ui: &mut Ui, t: &Tokens, side: Side) {
        let width = ui.available_width() - 10.0;
        if let Some(mut text) = self.pane(side).path_edit.clone() {
            let r = ui.add(
                TextEdit::singleline(&mut text)
                    .desired_width(width)
                    .font(egui::TextStyle::Monospace),
            );
            r.request_focus();
            if r.lost_focus() {
                if ui.input(|i| i.key_pressed(Key::Enter)) {
                    let p = mock::path_from(&text);
                    if self.fs(side).get(&p).is_some() {
                        self.pane_mut(side).go(p);
                    } else {
                        self.notify(format!("Ordner nicht gefunden: {text}"));
                    }
                }
                self.pane_mut(side).path_edit = None;
            } else {
                self.pane_mut(side).path_edit = Some(text);
            }
            return;
        }
        let frame = egui::Frame::new()
            .fill(t.surface_alt)
            .corner_radius(t.r_small())
            .inner_margin(Margin::symmetric(6, 2));
        let resp = frame
            .show(ui, |ui| {
                ui.set_width(width - 12.0);
                ui.spacing_mut().item_spacing.x = 0.0;
                let path = self.pane(side).path.clone();
                let mut go = None;
                if ui
                    .add(egui::Button::new(RichText::new("/").color(t.text_muted)).frame(false))
                    .clicked()
                {
                    go = Some(Vec::new());
                }
                for (i, seg) in path.iter().enumerate() {
                    if i > 0 {
                        icons::show(ui, Icon::ChevronRight, 12.0, t.text_muted);
                    }
                    let last = i + 1 == path.len();
                    let txt = RichText::new(seg).color(if last { t.text } else { t.text_muted });
                    if ui.add(egui::Button::new(txt).frame(false)).clicked() {
                        go = Some(path[..=i].to_vec());
                    }
                }
                // Empty space → edit as text
                let rest = ui.available_rect_before_wrap();
                let r = ui.interact(rest, egui::Id::unique(("path_edit", side as u8)), Sense::click());
                if r.clicked() {
                    let s = self.pane(side).path_string();
                    self.pane_mut(side).path_edit = Some(s);
                }
                r.on_hover_text("Klicken, um den Pfad einzugeben");
                go
            })
            .inner;
        if let Some(p) = resp {
            self.pane_mut(side).go(p);
        }
    }

    fn remote_empty(&mut self, ui: &mut Ui, t: &Tokens) {
        let rect = ui.available_rect_before_wrap();
        let mut child = ui.new_child(UiBuilder::new().max_rect(rect).layout(Layout::top_down(Align::Center)));
        let ui = &mut child;
        ui.add_space((rect.height() / 2.0 - 90.0).max(10.0));
        if let Conn::Connecting { site, .. } = &self.conn {
            ui.add(egui::Spinner::new().size(28.0).color(t.accent));
            ui.add_space(10.0);
            ui.label(RichText::new(format!("Verbinde mit {} …", site.host)).size(15.0));
            ui.label(widgets::muted(
                t,
                format!("{} · Port {}", site.protocol.label(), site.port),
            ));
            return;
        }
        icons::show(ui, Icon::Plug, 40.0, t.text_muted.gamma_multiply(0.7));
        ui.add_space(10.0);
        ui.label(RichText::new("Nicht verbunden").size(16.0).strong());
        ui.label(widgets::muted(
            t,
            "Wähle links einen Server oder nutze die Schnellverbindung.",
        ));
        ui.add_space(12.0);
        {
            if let Some(id) = self.selected_site
                && let Some(site) = self.sites.iter().find(|s| s.id == id).cloned()
            {
                if widgets::primary(ui, t, &format!("Mit „{}“ verbinden", site.name)).clicked() {
                    self.connect(site);
                }
            } else if widgets::primary(ui, t, "Neuen Server anlegen").clicked() {
                self.run("site.new");
            }
        }
    }

    // ---- queue -----------------------------------------------------------------------------

    fn queue_panel(&mut self, ui: &mut Ui, t: &Tokens) {
        t.card().show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                let q = self
                    .transfers
                    .iter()
                    .filter(|t| matches!(t.state, TState::Queued | TState::Running | TState::Paused))
                    .count();
                let f = self
                    .transfers
                    .iter()
                    .filter(|t| matches!(t.state, TState::Failed(_)))
                    .count();
                let d = self.transfers.iter().filter(|t| t.state == TState::Done).count();
                let mut tab = self.tab;
                widgets::segmented(
                    ui,
                    t,
                    &mut tab,
                    &[
                        (BottomTab::Queue, &format!("Warteschlange  {q}")),
                        (BottomTab::Failed, &format!("Fehlgeschlagen  {f}")),
                        (BottomTab::Done, &format!("Erledigt  {d}")),
                        (BottomTab::Log, "Protokoll"),
                    ],
                );
                self.tab = tab;
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_space(6.0);
                    match self.tab {
                        BottomTab::Queue => {
                            let (icon, tip, id) = if self.queue_paused {
                                (Icon::Play, "Alle fortsetzen", "queue.resumeAll")
                            } else {
                                (Icon::Pause, "Alle pausieren", "queue.pauseAll")
                            };
                            if icons::button(ui, t, icon, tip).clicked() {
                                self.run(id);
                            }
                            if self.queue_paused {
                                ui.label(RichText::new("pausiert").color(t.warning));
                            } else {
                                let speed: f64 = self
                                    .transfers
                                    .iter()
                                    .filter(|t| t.state == TState::Running)
                                    .map(|t| t.speed)
                                    .sum();
                                if speed > 0.0 {
                                    ui.label(widgets::muted(t, format!("{}/s", mock::human_size(speed as u64))));
                                }
                            }
                        }
                        BottomTab::Failed => {
                            if icons::button(ui, t, Icon::Retry, "Alle wiederholen").clicked() {
                                self.run("queue.retryFailed");
                            }
                        }
                        BottomTab::Done => {
                            if icons::button(ui, t, Icon::Trash, "Liste leeren").clicked() {
                                self.run("queue.clearDone");
                            }
                        }
                        BottomTab::Log => {
                            if icons::button(ui, t, Icon::Trash, "Protokoll leeren").clicked() {
                                self.log.clear();
                            }
                        }
                    }
                });
            });
            ui.add_space(4.0);
            let r = ui.available_rect_before_wrap();
            ui.painter().hline(r.x_range(), r.top(), Stroke::new(1.0, t.border));
            if self.tab == BottomTab::Log {
                self.log_view(ui, t);
            } else {
                self.transfer_list(ui, t);
            }
        });
    }

    fn transfer_list(&mut self, ui: &mut Ui, t: &Tokens) {
        let tab = self.tab;
        let items: Vec<_> = self
            .transfers
            .iter()
            .filter(|x| match tab {
                BottomTab::Queue => matches!(x.state, TState::Queued | TState::Running | TState::Paused),
                BottomTab::Failed => matches!(x.state, TState::Failed(_)),
                BottomTab::Done => x.state == TState::Done,
                BottomTab::Log => false,
            })
            .cloned()
            .collect();
        if items.is_empty() {
            let r = ui.available_rect_before_wrap();
            let msg = match tab {
                BottomTab::Queue => "Keine Übertragungen. Dateien zwischen den Fenstern ziehen oder doppelklicken.",
                BottomTab::Failed => "Keine fehlgeschlagenen Übertragungen.",
                _ => "Noch nichts erledigt.",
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
        let mut action: Option<(u64, &str)> = None;
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for x in &items {
                let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
                if resp.hovered() {
                    ui.painter()
                        .rect_filled(r.shrink2(vec2(4.0, 1.0)), t.r_small(), t.row_hover);
                }
                let icon = if x.dir == Dir::Up { Icon::Upload } else { Icon::Download };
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
                let name_icon = if x.node.dir { "Ordner · " } else { "" };
                ui.painter().text(
                    r.left_top() + vec2(40.0, 5.0),
                    Align2::LEFT_TOP,
                    &x.node.name,
                    FontId::proportional(13.0),
                    t.text,
                );
                let route = format!("{name_icon}{}  »  {}", x.from, x.to);
                ui.painter().text(
                    r.left_bottom() + vec2(40.0, -5.0),
                    Align2::LEFT_BOTTOM,
                    route,
                    FontId::proportional(11.0),
                    t.text_muted,
                );

                // Right side: progress / status + buttons
                let right = r.right() - 8.0;
                let btn = |ui: &mut Ui, x_off: f32, icon: Icon, tip: &str| {
                    let br = Rect::from_center_size(pos2(right - x_off, r.center().y), vec2(28.0, 28.0));
                    let mut child = ui.new_child(UiBuilder::new().max_rect(br));
                    icons::button(&mut child, t, icon, tip).clicked()
                };
                let frac = (x.done / x.size as f64) as f32;
                let info_x = right - 420.0;
                match &x.state {
                    TState::Running | TState::Queued | TState::Paused => {
                        let mut child = ui.new_child(
                            UiBuilder::new()
                                .max_rect(Rect::from_min_size(pos2(info_x, r.center().y - 3.0), vec2(160.0, 6.0))),
                        );
                        widgets::progress(
                            &mut child,
                            t,
                            160.0,
                            frac,
                            if x.state == TState::Running {
                                t.accent
                            } else {
                                t.text_muted
                            },
                        );
                        let status = match x.state {
                            TState::Running if self.queue_paused => {
                                format!("{} %  ·  angehalten", (frac * 100.0) as u32)
                            }
                            TState::Running => {
                                let left = (1.0 - f64::from(frac)) * (x.size as f64 / x.speed.max(1.0)).max(2.5);
                                format!(
                                    "{} %  ·  {}/s  ·  noch {}",
                                    (frac * 100.0) as u32,
                                    mock::human_size(x.speed as u64),
                                    eta(left)
                                )
                            }
                            TState::Paused => "pausiert".into(),
                            _ => format!("wartet · {}", mock::human_size(x.size)),
                        };
                        ui.painter().text(
                            pos2(info_x + 170.0, r.center().y),
                            Align2::LEFT_CENTER,
                            status,
                            FontId::proportional(11.5),
                            t.text_muted,
                        );
                        let paused = x.state == TState::Paused;
                        if btn(ui, 14.0, Icon::Close, "Abbrechen") {
                            action = Some((x.id, "cancel"));
                        }
                        if btn(
                            ui,
                            46.0,
                            if paused { Icon::Play } else { Icon::Pause },
                            if paused { "Fortsetzen" } else { "Pausieren" },
                        ) {
                            action = Some((x.id, if paused { "resume" } else { "pause" }));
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
                        if btn(ui, 14.0, Icon::Close, "Entfernen") {
                            action = Some((x.id, "cancel"));
                        }
                        if btn(ui, 46.0, Icon::Retry, "Erneut versuchen") {
                            action = Some((x.id, "retry"));
                        }
                    }
                    TState::Done => {
                        icons::paint(
                            ui,
                            Rect::from_center_size(pos2(info_x + 8.0, r.center().y), vec2(14.0, 14.0)),
                            Icon::Check,
                            t.success,
                        );
                        ui.painter().text(
                            pos2(info_x + 22.0, r.center().y),
                            Align2::LEFT_CENTER,
                            format!("fertig · {}", mock::human_size(x.size)),
                            FontId::proportional(12.0),
                            t.text_muted,
                        );
                    }
                }
            }
        });
        if let Some((id, what)) = action {
            if what == "cancel" {
                self.transfers.retain(|x| x.id != id);
            } else if let Some(x) = self.transfers.iter_mut().find(|x| x.id == id) {
                x.state = match what {
                    "pause" => TState::Paused,
                    "retry" => {
                        x.done = 0.0;
                        TState::Queued
                    }
                    _ => TState::Queued,
                };
            }
        }
    }

    fn log_view(&mut self, ui: &mut Ui, t: &Tokens) {
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .stick_to_bottom(true)
            .show(ui, |ui| {
                ui.add_space(4.0);
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.spacing_mut().interact_size.y = 18.0;
                for (ts, kind, text) in &self.log {
                    ui.horizontal(|ui| {
                        ui.add_space(10.0);
                        ui.label(RichText::new(ts).monospace().color(t.text_muted));
                        let (prefix, c) = match kind {
                            LogKind::Info => ("  ", t.text_muted),
                            LogKind::Command => ("› ", t.accent),
                            LogKind::Reply => ("‹ ", t.success),
                            LogKind::Error => ("! ", t.danger),
                        };
                        ui.label(
                            RichText::new(format!("{prefix}{text}"))
                                .monospace()
                                .color(if *kind == LogKind::Info { t.text } else { c }),
                        );
                    });
                }
            });
    }

    // ---- status bar ------------------------------------------------------------------------

    fn status_bar(&mut self, ui: &mut Ui, t: &Tokens) {
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            let (dot, text, lock) = match &self.conn {
                Conn::Off => (t.text_muted, "Nicht verbunden".to_string(), None),
                Conn::Connecting { site, .. } => (t.warning, format!("Verbinde mit {} …", site.host), None),
                Conn::Online { site } => (
                    t.success,
                    format!("Verbunden · {}@{}", site.user, site.host),
                    Some(site.protocol),
                ),
            };
            let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
            ui.painter().circle_filled(r.center(), 4.0, dot);
            ui.label(RichText::new(text).size(12.0));
            if let Some(p) = lock {
                ui.add_space(6.0);
                let (icon, c, label) = if p.encrypted() {
                    (Icon::Lock, t.success, format!("{} · verschlüsselt", p.label()))
                } else {
                    (Icon::Unlock, t.warning, "FTP · unverschlüsselt".into())
                };
                icons::show(ui, icon, 13.0, c);
                ui.label(RichText::new(label).size(12.0).color(c));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let running = self.transfers.iter().filter(|x| x.state == TState::Running).count();
                let waiting = self.transfers.iter().filter(|x| x.state == TState::Queued).count();
                if icons::button_ex(
                    ui,
                    t,
                    Icon::Log,
                    "Warteschlange ein/aus (Strg+J)",
                    self.queue_open,
                    true,
                )
                .clicked()
                {
                    self.run("view.toggleQueue");
                }
                ui.label(widgets::muted(t, format!("{running} aktiv · {waiting} wartend")).size(12.0));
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
        // Backdrop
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

        // Entries: commands + "connect to" sites
        let q = pal.query.to_lowercase();
        let mut items: Vec<PaletteItem> = Vec::new();
        for s in &self.sites {
            items.push((format!("Verbinden: {}", s.name), Some(s.host.clone()), None, Some(s.id)));
        }
        for c in COMMANDS {
            if self.enabled(c.id) {
                items.push((c.label.to_string(), commands::shortcut_text(c), Some(c.id), None));
            }
        }
        let items: Vec<_> = items
            .into_iter()
            .filter(|(label, extra, _, _)| {
                q.split_whitespace().all(|w| {
                    label.to_lowercase().contains(w) || extra.as_ref().is_some_and(|e| e.to_lowercase().contains(w))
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
                                    .hint_text("Befehl oder Server suchen …")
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
                            ui.label(widgets::muted(t, "Keine Treffer"));
                            ui.add_space(8.0);
                        }
                        for (i, (label, extra, _, site)) in items.iter().enumerate() {
                            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::click());
                            if resp.hovered() && ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO) {
                                pal.selected = i;
                            }
                            if i == pal.selected {
                                ui.painter().rect_filled(r, t.r_small(), t.accent_soft);
                            }
                            let icon = if site.is_some() {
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
                                label,
                                FontId::proportional(13.5),
                                t.text,
                            );
                            if let Some(e) = extra {
                                ui.painter().text(
                                    r.right_center() - vec2(10.0, 0.0),
                                    Align2::RIGHT_CENTER,
                                    e,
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
            && let Some((_, _, cmd, site)) = items.get(i).cloned()
        {
            close = true;
            if let Some(id) = cmd {
                self.palette = None;
                self.run(id);
                if id == "app.palette" {
                    return;
                }
            } else if let Some(sid) = site
                && let Some(s) = self.sites.iter().find(|s| s.id == sid).cloned()
            {
                self.connect(s);
            }
        }
        if !close {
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
        let label = if d.names.len() == 1 {
            d.names[0].clone()
        } else {
            format!("{} Elemente", d.names.len())
        };
        let verb = if d.from == Side::Local {
            "Hochladen"
        } else {
            "Herunterladen"
        };
        let painter = ctx.layer_painter(egui::LayerId::new(Order::Tooltip, Id::unique("drag_ghost")));
        let galley = painter.layout_no_wrap(format!("{verb}: {label}"), FontId::proportional(12.5), t.on_accent);
        let r = Rect::from_min_size(p + vec2(14.0, 10.0), galley.size() + vec2(20.0, 10.0));
        painter.rect_filled(r, t.r_small(), t.accent);
        painter.galley(r.min + vec2(10.0, 5.0), galley, t.on_accent);
        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
    }
}

/// Palette entry: label, right-hand hint, command id or site id.
type PaletteItem = (String, Option<String>, Option<&'static str>, Option<u32>);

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
    if button(ui, Icon::Close, "Schließen", true) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
    let (icon, label) = if maximized {
        (Icon::WinRestore, "Wiederherstellen")
    } else {
        (Icon::WinMaximize, "Maximieren")
    };
    if button(ui, icon, label, false) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
    }
    if button(ui, Icon::WinMinimize, "Minimieren", false) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
    }
}

fn logo(ui: &mut Ui, t: &Tokens) {
    let (r, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
    ui.painter().rect_filled(r, CornerRadius::same(6), t.accent);
    icons::paint(ui, r.shrink(4.0), Icon::Upload, t.on_accent);
}

fn eta(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    if s >= 60 {
        format!("{} min {} s", s / 60, s % 60)
    } else {
        format!("{s} s")
    }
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
        let perm_w = if side == Side::Remote && width > 560.0 {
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
            (SortCol::Size, "Größe", self.name_w, self.size_w, true),
            (
                SortCol::Modified,
                "Geändert",
                self.name_w + self.size_w,
                self.date_w,
                false,
            ),
        ];
        if self.perm_w > 0.0 {
            v.push((
                SortCol::Perms,
                "Rechte",
                self.name_w + self.size_w + self.date_w,
                self.perm_w,
                false,
            ));
        }
        v
    }

    fn paint_row(&self, ui: &Ui, t: &Tokens, r: Rect, n: &Node, _side: Side) {
        let p = ui.painter();
        let y = r.center().y;
        let icon = if n.dir { Icon::Folder } else { Icon::File };
        let ic = if n.dir { t.folder } else { t.text_muted };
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
        let font = FontId::proportional(13.0);
        let galley = p.layout(n.name.clone(), font.clone(), t.text, f32::INFINITY);
        let clipped = p.with_clip_rect(name_rect.intersect(p.clip_rect()));
        clipped.galley(pos2(name_rect.left(), y - galley.size().y / 2.0), galley, t.text);
        let small = FontId::proportional(12.0);
        let size = if n.dir {
            "—".to_string()
        } else {
            mock::human_size(n.size)
        };
        p.text(
            pos2(r.left() + self.name_w + self.size_w - 10.0, y),
            Align2::RIGHT_CENTER,
            size,
            small.clone(),
            t.text_muted,
        );
        p.text(
            pos2(r.left() + self.name_w + self.size_w + 10.0, y),
            Align2::LEFT_CENTER,
            &n.modified,
            small.clone(),
            t.text_muted,
        );
        if self.perm_w > 0.0 {
            p.text(
                pos2(r.left() + self.name_w + self.size_w + self.date_w + 10.0, y),
                Align2::LEFT_CENTER,
                &n.perms,
                FontId::monospace(11.5),
                t.text_muted,
            );
        }
    }
}
