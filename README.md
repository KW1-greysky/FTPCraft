# FTPCraft

Ein nativer, quelloffener FTP-, FTPS- und SFTP-Client in reinem Rust, für Linux, Windows und macOS.
Die Bedienung ist vertraut (zwei Fenster, Warteschlange), die Oberfläche schlicht und modern, mit Dark- und Lightmode.
Alles, was die Oberfläche kann, geht auch per CLI und MCP, also für Skripte und KI-Agenten.

## Funktionen

- **SFTP** (Passwort, Schlüsseldatei mit oder ohne Passphrase, SSH-Agent), **FTP** und **FTPS** (explizit und implizit).
- **Sicher per Default:**
  - Host-Keys und selbst signierte Zertifikate werden beim ersten Mal per Fingerprint bestätigt und danach festgehalten. Ein geänderter Schlüssel wird immer abgelehnt.
  - Passwörter liegen im Schlüsselbund des Systems, nie in Dateien.
- **Übertragungen:** Dateien und ganze Ordner, mehrere gleichzeitig. Mit Fortschritt, Pausieren und Fortsetzen ab der Abbruchstelle. Konfliktdialog, Drag & Drop, auch aus dem Datei-Explorer.
- **Server-Manager** mit Gruppen, Schnellverbindung, Command-Palette (Strg/⌘+K), Deutsch und Englisch.
- **Für Agenten:**
  - `ftpcraft-cli mcp` ist ein MCP-Server mit festen Grenzen (siehe [docs/MCP.md](docs/MCP.md)).
  - `ftpcraft --control PORT` erlaubt die Fernsteuerung der laufenden App über einen lokalen Port mit Token-Schutz.

## Starten

```bash
cargo run --release -p ftpcraft             # App
cargo run --release -p ftpcraft -- --demo   # mit Demo-Servern, ohne echte Verbindungen
cargo run --release -p ftpcraft-cli -- --help
```

Unter Linux werden die Entwicklerpakete für X11/Wayland gebraucht (siehe `docs/UEBERGABE.md`). Ein Linux-Paket baut
`script/package-linux.sh` nach `dist/`.

## Fernsteuerung der laufenden App

```bash
ftpcraft --control 7979                     # schreibt einen Token in den Config-Ordner (nur für dich lesbar)
ftpcraft-cli control 7979 ui.state
ftpcraft-cli control 7979 engine.execute '{"command":"pane.refresh","params":{"side":"remote"}}'
ftpcraft-cli control 7979 ui.screenshot '{"path":"/tmp/ftpcraft.png"}'
```

Methoden: `commands`, `engine.execute`, `ui.run`, `ui.state`, `ui.screenshot`. Die erste Zeile jeder Verbindung muss
`{"id":0,"method":"auth","params":{"token":"…"}}` sein. Der Port lauscht nur auf 127.0.0.1.

## Dokumentation

- Konzept: [docs/KONZEPT.md](docs/KONZEPT.md)
- Projektstand und Aufbau: [docs/UEBERGABE.md](docs/UEBERGABE.md)
- Verlauf: [docs/VERLAUF.md](docs/VERLAUF.md)
- Agenten (MCP): [docs/MCP.md](docs/MCP.md)
- Änderungen: [CHANGELOG.md](CHANGELOG.md)

Lizenz: [MIT](LICENSE-MIT) oder [Apache-2.0](LICENSE-APACHE), nach Wahl.
