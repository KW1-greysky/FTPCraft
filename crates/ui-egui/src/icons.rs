//! Icons drawn in code (own work, no icon font or asset files).

use egui::{Color32, Pos2, Rect, Response, Sense, Shape, Stroke, Ui, Vec2, pos2, vec2};

use crate::theme::Tokens;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Folder,
    File,
    Server,
    Lock,
    Unlock,
    Upload,
    Download,
    Back,
    Forward,
    Up,
    Refresh,
    Search,
    Plus,
    NewFolder,
    Gear,
    Sun,
    Moon,
    Close,
    Pause,
    Play,
    Retry,
    Trash,
    Check,
    Warning,
    Plug,
    Sidebar,
    Log,
    Key,
    Home,
    ChevronRight,
    ChevronDown,
    ChevronUp,
    WinMinimize,
    WinMaximize,
    WinRestore,
    /// Pencil: edit a server file.
    Edit,
}

/// Paint `icon` centred in `rect`.
pub fn paint(ui: &Ui, rect: Rect, icon: Icon, color: Color32) {
    let p = ui.painter();
    let s = rect.width().min(rect.height());
    let c = rect.center();
    let u = s / 16.0; // design grid: 16×16
    let at = |x: f32, y: f32| -> Pos2 { pos2(c.x + (x - 8.0) * u, c.y + (y - 8.0) * u) };
    let st = Stroke::new(1.4 * u.max(0.8), color);

    match icon {
        Icon::Folder => {
            let tab = vec![
                at(1.5, 4.0),
                at(6.0, 4.0),
                at(7.5, 5.5),
                at(14.5, 5.5),
                at(14.5, 13.0),
                at(1.5, 13.0),
            ];
            p.add(Shape::convex_polygon(tab, color, Stroke::NONE));
            p.rect_filled(
                Rect::from_min_max(at(1.5, 6.8), at(14.5, 13.0)),
                1.5 * u,
                color.gamma_multiply(0.85),
            );
        }
        Icon::File => {
            let pts = vec![
                at(3.5, 1.5),
                at(9.5, 1.5),
                at(12.5, 4.5),
                at(12.5, 14.5),
                at(3.5, 14.5),
                at(3.5, 1.5),
            ];
            p.add(Shape::line(pts, st));
            p.add(Shape::line(vec![at(9.5, 1.5), at(9.5, 4.5), at(12.5, 4.5)], st));
        }
        Icon::Server => {
            for y in [2.5, 8.5] {
                p.rect_stroke(
                    Rect::from_min_max(at(2.0, y), at(14.0, y + 5.0)),
                    1.5 * u,
                    st,
                    egui::StrokeKind::Middle,
                );
                p.circle_filled(at(4.8, y + 2.5), 0.9 * u, color);
            }
        }
        Icon::Lock | Icon::Unlock => {
            p.rect_filled(Rect::from_min_max(at(3.0, 7.0), at(13.0, 14.5)), 1.5 * u, color);
            let shackle_end = if icon == Icon::Lock { 7.0 } else { 5.0 };
            let mut pts = vec![at(5.0, 7.0), at(5.0, 4.5)];
            for i in 0..=8 {
                let a = std::f32::consts::PI * (1.0 + i as f32 / 8.0);
                pts.push(at(8.0 + 3.0 * a.cos(), 4.5 + 3.0 * a.sin()));
            }
            pts.push(at(11.0, shackle_end));
            p.add(Shape::line(pts, st));
        }
        Icon::Upload | Icon::Download => {
            let (a, b) = if icon == Icon::Upload { (12.0, 2.5) } else { (2.5, 12.0) };
            p.line_segment([at(8.0, a), at(8.0, b)], st);
            let dir = if icon == Icon::Upload { 1.0 } else { -1.0 };
            p.add(Shape::line(
                vec![at(4.0, b + 4.0 * dir), at(8.0, b), at(12.0, b + 4.0 * dir)],
                st,
            ));
            p.line_segment([at(3.0, 14.5), at(13.0, 14.5)], st);
        }
        Icon::Back | Icon::Forward => {
            let d = if icon == Icon::Back { -1.0 } else { 1.0 };
            p.add(Shape::line(
                vec![at(8.0 - 2.5 * d, 3.5), at(8.0 + 2.5 * d, 8.0), at(8.0 - 2.5 * d, 12.5)],
                st,
            ));
        }
        Icon::Edit => {
            // Pencil from top right to bottom left, with its tip and a line to write on.
            p.add(Shape::line(
                vec![
                    at(10.5, 2.5),
                    at(13.5, 5.5),
                    at(5.5, 13.5),
                    at(2.5, 13.5),
                    at(2.5, 10.5),
                    at(10.5, 2.5),
                ],
                st,
            ));
            p.line_segment([at(9.0, 4.0), at(12.0, 7.0)], st);
            p.line_segment([at(8.5, 14.5), at(14.0, 14.5)], st);
        }
        Icon::ChevronRight => {
            p.add(Shape::line(vec![at(6.0, 4.0), at(10.0, 8.0), at(6.0, 12.0)], st));
        }
        Icon::ChevronDown => {
            p.add(Shape::line(vec![at(4.0, 6.0), at(8.0, 10.0), at(12.0, 6.0)], st));
        }
        Icon::WinMinimize => {
            p.line_segment([at(3.5, 8.5), at(12.5, 8.5)], Stroke::new(1.1 * u.max(0.8), color));
        }
        Icon::WinMaximize => {
            p.rect_stroke(
                Rect::from_min_max(at(3.5, 3.5), at(12.5, 12.5)),
                1.0 * u,
                Stroke::new(1.1 * u.max(0.8), color),
                egui::StrokeKind::Middle,
            );
        }
        Icon::WinRestore => {
            let thin = Stroke::new(1.1 * u.max(0.8), color);
            p.rect_stroke(
                Rect::from_min_max(at(3.5, 5.5), at(10.5, 12.5)),
                1.0 * u,
                thin,
                egui::StrokeKind::Middle,
            );
            p.add(Shape::line(
                vec![
                    at(5.5, 5.5),
                    at(5.5, 3.5),
                    at(12.5, 3.5),
                    at(12.5, 10.5),
                    at(10.5, 10.5),
                ],
                thin,
            ));
        }
        Icon::ChevronUp => {
            p.add(Shape::line(vec![at(4.0, 10.0), at(8.0, 6.0), at(12.0, 10.0)], st));
        }
        Icon::Up => {
            p.line_segment([at(8.0, 13.0), at(8.0, 3.5)], st);
            p.add(Shape::line(vec![at(3.5, 8.0), at(8.0, 3.5), at(12.5, 8.0)], st));
        }
        Icon::Refresh | Icon::Retry => {
            let mut pts = Vec::new();
            for i in 0..=20 {
                let a = 0.35 + (i as f32 / 20.0) * 5.2;
                pts.push(at(8.0 + 5.0 * a.cos(), 8.0 + 5.0 * a.sin()));
            }
            let end = *pts.last().unwrap_or(&at(8.0, 3.0));
            p.add(Shape::line(pts, st));
            p.add(Shape::convex_polygon(
                vec![
                    end + vec2(2.6, -1.2) * u,
                    end + vec2(-0.6, -2.6) * u,
                    end + vec2(0.4, 1.6) * u,
                ],
                color,
                Stroke::NONE,
            ));
        }
        Icon::Search => {
            p.circle_stroke(at(7.0, 7.0), 4.5 * u, st);
            p.line_segment([at(10.3, 10.3), at(14.0, 14.0)], st);
        }
        Icon::Plus => {
            p.line_segment([at(8.0, 3.0), at(8.0, 13.0)], st);
            p.line_segment([at(3.0, 8.0), at(13.0, 8.0)], st);
        }
        Icon::NewFolder => {
            let tab = vec![
                at(1.5, 3.5),
                at(6.0, 3.5),
                at(7.5, 5.0),
                at(14.5, 5.0),
                at(14.5, 13.0),
                at(1.5, 13.0),
                at(1.5, 3.5),
            ];
            p.add(Shape::line(tab, st));
            p.line_segment([at(8.0, 7.0), at(8.0, 11.5)], st);
            p.line_segment([at(5.75, 9.25), at(10.25, 9.25)], st);
        }
        Icon::Gear => {
            p.circle_stroke(at(8.0, 8.0), 2.2 * u, st);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::TAU / 8.0;
                p.line_segment(
                    [
                        at(8.0 + 4.0 * a.cos(), 8.0 + 4.0 * a.sin()),
                        at(8.0 + 6.0 * a.cos(), 8.0 + 6.0 * a.sin()),
                    ],
                    Stroke::new(2.0 * u, color),
                );
            }
            p.circle_stroke(at(8.0, 8.0), 4.4 * u, st);
        }
        Icon::Sun => {
            p.circle_filled(at(8.0, 8.0), 3.0 * u, color);
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::TAU / 8.0;
                p.line_segment(
                    [
                        at(8.0 + 4.8 * a.cos(), 8.0 + 4.8 * a.sin()),
                        at(8.0 + 6.6 * a.cos(), 8.0 + 6.6 * a.sin()),
                    ],
                    st,
                );
            }
        }
        Icon::Moon => {
            let mut pts = Vec::new();
            for i in 0..=24 {
                let a = 0.9 + i as f32 / 24.0 * 4.6;
                pts.push(at(8.0 + 5.8 * a.cos(), 8.0 + 5.8 * a.sin()));
            }
            for i in 0..=24 {
                let a = 5.5 - i as f32 / 24.0 * 4.6;
                pts.push(at(10.2 + 4.2 * a.cos(), 6.4 + 4.2 * a.sin()));
            }
            p.add(Shape::line(pts, st));
        }
        Icon::Close => {
            p.line_segment([at(4.0, 4.0), at(12.0, 12.0)], st);
            p.line_segment([at(12.0, 4.0), at(4.0, 12.0)], st);
        }
        Icon::Pause => {
            p.rect_filled(Rect::from_min_max(at(4.5, 3.5), at(6.8, 12.5)), 0.6 * u, color);
            p.rect_filled(Rect::from_min_max(at(9.2, 3.5), at(11.5, 12.5)), 0.6 * u, color);
        }
        Icon::Play => {
            p.add(Shape::convex_polygon(
                vec![at(5.0, 3.0), at(13.0, 8.0), at(5.0, 13.0)],
                color,
                Stroke::NONE,
            ));
        }
        Icon::Trash => {
            p.line_segment([at(2.5, 4.0), at(13.5, 4.0)], st);
            p.add(Shape::line(
                vec![at(6.0, 4.0), at(6.0, 2.0), at(10.0, 2.0), at(10.0, 4.0)],
                st,
            ));
            p.add(Shape::line(
                vec![at(4.0, 4.0), at(4.8, 14.0), at(11.2, 14.0), at(12.0, 4.0)],
                st,
            ));
        }
        Icon::Check => {
            p.add(Shape::line(
                vec![at(3.0, 8.5), at(6.5, 12.0), at(13.0, 4.5)],
                Stroke::new(1.8 * u, color),
            ));
        }
        Icon::Warning => {
            p.add(Shape::closed_line(
                vec![at(8.0, 1.8), at(14.8, 14.0), at(1.2, 14.0)],
                st,
            ));
            p.line_segment([at(8.0, 6.0), at(8.0, 9.8)], st);
            p.circle_filled(at(8.0, 12.0), 0.9 * u, color);
        }
        Icon::Plug => {
            p.line_segment([at(6.0, 1.5), at(6.0, 5.0)], st);
            p.line_segment([at(10.0, 1.5), at(10.0, 5.0)], st);
            p.add(Shape::line(
                vec![
                    at(3.5, 5.0),
                    at(12.5, 5.0),
                    at(12.5, 8.0),
                    at(8.0, 11.5),
                    at(3.5, 8.0),
                    at(3.5, 5.0),
                ],
                st,
            ));
            p.line_segment([at(8.0, 11.5), at(8.0, 14.5)], st);
        }
        Icon::Sidebar => {
            p.rect_stroke(
                Rect::from_min_max(at(1.5, 2.5), at(14.5, 13.5)),
                2.0 * u,
                st,
                egui::StrokeKind::Middle,
            );
            p.line_segment([at(6.0, 2.5), at(6.0, 13.5)], st);
        }
        Icon::Log => {
            for (i, w) in [11.0f32, 8.0, 10.0, 6.0].iter().enumerate() {
                let y = 3.5 + i as f32 * 3.0;
                p.line_segment([at(2.5, y), at(2.5 + w, y)], st);
            }
        }
        Icon::Key => {
            p.circle_stroke(at(5.0, 8.0), 3.0 * u, st);
            p.add(Shape::line(vec![at(8.0, 8.0), at(14.5, 8.0), at(14.5, 10.5)], st));
            p.line_segment([at(12.0, 8.0), at(12.0, 10.0)], st);
        }
        Icon::Home => {
            p.add(Shape::line(vec![at(2.0, 8.0), at(8.0, 2.5), at(14.0, 8.0)], st));
            p.add(Shape::line(
                vec![at(4.0, 6.5), at(4.0, 13.5), at(12.0, 13.5), at(12.0, 6.5)],
                st,
            ));
        }
    }
}

/// Allocate `size`×`size` and paint the icon.
pub fn show(ui: &mut Ui, icon: Icon, size: f32, color: Color32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    paint(ui, rect, icon, color);
    resp
}

/// Flat square icon button with hover background and tooltip.
pub fn button(ui: &mut Ui, t: &Tokens, icon: Icon, tooltip: &str) -> Response {
    button_ex(ui, t, icon, tooltip, false, true)
}

pub fn button_ex(ui: &mut Ui, t: &Tokens, icon: Icon, tooltip: &str, active: bool, enabled: bool) -> Response {
    let size = Vec2::splat(28.0);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    let resp = resp.on_hover_text(tooltip);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, tooltip));
    let bg = if active {
        t.accent_soft
    } else if enabled && resp.hovered() {
        t.surface_alt
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, t.r_small(), bg);
    let col = if !enabled {
        t.text_muted.gamma_multiply(0.45)
    } else if active {
        t.accent
    } else {
        t.text_muted
    };
    paint(ui, rect.shrink(6.0), icon, col);
    resp
}
