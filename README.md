# FTPCraft

Ein nativer, quelloffener FTP-, FTPS- und SFTP-Client in reinem Rust, für Linux, Windows und macOS.
Die Bedienung ist vertraut, die Oberfläche modern und schlicht, mit Dark- und Lightmode. Alle Funktionen sind
auch per CLI und MCP für Skripte und KI-Agenten gedacht.

> **Status:** frühes Stadium, Clickdummy (M1). Die Oberfläche läuft mit Fake-Daten, echte Verbindungen gibt es noch nicht.

```bash
cargo run -p ftpcraft
cargo run -p ftpcraft -- --scene live --theme dark   # Demo mit laufenden Übertragungen
```

- Konzept: [docs/KONZEPT.md](docs/KONZEPT.md)
- Projektstand: [docs/UEBERGABE.md](docs/UEBERGABE.md)
- Verlauf: [docs/VERLAUF.md](docs/VERLAUF.md)

Lizenz: [MIT](LICENSE-MIT) oder [Apache-2.0](LICENSE-APACHE), nach Wahl.
