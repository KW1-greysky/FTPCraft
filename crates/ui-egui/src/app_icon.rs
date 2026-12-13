//! The app icon, drawn in code: a rounded blue square with an upload arrow.
//! Used for the window icon and exported for packages: PNG (`ftpcraft --write-icon x.png`) or
//! Windows `.ico` (`--write-icon x.ico`, checked in as `apps/ftpcraft/assets/ftpcraft.ico`).

/// RGBA pixels, `size`×`size`.
pub fn rgba(size: u32) -> Vec<u8> {
    let n = size as f32;
    let mut px = vec![0u8; (size * size * 4) as usize];
    let radius = n * 0.22;
    let accent = [0x25u8, 0x63, 0xeb];
    // Signed-distance helpers with 1px anti-aliasing.
    let rounded = |x: f32, y: f32| -> f32 {
        let (cx, cy) = (
            (x - n / 2.0).abs() - (n / 2.0 - radius),
            (y - n / 2.0).abs() - (n / 2.0 - radius),
        );
        let outside = (cx.max(0.0).powi(2) + cy.max(0.0).powi(2)).sqrt();
        outside + cx.max(cy).min(0.0) - radius
    };
    let segment = |x: f32, y: f32, ax: f32, ay: f32, bx: f32, by: f32| -> f32 {
        let (px, py, vx, vy) = (x - ax, y - ay, bx - ax, by - ay);
        let t = ((px * vx + py * vy) / (vx * vx + vy * vy)).clamp(0.0, 1.0);
        ((px - vx * t).powi(2) + (py - vy * t).powi(2)).sqrt()
    };
    let w = n * 0.052; // stroke half width
    let s = |v: f32| v * n;
    for y in 0..size {
        for x in 0..size {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let bg = (0.5 - rounded(fx, fy)).clamp(0.0, 1.0);
            let d = segment(fx, fy, s(0.5), s(0.66), s(0.5), s(0.24))
                .min(segment(fx, fy, s(0.31), s(0.43), s(0.5), s(0.24)))
                .min(segment(fx, fy, s(0.69), s(0.43), s(0.5), s(0.24)))
                .min(segment(fx, fy, s(0.28), s(0.78), s(0.72), s(0.78)));
            let fg = (w - d + 0.5).clamp(0.0, 1.0);
            let i = ((y * size + x) * 4) as usize;
            for c in 0..3 {
                let v = f32::from(accent[c]) * (1.0 - fg) + 255.0 * fg;
                px[i + c] = v.round() as u8;
            }
            px[i + 3] = (bg * 255.0).round() as u8;
        }
    }
    px
}

/// Window icon for eframe.
pub fn icon_data() -> egui::IconData {
    egui::IconData {
        rgba: rgba(256),
        width: 256,
        height: 256,
    }
}

/// Save a PNG of the icon.
pub fn write_png(path: &std::path::Path, size: u32) -> Result<(), String> {
    let img = image::RgbaImage::from_raw(size, size, rgba(size)).ok_or("invalid icon buffer")?;
    img.save(path).map_err(|e| e.to_string())
}

/// Sizes in the Windows `.ico` (Explorer, taskbar, Alt+Tab at 100–200 % scaling).
pub const ICO_SIZES: [u32; 7] = [16, 24, 32, 48, 64, 128, 256];

/// The icon as a Windows `.ico` file: one PNG-compressed image per size in [`ICO_SIZES`]
/// (supported since Windows Vista).
pub fn ico_bytes() -> Result<Vec<u8>, String> {
    let mut pngs = Vec::with_capacity(ICO_SIZES.len());
    for size in ICO_SIZES {
        let img = image::RgbaImage::from_raw(size, size, rgba(size)).ok_or("invalid icon buffer")?;
        let mut png = std::io::Cursor::new(Vec::new());
        img.write_to(&mut png, image::ImageFormat::Png)
            .map_err(|e| e.to_string())?;
        pngs.push((size, png.into_inner()));
    }
    let count = u16::try_from(pngs.len()).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    // ICONDIR: reserved, type 1 = icon, image count.
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    let mut offset = 6 + 16 * pngs.len();
    for (size, png) in &pngs {
        // ICONDIRENTRY: width and height (0 means 256), no palette, 1 plane, 32 bits per pixel.
        let side = u8::try_from(*size).unwrap_or(0);
        out.extend_from_slice(&[side, side, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        let len = u32::try_from(png.len()).map_err(|e| e.to_string())?;
        let at = u32::try_from(offset).map_err(|e| e.to_string())?;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&at.to_le_bytes());
        offset += png.len();
    }
    for (_, png) in pngs {
        out.extend_from_slice(&png);
    }
    Ok(out)
}

/// Save the icon as PNG (`size`×`size`), or as a Windows `.ico` with all sizes if the path
/// ends in `.ico`.
pub fn write_icon(path: &std::path::Path, size: u32) -> Result<(), String> {
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("ico")) {
        std::fs::write(path, ico_bytes()?).map_err(|e| e.to_string())
    } else {
        write_png(path, size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u16_at(b: &[u8], i: usize) -> Option<u16> {
        Some(u16::from_le_bytes([*b.get(i)?, *b.get(i + 1)?]))
    }

    fn u32_at(b: &[u8], i: usize) -> Option<u32> {
        Some(u32::from_le_bytes([
            *b.get(i)?,
            *b.get(i + 1)?,
            *b.get(i + 2)?,
            *b.get(i + 3)?,
        ]))
    }

    #[test]
    fn ico_has_every_size_as_png() {
        let b = ico_bytes().unwrap_or_default();
        assert_eq!(u16_at(&b, 2), Some(1));
        assert_eq!(u16_at(&b, 4), Some(ICO_SIZES.len() as u16));
        for (i, size) in ICO_SIZES.iter().enumerate() {
            let e = 6 + 16 * i;
            let side = if *size == 256 { 0 } else { *size as u8 };
            assert_eq!(b.get(e), Some(&side));
            let len = u32_at(&b, e + 8).unwrap_or(0) as usize;
            let at = u32_at(&b, e + 12).unwrap_or(0) as usize;
            let png = b.get(at..at + len).unwrap_or_default();
            assert!(png.starts_with(b"\x89PNG"), "entry {i} is not a PNG");
        }
    }

    #[test]
    fn checked_in_windows_icon_is_current() {
        // apps/ftpcraft/assets/ftpcraft.ico is embedded into ftpcraft.exe. After changing the
        // drawing, regenerate it: cargo run -p ftpcraft -- --write-icon apps/ftpcraft/assets/ftpcraft.ico
        let file = include_bytes!("../../../apps/ftpcraft/assets/ftpcraft.ico");
        assert!(ico_bytes().is_ok_and(|b| b == file), "ftpcraft.ico is outdated");
    }
}
