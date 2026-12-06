# Changelog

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
