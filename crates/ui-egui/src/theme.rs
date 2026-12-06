//! Theme tokens. Every colour, radius and size the UI paints comes from [`Tokens`],
//! so light, dark and future themes apply everywhere.

use egui::{Color32, CornerRadius, FontFamily, FontId, Margin, Shadow, Stroke, TextStyle, Theme};

/// User choice; `System` follows the operating system.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeMode {
    System,
    Light,
    Dark,
}

impl ThemeMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::System => ftpcraft_i18n::tr("System"),
            Self::Light => ftpcraft_i18n::tr("Light"),
            Self::Dark => ftpcraft_i18n::tr("Dark"),
        }
    }

    pub fn preference(self) -> egui::ThemePreference {
        match self {
            Self::System => egui::ThemePreference::System,
            Self::Light => egui::ThemePreference::Light,
            Self::Dark => egui::ThemePreference::Dark,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Tokens {
    pub dark: bool,
    /// Window background behind panels.
    pub bg: Color32,
    /// Panels, panes, cards.
    pub surface: Color32,
    /// Headers, inputs, hovered rows.
    pub surface_alt: Color32,
    pub border: Color32,
    pub text: Color32,
    pub text_muted: Color32,
    pub accent: Color32,
    /// Fill of primary buttons: dark enough for white text (WCAG 4.5:1).
    pub accent_fill: Color32,
    pub accent_soft: Color32,
    pub on_accent: Color32,
    pub success: Color32,
    pub warning: Color32,
    pub danger: Color32,
    pub folder: Color32,
    pub row_hover: Color32,
    pub row_selected: Color32,
    pub radius: u8,
    pub radius_small: u8,
    pub row_height: f32,
    pub gap: f32,
}

impl Tokens {
    pub fn for_theme(theme: Theme) -> Self {
        match theme {
            Theme::Dark => Self::dark(),
            Theme::Light => Self::light(),
        }
    }

    pub fn dark() -> Self {
        Self {
            dark: true,
            bg: Color32::from_rgb(0x13, 0x15, 0x19),
            surface: Color32::from_rgb(0x1b, 0x1e, 0x24),
            surface_alt: Color32::from_rgb(0x24, 0x28, 0x30),
            border: Color32::from_rgb(0x2c, 0x31, 0x3a),
            text: Color32::from_rgb(0xe6, 0xe8, 0xec),
            text_muted: Color32::from_rgb(0x9a, 0xa1, 0xad),
            accent: Color32::from_rgb(0x4c, 0x8d, 0xff),
            accent_fill: Color32::from_rgb(0x2d, 0x6f, 0xe8),
            accent_soft: Color32::from_rgba_unmultiplied(0x4c, 0x8d, 0xff, 40),
            on_accent: Color32::WHITE,
            success: Color32::from_rgb(0x3f, 0xb9, 0x7a),
            warning: Color32::from_rgb(0xe0, 0xa4, 0x3a),
            danger: Color32::from_rgb(0xf0, 0x6a, 0x62),
            folder: Color32::from_rgb(0x6f, 0xa8, 0xff),
            row_hover: Color32::from_rgb(0x22, 0x26, 0x2e),
            row_selected: Color32::from_rgba_unmultiplied(0x4c, 0x8d, 0xff, 56),
            radius: 8,
            radius_small: 5,
            row_height: 26.0,
            gap: 8.0,
        }
    }

    pub fn light() -> Self {
        Self {
            dark: false,
            bg: Color32::from_rgb(0xee, 0xf0, 0xf3),
            surface: Color32::WHITE,
            surface_alt: Color32::from_rgb(0xf4, 0xf5, 0xf7),
            border: Color32::from_rgb(0xdd, 0xe1, 0xe6),
            text: Color32::from_rgb(0x1d, 0x21, 0x29),
            text_muted: Color32::from_rgb(0x5b, 0x63, 0x70),
            accent: Color32::from_rgb(0x25, 0x63, 0xeb),
            accent_fill: Color32::from_rgb(0x25, 0x63, 0xeb),
            accent_soft: Color32::from_rgba_unmultiplied(0x25, 0x63, 0xeb, 28),
            on_accent: Color32::WHITE,
            success: Color32::from_rgb(0x15, 0x80, 0x4f),
            warning: Color32::from_rgb(0xa1, 0x5c, 0x00),
            danger: Color32::from_rgb(0xc4, 0x32, 0x2a),
            folder: Color32::from_rgb(0x3b, 0x7b, 0xf0),
            row_hover: Color32::from_rgb(0xf1, 0xf4, 0xf9),
            row_selected: Color32::from_rgba_unmultiplied(0x25, 0x63, 0xeb, 34),
            radius: 8,
            radius_small: 5,
            row_height: 26.0,
            gap: 8.0,
        }
    }

    pub fn r(&self) -> CornerRadius {
        CornerRadius::same(self.radius)
    }

    pub fn r_small(&self) -> CornerRadius {
        CornerRadius::same(self.radius_small)
    }

    /// Card frame used by panes and the bottom panel.
    pub fn card(&self) -> egui::Frame {
        egui::Frame::new()
            .fill(self.surface)
            .stroke(Stroke::new(1.0, self.border))
            .corner_radius(self.r())
            .inner_margin(Margin::same(0))
    }

    pub fn visuals(&self) -> egui::Visuals {
        let mut v = if self.dark {
            egui::Visuals::dark()
        } else {
            egui::Visuals::light()
        };
        v.override_text_color = Some(self.text);
        v.weak_text_color = Some(self.text_muted);
        v.panel_fill = self.bg;
        v.window_fill = self.surface;
        v.window_stroke = Stroke::new(1.0, self.border);
        v.window_corner_radius = CornerRadius::same(12);
        v.menu_corner_radius = self.r();
        v.window_shadow = Shadow {
            offset: [0, 8],
            blur: 28,
            spread: 0,
            color: Color32::from_black_alpha(if self.dark { 120 } else { 40 }),
        };
        v.popup_shadow = Shadow {
            offset: [0, 4],
            blur: 16,
            spread: 0,
            color: Color32::from_black_alpha(if self.dark { 100 } else { 30 }),
        };
        v.extreme_bg_color = self.surface_alt;
        v.text_edit_bg_color = Some(if self.dark { self.bg } else { self.surface });
        v.faint_bg_color = self.surface_alt;
        v.hyperlink_color = self.accent;
        v.selection.bg_fill = self.accent_soft;
        v.selection.stroke = Stroke::new(1.0, self.accent);
        v.warn_fg_color = self.warning;
        v.error_fg_color = self.danger;
        v.striped = false;
        v.indent_has_left_vline = false;
        v.collapsing_header_frame = false;

        let w = &mut v.widgets;
        w.noninteractive.bg_fill = self.surface;
        w.noninteractive.weak_bg_fill = self.surface;
        w.noninteractive.bg_stroke = Stroke::new(1.0, self.border);
        w.noninteractive.fg_stroke = Stroke::new(1.0, self.text);
        w.noninteractive.corner_radius = self.r_small();

        w.inactive.bg_fill = self.surface_alt;
        w.inactive.weak_bg_fill = self.surface_alt;
        w.inactive.bg_stroke = Stroke::new(1.0, self.border);
        w.inactive.fg_stroke = Stroke::new(1.0, self.text);
        w.inactive.corner_radius = self.r_small();

        w.hovered.bg_fill = self.row_hover;
        w.hovered.weak_bg_fill = self.row_hover;
        w.hovered.bg_stroke = Stroke::new(1.0, self.accent);
        w.hovered.fg_stroke = Stroke::new(1.0, self.text);
        w.hovered.corner_radius = self.r_small();
        w.hovered.expansion = 0.0;

        w.active.bg_fill = self.accent_soft;
        w.active.weak_bg_fill = self.accent_soft;
        w.active.bg_stroke = Stroke::new(1.0, self.accent);
        w.active.fg_stroke = Stroke::new(1.0, self.text);
        w.active.corner_radius = self.r_small();
        w.active.expansion = 0.0;

        w.open.bg_fill = self.surface_alt;
        w.open.weak_bg_fill = self.surface_alt;
        w.open.bg_stroke = Stroke::new(1.0, self.border);
        w.open.corner_radius = self.r_small();
        v
    }
}

/// Install both themes and spacing once at start.
pub fn install(ctx: &egui::Context, mode: ThemeMode) {
    ctx.set_visuals_of(Theme::Dark, Tokens::dark().visuals());
    ctx.set_visuals_of(Theme::Light, Tokens::light().visuals());
    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
        style.spacing.interact_size.y = 28.0;
        style.spacing.menu_margin = Margin::same(6);
        style.spacing.window_margin = Margin::same(20);
        style
            .text_styles
            .insert(TextStyle::Body, FontId::new(13.5, FontFamily::Proportional));
        style
            .text_styles
            .insert(TextStyle::Button, FontId::new(13.5, FontFamily::Proportional));
        style
            .text_styles
            .insert(TextStyle::Small, FontId::new(11.5, FontFamily::Proportional));
        style
            .text_styles
            .insert(TextStyle::Heading, FontId::new(18.0, FontFamily::Proportional));
        style
            .text_styles
            .insert(TextStyle::Monospace, FontId::new(12.5, FontFamily::Monospace));
    });
    ctx.set_theme(mode.preference());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WCAG relative luminance.
    fn lum(c: Color32) -> f64 {
        let ch = |v: u8| {
            let v = f64::from(v) / 255.0;
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * ch(c.r()) + 0.7152 * ch(c.g()) + 0.0722 * ch(c.b())
    }

    fn ratio(a: Color32, b: Color32) -> f64 {
        let (x, y) = (lum(a), lum(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn text_and_controls_meet_wcag_contrast_in_both_themes() {
        for t in [Tokens::light(), Tokens::dark()] {
            for bg in [t.surface, t.surface_alt, t.bg] {
                assert!(ratio(t.text, bg) >= 4.5, "text on {bg:?} (dark={})", t.dark);
                assert!(ratio(t.text_muted, bg) >= 4.5, "muted text on {bg:?} (dark={})", t.dark);
            }
            for c in [t.accent, t.success, t.warning, t.danger] {
                assert!(ratio(c, t.surface) >= 3.0, "{c:?} on surface (dark={})", t.dark);
            }
            assert!(
                ratio(t.on_accent, t.accent_fill) >= 4.5,
                "button text (dark={})",
                t.dark
            );
        }
    }

    /// Compare tags: normal text on the surface tinted with a status colour.
    #[test]
    fn text_on_status_tinted_tags_stays_readable() {
        let a = crate::view::TAG_TINT;
        let blend = |c: Color32, bg: Color32| {
            let m = |x: u8, y: u8| (f32::from(x) * a + f32::from(y) * (1.0 - a)).round() as u8;
            Color32::from_rgb(m(c.r(), bg.r()), m(c.g(), bg.g()), m(c.b(), bg.b()))
        };
        for t in [Tokens::light(), Tokens::dark()] {
            for c in [t.accent, t.success, t.warning, t.danger] {
                let bg = blend(c, t.surface);
                assert!(ratio(t.text, bg) >= 4.5, "text on {c:?} tag (dark={})", t.dark);
            }
        }
    }
}
