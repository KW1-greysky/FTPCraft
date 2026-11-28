//! FTPCraft user interface.
//!
//! **Clickdummy stage:** all data is fake (`mock`), there is no networking. The layout, theme
//! tokens, icons and command registry are meant to carry over into the real app.

pub mod app;
pub mod commands;
mod dialogs;
pub mod icons;
pub mod mock;
pub mod theme;
mod view;
pub mod widgets;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub use app::App;
pub use theme::ThemeMode;

/// Options from the command line.
#[derive(Clone, Debug, Default)]
pub struct Options {
    pub theme: Option<ThemeMode>,
    /// Named demo state, see [`App::apply_scene`].
    pub scene: Option<String>,
    /// Save a PNG of the window after a few frames and quit.
    pub screenshot: Option<PathBuf>,
    /// Use the operating system's window frame instead of FTPCraft's own title bar.
    pub native_frame: bool,
}

pub struct FtpCraftApp {
    app: App,
    shot: Option<Shot>,
    frame: u64,
}

struct Shot {
    path: PathBuf,
    requested: bool,
    done: Arc<AtomicBool>,
}

impl FtpCraftApp {
    pub fn new(cc: &eframe::CreationContext<'_>, opts: Options) -> Self {
        let mode = opts.theme.unwrap_or(ThemeMode::System);
        theme::install(&cc.egui_ctx, mode);
        let mut app = App::new(mode);
        app.custom_frame = !opts.native_frame && !cfg!(target_os = "macos");
        if let Some(scene) = &opts.scene {
            app.apply_scene(scene);
        }
        let shot = opts.screenshot.map(|path| Shot {
            path,
            requested: false,
            done: Arc::new(AtomicBool::new(false)),
        });
        Self { app, shot, frame: 0 }
    }
}

impl eframe::App for FtpCraftApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.frame += 1;
        self.app.show(ui);

        if let Some(shot) = &mut self.shot {
            let ctx = ui.ctx().clone();
            ctx.request_repaint();
            if shot.done.load(Ordering::SeqCst) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else if !shot.requested && self.frame > 12 {
                shot.requested = true;
                let path = shot.path.clone();
                let done = shot.done.clone();
                let repaint = ctx.clone();
                ctx.request_screenshot(move |img| {
                    let [w, h] = img.size;
                    let bytes: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
                    match image::RgbaImage::from_raw(w as u32, h as u32, bytes) {
                        Some(buf) => {
                            if let Err(e) = buf.save(&path) {
                                eprintln!("screenshot: {e}");
                            } else {
                                eprintln!("screenshot: {}", path.display());
                            }
                        }
                        None => eprintln!("screenshot: invalid image buffer"),
                    }
                    done.store(true, Ordering::SeqCst);
                    repaint.request_repaint();
                });
            }
        }
    }
}
