# FTPCraft für KI-Agenten (MCP)

`ftpcraft-cli mcp` ist ein MCP-Server (Model Context Protocol) über stdin/stdout. Damit können
Claude Code, Claude Desktop und andere MCP-fähige Agenten Dateien per SFTP, FTP und FTPS übertragen,
aber nur innerhalb der Grenzen, die du beim Start festlegst.

## Grenzen (Pflicht und Optionen)

| Option | Bedeutung |
|---|---|
| `--automation-read-root DIR` | **Pflicht.** Lokaler Ordner, aus dem der Agent lesen bzw. hochladen darf (mehrfach möglich). |
| `--automation-write-root DIR` | **Pflicht.** Lokaler Ordner, in den der Agent herunterladen darf (mehrfach möglich; zählt auch als lesbar). |
| `--allow-site ID\|NAME` | Gespeicherter Server, den der Agent nutzen darf (mehrfach). Ohne diese Option ist kein Server erlaubt. |
| `--remote-root PATH` | Der Agent bleibt auf dem Server unterhalb dieses Ordners (Standard `/`). |
| `--read-only` | Nur ansehen und herunterladen, keine Änderungen auf dem Server. |
| `--allow-destructive` | Löschen und Überschreiben erlauben. Ohne die Option wird nie gelöscht oder überschrieben. |
| `--password-env VAR` | Passwort aus dieser Umgebungsvariable nehmen, falls es nicht im Schlüsselbund oder Tresor liegt. |
| `--vault-password-env VAR` | FTPCraft-Tresor beim Start mit dem Master-Passwort aus dieser Umgebungsvariable entsperren. |

Weitere Regeln:
- Pfade werden aufgelöst (`..` und Symlinks), bevor sie geprüft werden.
- Der Agent sieht nie Passwörter.
- Server-Schlüssel und Zertifikate kann er nicht bestätigen: Verbinde dich einmal in der App und bestätige dort.
- Server legst du in der App an. Der Agent nutzt die gespeicherten Server per ID oder Name.

## Werkzeuge

`status`, `list_servers`, `connect`, `disconnect`, `list_remote`, `list_local`, `download`,
`upload`, `make_remote_dir`, `rename_remote`, `chmod_remote`, `delete_remote`.

Zeitstempel (`modified`) sind RFC 3339 in UTC, z. B. `2026-11-27T17:12:00Z`.

`chmod_remote` ändert mit `recursive: true` einen Ordner samt Inhalt. `apply` (`all`, `files`, `dirs`) legt fest, was
geändert wird. Symbolische Links werden übersprungen und nie verfolgt. Höchstens 64 Ebenen und 100 000 Einträge.
Der Lauf ist ein Job auf einer eigenen Verbindung. Das Werkzeug wartet darauf (höchstens 6 Stunden) und meldet dann
`changed` und `skipped_links`. Konnte etwas nicht geändert werden, meldet das Werkzeug einen Fehler mit der Anzahl.

Werkzeuge, die die Grenzen nicht erlauben, werden gar nicht erst angeboten:
- `--read-only` blendet alle ändernden Werkzeuge aus.
- `delete_remote` gibt es nur mit `--allow-destructive`.

Übertragungen warten, bis sie fertig sind, und melden dann Größe und Dauer.

## Einrichten in Claude Code

```bash
cargo build --release -p ftpcraft-cli
claude mcp add ftpcraft -- /home/user/projects/FTPCraft/target/release/ftpcraft-cli mcp \
  --automation-read-root ~/projekte/kundenportal \
  --automation-write-root ~/Downloads/ftpcraft \
  --allow-site "Kundenportal Staging" --remote-root /var/www/html
```

Zum Ausprobieren ohne echte Server gibt es `ftpcraft-cli --demo mcp …` mit den Demo-Servern
(z. B. `--allow-site 1`).
