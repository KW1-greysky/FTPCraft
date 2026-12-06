# Changelog

## Unveröffentlicht (nach 0.1.0)

- **Sicherheit:**
  - Dateinamen vom Server können unter Windows den Zielordner nicht mehr verlassen (`..\`, `C:\`, Gerätenamen). Solche Namen werden beim Download übersprungen und gemeldet.
  - Namen mit Steuerzeichen werden abgelehnt.
  - Serverliste, Einstellungen und `known_hosts` sind nur noch für den eigenen Benutzer lesbar.
  - Listings werden beim Einlesen begrenzt, auf 200 000 Einträge, und bei FTP zusätzlich auf eine Zeilenlänge von 64 KiB. Ein feindlicher Server kann den Speicher nicht mehr füllen.
  - `chrono` (nicht mehr gepflegt) wurde durch `jiff` ersetzt.
  - `cargo audit` läuft jetzt in der CI.
  - `curve25519-dalek` auf 5.1.0 aktualisiert (RUSTSEC-2026-0620, Rechenfehler im AVX-512-Backend, betrifft SSH). Zurückgezogene Versionen von `pin-project-lite` und `sha2` ersetzt.
- **Plattformen:** macOS wird vorerst nicht unterstützt und ist aus CI und Release entfernt. Unterstützt sind Linux und Windows.
- **Geschwindigkeit:**
  - Große Ordner: 100 000 Dateien kosten 0,2 ms pro Frame statt rund 80 ms.
  - Protokoll: 0,15 ms pro Frame statt 19 ms.
  - Während etwas läuft, zeichnet die App höchstens etwa 20-mal pro Sekunde neu.
  - SFTP prüft Symlink-Ziele parallel.
  - FTP: `stat` über MLST bzw. mit Zwischenspeicher; ein Ordner-Upload mit Fortsetzen lädt nicht mehr für jede Datei das Listing neu.
- **Barrierefreiheit:** Die Protokoll-Auswahl der Schnellverbindung hat einen Namen für Screenreader.
- **MCP:** Zeitstempel enden jetzt auf `Z` statt `+00:00`. Beides ist gültiges RFC 3339.

- **Rechte rekursiv als Job:** läuft in der Warteschlange mit Zähler, Pausieren und Abbrechen.
  - Auf dem Server über eine eigene Verbindung, lokal in einem Hintergrund-Thread. Fenster und Navigation bleiben bedienbar.
  - Ergebnis in „Erledigt“: Anzahl geändert; bei Teilfehlern Warnsymbol und Anzahl.
  - MCP `chmod_remote` wartet auf den Job und meldet die Zahlen.
- **Tabs:** mehrere Verbindungen gleichzeitig (höchstens 16)
  - Jeder Tab hat sein eigenes lokales und Server-Fenster samt Verlauf.
  - Gemeinsame Warteschlange; Übertragungen laufen weiter, wenn ihr Tab geschlossen wird.
  - Strg+T, Strg+W, Strg+Tab, Strg+Umschalt+Tab
  - In der Serverliste: „In neuem Tab verbinden“, Mittelklick oder Strg+Doppelklick
  - Das Protokoll nennt bei mehreren Tabs den Server jeder Zeile.
  - Befehle `tab.new`, `tab.close`, `tab.select`, `tab.next`, `tab.previous`, `tab.list`; jeder Befehl nimmt `tab` an.
- **Korrektur:** Übertragungen in der Warteschlange starten nur noch auf dem Server, für den sie angelegt wurden (vorher auch nach dem Verbinden mit einem anderen Server).
- **Rechte:**
  - Rechte rekursiv setzen: Ordner samt Inhalt, wahlweise alle Einträge, nur Dateien oder nur Ordner
  - Symbolische Links werden übersprungen
  - Grenzen: 64 Ebenen, 100 000 Einträge
- **Zahlenwert:** Der Zahlenwert (z. B. `755`) lässt sich direkt eintippen und bleibt mit den Kästchen abgeglichen; setuid/setgid/sticky bleiben erhalten (4 Ziffern).
- **CLI/MCP:** `file.chmod` und `chmod_remote` kennen `recursive` und `apply`.

## 0.1.0 (unveröffentlicht)

Erste vollständige Version (MVP).

- **Oberfläche:**
  - zwei Dateifenster mit Breadcrumbs, Filter, Sortierung, „..“-Zeile und Drag & Drop
  - Serverliste mit Gruppen und Schnellverbindung
  - Warteschlange mit Fehlgeschlagen, Erledigt und Protokoll
  - Command-Palette und eigene Titelleiste
  - Dark, Light und System; Deutsch und Englisch
- **Protokolle:**
  - SFTP: Passwort, Schlüsseldatei, SSH-Agent
  - FTP; FTPS explizit und implizit
  - Host-Key- und Zertifikatsprüfung mit Fingerprint-Bestätigung und Pinning
- **Übertragungen:**
  - Dateien und Ordner rekursiv, parallel mit eigenen Verbindungen
  - Pausieren, Fortsetzen ab der Abbruchstelle, Wiederholen
  - Konfliktregeln; Drop aus dem Datei-Explorer
- **Speichern:**
  - Server und Einstellungen im Config-Ordner
  - Passwörter wahlweise im Schlüsselbund des Systems oder im FTPCraft-Tresor mit Master-Passwort (Argon2id + XChaCha20-Poly1305)
- **Automatisierung:**
  - Command-Registry (JSON)
  - `ftpcraft-cli` (exec, run, ls)
  - MCP-Server mit Grenzen
  - Control-Port für die laufende App
- **Barrierefreiheit:**
  - Tastaturbedienung
  - AccessKit-Rollen
  - geprüfte WCAG-Kontraste in beiden Designs
