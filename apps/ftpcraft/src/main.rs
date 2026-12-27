// No console window behind the app on Windows (release builds).
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
//! FTPCraft desktop app.
//!
//! ```text
//! ftpcraft [--theme light|dark|system] [--scene NAME] [--screenshot out.png] [--size 1440x900] [--native-frame] [--demo] [--lang de|en] [--control PORT]
//! ```
//! Scenes: empty, main, live, conflict, hostkey, palette, site, settings, delete, permissions, log.

use ftpcraft_ui_egui::{FtpCraftApp, Lang, Options, ThemeMode};

/// The start options that should survive an update.
fn keep_args() -> Vec<std::ffi::OsString> {
    let mut kept = Vec::new();
    let mut args = std::env::args_os().skip(1);
    while let Some(a) = args.next() {
        match a.to_str() {
            Some("--native-frame") => kept.push(a),
            Some("--lang" | "--theme" | "--control") => {
                kept.push(a);
                kept.extend(args.next());
            }
            _ => {}
        }
    }
    kept
}

/// The icon set while running. Inside a Mac app bundle there is none: macOS already shows the
/// bundle's own icon, and one set at runtime appears larger in the Dock than that.
fn window_icon() -> eframe::egui::IconData {
    let bundled = cfg!(target_os = "macos")
        && std::env::current_exe().is_ok_and(|exe| exe.parent().is_some_and(|p| p.ends_with("Contents/MacOS")));
    if bundled {
        // eframe leaves the system's icon alone for an empty one.
        eframe::egui::IconData::default()
    } else {
        ftpcraft_ui_egui::app_icon::icon_data()
    }
}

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
            "--native-frame" => opts.native_frame = true,
            "--demo" => opts.demo = true,
            "--version" => {
                // The updater checks this line before it installs a new version.
                println!("ftpcraft {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            ftpcraft_ui_egui::selfupdate::CONFIRM_ARG => {
                opts.update_confirm = args.next().map(Into::into);
                if let Some(path) = &opts.update_confirm {
                    ftpcraft_ui_egui::selfupdate::announce(path);
                    // A test build that fails right after an update, to see the way back.
                    #[cfg(feature = "update-test")]
                    if option_env!("FTPCRAFT_TEST_CRASH").is_some() {
                        std::process::exit(1);
                    }
                }
            }
            ftpcraft_ui_egui::selfupdate::FAILED_ARG => opts.update_failed = true,
            "--write-icon" => {
                let path = args.next().unwrap_or_else(|| "ftpcraft.png".into());
                return match ftpcraft_ui_egui::app_icon::write_icon(std::path::Path::new(&path), 512) {
                    Ok(()) => Ok(()),
                    Err(e) => {
                        eprintln!("{e}");
                        Ok(())
                    }
                };
            }
            "--control" => opts.control = args.next().and_then(|p| p.parse().ok()),
            "--lang" => {
                opts.lang = match args.next().as_deref() {
                    Some("de") => Some(Lang::De),
                    Some("en") => Some(Lang::En),
                    _ => None,
                }
            }
            "--screenshot" => opts.screenshot = args.next().map(Into::into),
            "--size" => {
                if let Some((w, h)) = args.next().as_deref().and_then(|s| s.split_once('x'))
                    && let (Ok(w), Ok(h)) = (w.parse(), h.parse())
                {
                    size = [w, h];
                }
            }
            "--help" | "-h" => {
                println!(
                    "ftpcraft [--theme light|dark|system] [--scene NAME] [--screenshot out.png] [--size WxH] [--native-frame] [--demo] [--lang de|en] [--control PORT]"
                );
                return Ok(());
            }
            other => eprintln!("Unbekannte Option: {other}"),
        }
    }

    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_title("FTPCraft")
        .with_app_id("ftpcraft")
        .with_icon(std::sync::Arc::new(window_icon()))
        .with_inner_size(size)
        .with_min_inner_size([960.0, 600.0]);
    if cfg!(target_os = "macos") {
        // Keep the native traffic lights, draw our bar underneath them.
        viewport = viewport
            .with_fullsize_content_view(true)
            .with_title_shown(false)
            .with_titlebar_shown(false);
    } else if !opts.native_frame {
        viewport = viewport.with_decorations(false);
    }
    let native = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    let handover = opts.handover.clone();
    let result = eframe::run_native(
        "FTPCraft",
        native,
        Box::new(move |cc| Ok(Box::new(FtpCraftApp::new(cc, opts)))),
    );
    // The window is gone and everything is closed: now the apps can be exchanged.
    let staged = handover.lock().ok().and_then(|mut slot| slot.take());
    if let Some(staged) = staged {
        // The new version gets the same options.
        ftpcraft_ui_egui::selfupdate::apply(staged, &keep_args());
    }
    result
}
