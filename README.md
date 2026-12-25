# FTPCraft

**English** | [Deutsch](README.de.md)

A native, open-source FTP, FTPS and SFTP client written in pure Rust, for Linux, macOS and Windows.
Familiar to use (two panes, a transfer queue), with a clean, modern interface in dark and light mode.
Everything the interface can do also works from the command line and over MCP, for scripts and AI agents.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/main-en-dark.png">
  <img alt="FTPCraft: local pane and server pane side by side, the server list on the left, the transfer queue with running transfers at the bottom" src="docs/images/main-en-light.png">
</picture>

## Download

Get the latest version from the [Releases page](https://github.com/KW1-greysky/FTPCraft/releases/latest).

- **Windows:** download `ftpcraft-windows-x86_64.zip`, unzip it and start `ftpcraft.exe`.
  On first start Windows may show "Windows protected your PC", because the program is not signed (yet).
  Click "More info" → "Run anyway".
- **macOS** (11 or later, Intel and Apple Silicon): download `ftpcraft-<version>-macos-universal.dmg`, open it and drag
  FTPCraft into the Applications folder. The app is not notarized by Apple (yet), so macOS blocks the first start:
  open System Settings → Privacy & Security and click "Open Anyway".
- **Linux:** download `ftpcraft-<version>-linux-x86_64.tar.gz`, unpack it and run `./install.sh` in the unpacked
  folder (installs to `~/.local/bin`, no root needed).

The interface is in English and German (Settings → Language).

## Updates and privacy

FTPCraft has no account and no telemetry. On first start it asks whether it may look for a new version once a day;
without your yes it only looks when you ask. A check downloads the signed release information from GitHub. GitHub
then sees your IP address; FTPCraft sends no identifier and not even its version number. You can change your answer
in the settings.

On macOS, FTPCraft in the Applications folder can install the new version itself, after you click "Install and
restart". The download is checked against the project's signature, and if the new version does not start, the previous
one comes back. On Windows and Linux you get a link to the download.

## Features

- **SFTP** (password, key file (OpenSSH or PuTTY `.ppk`, with or without passphrase), SSH agent), **FTP** and **FTPS** (explicit and implicit).
- **Secure by default:**
  - Host keys and self-signed certificates are confirmed by fingerprint the first time and pinned afterwards. A changed key is always refused.
  - Passwords are kept in the system keychain or, if you prefer, in FTPCraft's own vault, encrypted with a master password (Argon2id, XChaCha20-Poly1305). Never in plain text.
- **Transfers:** files and whole folders, several at once, with progress, pause and resume from where they stopped. Conflict dialog, drag & drop, also onto a folder and from your file manager. Right-click a waiting transfer to give it high, normal or low priority.
- **Deleting runs in the queue** on a connection of its own: you see how far it is, can cancel it, and keep working in the server pane.
- **Coming from FileZilla?** Import your servers (folders, login type and saved passwords, which go into the keychain or vault) from FileZilla's site manager.
- **Reconnects on its own:** if the server drops the connection (idle timeout, restart, network), FTPCraft connects again, opens the same folder and continues interrupted transfers. Can be switched off in the settings.
- **Tabs:** several connections at once, each with its own local and server pane. One shared queue; transfers keep running when their tab is closed.
- **New file** (Shift+F4), local or on the server, optionally opened right away. Local files open in their default program or show in the file manager (right-click).
- **Edit server files** (F4): the file opens in your default program or an editor of your choice. When you save, FTPCraft uploads it, but never overwrites a change someone else made on the server in the meantime.
- **Quick preview** (Space): look into a text file or an image, local or on the server, without opening an editor. Arrow keys go to the next file. Only the first 512 KB of a text file are fetched.
- **Compare folders** (Ctrl+Shift+C): both panes show what exists on one side only, what is newer, older or a different size; optionally only the differences.
- **Folder pairs** with a **Publish** button (Ctrl+Shift+P): save a local folder and a server folder per server; one click compares them and shows what would be uploaded, nothing is uploaded before you confirm. A pair can also be where a connection starts.
- **Synchronized browsing** (Ctrl+Y): links the two open folders; opening a folder on one side opens the same folder on the other. It switches itself off, with a message, when a counterpart is missing.
- **Synchronize** (Transfer → Synchronize…): local → server or server → local, including subfolders, with a preview where you tick what should happen. Deleting only if you ask for it, with a second confirmation.
- **Permissions**, also recursively (all, files only, folders only), by checkbox or number.
- **Server manager** with groups, quick connect and a command palette (Ctrl+K).
- **The connection is watched:** if a server drops an idle connection, FTPCraft shows it instead of pretending to be connected.
- **For agents and scripts:**
  - `ftpcraft-cli mcp` is an MCP server with strict limits (see [docs/MCP.md](docs/MCP.md), German).
  - `ftpcraft --control PORT` lets you remote-control the running app over a local, token-protected port.

## Keyboard

| Key | Action |
|---|---|
| ↑ ↓, Home, End, Page ↑/↓ | move the selection (with Shift: extend it) |
| Enter | open folder or transfer the selection |
| Backspace, Alt+↑ | one level up |
| Alt+← / Alt+→ | back / forward (also with the mouse's back and forward buttons; on a Mac, swipe right / left with two fingers) |
| Del | delete (asks first; Enter confirms) |
| F2 / F5 / F7 | rename / refresh / new folder |
| Space | quick preview (Space or Esc closes it) |
| F4 | open / edit a server file |
| Shift+F4 | new file |
| Ctrl+Shift+P | publish (folder pair) |
| Tab | switch between local and server |
| Esc | clear the selection or close a dialog |
| Ctrl+A / Ctrl+C | select all / copy path |
| typing letters | jump to the matching file |
| Ctrl+K | command palette |
| Ctrl+N / Ctrl+Shift+N | new server / new folder |
| Ctrl+R / Ctrl+D | reconnect / disconnect |
| Ctrl+Shift+C | compare folders (on/off) |
| Ctrl+Y | synchronized browsing (on/off) |
| Ctrl+T / Ctrl+W | new tab / close tab |
| Ctrl+Tab / Ctrl+Shift+Tab | next / previous tab |
| Ctrl+Shift+Page ↑/↓ | move the tab left / right (or drag it with the mouse) |
| Ctrl+B / Ctrl+J / Ctrl+H | server list / transfer queue / hidden files (on/off) |
| Ctrl+, | settings |

On a Mac use Cmd instead of Ctrl, except for the shortcuts with Tab and Page ↑/↓. Cmd+Backspace deletes, and hidden
files are on Cmd+Shift+H.

A right click on a file or on the empty space of a pane opens a context menu.

## Build from source

```bash
cargo run --release -p ftpcraft             # the app
cargo run --release -p ftpcraft -- --demo   # with demo servers, no real connections
cargo run --release -p ftpcraft-cli -- --help
```

On Linux you need the development packages for X11/Wayland, e.g. on Debian/Ubuntu:

```bash
sudo apt install build-essential pkg-config libxkbcommon-dev libwayland-dev libgl1-mesa-dev \
  libx11-dev libxcursor-dev libxi-dev libxrandr-dev libdbus-1-dev
```

On macOS the Xcode Command Line Tools are enough (`xcode-select --install`).

`script/package-linux.sh` builds a Linux package into `dist/`, `script/package-macos.sh` a universal disk image for macOS
(`--native`: only for the processor of this Mac, faster).

## Remote control of the running app

```bash
ftpcraft --control 7979                     # writes a token into the config folder (readable only by you)
ftpcraft-cli control 7979 ui.state
ftpcraft-cli control 7979 engine.execute '{"command":"pane.refresh","params":{"side":"remote"}}'
ftpcraft-cli control 7979 ui.screenshot '{"path":"/tmp/ftpcraft.png"}'
```

Methods: `commands`, `engine.execute`, `ui.run`, `ui.state`, `ui.screenshot`. The first line of every connection must
be `{"id":0,"method":"auth","params":{"token":"…"}}`. The port listens on 127.0.0.1 only.

## Documentation

- Agents (MCP): [docs/MCP.md](docs/MCP.md) (German)
- Changes: [CHANGELOG.md](CHANGELOG.md) (German)

License: [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
