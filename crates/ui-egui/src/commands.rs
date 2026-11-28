//! Command registry. Menus, the command palette and shortcuts all read from here, and
//! panels change state only through [`crate::App::run`]. In the real app this moves to
//! `crates/engine` so CLI and MCP get the same commands.

#[derive(Clone, Copy, Debug)]
pub struct CommandSpec {
    pub id: &'static str,
    pub label: &'static str,
    /// Menu the command appears in; empty = palette only.
    pub menu: &'static str,
    /// Portable notation; `Cmd` is ⌘ on macOS and Ctrl elsewhere.
    pub shortcut: Option<&'static str>,
}

const fn c(id: &'static str, label: &'static str, menu: &'static str, shortcut: Option<&'static str>) -> CommandSpec {
    CommandSpec {
        id,
        label,
        menu,
        shortcut,
    }
}

pub const MENUS: [&str; 5] = ["Datei", "Server", "Übertragung", "Ansicht", "Hilfe"];

pub const COMMANDS: &[CommandSpec] = &[
    c("pane.newFolder", "Neuer Ordner…", "Datei", Some("Cmd+Shift+N")),
    c("file.rename", "Umbenennen…", "Datei", Some("F2")),
    c("file.delete", "Löschen…", "Datei", Some("Entf")),
    c("file.permissions", "Rechte ändern…", "Datei", None),
    c("file.copyPath", "Pfad kopieren", "Datei", None),
    c("app.settings", "Einstellungen…", "Datei", Some("Cmd+,")),
    c("app.quit", "Beenden", "Datei", Some("Cmd+Q")),
    c("site.new", "Neuer Server…", "Server", Some("Cmd+N")),
    c("site.edit", "Server bearbeiten…", "Server", None),
    c("site.reconnect", "Erneut verbinden", "Server", Some("Cmd+R")),
    c("site.disconnect", "Trennen", "Server", Some("Cmd+D")),
    c("transfer.upload", "Auswahl hochladen", "Übertragung", None),
    c("transfer.download", "Auswahl herunterladen", "Übertragung", None),
    c("queue.pauseAll", "Alle pausieren", "Übertragung", None),
    c("queue.resumeAll", "Alle fortsetzen", "Übertragung", None),
    c("queue.retryFailed", "Fehlgeschlagene wiederholen", "Übertragung", None),
    c("queue.clearDone", "Erledigte entfernen", "Übertragung", None),
    c("pane.refresh", "Aktualisieren", "Ansicht", Some("F5")),
    c("pane.up", "Übergeordneter Ordner", "Ansicht", Some("Backspace")),
    c("view.toggleSidebar", "Serverliste ein/aus", "Ansicht", Some("Cmd+B")),
    c("view.toggleQueue", "Warteschlange ein/aus", "Ansicht", Some("Cmd+J")),
    c("view.showLog", "Protokoll anzeigen", "Ansicht", None),
    c(
        "view.toggleHidden",
        "Versteckte Dateien ein/aus",
        "Ansicht",
        Some("Cmd+H"),
    ),
    c("view.themeSystem", "Design: System", "Ansicht", None),
    c("view.themeLight", "Design: Hell", "Ansicht", None),
    c("view.themeDark", "Design: Dunkel", "Ansicht", None),
    c("app.palette", "Befehle durchsuchen…", "Hilfe", Some("Cmd+K")),
    c("app.about", "Über FTPCraft", "Hilfe", None),
];

pub fn find(id: &str) -> Option<&'static CommandSpec> {
    COMMANDS.iter().find(|c| c.id == id)
}

/// Shortcut text for the running platform.
pub fn shortcut_text(spec: &CommandSpec) -> Option<String> {
    let s = spec.shortcut?;
    if cfg!(target_os = "macos") {
        Some(s.replace("Cmd+", "⌘").replace("Shift+", "⇧"))
    } else {
        Some(s.replace("Cmd", "Strg"))
    }
}
