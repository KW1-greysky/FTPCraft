//! Import servers from FileZilla's site manager (`sitemanager.xml`, or an exported file).
//!
//! Written from the file format only (clean room, no FileZilla code). The file is local but
//! still treated as untrusted input: size, nesting, text length and server count are limited,
//! and nothing in it is executed or followed (no external entities).
//!
//! Passwords: FileZilla stores them base64-encoded (or in plain text in old versions), or
//! encrypted with its own master password. The first kind can go into the keychain or the
//! vault (never into `sites.json`); encrypted ones cannot be read, FTPCraft asks on connect.
//! Passwords never appear in command results, events or logs.

use std::path::{Path, PathBuf};

use ftpcraft_core::{AuthKind, Protocol, Site};
use quick_xml::events::Event as XmlEvent;

use crate::cmd::req_str;
use crate::passwords::Stored;
use crate::{EngineError, LogKind, Result, Session, err};
use ftpcraft_i18n::{tr, trf};
use serde_json::{Value as Json, json};

/// Largest file we read.
pub const MAX_FILE_BYTES: u64 = 10 * 1024 * 1024;
/// Most servers taken from one file.
pub const MAX_SERVERS: usize = 5_000;
/// Deepest element nesting (folders in folders).
pub const MAX_DEPTH: usize = 64;
/// Longest text kept from one element; longer text is cut.
pub const MAX_TEXT: usize = 4_096;

/// A password as FileZilla stored it.
#[derive(Clone, PartialEq, Eq)]
pub enum FzPass {
    None,
    Known(String),
    /// Encrypted with FileZilla's master password: cannot be imported.
    Encrypted,
}

impl std::fmt::Debug for FzPass {
    // Never print a password, not even in debug output.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::None => "None",
            Self::Known(_) => "Known(…)",
            Self::Encrypted => "Encrypted",
        })
    }
}

/// One `<Server>` entry, as found in the file.
#[derive(Clone, Debug, Default)]
pub struct FzServer {
    pub name: String,
    /// Folder path in the site manager, e.g. `Customers / Shop`.
    pub group: String,
    pub host: String,
    pub port: Option<u16>,
    /// FileZilla's protocol number (0 = FTP, 1 = SFTP, 3 = FTPS implicit, 4 = FTPS explicit, 6 = plain FTP).
    pub protocol: Option<u32>,
    pub logon_type: Option<u32>,
    pub user: String,
    pub pass: Option<FzPass>,
    pub key_file: String,
    pub remote_dir: String,
    pub local_dir: String,
}

/// What an entry becomes in FTPCraft.
#[derive(Clone, Debug)]
pub struct Candidate {
    pub site: Site,
    pub pass: FzPass,
    /// Why it cannot be imported (`None` = it can).
    pub unsupported: Option<String>,
    /// Worth knowing before importing (e.g. how the protocol was chosen).
    pub note: Option<String>,
    /// A server with the same protocol, host, port and user exists already.
    pub duplicate: bool,
}

#[derive(Default)]
struct Frame {
    tag: String,
    text: String,
    /// `encoding` attribute (for `<Pass>`).
    encoding: Option<String>,
}

/// Parse the site manager XML. Errors are translated messages.
pub fn parse(xml: &str) -> std::result::Result<Vec<FzServer>, String> {
    let mut reader = quick_xml::Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    let mut stack: Vec<Frame> = Vec::new();
    let mut servers = Vec::new();
    // Index in `stack` of the open <Server>, if any.
    let mut server_at: Option<usize> = None;
    let mut current = FzServer::default();
    let bad = |e: &dyn std::fmt::Display| trf("Not a valid FileZilla file: {detail}", &[("detail", &e.to_string())]);
    loop {
        let event = reader.read_event().map_err(|e| bad(&e))?;
        match event {
            XmlEvent::Start(e) => {
                if stack.len() >= MAX_DEPTH {
                    return Err(bad(&"nested too deeply"));
                }
                let tag = e.local_name().as_ref().to_string();
                let encoding = e.try_get_attribute("encoding").ok().flatten().and_then(|a| {
                    a.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                        .ok()
                        .map(|v| v.into_owned())
                });
                if tag == "Server" && server_at.is_none() {
                    server_at = Some(stack.len());
                    current = FzServer::default();
                }
                stack.push(Frame {
                    tag,
                    text: String::new(),
                    encoding,
                });
            }
            XmlEvent::Empty(e) => {
                // `<Pass encoding="crypt" pubkey="…"/>` would be empty only if broken; nothing to keep.
                let _ = e;
            }
            XmlEvent::Text(t) => push_text(&mut stack, &t.xml10_content()),
            XmlEvent::CData(t) => push_text(&mut stack, &t),
            XmlEvent::GeneralRef(r) => {
                let resolved = match r.resolve_char_ref() {
                    Ok(Some(c)) => Some(c.to_string()),
                    _ => match &*r {
                        "amp" => Some("&".into()),
                        "lt" => Some("<".into()),
                        "gt" => Some(">".into()),
                        "quot" => Some("\"".into()),
                        "apos" => Some("'".into()),
                        _ => None,
                    },
                };
                if let Some(s) = resolved {
                    push_text(&mut stack, &s);
                }
            }
            XmlEvent::End(_) => {
                let Some(frame) = stack.pop() else {
                    return Err(bad(&"unbalanced elements"));
                };
                match server_at {
                    Some(at) if stack.len() == at => {
                        // </Server>
                        server_at = None;
                        let mut s = std::mem::take(&mut current);
                        if s.name.trim().is_empty() {
                            s.name = frame.text.trim().to_string();
                        }
                        s.group = stack
                            .iter()
                            .filter(|f| f.tag == "Folder")
                            .map(|f| f.text.trim())
                            .filter(|n| !n.is_empty())
                            .collect::<Vec<_>>()
                            .join(" / ");
                        if servers.len() >= MAX_SERVERS {
                            return Err(trf(
                                "The file has more than {max} servers",
                                &[("max", &MAX_SERVERS.to_string())],
                            ));
                        }
                        servers.push(s);
                    }
                    Some(at) if stack.len() == at + 1 => set_field(&mut current, &frame),
                    _ => {}
                }
            }
            XmlEvent::Eof => break,
            // Declarations, comments, processing instructions, DOCTYPE: ignored (never resolved).
            _ => {}
        }
    }
    if !stack.is_empty() {
        return Err(bad(&"the file ends in the middle"));
    }
    Ok(servers)
}

fn push_text(stack: &mut [Frame], s: &str) {
    if let Some(f) = stack.last_mut() {
        let room = MAX_TEXT.saturating_sub(f.text.chars().count());
        f.text.extend(s.chars().take(room));
    }
}

fn set_field(s: &mut FzServer, f: &Frame) {
    let text = f.text.trim();
    match f.tag.as_str() {
        "Host" => s.host = text.to_string(),
        "Port" => s.port = text.parse().ok(),
        "Protocol" => s.protocol = text.parse().ok(),
        "Logontype" => s.logon_type = text.parse().ok(),
        "User" => s.user = text.to_string(),
        "Pass" => {
            s.pass = Some(match f.encoding.as_deref() {
                _ if f.text.is_empty() => FzPass::None,
                Some("base64") => match base64_decode(text).and_then(|b| String::from_utf8(b).ok()) {
                    Some(p) => FzPass::Known(p),
                    None => FzPass::None,
                },
                Some("crypt") => FzPass::Encrypted,
                // Old versions: plain text. Unknown encodings: do not guess.
                None | Some("plain") => FzPass::Known(f.text.clone()),
                Some(_) => FzPass::Encrypted,
            })
        }
        "Keyfile" => s.key_file = text.to_string(),
        "RemoteDir" => s.remote_dir = text.to_string(),
        "LocalDir" => s.local_dir = text.to_string(),
        "Name" => s.name = text.to_string(),
        _ => {}
    }
}

/// Standard base64 (with or without padding). `None` on anything else.
pub fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32)
    };
    let bytes: Vec<u8> = s.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    let data = bytes
        .strip_suffix(b"==")
        .or_else(|| bytes.strip_suffix(b"="))
        .unwrap_or(&bytes);
    if data.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(data.len() * 3 / 4);
    for chunk in data.chunks(4) {
        let mut n = 0u32;
        for (i, c) in chunk.iter().enumerate() {
            n |= val(*c)? << (18 - 6 * i);
        }
        let b = n.to_be_bytes();
        out.extend_from_slice(&b[1..chunk.len()]);
    }
    Some(out)
}

/// FileZilla's server path (`1 0 3 var 3 www` = Unix, no prefix, segments `var`, `www`) as
/// `/var/www`. Only Unix-style paths; anything else gives `None`.
pub fn remote_dir(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let chars: Vec<char> = raw.chars().collect();
    let mut i = 0;
    let number = |i: &mut usize| -> Option<usize> {
        let start = *i;
        while *i < chars.len() && chars[*i].is_ascii_digit() {
            *i += 1;
        }
        let n = chars[start..*i].iter().collect::<String>().parse().ok()?;
        if *i < chars.len() && chars[*i] == ' ' {
            *i += 1;
        }
        Some(n)
    };
    let kind = number(&mut i)?;
    let prefix_len = number(&mut i)?;
    if kind != 1 || prefix_len != 0 {
        return None; // not a plain Unix path
    }
    let mut segments = Vec::new();
    while i < chars.len() {
        let len = number(&mut i)?;
        if len == 0 || i + len > chars.len() || segments.len() >= 256 {
            return None;
        }
        segments.push(chars[i..i + len].iter().collect::<String>());
        i += len;
        if i < chars.len() {
            if chars[i] != ' ' {
                return None;
            }
            i += 1;
        }
    }
    let path = format!("/{}", segments.join("/"));
    ftpcraft_core::VPath::parse(&path).ok().map(|p| p.to_string())
}

/// Turn a FileZilla entry into a FTPCraft server (id 0 = not saved yet).
pub fn candidate(fz: &FzServer, existing: &[Site]) -> Candidate {
    let mut site = Site::new(0);
    let mut unsupported = None;
    let mut notes: Vec<String> = Vec::new();
    let code = fz.protocol.unwrap_or(0);
    site.protocol = match code {
        0 => {
            notes.push(
                tr("FileZilla used TLS only if available; imported as FTPS. If the server has no TLS, switch to FTP.")
                    .to_string(),
            );
            Protocol::Ftps
        }
        1 => Protocol::Sftp,
        3 | 4 => Protocol::Ftps,
        6 => Protocol::Ftp,
        n => {
            unsupported = Some(trf(
                "Protocol not supported (FileZilla type {n})",
                &[("n", &n.to_string())],
            ));
            Protocol::Ftp
        }
    };
    site.host = fz.host.chars().take(255).collect();
    if site.host.trim().is_empty() && unsupported.is_none() {
        unsupported = Some(tr("No host").to_string());
    }
    site.port = fz.port.filter(|p| *p != 0).unwrap_or(match code {
        3 => 990,
        _ => site.protocol.default_port(),
    });
    site.user = fz.user.chars().take(255).collect();
    let mut pass = fz.pass.clone().unwrap_or(FzPass::None);
    site.auth = match fz.logon_type.unwrap_or(1) {
        0 => {
            if site.user.is_empty() {
                site.user = "anonymous".into();
            }
            pass = FzPass::None;
            AuthKind::Password
        }
        2 | 3 => {
            pass = FzPass::None;
            AuthKind::AskEveryTime
        }
        5 => {
            site.key_file = fz.key_file.chars().take(1_024).collect();
            pass = FzPass::None;
            AuthKind::KeyFile
        }
        6 => {
            unsupported.get_or_insert_with(|| tr("Login with a cloud profile is not supported").to_string());
            AuthKind::Password
        }
        _ => AuthKind::Password,
    };
    if site.auth == AuthKind::KeyFile && site.protocol != Protocol::Sftp {
        unsupported.get_or_insert_with(|| tr("FTP and FTPS only support password login.").to_string());
    }
    if site.auth == AuthKind::Password && pass == FzPass::Encrypted {
        notes.push(
            tr("Password is protected by FileZilla's master password; FTPCraft asks when connecting.").to_string(),
        );
    }
    let name: String = fz.name.trim().chars().take(200).collect();
    site.name = if name.is_empty() { site.host.clone() } else { name };
    site.group = fz.group.chars().take(200).collect();
    site.remote_dir = remote_dir(&fz.remote_dir).unwrap_or_default();
    // Only folders that exist here (a Windows path is no use on Linux and the other way round).
    let local = fz.local_dir.trim();
    if !local.is_empty() && Path::new(local).is_dir() {
        site.local_dir = local.to_string();
    }
    let duplicate = existing.iter().any(|x| {
        x.protocol == site.protocol
            && x.host.eq_ignore_ascii_case(&site.host)
            && x.port == site.port
            && x.user == site.user
    });
    Candidate {
        site,
        pass,
        unsupported,
        note: (!notes.is_empty()).then(|| notes.join(" ")),
        duplicate,
    }
}

/// Where FileZilla keeps its site manager on this computer (only files that exist).
/// Under WSL also the Windows users' FileZilla folders.
pub fn find_files() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(appdata) = std::env::var_os("APPDATA") {
        dirs.push(PathBuf::from(appdata).join("FileZilla"));
    }
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
        dirs.push(PathBuf::from(xdg).join("filezilla"));
    }
    if let Some(home) = std::env::var_os("HOME") {
        dirs.push(PathBuf::from(&home).join(".config/filezilla"));
        dirs.push(PathBuf::from(&home).join(".filezilla"));
    }
    // WSL: the Windows side.
    if let Ok(users) = std::fs::read_dir("/mnt/c/Users") {
        for u in users.flatten().take(64) {
            dirs.push(u.path().join("AppData/Roaming/FileZilla"));
        }
    }
    let mut out: Vec<PathBuf> = Vec::new();
    for d in dirs {
        let f = d.join("sitemanager.xml");
        if f.is_file() && !out.contains(&f) {
            out.push(f);
        }
    }
    out
}

fn read(path: &str) -> Result<Vec<FzServer>> {
    let p = Path::new(path.trim());
    let meta = std::fs::metadata(p).map_err(|e| {
        EngineError(trf(
            "Could not read {path}: {detail}",
            &[("path", path), ("detail", &e.to_string())],
        ))
    })?;
    if !meta.is_file() {
        return err(trf("Not a file: {path}", &[("path", path)]));
    }
    if meta.len() > MAX_FILE_BYTES {
        return err(tr("The file is too large for a FileZilla server list"));
    }
    let xml = std::fs::read_to_string(p).map_err(|e| {
        EngineError(trf(
            "Could not read {path}: {detail}",
            &[("path", path), ("detail", &e.to_string())],
        ))
    })?;
    parse(&xml).map_err(EngineError)
}

fn candidate_json(i: usize, c: &Candidate) -> Json {
    json!({
        "index": i,
        "name": c.site.name,
        "group": c.site.group,
        "protocol": c.site.protocol,
        "host": c.site.host,
        "port": c.site.port,
        "user": c.site.user,
        "auth": c.site.auth,
        "remoteDir": c.site.remote_dir,
        // Only whether there is one, never the password itself.
        "password": match (&c.pass, c.site.auth) {
            (FzPass::Known(_), AuthKind::Password) => "available",
            (FzPass::Encrypted, AuthKind::Password) => "encrypted",
            _ => "none",
        },
        "duplicate": c.duplicate,
        "supported": c.unsupported.is_none(),
        "reason": c.unsupported,
        "note": c.note,
    })
}

// ---- commands ------------------------------------------------------------------------------

/// `site.importFind {}` → `{files: [path]}`.
pub(crate) fn import_find(_: &mut Session, _: &Json) -> Result<Json> {
    let files: Vec<String> = find_files().iter().map(|p| p.display().to_string()).collect();
    Ok(json!({ "files": files }))
}

/// `site.importPreview {path}` → what would be imported, without changing anything.
pub(crate) fn import_preview(s: &mut Session, p: &Json) -> Result<Json> {
    let path = req_str(p, "path")?;
    let found = read(path)?;
    Ok(json!({ "path": path, "servers": preview(&found, &s.sites) }))
}

/// The preview rows for `found` (as `site.importPreview` returns them).
pub fn preview(found: &[FzServer], existing: &[Site]) -> Vec<Json> {
    found
        .iter()
        .enumerate()
        .map(|(i, fz)| candidate_json(i, &candidate(fz, existing)))
        .collect()
}

/// `site.import {path, items?: [index], passwords?: bool}`: add the chosen servers (default:
/// all that are supported and not there yet). Passwords go to the keychain or vault if wanted.
pub(crate) fn import(s: &mut Session, p: &Json) -> Result<Json> {
    let path = req_str(p, "path")?;
    let found = read(path)?;
    let chosen: Option<Vec<usize>> = p.get("items").and_then(Json::as_array).map(|a| {
        a.iter()
            .filter_map(Json::as_u64)
            .filter_map(|n| usize::try_from(n).ok())
            .collect()
    });
    let with_passwords = p.get("passwords").and_then(Json::as_bool).unwrap_or(true);
    let mut imported = 0usize;
    let mut skipped = 0usize;
    let (mut saved, mut waiting, mut failed) = (0usize, 0usize, None::<String>);
    for (i, fz) in found.iter().enumerate() {
        let c = candidate(fz, &s.sites);
        let wanted = match &chosen {
            Some(list) => list.contains(&i),
            None => !c.duplicate,
        };
        if !wanted || c.unsupported.is_some() {
            skipped += usize::from(wanted);
            continue;
        }
        let mut site = c.site;
        site.id = s.sites.iter().map(|x| x.id).max().unwrap_or(0) + 1;
        if with_passwords
            && site.auth == AuthKind::Password
            && let FzPass::Known(pw) = &c.pass
        {
            let key = crate::cmd::secret_key(&site);
            s.secrets.insert(key.clone(), pw.clone());
            match s.store_password(&key, pw) {
                Stored::Vault | Stored::Keychain => saved += 1,
                Stored::WaitingForVault => waiting += 1,
                Stored::SessionOnly => {}
                Stored::Failed(msg) => failed = Some(msg),
            }
        }
        s.sites.push(site);
        imported += 1;
    }
    if imported > 0 {
        crate::cmd::persist_sites(s);
    }
    s.log(
        LogKind::Info,
        trf(
            "Imported {count} servers from FileZilla",
            &[("count", &imported.to_string())],
        ),
    );
    if waiting > 0 {
        s.events.push(crate::Event::VaultLocked {
            command: None,
            params: Json::Null,
        });
    }
    if let Some(msg) = &failed {
        s.log(LogKind::Error, msg.clone());
        s.events.push(crate::Event::Notice { message: msg.clone() });
    }
    Ok(json!({
        "imported": imported,
        "skipped": skipped,
        "passwordsSaved": saved,
        "passwordsWaitingForVault": waiting,
        "passwordsNotSaved": failed.is_some(),
    }))
}

/// A small `sitemanager.xml` for the demo and tests (no real data).
pub const DEMO_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<FileZilla3 version="3.66.4" platform="windows">
  <Servers>
    <Folder expanded="1">Customers&#x0A;
      <Server>
        <Host>shop.example.com</Host><Port>22</Port><Protocol>1</Protocol><Type>0</Type>
        <User>deploy</User><Pass encoding="base64">c2VjcmV0</Pass><Logontype>1</Logontype>
        <RemoteDir>1 0 3 var 3 www 4 shop</RemoteDir><LocalDir /><SyncBrowsing>0</SyncBrowsing>
        <Name>Shop &amp; Blog</Name>
      </Server>
      <Folder expanded="0">Archive
        <Server>
          <Host>old.example.net</Host><Port>21</Port><Protocol>0</Protocol>
          <User>web</User><Pass encoding="crypt" pubkey="abc">xyz</Pass><Logontype>1</Logontype>
          <Name>Old webspace</Name>
        </Server>
      </Folder>
    </Folder>
    <Server>
      <Host>files.example.org</Host><Port>990</Port><Protocol>3</Protocol>
      <User>me</User><Logontype>2</Logontype>
      Files (implicit TLS)
    </Server>
    <Server>
      <Host>bucket.s3.example.com</Host><Protocol>7</Protocol><Logontype>1</Logontype>
      <Name>S3 bucket</Name>
    </Server>
  </Servers>
</FileZilla3>
"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn demo() -> Vec<FzServer> {
        parse(DEMO_XML).unwrap_or_default()
    }

    #[test]
    fn site_manager_entries_folders_and_names() {
        let list = demo();
        let names: Vec<&str> = list.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            names,
            ["Shop & Blog", "Old webspace", "Files (implicit TLS)", "S3 bucket"]
        );
        let groups: Vec<&str> = list.iter().map(|s| s.group.as_str()).collect();
        assert_eq!(groups, ["Customers", "Customers / Archive", "", ""]);
    }

    #[test]
    fn entries_become_ftpcraft_servers() {
        let list = demo();
        let c: Vec<Candidate> = list.iter().map(|s| candidate(s, &[])).collect();
        assert_eq!(c.len(), 4);

        assert_eq!(c[0].site.protocol, Protocol::Sftp);
        assert_eq!((c[0].site.port, c[0].site.user.as_str()), (22, "deploy"));
        assert_eq!(c[0].pass, FzPass::Known("secret".into()));
        assert_eq!(c[0].site.remote_dir, "/var/www/shop");
        assert!(c[0].unsupported.is_none());

        assert_eq!(
            c[1].site.protocol,
            Protocol::Ftps,
            "TLS if available becomes FTPS, with a note"
        );
        assert!(c[1].note.is_some());
        assert_eq!(c[1].pass, FzPass::Encrypted);

        assert_eq!((c[2].site.protocol, c[2].site.port), (Protocol::Ftps, 990));
        assert_eq!(c[2].site.auth, AuthKind::AskEveryTime);

        assert!(c[3].unsupported.is_some(), "S3 is listed but not importable");
    }

    #[test]
    fn existing_servers_are_marked() {
        let list = demo();
        let mut have = Site::new(1);
        have.protocol = Protocol::Sftp;
        have.host = "SHOP.example.com".into();
        have.port = 22;
        have.user = "deploy".into();
        assert!(candidate(&list[0], &[have.clone()]).duplicate);
        assert!(!candidate(&list[1], &[have]).duplicate);
    }

    #[test]
    fn server_paths() {
        assert_eq!(remote_dir("1 0 3 var 3 www").as_deref(), Some("/var/www"));
        assert_eq!(remote_dir("1 0 6 my dir 1 x").as_deref(), Some("/my dir/x"));
        assert_eq!(
            remote_dir("1 0 2 .. 3 etc").as_deref(),
            Some("/etc"),
            "never above the root"
        );
        assert_eq!(remote_dir(""), None);
        assert_eq!(remote_dir("2 3 C:\\ 4 temp"), None, "not a Unix path");
        assert_eq!(remote_dir("1 0 99 short"), None);
    }

    #[test]
    fn base64() {
        assert_eq!(base64_decode("c2VjcmV0").as_deref(), Some(&b"secret"[..]));
        assert_eq!(base64_decode("cGFzcw==").as_deref(), Some(&b"pass"[..]));
        assert_eq!(base64_decode("not base64!"), None);
        assert_eq!(base64_decode(""), Some(vec![]));
    }

    #[test]
    fn hostile_files_are_refused_or_cut() {
        // External entities are never resolved.
        let xxe = r#"<?xml version="1.0"?><!DOCTYPE x [<!ENTITY e SYSTEM "file:///etc/passwd">]>
            <FileZilla3><Servers><Server><Host>&e;</Host></Server></Servers></FileZilla3>"#;
        let hosts: Vec<String> = parse(xxe).unwrap_or_default().into_iter().map(|s| s.host).collect();
        assert!(hosts.iter().all(|h| !h.contains("root")), "{hosts:?}");

        let deep = format!(
            "{}{}",
            "<Folder>".repeat(MAX_DEPTH + 5),
            "</Folder>".repeat(MAX_DEPTH + 5)
        );
        assert!(parse(&deep).is_err());

        let many = format!(
            "<Servers>{}</Servers>",
            "<Server><Host>h</Host></Server>".repeat(MAX_SERVERS + 1)
        );
        assert!(parse(&many).is_err());

        let long = format!(
            "<Servers><Server><Host>{}</Host></Server></Servers>",
            "a".repeat(MAX_TEXT * 3)
        );
        let s = parse(&long).unwrap_or_default();
        assert_eq!(s.first().map(|s| s.host.len()), Some(MAX_TEXT));

        assert!(parse("<Servers><Server><Host>x</Host>").is_err(), "cut off");
        assert!(parse("<a></b>").is_err());
    }

    #[test]
    fn passwords_never_show_in_debug_output() {
        let s = format!("{:?}", demo());
        assert!(!s.contains("secret"), "{s}");
    }
}
