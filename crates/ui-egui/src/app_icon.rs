//! The app icon, drawn in code: a rounded blue square with an upload arrow.
//! Used for the window icon and exported as PNG for packages (`ftpcraft --write-icon`).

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
