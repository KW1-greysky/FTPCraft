# Regeln für Agenten in FTPCraft

Zuerst lesen: `docs/UEBERGABE.md` (aktueller Stand, Arbeitsweise), dann `docs/KONZEPT.md`.

## Arbeitsweise
- Mit dem Inhaber auf Deutsch kommunizieren. Code, Bezeichner und Kommentare auf Englisch.
- Ein Branch pro Feature. Nach `main` wird nur mit ausdrücklicher Freigabe des Inhabers gemergt.
- Nach jedem abgeschlossenen Schritt: `docs/UEBERGABE.md` aktualisieren und einen kurzen Eintrag an `docs/VERLAUF.md` **anhängen** (dort nie etwas löschen oder umschreiben).
- Nur melden, was wirklich gelaufen ist: Build, Clippy, Tests und Screenshots. Was nicht lief, auch so benennen.
- Nicht unterstützte oder Platzhalter-Funktionen nie als Erfolg darstellen, weder in der GUI noch in CLI oder MCP.

## Code
- Nur Rust. Kein Webview, kein Electron, kein Tauri, kein handgeschriebenes JS/TS.
- Kein `unsafe` (workspace-weit `forbid`). Im Produktivcode keine Panics: `unwrap`, `expect`, `panic!`, `todo!` usw. sind per Lint verboten.
- Lint-Meldungen beheben, nicht mit `allow` unterdrücken.
- Eingaben von Servern und aus dem Netz sind feindlich: Länge, Rekursion und Speicher begrenzen.
- Panels ändern den Zustand nur über registrierte Commands (`App::exec` → `Session::execute`), damit CLI und MCP alles können, was die GUI kann.
  Ausnahme (Inhaber, 25.12.2026): Der Updates-Suche zustimmen und ein Update installieren geht nur im Fenster.
  Dafür gibt es weder einen Engine- noch einen UI-Befehl, weder für CLI noch Steuerkanal oder MCP.
- Texte für Nutzer: Englisch im Code (`tr("…")`, `trf("… {name}", …)`), Deutsch in `crates/i18n/src/de.rs`.
- Schichten: core/i18n (L0) → vfs/protocol (L1) → engine (L2) → ui-egui/mcp (L3) → apps. Unterhalb von ui-egui keine egui-Abhängigkeit.
- Farben, Radien und Größen kommen nur aus den Theme-Tokens (`crates/ui-egui/src/theme.rs`).
- Bedienbar per Tastatur; Kontrast für Text mindestens 4.5:1. Farbe nie als einziges Signal verwenden (z. B. Schloss **und** Text für Verschlüsselung).
- Zeit und Datum über `jiff` (`jiff::Timestamp`; Anzeige über `fmt_datetime`/`fmt_time` in `ftpcraft-i18n`). Nicht `chrono`, das ist nicht mehr gepflegt.
- Passwörter und Secrets nie loggen oder an Agenten ausgeben, immer schwärzen.

## Lizenzen und Clean Room
- Projektlizenz: MIT OR Apache-2.0. Neue Abhängigkeiten nur mit freizügiger Lizenz (MIT, Apache-2.0, BSD, ISC, Zlib, Unicode, MPL-2.0 unverändert). GPL/LGPL/AGPL sind ausgeschlossen.
- **Keinen GPL-Quellcode lesen**, insbesondere nicht FileZilla. Wir lernen nur aus beobachtetem Verhalten und öffentlichen Spezifikationen (RFC 959, 2228, 3659, 4217; SFTP-Draft).
- Icons und Grafiken entstehen selbst im Code. Fremde Assets brauchen einen Herkunftsnachweis in `ATTRIBUTION.md`.

## Prüfungen vor dem Melden
```bash
cargo build --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings   # Windows-Code (cfg) mitprüfen
cargo test --workspace
script/screenshots.sh   # bei UI-Änderungen; Bilder in docs/screenshots/ ansehen
script/i18n-keys.py --missing   # muss leer sein
script/licenses.py              # muss "all licences allowed" melden
cargo audit                     # muss ohne Fehler durchlaufen; Ausnahmen nur mit Begründung in .cargo/audit.toml
```
