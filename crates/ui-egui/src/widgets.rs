//! Small styled widgets shared by panels and dialogs.

use egui::{Button, Color32, CornerRadius, Response, RichText, Sense, Stroke, Ui, vec2};

use crate::theme::Tokens;

pub fn primary(ui: &mut Ui, t: &Tokens, text: &str) -> Response {
    ui.add(
        Button::new(RichText::new(text).color(t.on_accent).strong())
            .fill(t.accent_fill)
            .stroke(Stroke::NONE)
            .corner_radius(t.r_small())
            .min_size(vec2(0.0, 30.0)),
    )
}

pub fn danger(ui: &mut Ui, t: &Tokens, text: &str) -> Response {
    ui.add(
        Button::new(RichText::new(text).color(Color32::WHITE).strong())
            .fill(t.danger)
            .stroke(Stroke::NONE)
            .corner_radius(t.r_small())
            .min_size(vec2(0.0, 30.0)),
    )
}

pub fn secondary(ui: &mut Ui, t: &Tokens, text: &str) -> Response {
    ui.add(
        Button::new(RichText::new(text).color(t.text))
            .fill(t.surface_alt)
            .stroke(Stroke::new(1.0, t.border))
            .corner_radius(t.r_small())
            .min_size(vec2(0.0, 30.0)),
    )
}

/// Segmented control (pill group). Returns true when the value changed.
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, t: &Tokens, value: &mut T, options: &[(T, &str)]) -> bool {
    let mut changed = false;
    egui::Frame::new()
        .fill(t.surface_alt)
        .stroke(Stroke::new(1.0, t.border))
        .corner_radius(t.r_small())
        .inner_margin(2)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            ui.horizontal(|ui| {
                for (v, label) in options {
                    let on = *value == *v;
                    let text = RichText::new(*label).color(if on { t.text } else { t.text_muted });
                    let b = Button::new(text)
                        .fill(if on { t.surface } else { Color32::TRANSPARENT })
                        .stroke(if on { Stroke::new(1.0, t.border) } else { Stroke::NONE })
                        .corner_radius(CornerRadius::same(t.radius_small.saturating_sub(1)))
                        .min_size(vec2(0.0, 24.0));
                    if ui.add(b).clicked() && !on {
                        *value = *v;
                        changed = true;
                    }
                }
            });
        });
    changed
}

/// Small rounded badge, e.g. protocol names.
pub fn badge(ui: &mut Ui, t: &Tokens, text: &str, color: Color32) -> Response {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), egui::FontId::proportional(10.5), color);
    let size = galley.size() + vec2(10.0, 4.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect_filled(
        rect,
        CornerRadius::same(4),
        color.gamma_multiply(if t.dark { 0.18 } else { 0.12 }),
    );
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, color);
    resp
}

/// Thin progress bar in theme colours.
pub fn progress(ui: &mut Ui, t: &Tokens, width: f32, frac: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 6.0), Sense::hover());
    let r = CornerRadius::same(3);
    ui.painter().rect_filled(rect, r, t.surface_alt);
    let mut fill = rect;
    fill.set_width((rect.width() * frac.clamp(0.0, 1.0)).max(if frac > 0.0 { 6.0 } else { 0.0 }));
    ui.painter().rect_filled(fill, r, color);
}

pub fn muted(t: &Tokens, text: impl Into<String>) -> RichText {
    RichText::new(text.into()).color(t.text_muted)
}

pub fn section_label(ui: &mut Ui, t: &Tokens, text: &str) {
    ui.label(
        RichText::new(text.to_uppercase())
            .size(10.5)
            .color(t.text_muted)
            .strong(),
    );
}

/// A headline. The bundled font has no bold face, and `strong()` only changes the colour: the
/// text is painted a second time, slightly shifted.
pub fn bold(ui: &mut Ui, text: RichText) {
    let (pos, galley, response) = egui::Label::new(text).layout_in_ui(ui);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, galley.text()));
    let color = ui.visuals().text_color();
    for shift in [0.0, 0.6] {
        ui.painter().galley(pos + egui::vec2(shift, 0.0), galley.clone(), color);
    }
}
