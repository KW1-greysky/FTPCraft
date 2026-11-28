//! FTPCraft user interface (egui). It is a client of the engine: every state change goes
//! through an engine command, so the CLI and MCP can do the same things.

pub mod app;
mod dialogs;
pub mod icons;
pub mod theme;
mod view;
pub mod widgets;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub use app::App;
use ftpcraft_engine::Session;
pub use ftpcraft_i18n::Lang;
pub use theme::ThemeMode;

/// Options from the command line.
#[derive(Clone, Debug, Default)]
pub struct Options {
    pub theme: Option<ThemeMode>,
    pub lang: Option<Lang>,
    /// Fake servers and simulated transfers (implied by `scene`).
    pub demo: bool,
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
        let demo = opts.demo || opts.scene.is_some();
        let session = if demo {
            ftpcraft_engine::demo::session()
        } else {
            Session::new()
        };
        let mut app = App::new(session, mode, opts.lang.unwrap_or_else(Lang::from_env));
        app.custom_frame = !opts.native_frame && !cfg!(target_os = "macos");
        app.load_prefs(opts.theme.is_some(), opts.lang.is_some());
        theme::install(&cc.egui_ctx, app.theme);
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
                        Some(buf) => match buf.save(&path) {
                            Ok(()) => eprintln!("screenshot: {}", path.display()),
                            Err(e) => eprintln!("screenshot: {e}"),
                        },
                        None => eprintln!("screenshot: invalid image buffer"),
                    }
                    done.store(true, Ordering::SeqCst);
                    repaint.request_repaint();
                });
            }
        }
    }
}
