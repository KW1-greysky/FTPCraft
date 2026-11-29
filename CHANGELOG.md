# Changelog

## Unveröffentlicht (nach 0.1.0)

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
