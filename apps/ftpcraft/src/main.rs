//! FTPCraft desktop app.
//!
//! ```text
//! ftpcraft [--theme light|dark|system] [--scene NAME] [--screenshot out.png] [--size 1440x900]
//! ```
//! Scenes: empty, main, live, conflict, hostkey, palette, site, settings, delete, permissions, log.

use ftpcraft_ui_egui::{FtpCraftApp, Options, ThemeMode};

fn main() -> eframe::Result {
    let mut opts = Options::default();
    let mut size = [1440.0_f32, 900.0];
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--theme" => {
                opts.theme = match args.next().as_deref() {
                    Some("light") => Some(ThemeMode::Light),
                    Some("dark") => Some(ThemeMode::Dark),
                    _ => Some(ThemeMode::System),
                }
            }
            "--scene" => opts.scene = args.next(),
            "--screenshot" => opts.screenshot = args.next().map(Into::into),
            "--size" => {
                if let Some((w, h)) = args.next().as_deref().and_then(|s| s.split_once('x'))
                    && let (Ok(w), Ok(h)) = (w.parse(), h.parse())
                {
                    size = [w, h];
                }
            }
            "--help" | "-h" => {
                println!("ftpcraft [--theme light|dark|system] [--scene NAME] [--screenshot out.png] [--size WxH]");
                return Ok(());
            }
            other => eprintln!("Unbekannte Option: {other}"),
        }
    }

    let native = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("FTPCraft")
            .with_app_id("ftpcraft")
            .with_inner_size(size)
            .with_min_inner_size([960.0, 600.0]),
        ..Default::default()
    };
    eframe::run_native(
        "FTPCraft",
        native,
        Box::new(move |cc| Ok(Box::new(FtpCraftApp::new(cc, opts)))),
    )
}
