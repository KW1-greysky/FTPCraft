# FTPCraft

[English](README.md) | **Deutsch**

Ein nativer, quelloffener FTP-, FTPS- und SFTP-Client in reinem Rust, für Linux, macOS und Windows.
Die Bedienung ist vertraut (zwei Fenster, Warteschlange), die Oberfläche schlicht und modern, mit Dark- und Lightmode.
Alles, was die Oberfläche kann, geht auch per Kommandozeile und MCP, also für Skripte und KI-Agenten.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/main-dark.png">
  <img alt="FTPCraft: lokales Fenster und Server-Fenster nebeneinander, links die Server-Liste, unten die Warteschlange mit laufenden Übertragungen" src="docs/images/main-light.png">
</picture>

## Download

Die aktuelle Version gibt es auf der [Release-Seite](https://github.com/KW1-greysky/FTPCraft/releases/latest).

- **Windows:** `ftpcraft-windows-x86_64.zip` herunterladen, entpacken, `ftpcraft.exe` starten.
  Windows zeigt beim ersten Start eventuell „Der Computer wurde durch Windows geschützt“, weil das Programm (noch)
  nicht signiert ist. Klicke auf „Weitere Informationen“ → „Trotzdem ausführen“.
- **macOS** (ab 11, Intel und Apple Silicon): `ftpcraft-<version>-macos-universal.dmg` herunterladen, öffnen und
  FTPCraft in den Ordner „Programme“ ziehen. Die App ist (noch) nicht von Apple notarisiert, deshalb blockiert macOS
  den ersten Start: Systemeinstellungen → Datenschutz & Sicherheit öffnen und auf „Dennoch öffnen“ klicken.
- **Linux:** `ftpcraft-<version>-linux-x86_64.tar.gz` herunterladen, entpacken und im entpackten Ordner
  `./install.sh` ausführen (installiert nach `~/.local/bin`, ohne root).

Die Oberfläche gibt es auf Deutsch und Englisch (Einstellungen → Sprache).

## Updates und Datenschutz

FTPCraft hat kein Konto und keine Telemetrie. Beim ersten Start fragt die App, ob sie einmal am Tag nach einer neuen
Version suchen darf; ohne dein Ja sucht sie nur, wenn du es anstößt. Bei der Suche lädt sie die signierten
Release-Angaben von GitHub. GitHub sieht dabei deine IP-Adresse; FTPCraft sendet keine Kennung und nicht einmal die
eigene Versionsnummer. Du kannst deine Antwort in den Einstellungen ändern.

Auf dem Mac kann FTPCraft aus dem Programme-Ordner die neue Version selbst installieren, nachdem du auf
„Installieren und neu starten“ geklickt hast. Der Download wird gegen die Signatur des Projekts geprüft, und startet
die neue Version nicht, kommt die vorige zurück. Unter Windows und Linux bekommst du einen Link zum Download.

## Funktionen

- **SFTP** (Passwort, Schlüsseldatei (OpenSSH oder PuTTY-`.ppk`, mit oder ohne Passphrase), SSH-Agent), **FTP** und **FTPS** (explizit und implizit).
- **Sicher per Default:**
  - Host-Keys und selbst signierte Zertifikate werden beim ersten Mal per Fingerprint bestätigt und danach festgehalten. Ein geänderter Schlüssel wird immer abgelehnt.
  - Passwörter liegen im Schlüsselbund des Systems oder, wenn du willst, im FTPCraft-Tresor, verschlüsselt mit einem Master-Passwort (Argon2id, XChaCha20-Poly1305). Nie im Klartext.
- **Übertragungen:** Dateien und ganze Ordner, mehrere gleichzeitig. Mit Fortschritt, Pausieren und Fortsetzen ab der Abbruchstelle. Konfliktdialog, Drag & Drop, auch auf einen Ordner und aus dem Datei-Explorer. Wartende Übertragungen bekommen per Rechtsklick hohe, normale oder niedrige Priorität.
- **Löschen läuft in der Warteschlange** über eine eigene Verbindung: Du siehst, wie weit es ist, kannst es abbrechen und im Server-Fenster weiterarbeiten.
- **Umstieg von FileZilla:** Server samt Ordnern, Anmeldeart und gespeicherten Passwörtern (diese landen im Schlüsselbund oder Tresor) aus dem FileZilla-Servermanager importieren.
- **Verbindet selbst neu:** Trennt der Server die Verbindung (Zeitüberschreitung, Neustart, Netzwerk), verbindet FTPCraft von allein neu, öffnet denselben Ordner und setzt unterbrochene Übertragungen fort. In den Einstellungen abschaltbar.
- **Tabs:** mehrere Verbindungen gleichzeitig, jede mit eigenem lokalen und Server-Fenster. Die Warteschlange ist gemeinsam; Übertragungen laufen weiter, wenn ihr Tab geschlossen wird.
- **Neue Datei** (Umschalt+F4), lokal oder auf dem Server, auf Wunsch gleich geöffnet. Lokale Dateien öffnen im Standardprogramm oder lassen sich im Dateimanager zeigen (Rechtsklick).
- **Server-Dateien bearbeiten** (F4): Die Datei öffnet sich im Standardprogramm oder einem Editor deiner Wahl. Nach dem Speichern lädt FTPCraft sie automatisch hoch, überschreibt aber nie eine Änderung, die jemand anderes inzwischen auf dem Server gemacht hat.
- **Schnellvorschau** (Leertaste): in eine Textdatei oder ein Bild schauen, lokal oder auf dem Server, ohne Editor. Pfeiltasten zeigen die nächste Datei. Von Textdateien werden nur die ersten 512 KB geladen.
- **Ordner vergleichen** (Strg+Umschalt+C): markiert in beiden Fenstern, was nur auf einer Seite liegt, neuer, älter oder anders groß ist; auf Wunsch nur die Unterschiede.
- **Ordnerpaare** mit **Veröffentlichen**-Knopf (Strg+Umschalt+P): pro Server lokalen Ordner und Server-Ordner speichern; ein Klick vergleicht und zeigt, was hochgeladen würde, hochgeladen wird erst nach deiner Bestätigung. Ein Paar kann auch der Start-Ordner einer Verbindung sein.
- **Synchron navigieren** (Strg+Y): verknüpft die beiden offenen Ordner; ein Ordnerwechsel auf einer Seite wechselt auf der anderen in denselben Ordner. Fehlt dort das Gegenstück, schaltet es sich mit einer Meldung aus.
- **Synchronisieren** (Übertragung → Synchronisieren …): lokal → Server oder Server → lokal, mit Unterordnern und einer Vorschau zum Abhaken. Löschen nur auf Wunsch und mit zweiter Bestätigung.
- **Rechte** setzen, auch rekursiv (alle, nur Dateien, nur Ordner), per Kästchen oder Zahlenwert.
- **Server-Manager** mit Gruppen, Schnellverbindung und Command-Palette (Strg+K).
- **Die Verbindung wird überwacht:** Trennt ein Server eine untätige Verbindung, zeigt FTPCraft das an, statt weiter „verbunden“ anzuzeigen.
- **Für Agenten und Skripte:**
  - `ftpcraft-cli mcp` ist ein MCP-Server mit festen Grenzen (siehe [docs/MCP.md](docs/MCP.md)).
  - `ftpcraft --control PORT` erlaubt die Fernsteuerung der laufenden App über einen lokalen Port mit Token-Schutz.

## Tastatur

| Taste | Wirkung |
|---|---|
| ↑ ↓, Pos1, Ende, Bild ↑/↓ | Auswahl bewegen (mit Umschalt: erweitern) |
| Enter | Ordner öffnen bzw. Auswahl übertragen |
| Rücktaste, Alt+↑ | eine Ebene höher |
| Alt+← / Alt+→ | zurück / vor (auch mit den Zusatztasten der Maus; auf dem Mac mit zwei Fingern nach rechts / links wischen) |
| Entf | Löschen (mit Rückfrage; Enter bestätigt) |
| F2 / F5 / F7 | Umbenennen / Aktualisieren / Neuer Ordner |
| Leertaste | Schnellvorschau (Leertaste oder Esc schließt sie) |
| F4 | Server-Datei öffnen / bearbeiten |
| Umschalt+F4 | Neue Datei |
| Strg+Umschalt+P | Veröffentlichen (Ordnerpaar) |
| Tab | zwischen lokal und Server wechseln |
| Esc | Auswahl aufheben bzw. Dialog schließen |
| Strg+A / Strg+C | alles auswählen / Pfad kopieren |
| Buchstaben tippen | zur passenden Datei springen |
| Strg+K | Command-Palette |
| Strg+N / Strg+Umschalt+N | neuer Server / neuer Ordner |
| Strg+R / Strg+D | neu verbinden / trennen |
| Strg+Umschalt+C | Ordner vergleichen (an/aus) |
| Strg+Y | synchron navigieren (an/aus) |
| Strg+T / Strg+W | neuer Tab / Tab schließen |
| Strg+Tab / Strg+Umschalt+Tab | nächster / vorheriger Tab |
| Strg+Umschalt+Bild↑/↓ | Tab nach links / rechts verschieben (oder mit der Maus ziehen) |
| Strg+B / Strg+J / Strg+H | Server-Liste / Warteschlange / versteckte Dateien (an/aus) |
| Strg+, | Einstellungen |

Am Mac gilt Cmd statt Strg, außer bei den Kürzeln mit Tab und Bild↑/↓. Cmd+Rücktaste löscht, versteckte Dateien
liegen auf Cmd+Umschalt+H.

Ein Rechtsklick auf eine Datei oder auf die leere Fläche eines Fensters öffnet ein Kontextmenü.

## Aus dem Quellcode bauen

```bash
cargo run --release -p ftpcraft             # App
cargo run --release -p ftpcraft -- --demo   # mit Demo-Servern, ohne echte Verbindungen
cargo run --release -p ftpcraft-cli -- --help
```

Unter Linux werden die Entwicklerpakete für X11/Wayland gebraucht, z. B. unter Debian/Ubuntu:

```bash
sudo apt install build-essential pkg-config libxkbcommon-dev libwayland-dev libgl1-mesa-dev \
  libx11-dev libxcursor-dev libxi-dev libxrandr-dev libdbus-1-dev
```

Unter macOS genügen die Xcode Command Line Tools (`xcode-select --install`).

Ein Linux-Paket baut `script/package-linux.sh` nach `dist/`, ein Universal-DMG für macOS `script/package-macos.sh`
(`--native`: nur für den Prozessor dieses Macs, schneller).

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

- Agenten (MCP): [docs/MCP.md](docs/MCP.md)
- Änderungen: [CHANGELOG.md](CHANGELOG.md)

Lizenz: [MIT](LICENSE-MIT) oder [Apache-2.0](LICENSE-APACHE), nach Wahl.
