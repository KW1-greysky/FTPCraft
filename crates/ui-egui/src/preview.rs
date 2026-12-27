//! Quick preview window (Space on a file). The engine reads the file (`file.preview`); this
//! shows its text or decodes the image. Space or Esc closes it, arrow keys go to the next
//! file (handled with the other file keys in `view.rs`). Characters no font has are drawn
//! as boxes (egui's default policy), never a crash.

use egui::{Align, FontId, Id, Layout, Margin, RichText, TextureHandle, TextureOptions, Ui, vec2};
use ftpcraft_engine::Side;
use ftpcraft_engine::preview::{Body, Preview, TEXT_MAX, too_large_text};
use ftpcraft_i18n::{fmt_size, tr, trf};
use serde_json::json;

use crate::app::{App, shortcut_text};
use crate::icons::{self, Icon};
use crate::theme::Tokens;
use crate::widgets;

/// Longest line drawn (the rest is cut; a minified file can be one huge line).
const MAX_LINE: usize = 2_000;
/// Images are scaled down to this size before they become a texture.
const MAX_TEXTURE: u32 = 4096;
/// Decoding stops above this many pixels per side or bytes of memory.
const MAX_PIXELS: u32 = 16_384;
const MAX_DECODE_BYTES: u64 = 512 * 1024 * 1024;

/// What is drawn for the current preview, prepared once instead of every frame.
pub struct View {
    /// Preview id and whether its content had arrived when this was prepared.
    key: (u64, bool),
    lines: Vec<String>,
    image: Option<(TextureHandle, [u32; 2])>,
    error: Option<String>,
}

fn prepare(ctx: &egui::Context, p: &Preview) -> View {
    let mut v = View {
        key: key(p),
        lines: Vec::new(),
        image: None,
        error: None,
    };
    match &p.body {
        Body::Text { text, .. } => {
            v.lines = text
                .lines()
                .map(|l| {
                    let l = l.replace('\t', "    ");
                    match l.char_indices().nth(MAX_LINE) {
                        Some((cut, _)) => format!("{}…", &l[..cut]),
                        None => l,
                    }
                })
                .collect();
        }
        Body::Image(data) => match decode(&data.0) {
            Ok((img, size)) => {
                let tex = ctx.load_texture(format!("preview-{}", p.id), img, TextureOptions::LINEAR);
                v.image = Some((tex, size));
            }
            Err(e) => v.error = Some(trf("Could not read the image: {detail}", &[("detail", &e)])),
        },
        _ => {}
    }
    v
}

fn key(p: &Preview) -> (u64, bool) {
    (p.id, !matches!(p.body, Body::Loading))
}

/// Decode with limits (server data is hostile); big pictures are scaled down.
fn decode(data: &[u8]) -> Result<(egui::ColorImage, [u32; 2]), String> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(data))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_PIXELS);
    limits.max_image_height = Some(MAX_PIXELS);
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    reader.limits(limits);
    let img = reader.decode().map_err(|e| e.to_string())?;
    let size = [img.width(), img.height()];
    let img = if img.width() > MAX_TEXTURE || img.height() > MAX_TEXTURE {
        img.thumbnail(MAX_TEXTURE, MAX_TEXTURE)
    } else {
        img
    };
    let rgba = img.to_rgba8();
    let dims = [rgba.width() as usize, rgba.height() as usize];
    Ok((egui::ColorImage::from_rgba_unmultiplied(dims, rgba.as_raw()), size))
}

impl App {
    /// The preview window, while a preview is open.
    pub(crate) fn preview_overlay(&mut self, ui: &mut Ui, t: &Tokens) {
        let Some(p) = self.s.preview.clone() else {
            self.preview_view = None;
            return;
        };
        let ctx = ui.ctx().clone();
        if self.preview_view.as_ref().map(|v| v.key) != Some(key(&p)) {
            self.preview_view = Some(prepare(&ctx, &p));
        }
        let screen = ctx.content_rect();
        let size = vec2(
            (screen.width() * 0.8).clamp(320.0, 1100.0),
            (screen.height() * 0.8).clamp(240.0, 820.0),
        );
        let modal = egui::Modal::new(Id::unique("preview"))
            .backdrop_color(egui::Color32::from_black_alpha(if t.dark { 130 } else { 70 }))
            .frame(
                egui::Frame::popup(&ctx.global_style())
                    .fill(t.surface)
                    .corner_radius(12)
                    .inner_margin(Margin::same(18)),
            );
        let mut close = false;
        let resp = modal.show(&ctx, |ui| {
            ui.set_width(size.x);
            ui.set_height(size.y);
            close = self.preview_header(ui, t, &p);
            ui.add_space(10.0);
            let footer = 26.0;
            let body_h = (ui.available_height() - footer).max(60.0);
            egui::Frame::new()
                .fill(t.surface_alt)
                .corner_radius(t.r_small())
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.set_height(body_h - 20.0);
                    self.preview_body(ui, t, &p);
                });
            ui.add_space(8.0);
            let hint = trf(
                "{close} or Esc closes · arrow keys show the next file",
                &[("close", &shortcut_text("Space"))],
            );
            ui.label(widgets::muted(t, hint).size(11.5));
        });
        if close || resp.should_close() {
            self.exec("preview.close", json!({}));
        }
    }

    /// Name, size and where the file is; returns true when the close button was clicked.
    fn preview_header(&mut self, ui: &mut Ui, t: &Tokens, p: &Preview) -> bool {
        let mut close = false;
        ui.horizontal(|ui| {
            let icon = if matches!(p.body, Body::Folder) {
                Icon::Folder
            } else {
                Icon::File
            };
            icons::show(ui, icon, 18.0, t.accent);
            ui.vertical(|ui| {
                widgets::bold(ui, RichText::new(&p.name).size(15.0).color(t.text));
                let place = match p.side {
                    Side::Local => tr("Local").to_string(),
                    Side::Remote => self
                        .s
                        .online_site()
                        .map(|s| s.name.clone())
                        .unwrap_or_else(|| tr("Server").to_string()),
                };
                let mut meta = format!("{place} · {}", p.dir);
                if !matches!(p.body, Body::Folder) {
                    meta = format!("{} · {meta}", fmt_size(p.size));
                }
                if let Some(View {
                    image: Some((_, [w, h])),
                    ..
                }) = &self.preview_view
                {
                    meta = format!("{w} × {h} px · {meta}");
                }
                ui.label(widgets::muted(t, meta).size(12.0));
            });
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                let tip = format!("{} ({})", tr("Close preview"), shortcut_text("Esc"));
                if icons::button(ui, t, Icon::Close, &tip).clicked() {
                    close = true;
                }
            });
        });
        close
    }

    fn preview_body(&mut self, ui: &mut Ui, t: &Tokens, p: &Preview) {
        let centered = |ui: &mut Ui, text: RichText| {
            ui.centered_and_justified(|ui| {
                ui.label(text);
            });
        };
        match &p.body {
            Body::Loading => {
                ui.centered_and_justified(|ui| {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(widgets::muted(t, tr("Loading …")));
                    });
                });
            }
            Body::Folder => centered(ui, widgets::muted(t, tr("Folders have no preview"))),
            Body::Binary => centered(ui, widgets::muted(t, tr("No preview for this file type"))),
            Body::TooLarge => centered(ui, widgets::muted(t, too_large_text(p.size))),
            Body::Failed(e) => centered(ui, RichText::new(e).color(t.danger)),
            Body::Image(_) => {
                let Some(v) = &self.preview_view else { return };
                if let Some(e) = &v.error {
                    centered(ui, RichText::new(e).color(t.danger));
                    return;
                }
                let Some((tex, _)) = &v.image else { return };
                let avail = ui.available_size();
                let tex_size = tex.size_vec2();
                // Never larger than the picture itself.
                let scale = (avail.x / tex_size.x).min(avail.y / tex_size.y).min(1.0);
                ui.centered_and_justified(|ui| {
                    ui.add(egui::Image::new((tex.id(), tex_size * scale)));
                });
            }
            Body::Text { truncated, .. } => {
                let Some(v) = &self.preview_view else { return };
                if *truncated {
                    ui.label(
                        RichText::new(trf("Only the first {size} are shown", &[("size", &fmt_size(TEXT_MAX))]))
                            .color(t.warning)
                            .size(12.0),
                    );
                    ui.add_space(4.0);
                }
                if v.lines.is_empty() {
                    centered(ui, widgets::muted(t, tr("The file is empty")));
                    return;
                }
                let font = FontId::monospace(12.5);
                let row_h = ui.fonts_mut(|f| f.row_height(&font));
                let digits = v.lines.len().to_string().len();
                // Lines close together like in an editor (rows are as high as the text).
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.spacing_mut().interact_size.y = row_h;
                egui::ScrollArea::both()
                    .auto_shrink([false, false])
                    .show_rows(ui, row_h, v.lines.len(), |ui, rows| {
                        for i in rows {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 12.0;
                                ui.label(
                                    RichText::new(format!("{:>digits$}", i + 1))
                                        .font(font.clone())
                                        .color(t.text_muted),
                                );
                                let line = v.lines.get(i).map(String::as_str).unwrap_or_default();
                                ui.add(egui::Label::new(RichText::new(line).font(font.clone())).extend());
                            });
                        }
                    });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encoded(w: u32, h: u32, format: image::ImageFormat) -> Vec<u8> {
        let img = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(w, h, image::Rgb([200, 40, 40])));
        let mut out = std::io::Cursor::new(Vec::new());
        let _ = img.write_to(&mut out, format);
        out.into_inner()
    }

    #[test]
    fn png_and_jpeg_decode_and_big_pictures_are_scaled_down() {
        for format in [image::ImageFormat::Png, image::ImageFormat::Jpeg] {
            let r = decode(&encoded(40, 30, format));
            assert!(r.is_ok(), "{format:?}: {:?}", r.as_ref().err());
            let Ok((img, size)) = r else { continue };
            assert_eq!(size, [40, 30]);
            assert_eq!(img.size, [40, 30]);
        }
        let (img, size) = decode(&encoded(MAX_TEXTURE + 100, 10, image::ImageFormat::Png))
            .unwrap_or((egui::ColorImage::default(), [0, 0]));
        assert_eq!(size, [MAX_TEXTURE + 100, 10], "the real size is reported");
        assert!(img.size[0] <= MAX_TEXTURE as usize, "the texture is smaller");
    }

    #[test]
    fn broken_data_is_an_error_not_a_crash() {
        assert!(decode(b"\x89PNG\r\n\x1a\nbroken").is_err());
        assert!(decode(b"not an image").is_err());
    }
}