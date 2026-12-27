# Changelog

## Unveröffentlicht

- Behoben (Mac): Das Icon im Dock wurde beim Start größer.

## 0.11.0 (2026-12-27)

- **Mac: Die Menüs stehen oben in der Menüleiste**, mit App-Menü und „Fenster“. Logo und Name im Fenster entfallen dort. Windows und Linux bleiben, wie sie waren.
- **„Nach Updates suchen …“** steht jetzt im Hilfe-Menü (auf dem Mac auch im App-Menü), nicht mehr nur in den Einstellungen. Ist die Frage zur Update-Suche noch offen, wird erst auf „Jetzt suchen“ bei GitHub nachgesehen.
- **Beenden während einer Löschung** fragt jetzt nach.
- Dialoge haben fettere Überschriften ohne Symbol.

## 0.10.1 (2026-12-26)

- Behoben (Issue #13): Das Feld zum Eintippen eines Pfads ließ sich nicht verlassen. Enter öffnet jetzt den Pfad; ein Klick daneben oder Escape schließt das Feld.

## 0.10.0 (2026-12-25)

- **Updates:** FTPCraft sagt, wenn es eine neue Version gibt, und zeigt, was sie bringt. Beim ersten Start fragt die App, ob sie einmal am Tag bei GitHub nachsehen darf; in den Einstellungen gibt es dazu den Schalter und „Jetzt suchen“. Befehle `update.check`, `update.status`, `update.skip`.
- **Auf dem Mac installiert die App das Update selbst** („Installieren und neu starten“), wenn sie im Programme-Ordner oder einem anderen beschreibbaren Ordner liegt. Die Release-Angaben sind signiert; startet die neue Version nicht, kommt die vorige zurück. Diese Version muss noch einmal von Hand installiert werden.
- Behoben: Eine nicht lesbare `sites.json` oder `settings.json` wurde überschrieben. Sie wird jetzt als `.unreadable` beiseitegelegt.
- Behoben: Fehler beim Lesen aus dem Schlüsselbund werden gemeldet statt wie „kein Passwort gespeichert“ behandelt.
- Behoben: Eine beschädigte `known_hosts` wird nicht mehr überschrieben; die lesbaren Schlüssel gelten weiter.

## 0.9.0 (2026-12-25)

- **Zurück und Vor mit den Zusatztasten der Maus** (Issue #7): wirkt in dem Fenster, über dem der Mauszeiger steht. Auf dem Mac auch durch Wischen mit zwei Fingern auf dem Touchpad: nach rechts zurück, nach links vor. Gibt es kein Zurück mehr, geht es eine Ebene höher, bis zum obersten Ordner; ebenso mit Alt+←.
- **Priorität in der Warteschlange** (Issue #6): Rechtsklick auf eine Übertragung → Hoch, Normal oder Niedrig. Wartende Übertragungen starten in dieser Reihenfolge, und so zeigt sie auch die Liste. Laufende werden nicht unterbrochen. Befehl `queue.setPriority {id, priority}`.
- **Löschen läuft in der Warteschlange** (Issue #8), auf dem Server über eine eigene Verbindung: Das Server-Fenster bleibt dabei benutzbar, und große Ordner scheitern nicht mehr am Zeitlimit von 60 Sekunden. Die Zeile zeigt, wie viel schon gelöscht ist.
  - Löschen beginnt sofort, auch bei angehaltener Warteschlange. Es lässt sich abbrechen, aber nicht pausieren oder wiederholen; nach einem Verbindungsabbruch startet es nie von selbst neu.
  - Übertragungen warten, solange ihr Ziel oder ihre Quelle gelöscht wird. Was eine offene Übertragung noch braucht, lässt sich nicht löschen.
  - Dateien, die auf dem Server erst während des Löschens dazukommen, bleiben erhalten. Bei Verknüpfungen wird nur die Verknüpfung gelöscht.
  - Synchronisieren löscht jetzt vor dem Kopieren (wichtig bei `Readme` → `README`).
  - `file.delete` liefert die `id` des Auftrags; Kommandozeile und MCP melden Erfolg erst, wenn wirklich alles gelöscht ist.
- Behoben: Eine Übertragung konnte doppelt laufen, wenn man sie sehr schnell pausierte und fortsetzte.

## 0.8.1 (2026-12-25)

- **Protokoll zeigt immer die neueste Zeile** (Issue #9): Es öffnete sich oft bei der ältesten, weil es sich die Scroll-Position mit der Warteschlange teilte. Wer hochscrollt, bleibt weiterhin an der gelesenen Stelle.
- **Ziehen auf einen Ordner überträgt in diesen Ordner** (Issue #10), in beide Richtungen; bisher landete alles im gerade geöffneten Ordner. Der Zielordner wird umrandet und am Mauszeiger genannt. Ein Ziehen auf „..“ überträgt in den übergeordneten Ordner.
  - Gibt es den Namen im Zielordner schon, fragt FTPCraft wie gewohnt nach; dazu wird der Ordner vorher gelesen.
  - `transfer.upload`, `transfer.download` und `transfer.resolve` nehmen dafür `to` (Zielordner). Ist ein Server-Ordner nicht geöffnet, kommt das Ergebnis als Ereignis `transferPrepared`.

## 0.8.0 (2026-12-23)

- **FTPCraft für macOS** (ab macOS 11): ein DMG für Intel und Apple Silicon, App und Kommandozeile (`FTPCraft.app/Contents/MacOS/ftpcraft-cli`). Passwörter liegen im macOS-Schlüsselbund oder im FTPCraft-Tresor.
  - Tastenkürzel mit Cmd statt Strg. Cmd+Rücktaste löscht (mit Rückfrage); versteckte Dateien liegen auf Cmd+Umschalt+H, weil macOS mit Cmd+H die App ausblendet.
  - Menüs und Command-Palette schreiben die Tasten aus („Cmd+K“); die Zeichen ⌘⌃⇧⌥ fehlen in der mitgelieferten Schrift und erschienen als leere Kästchen.
  - Noch nicht von Apple notarisiert: Der erste Start muss unter Systemeinstellungen → Datenschutz & Sicherheit erlaubt werden. Auf Apple Silicon noch nicht auf einem echten Gerät getestet.
- `script/package-macos.sh` baut das DMG; CI und Release-Workflow bauen macOS mit.

## 0.7.0 (2026-12-15)

- **Ordnerpaare und „Veröffentlichen“:** Pro Server lokaler Ordner ↔ Server-Ordner speichern (Menü Server → „Aktuelle Ordner als Ordnerpaar speichern …“), mit eigenen Ausnahmen und Vergleichsart. Der Knopf **Veröffentlichen** im Server-Fenster (Strg+Umschalt+P) vergleicht lokal → Server und zeigt immer erst die Vorschau zum Abhaken; hochgeladen wird erst nach der Bestätigung.
  - Mehrere Paare pro Server (bis 50): der Knopf wird zur Auswahl; „Ordner öffnen“ springt in beide Ordner (Lesezeichen).
  - Ein Paar kann „beim Verbinden öffnen“: Nach dem Verbinden stehen beide Fenster in seinen Ordnern. Ohne solches Paar öffnet sich jetzt auch der lokale Start-Ordner aus den Server-Einstellungen (bisher nur der Server-Ordner).
  - Löschen auf dem Server nur, wenn beim Paar eingeschaltet, und dann mit zweiter Bestätigung. Fehlt der lokale Ordner, wird nichts verglichen (sonst sähe es aus wie „alles auf dem Server löschen“).
  - „Zuletzt veröffentlicht“ mit Zeitpunkt und Anzahl; Verwaltung unter Server → „Ordnerpaare …“ oder per Rechtsklick auf einen Server.
  - Befehle `pair.list`, `pair.save`, `pair.saveCurrent`, `pair.delete`, `pair.open`, `pair.publish`. Server bearbeiten (`site.save`) ändert die Paare nie.
- **Synchron navigieren** (Strg+Y, Menü Ansicht, Rechtsklick auf die leere Fläche): verknüpft die beiden gerade offenen Ordner. Danach wechselt ein Ordnerwechsel auf einer Seite (Unterordner, nach oben, Zurück/Vor, Pfad) auf der anderen Seite in denselben relativen Ordner. Beide Fenster zeigen dabei das Abzeichen „Synchron“.
  - Es schaltet sich mit einer Meldung aus, wenn ein Ordner die verknüpften Ordner verlässt oder das Gegenstück auf der anderen Seite fehlt. Es legt nie selbst Ordner an.
  - „Ordner öffnen“ eines Ordnerpaars verknüpft bei eingeschaltetem Synchron-Navigieren gleich die Ordner des Paars. Trennen schaltet es aus.
  - Befehl `browse.sync {on?}`; der Zustand steht in `state` unter `syncBrowse`.
- **Tabs per Ziehen umsortieren**, wie im Browser: Der gehaltene Tab folgt der Maus, die anderen rutschen flüssig zur Seite, beim Loslassen gilt die neue Reihenfolge. Esc während des Ziehens bricht ab. Bei vielen Tabs scrollt die Leiste am Rand mit. Ein Tab wird jetzt schon beim Drücken der Maustaste aktiv, nicht erst beim Loslassen.
  - Ohne Maus: Strg+Umschalt+Bild↑/Bild↓ verschiebt den aktiven Tab, außerdem „Nach links/rechts verschieben“ im Rechtsklick-Menü eines Tabs.
  - Befehle `tab.move {tab?, to?, by?}`, `tab.moveLeft`, `tab.moveRight`; Strg+Tab folgt der neuen Reihenfolge.
- Server-Liste: Ein Rechtsklick auf die freie Fläche (oder eine Gruppenüberschrift) öffnet jetzt ein Menü mit „Neuer Server …“ und „Aus FileZilla importieren …“; bisher passierte dort nichts (Issue #5). Die Server-Einträge behalten ihr eigenes Menü.
- Barrierefreiheit: Die Namensfelder in „Umbenennen“, „Neuer Ordner“ und „Neue Datei“ sowie die Kästchen der Sync-Vorschau haben jetzt Namen für Screenreader.

## 0.6.0 (2026-12-14)

- **Sicherheit:** SSH-Bibliothek russh auf 0.66.1 aktualisiert. Sie behebt u. a. GHSA-x27v-4rm5-89m6 (Zertifikate vom falschen Typ wurden akzeptiert, auch als Server-Schlüssel). FTPCraft vergleicht Server-Schlüssel ohnehin per Fingerprint, das Update schließt die Lücke trotzdem an der Wurzel. Dazu alle kompatiblen Updates der übrigen Abhängigkeiten (u. a. tokio, accesskit). Die Liste der ausgenommenen Warnungen von `cargo audit` ist kürzer geworden (chrono ist ganz aus den Abhängigkeiten verschwunden).
- **Neue Datei** (Umschalt+F4, Menü Datei, Rechtsklick): legt eine leere Datei an, lokal oder auf dem Server, z. B. eine `.htaccess` oder `robots.txt`. Auf Wunsch öffnet sie sich danach gleich: auf dem Server im Editor (wie F4), lokal im Standardprogramm. Eine vorhandene Datei wird nie überschrieben (SFTP legt exklusiv an, FTP prüft vorher die Ordnerliste).
- **Lokale Dateien öffnen** mit dem Standardprogramm und **im Dateimanager zeigen** (Rechtsklick im lokalen Fenster, Menü Datei; auf der leeren Fläche zeigt es den Ordner). Windows: Explorer mit markierter Datei; Linux: Dateimanager über die freedesktop-Schnittstelle, sonst der Ordner; unter WSL der Windows-Explorer.
- Befehle `file.create {side?, name, open?}`, `file.open {name?}`, `file.reveal {name?, folder?}`.
- **PuTTY-Schlüssel (`.ppk`)** für SFTP: Schlüsseldateien aus PuTTYgen (Format 2 und 3, mit oder ohne Passphrase) funktionieren direkt, ohne Umwandeln. Das gilt auch für Server, die aus FileZilla importiert wurden.
  - Klarere Rückfragen: Ist der Schlüssel geschützt, fragt FTPCraft nach der Passphrase (ohne gleich „falsch?“ zu melden); eine falsche Passphrase wird als solche benannt. Fehlt die Datei oder ist sie kein Schlüssel, gibt es eine Fehlermeldung statt einer Passphrase-Abfrage.
  - Schlüsseldateien gelten als fremde Eingabe: höchstens 64 KB, und die Argon2-Parameter einer `.ppk` (Speicher, Durchläufe, Threads) sind begrenzt, damit eine präparierte Datei den Rechner nicht lahmlegt.

## 0.5.0 (2026-12-13)

- **Schnellvorschau** (Leertaste, auch im Kontextmenü und im Menü Datei): zeigt eine Textdatei oder ein Bild direkt in FTPCraft, lokal und auf dem Server. Pfeiltasten wandern zur nächsten Datei, Leertaste oder Esc schließt.
  - Text mit Zeilennummern, UTF-8 oder Latin-1; von großen Dateien werden nur die ersten 512 KB geladen (der Rest wird gar nicht erst übertragen). Binärdateien werden erkannt und nicht angezeigt.
  - Bilder: PNG, JPEG, GIF, WebP, BMP, ICO bis 20 MB; große Bilder werden verkleinert, die echte Größe steht im Kopf. Kaputte Bilder zeigen eine Meldung.
  - Server-Dateien kommen über die bestehende Verbindung im Hintergrund, die Oberfläche wartet nie. Nach einem abgebrochenen FTP-Lesen wird die Verbindung geprüft (bei Bedarf greift das automatische Neuverbinden).
  - Befehle `file.preview {side?, name?}`, `preview.show`, `preview.close`.

## 0.4.0 (2026-12-13)

- **Server aus FileZilla importieren** (Menü Server → „Aus FileZilla importieren …“): FTPCraft findet `sitemanager.xml` von selbst (Linux, Windows, unter WSL auch die Windows-Seite) oder nimmt einen Pfad, auch eine exportierte Datei.
  - Vorschau mit Kästchen; FileZilla-Ordner werden zu Gruppen, Server-Ordner und Anmeldeart werden übernommen. Was es schon gibt, ist nicht angehakt; nicht unterstützte Protokolle (z. B. S3) werden nur angezeigt.
  - Gespeicherte Passwörter wahlweise in Schlüsselbund oder Tresor, nie in eine Datei, nie in Ausgaben oder Protokoll. Mit FileZillas Master-Passwort verschlüsselte Passwörter lassen sich nicht lesen; FTPCraft fragt beim Verbinden.
  - FileZillas „FTP, TLS wenn verfügbar“ wird als FTPS übernommen (mit Hinweis).
  - Die Datei wird wie fremde Eingabe behandelt: Größe, Verschachtelung, Textlänge und Anzahl begrenzt, externe Verweise (XXE) werden nie aufgelöst.
  - Befehle `site.importFind`, `site.importPreview {path}`, `site.import {path, items?, passwords?}`.
- **Automatisch neu verbinden:** Trennt der Server eine Verbindung (Zeitüberschreitung, Neustart, Netzwerk), verbindet FTPCraft von selbst neu: nach 2, 5, 15, 30 und 60 Sekunden, danach Hinweis mit Strg+R. Der Tab öffnet wieder denselben Server-Ordner.
  - Unterbrochene Übertragungen laufen danach an der Abbruchstelle weiter, auch solche, die wegen der getrennten Verbindung fehlgeschlagen waren.
  - Während des Wartens zeigen Tab, Statusleiste und Server-Fenster den Countdown, mit „Jetzt verbinden“ und „Nicht mehr versuchen“. Trennen beendet die Versuche.
  - Falsches Passwort oder geänderter Host-Key beenden die Versuche sofort und fragen wie gewohnt nach.
  - Strg+R nach einem Abbruch verbindet mit genau diesem Server und Ordner (vorher: mit dem in der Liste gewählten Server).
  - Einstellung „Verbindung abgebrochen: automatisch neu verbinden“ (Standard an; `settings.set {autoReconnect}`). MCP-`status` meldet `reconnecting`.
- **README zweisprachig:** `README.md` auf Englisch, `README.de.md` auf Deutsch, mit Sprachumschalter; beide auch im Download-Paket. Neu: Download-Abschnitt, vollständige Tastenkürzel, Passwort-Tresor korrekt beschrieben, Screenshots je Sprache.
- **Tastenkürzel (#4):** Strg+Umschalt+N öffnete „Neuer Server“ statt „Neuer Ordner“. egui erkennt Strg+N auch, wenn Umschalt gedrückt ist; Kürzel mit Umschalt werden jetzt immer zuerst geprüft.
- **Windows-Icon:** `ftpcraft.exe` trägt jetzt das App-Icon; Explorer, Taskleiste und Verknüpfungen zeigen es statt des Standard-Programmsymbols. `ftpcraft --write-icon datei.ico` schreibt das Icon als `.ico` (7 Größen von 16 bis 256 Pixel).
- **Intern:** Engine aufgeräumt, ohne Änderung im Verhalten: Befehle nach Bereichen in eigenen Dateien (`cmd/site.rs`, `tabs.rs`, `pane.rs`, `files.rs`, `queue.rs`, `settings.rs`), Tabs, Hintergrundnachrichten, Übertragungsstart und Passwörter aus `lib.rs` ausgelagert, Tests nach Themen aufgeteilt. Die Oberfläche setzt den Fenster-Fokus jetzt über den Befehl `pane.focus`.

## 0.3.1 (2026-12-11)

- **Verbindungsanzeige (#1):** Trennt der Server eine untätige Verbindung (Zeitüberschreitung), zeigt FTPCraft das jetzt an, statt grün zu bleiben. Dafür wird eine untätige Verbindung alle 30 Sekunden geprüft (FTP `NOOP`, bei SFTP eine kleine Abfrage); das hält sie zugleich offen. Bei SFTP wurde das eingestellte SSH-Keep-alive bisher zwischen den Aktionen gar nicht gesendet.
  - Auch die Übertragungsverbindungen werden vor dem nächsten Auftrag geprüft und bei Bedarf neu aufgebaut, statt die Übertragung erst fehlschlagen zu lassen.
- **Kontextmenü auf leerer Fläche (#2):** Rechtsklick unter die Dateien: Neuer Ordner, Aktualisieren, Alle auswählen, Ordnerpfad kopieren, versteckte Dateien, Ordner vergleichen, Synchronisieren. Ein Linksklick auf die leere Fläche hebt die Auswahl auf.
- **„Öffnen“ im Kontextmenü (#3):** Bei Server-Dateien heißt der Eintrag jetzt „Öffnen / Bearbeiten“ (F4).
- **Sicherheit:** `serde_json` auf 1.0.157 aktualisiert (RUSTSEC-2026-0650: Stapelüberlauf durch präparierte JSON-Eingabe; außerdem -0649, -0659). Betrifft die Stellen, an denen FTPCraft JSON von außen liest: MCP und den Control-Port.
- **Sicherheit:** `p521` auf 0.14.1 aktualisiert (RUSTSEC-2026-0662: mögliches Durchsickern privater Schlüssel beim Signieren mit ECDSA P-521; betrifft SFTP mit solchen Schlüsseln). Zurückgezogene Versionen von `ecdsa` und `serde` ersetzt.

## 0.3.0 (2026-12-06)

- **Ordner vergleichen** (Menü Ansicht oder Strg+Umschalt+C): Beide Fenster zeigen an jedem Eintrag, wie er zur anderen Seite steht: nur lokal / nur auf Server, neuer, älter, andere Größe, Ordner/Datei. Gleiche Einträge werden abgeblendet. Farbe und Text, nie nur Farbe.
  - „Nur Unterschiede zeigen“ blendet Gleiches aus.
  - Zeiten gelten als gleich, wenn sie höchstens 2 Sekunden auseinanderliegen.
  - FTP-Server ohne MLSD liefern Zeiten ohne Zeitzone; dann wird nur die Größe verglichen, und die Fußzeile sagt das.
  - Befehle `compare.toggle`, `compare.onlyDifferences`, `compare.list`.
- **Ordner synchronisieren** (Menü Übertragung → „Synchronisieren …“): Einweg, lokal → Server oder Server → lokal; die Quelle gewinnt.
  - Rekursiver Vergleich als Job in der Warteschlange (Zähler, Abbrechen), danach eine **Vorschau** mit Kästchen je Aktion. Erst „Ausführen“ ändert etwas, über die normale Warteschlange.
  - Vergleich nach Größe und Zeit (2 s Toleranz) oder nur Größe; FTP ohne MLSD vergleicht automatisch nur die Größe.
  - Ist das Ziel neuer, steht der Eintrag in der Vorschau mit Warnsymbol und ist nicht angehakt.
  - Löschen (was in der Quelle fehlt) nur, wenn ausgewählt, rot in der Vorschau und mit zweiter Bestätigung. Hat der Vergleich an einer Grenze aufgehört (64 Ebenen, 100 000 Einträge), wird nichts gelöscht.
  - Ausnahmen (Standard `.git`, `node_modules`, `.DS_Store`, `Thumbs.db`) in den Einstellungen; `*` und `?` als Platzhalter.
  - Befehle `sync.plan`, `sync.show`, `sync.run`.
  - **MCP:** neues Werkzeug `sync_preview` (ändert nichts, plant nie Löschen). `sync_run` nur, wenn in den Einstellungen erlaubt (Standard aus), nie Löschen, Ersetzen bestehender Dateien nur mit `--allow-destructive`.
- **Lesbarkeit:** Problem-Texte im Bereich „Bearbeitet“ stehen jetzt in normaler Textfarbe (das rote Symbol bleibt); Statusfarben erreichen als Text nicht überall 4,5:1.

### Bekannte Einschränkungen

- Wie bisher: kein macOS; FTPS, SSH-Agent und rekursive Rechte per FTP sind nicht gegen echte Server getestet.
- Synchronisieren: nur Einweg; sehr große Ordnerbäume (über 100 000 Einträge oder 64 Ebenen) werden nur teilweise verglichen, dann wird nichts gelöscht.

## 0.2.0 (2026-12-06)

- **Server-Dateien bearbeiten:** Rechtsklick → „Bearbeiten“ oder F4 auf einer Datei im Server-Fenster.
  - Die Datei wird in einen privaten temporären Ordner geladen und im Standardprogramm geöffnet. In den Einstellungen lässt sich ein fester Editor eintragen, z. B. `code`.
  - Nach dem Speichern wird sie automatisch hochgeladen, sobald sie etwa eine Sekunde unverändert ist. Speichern ohne Änderung lädt nichts hoch.
  - Vor jedem Upload prüft FTPCraft, ob die Datei auf dem Server inzwischen geändert oder gelöscht wurde. Dann wird nichts überschrieben, sondern gefragt: Überschreiben, Server-Version laden (deine Version bleibt als Kopie erhalten) oder später entscheiden.
  - Neuer Bereich „Bearbeitet“ unten: Status jeder Datei, erneut öffnen, jetzt hochladen, beenden.
  - Beenden einer Bearbeitung oder der App mit nicht hochgeladenen Änderungen fragt vorher nach.
  - Grenze: 50 MB pro Datei, einstellbar.
  - Befehle `file.edit`, `edit.list`, `edit.open`, `edit.upload`, `edit.resolve`, `edit.stop` (CLI, Control-Port). Bewusst kein MCP-Werkzeug.
  - Unter WSL öffnet FTPCraft die Datei über Windows, wenn Linux kein Programm dafür hat (auch mit `appendWindowsPath = false`). Ein eingetragener Windows-Editor (`…\notepad++.exe`) funktioniert dort ebenfalls.

### Bekannte Einschränkungen

- Wie in 0.1.0: kein macOS; FTPS, SSH-Agent und rekursive Rechte per FTP sind nicht gegen echte Server getestet.
- Bearbeiten: getestet unter WSL mit Windows-Standardprogramm. Die native Windows-Version und der Konfliktfall gegen einen echten Server sind nur automatisch getestet.

## 0.1.0 (2026-12-06)

Erste veröffentlichte Version. Unterstützt werden Linux und Windows.

- **Oberfläche:**
  - zwei Dateifenster mit Breadcrumbs, Filter, Sortierung, „..“-Zeile und Drag & Drop
  - Serverliste mit Gruppen und Schnellverbindung
  - Warteschlange mit Fehlgeschlagen, Erledigt und Protokoll
  - Command-Palette und eigene Titelleiste
  - Dark, Light und System; Deutsch und Englisch
- **Tabs:** mehrere Verbindungen gleichzeitig (höchstens 16)
  - Jeder Tab hat sein eigenes lokales und Server-Fenster samt Verlauf.
  - Gemeinsame Warteschlange; Übertragungen laufen weiter, wenn ihr Tab geschlossen wird.
  - Strg+T, Strg+W, Strg+Tab, Strg+Umschalt+Tab
  - In der Serverliste: „In neuem Tab verbinden“, Mittelklick oder Strg+Doppelklick
  - Das Protokoll nennt bei mehreren Tabs den Server jeder Zeile.
- **Protokolle:**
  - SFTP: Passwort, Schlüsseldatei, SSH-Agent
  - FTP; FTPS explizit und implizit
  - Host-Key- und Zertifikatsprüfung mit Fingerprint-Bestätigung und Pinning
- **Übertragungen:**
  - Dateien und Ordner rekursiv, parallel mit eigenen Verbindungen
  - Pausieren, Fortsetzen ab der Abbruchstelle, Wiederholen
  - Konfliktregeln; Drop aus dem Datei-Explorer
- **Rechte:**
  - per Kästchen oder Zahlenwert (z. B. `755`, auch 4-stellig mit setuid/setgid/sticky)
  - rekursiv für Ordner samt Inhalt: alle Einträge, nur Dateien oder nur Ordner; symbolische Links werden übersprungen
  - läuft als Job in der Warteschlange mit Zähler, Pausieren und Abbrechen; Fenster bleiben bedienbar
  - Grenzen: 64 Ebenen, 100 000 Einträge
- **Speichern:**
  - Server und Einstellungen im Config-Ordner, nur für den eigenen Benutzer lesbar
  - Passwörter wahlweise im Schlüsselbund des Systems oder im FTPCraft-Tresor mit Master-Passwort (Argon2id + XChaCha20-Poly1305)
- **Sicherheit:**
  - Dateinamen vom Server können den Zielordner nicht verlassen (`..`, unter Windows auch `..\`, `C:\` und Gerätenamen). Solche Namen werden beim Download übersprungen und gemeldet; Namen mit Steuerzeichen werden abgelehnt.
  - Listings werden begrenzt (200 000 Einträge, bei FTP zusätzlich 64 KiB pro Zeile). Ein feindlicher Server kann den Speicher nicht füllen.
  - `cargo audit` läuft in der CI.
- **Geschwindigkeit:**
  - Große Ordner: 100 000 Dateien kosten 0,2 ms pro Frame.
  - Während etwas läuft, zeichnet die App höchstens etwa 20-mal pro Sekunde neu.
  - SFTP prüft Symlink-Ziele parallel; FTP nutzt MLST bzw. einen Zwischenspeicher für `stat`.
- **Automatisierung:**
  - Command-Registry (JSON); alles, was die Oberfläche kann, geht auch per Befehl (inklusive Tabs und rekursiver Rechte)
  - `ftpcraft-cli` (exec, run, ls)
  - MCP-Server mit Grenzen
  - Control-Port für die laufende App
- **Barrierefreiheit:**
  - Tastaturbedienung
  - AccessKit-Rollen und benannte Bedienelemente
  - geprüfte WCAG-Kontraste in beiden Designs

### Bekannte Einschränkungen

- macOS wird vorerst nicht unterstützt.
- Gegen echte Server getestet sind SFTP und FTP. FTPS, der SSH-Agent und rekursive Rechte per FTP (`SITE CHMOD`) sind nur gegen Testserver bzw. gar nicht geprüft.
- Unter Linux ohne Secret-Service-Dienst (z. B. WSL) kann der Schlüsselbund nicht genutzt werden; Passwörter gelten dann nur für die Sitzung, oder man nutzt den FTPCraft-Tresor.
