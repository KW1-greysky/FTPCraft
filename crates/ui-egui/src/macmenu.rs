//! The macOS menu bar at the top of the screen. It offers the same commands as the menus
//! inside the window on other systems ([`MENUS`]), arranged the way Mac users expect.

use std::sync::mpsc::{Receiver, channel};

use ftpcraft_i18n::{Lang, tr};
use muda::accelerator::Accelerator;
use muda::{IsMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};

use crate::app::{App, MENUS, command_meta};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Entry {
    Command(&'static str),
    Separator,
    Hide,
    HideOthers,
    ShowAll,
    Minimize,
    Zoom,
    Fullscreen,
}

/// The application menu comes first; its title is replaced by macOS with the app's name.
/// It repeats About, Settings and Quit where Mac users look for them; the other menus are
/// exactly those inside the window ([`MENUS`]).
fn layout() -> Vec<(&'static str, Vec<Entry>)> {
    use Entry::{Command, Separator};
    let mut menus = vec![(
        "FTPCraft",
        vec![
            Command("app.about"),
            Command("app.updates"),
            Separator,
            Command("app.settings"),
            Separator,
            Entry::Hide,
            Entry::HideOthers,
            Entry::ShowAll,
            Separator,
            Command("app.quit"),
        ],
    )];
    for (title, ids) in MENUS {
        let entry = |id: &&'static str| if *id == "-" { Separator } else { Command(id) };
        menus.push((title, ids.iter().map(entry).collect()));
    }
    // "Window" goes before "Help", which is always last on a Mac.
    let window = vec![Entry::Minimize, Entry::Zoom, Separator, Entry::Fullscreen];
    menus.insert(menus.len().saturating_sub(1), ("Window", window));
    menus
}

/// The key the menu takes for a command. macOS handles it before the window sees it, so keys
/// that also edit text (Del, Cmd+Backspace, Cmd+C, Space) stay with the window. F keys are
/// taken, but their entries are off while somebody types, see [`is_file_key`].
fn accelerator(id: &str) -> Option<String> {
    // macOS itself takes Cmd+H ("Hide FTPCraft").
    if id == "view.toggleHidden" {
        return Some("Cmd+Shift+H".into());
    }
    let (_, shortcut) = command_meta(id)?;
    shortcut
        .filter(|s| s.starts_with("Cmd+") || is_file_key(s))
        .map(str::to_string)
}

/// F2, F4, Shift+F4 …: these act on files and must not while a text field has the focus.
fn is_file_key(shortcut: &str) -> bool {
    let key = shortcut.strip_prefix("Shift+").unwrap_or(shortcut);
    key.strip_prefix('F').is_some_and(|n| n.parse::<u8>().is_ok())
}

/// Whether the entry can be chosen now. Unlike the menus inside the window, this menu stays
/// reachable while a dialog is open; nothing but quitting may act behind it.
fn available(app: &App, id: &str, typing: bool) -> bool {
    if typing && accelerator(id).is_some_and(|s| is_file_key(&s)) {
        return false;
    }
    if app.dialog.is_some() {
        return id == "app.quit";
    }
    if app.palette.is_some() {
        return id == "app.quit" || id == "app.palette";
    }
    app.enabled(id)
}

pub(crate) struct MacMenu {
    /// Keeps the native menu alive.
    _menu: Menu,
    items: Vec<(&'static str, MenuItem)>,
    lang: Lang,
    chosen: Receiver<String>,
}

impl MacMenu {
    /// Replace the application's menu bar. Main thread only, after the app has started.
    pub(crate) fn install(ctx: &egui::Context, lang: Lang) -> muda::Result<Self> {
        let (tx, chosen) = channel();
        let ctx = ctx.clone();
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
            if tx.send(event.id.0).is_ok() {
                ctx.request_repaint();
            }
        })));
        let (menu, items) = build()?;
        Ok(Self {
            _menu: menu,
            items,
            lang,
            chosen,
        })
    }

    /// The command ids chosen since the last call, without those no longer possible.
    pub(crate) fn chosen(&self, app: &App) -> Vec<&'static str> {
        self.chosen
            .try_iter()
            .filter_map(|chosen| self.items.iter().find(|(id, _)| *id == chosen))
            .map(|(id, _)| *id)
            .filter(|id| available(app, id, false))
            .collect()
    }

    /// Follow the language and grey out what cannot run.
    pub(crate) fn sync(&mut self, app: &App, typing: bool) {
        if self.lang != app.lang {
            self.lang = app.lang;
            match build() {
                Ok((menu, items)) => {
                    self._menu = menu;
                    self.items = items;
                }
                Err(e) => eprintln!("menu: {e}"),
            }
        }
        for (id, item) in &self.items {
            let enabled = available(app, id, typing);
            if item.is_enabled() != enabled {
                item.set_enabled(enabled);
            }
        }
    }
}

type Items = Vec<(&'static str, MenuItem)>;

fn build() -> muda::Result<(Menu, Items)> {
    let menu = Menu::new();
    let mut items = Items::new();
    let mut window = None;
    let mut help = None;
    for (title, entries) in layout() {
        // Titles come from a fixed table, so translate them by name.
        let text = match title {
            "Window" => tr("Window"),
            "FTPCraft" => "FTPCraft",
            other => tr(other),
        };
        let submenu = Submenu::new(text, true);
        for entry in entries {
            let standard: Box<dyn IsMenuItem> = match entry {
                Entry::Command(id) => {
                    let Some((label, _)) = command_meta(id) else {
                        continue;
                    };
                    let key = accelerator(id).and_then(|s| s.parse::<Accelerator>().ok());
                    let item = MenuItem::with_id(id, tr(label), true, key);
                    submenu.append(&item)?;
                    items.push((id, item));
                    continue;
                }
                Entry::Separator => Box::new(PredefinedMenuItem::separator()),
                Entry::Hide => Box::new(PredefinedMenuItem::hide(Some(tr("Hide FTPCraft")))),
                Entry::HideOthers => Box::new(PredefinedMenuItem::hide_others(Some(tr("Hide Others")))),
                Entry::ShowAll => Box::new(PredefinedMenuItem::show_all(Some(tr("Show All")))),
                Entry::Minimize => Box::new(PredefinedMenuItem::minimize(Some(tr("Minimize")))),
                Entry::Zoom => Box::new(PredefinedMenuItem::maximize(Some(tr("Zoom")))),
                Entry::Fullscreen => Box::new(PredefinedMenuItem::fullscreen(Some(tr("Toggle Full Screen")))),
            };
            submenu.append(standard.as_ref())?;
        }
        menu.append(&submenu)?;
        match title {
            "Window" => window = Some(submenu),
            "Help" => help = Some(submenu),
            _ => {}
        }
    }
    menu.init_for_nsapp();
    if let Some(m) = window {
        m.set_as_windows_menu_for_nsapp();
    }
    if let Some(m) = help {
        m.set_as_help_menu_for_nsapp();
    }
    Ok((menu, items))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commands(entries: &[Entry]) -> Vec<&'static str> {
        let id = |e: &Entry| match e {
            Entry::Command(id) => Some(*id),
            _ => None,
        };
        entries.iter().filter_map(id).collect()
    }

    #[test]
    fn menus_match_the_ones_inside_the_window() {
        let bar = layout();
        for (title, ids) in MENUS {
            let entries = bar.iter().filter(|(t, _)| t == title).flat_map(|(_, e)| e.clone()).collect::<Vec<_>>();
            let want: Vec<_> = ids.iter().filter(|id| **id != "-").copied().collect();
            assert_eq!(commands(&entries), want, "{title}");
        }
    }

    #[test]
    fn accelerators_parse_and_are_unique_per_command() {
        let mut seen: Vec<(String, &str)> = Vec::new();
        for id in layout().iter().flat_map(|(_, entries)| commands(entries)) {
            let Some(text) = accelerator(id) else { continue };
            assert!(text.parse::<Accelerator>().is_ok(), "{id}: {text}");
            assert!(seen.iter().all(|(t, other)| *t != text || *other == id), "{id}: {text} used twice");
            seen.push((text, id));
        }
    }

    #[test]
    fn keys_that_edit_text_stay_with_the_window() {
        for id in ["file.delete", "file.copyPath", "pane.up", "file.preview"] {
            assert_eq!(accelerator(id), None, "{id}");
        }
    }

    #[test]
    fn a_dialog_leaves_only_quit() {
        let mut app = App::new(ftpcraft_engine::demo::session(), crate::ThemeMode::Dark, Lang::En);
        assert!(available(&app, "site.new", false));
        app.run("app.about");
        assert!(!available(&app, "site.new", false));
        assert!(available(&app, "app.quit", false));
    }

    #[test]
    fn f_keys_are_shown_but_off_while_typing() {
        let app = App::new(ftpcraft_engine::demo::session(), crate::ThemeMode::Dark, Lang::En);
        assert_eq!(accelerator("file.rename").as_deref(), Some("F2"));
        assert_eq!(accelerator("file.create").as_deref(), Some("Shift+F4"));
        assert!(available(&app, "pane.refresh", false));
        assert!(!available(&app, "pane.refresh", true));
        assert!(available(&app, "site.new", true));
    }
}
