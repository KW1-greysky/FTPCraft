//! FTPCraft user interface (egui). It is a client of the engine: every state change goes
//! through an engine command, so the CLI and MCP can do the same things.

pub mod app;
pub mod app_icon;
pub mod control;
mod dialogs;
pub mod pairs;
pub mod icons;
#[cfg(target_os = "macos")]
mod macmenu;
mod preview;
mod swipe;
pub mod theme;
mod view;
pub mod widgets;

#[cfg(test)]
mod keys_tests;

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
    /// Listen for control requests on this loopback port.
    pub control: Option<u16>,
    /// File to write once the window is up: the previous version waits for it.
    pub update_confirm: Option<PathBuf>,
    /// The previous version was started again because an update did not work.
    pub update_failed: bool,
    pub handover: Handover,
}

/// Where a downloaded update waits for the window to close; see [`selfupdate::apply`].
pub type Handover = std::sync::Arc<std::sync::Mutex<Option<selfupdate::Staged>>>;

pub use ftpcraft_engine::selfupdate;

pub struct FtpCraftApp {
    app: App,
    control: Option<control::Control>,
    shot: Option<Shot>,
    frame: u64,
    update_confirm: Option<PathBuf>,
    cleanup_due: Option<PathBuf>,
    #[cfg(target_os = "macos")]
    menu: Option<macmenu::MacMenu>,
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
        app.handover = opts.handover;
        // Only a real window asks or looks on its own: not the demo, not screenshots.
        if !demo && opts.screenshot.is_none() {
            app.s.update.app = std::env::current_exe().ok().and_then(|exe| selfupdate::target(&exe));
            if opts.update_failed {
                app.dialog = Some(app::Dialog::UpdateFailed);
            } else if app.s.update_needs_consent() {
                app.dialog = Some(app::Dialog::UpdateConsent);
            }
            app.s.update_autocheck();
        }
        #[cfg(target_os = "macos")]
        let screenshots = opts.screenshot.is_some();
        let shot = opts.screenshot.map(|path| Shot {
            path,
            requested: false,
            done: Arc::new(AtomicBool::new(false)),
        });
        let control = opts.control.and_then(|port| {
            let ctx = cc.egui_ctx.clone();
            let token = std::env::var("FTPCRAFT_CONTROL_TOKEN").ok();
            match control::start(port, token, move || ctx.request_repaint()) {
                Ok(c) => {
                    match &c.token_file {
                        Some(f) => eprintln!("control: 127.0.0.1:{} (token in {})", c.port, f.display()),
                        None => eprintln!("control: 127.0.0.1:{} (token from FTPCRAFT_CONTROL_TOKEN)", c.port),
                    }
                    Some(c)
                }
                Err(e) => {
                    eprintln!("control: {e}");
                    None
                }
            }
        });
        // Old versions are only removed once this window has shown that it works, and never
        // right after an update: the previous version is still needed then.
        let cleanup_due = opts.update_confirm.is_none().then(|| app.s.update.app.clone()).flatten();
        // Screenshots show the menus inside the window, as on the other systems.
        #[cfg(target_os = "macos")]
        let menu = (!screenshots)
            .then(|| macmenu::MacMenu::install(&cc.egui_ctx, app.lang))
            .and_then(|m| m.map_err(|e| eprintln!("menu: {e}")).ok());
        #[cfg(target_os = "macos")]
        {
            app.native_menu = menu.is_some();
        }
        Self {
            #[cfg(target_os = "macos")]
            menu,
            cleanup_due,
            update_confirm: opts.update_confirm,
            app,
            control,
            shot,
            frame: 0,
        }
    }
}

impl FtpCraftApp {
    /// Answer control requests between frames.
    fn handle_control(&mut self, ctx: &egui::Context) {
        let Some(c) = &self.control else { return };
        while let Ok(req) = c.requests.try_recv() {
            let app = &mut self.app;
            let answer = match req.method.as_str() {
                "commands" => {
                    let engine: Vec<_> = ftpcraft_engine::COMMANDS.iter().map(|c| c.info(&app.s)).collect();
                    let ui: Vec<_> = app::UI_COMMANDS
                        .iter()
                        .map(|c| serde_json::json!({"id": c.id, "label": c.label}))
                        .collect();
                    serde_json::json!({"engine": engine, "ui": ui})
                }
                "engine.execute" => {
                    let id = req.params["command"].as_str().unwrap_or_default().to_string();
                    let params = req
                        .params
                        .get("params")
                        .cloned()
                        .unwrap_or_else(|| serde_json::json!({}));
                    match app.s.execute(&id, &params) {
                        Ok(v) => v,
                        Err(e) => serde_json::json!({"error": e.0}),
                    }
                }
                "ui.run" => {
                    let id = req.params["id"].as_str().unwrap_or_default().to_string();
                    if app::command_meta(&id).is_some() {
                        app.run(&id);
                        serde_json::json!({})
                    } else {
                        serde_json::json!({"error": format!("unknown command: {id}")})
                    }
                }
                "ui.state" => app.state_json(),
                "ui.screenshot" => {
                    let Some(path) = req.params["path"].as_str().map(PathBuf::from) else {
                        let _ = req.reply.send(serde_json::json!({"error": "missing parameter: path"}));
                        continue;
                    };
                    let reply = req.reply.clone();
                    ctx.request_screenshot(move |img| {
                        let [w, h] = img.size;
                        let bytes: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
                        let r = match image::RgbaImage::from_raw(w as u32, h as u32, bytes) {
                            Some(buf) => match buf.save(&path) {
                                Ok(()) => serde_json::json!({"path": path, "width": w, "height": h}),
                                Err(e) => serde_json::json!({"error": e.to_string()}),
                            },
                            None => serde_json::json!({"error": "invalid image"}),
                        };
                        let _ = reply.send(r);
                    });
                    ctx.request_repaint();
                    continue;
                }
                other => serde_json::json!({"error": format!("unknown method: {other}")}),
            };
            let _ = req.reply.send(answer);
            ctx.request_repaint();
        }
    }
}

impl eframe::App for FtpCraftApp {
    /// Also runs while the window is minimized or hidden, where the menu bar still works.
    #[cfg(target_os = "macos")]
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let Some(menu) = &self.menu else { return };
        let chosen = menu.chosen(&self.app);
        if chosen.is_empty() || self.update_confirm.is_some() {
            return;
        }
        if ctx.input(|i| i.viewport().minimized == Some(true)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        for id in chosen {
            self.app.run(id);
        }
        ctx.request_repaint();
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.frame += 1;
        // "It works" needs one whole frame drawn before: this is at least the second.
        let drawn = ui.ctx().cumulative_frame_nr() >= 2;
        if drawn {
            if self.update_confirm.as_deref().is_some_and(selfupdate::confirm) {
                self.update_confirm = None;
            }
            if let Some(bundle) = self.cleanup_due.take() {
                selfupdate::cleanup(&bundle);
            }
        }
        // Until the previous version knows, nothing is changed or saved on anyone's behalf.
        self.app.unconfirmed = self.update_confirm.is_some();
        if self.app.unconfirmed || self.cleanup_due.is_some() {
            ui.ctx().request_repaint();
        }
        if !self.app.unconfirmed {
            self.handle_control(ui.ctx());
        }
        self.app.show(ui);
        #[cfg(target_os = "macos")]
        if let Some(menu) = &mut self.menu {
            menu.sync(&self.app, ui.ctx().text_edit_focused());
        }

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
