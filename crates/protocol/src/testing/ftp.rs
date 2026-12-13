//! A tiny plain-FTP server for tests (passive mode, LIST or MLSD, REST/APPE). Not secure,
//! not complete: it implements what FTPCraft uses, against a local folder.

use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use ftpcraft_core::VPath;

use super::{PASSWORD, USER};

pub struct FtpTestServer {
    pub port: u16,
    lists: Arc<AtomicUsize>,
}

impl FtpTestServer {
    /// How many directory listings (LIST/MLSD/NLST) the server has sent so far.
    pub fn lists(&self) -> usize {
        self.lists.load(Ordering::Relaxed)
    }
}

/// Serve `root` on a free port of 127.0.0.1. `mlsd`: announce and answer MLSD instead of LIST only.
pub fn start(root: &Path, mlsd: bool) -> Option<FtpTestServer> {
    start_on(root, 0, mlsd)
}

/// Like [`start`] on a given port (0 = any free port).
pub fn start_on(root: &Path, port: u16, mlsd: bool) -> Option<FtpTestServer> {
    let listener = TcpListener::bind(("127.0.0.1", port)).ok()?;
    let port = listener.local_addr().ok()?.port();
    let root = root.to_path_buf();
    let lists = Arc::new(AtomicUsize::new(0));
    let counter = lists.clone();
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let root = root.clone();
            let lists = counter.clone();
            std::thread::spawn(move || {
                let _ = Client {
                    root,
                    cwd: VPath::root(),
                    rest: 0,
                    rename_from: None,
                    pasv: None,
                    mlsd,
                    user: String::new(),
                    logged_in: false,
                    lists,
                }
                .run(conn);
            });
        }
    });
    Some(FtpTestServer { port, lists })
}

struct Client {
    root: PathBuf,
    cwd: VPath,
    rest: u64,
    rename_from: Option<PathBuf>,
    pasv: Option<TcpListener>,
    mlsd: bool,
    user: String,
    logged_in: bool,
    /// Directory listings served (shared with [`FtpTestServer::lists`]).
    lists: Arc<AtomicUsize>,
}

impl Client {
    fn path(&self, arg: &str) -> Option<(VPath, PathBuf)> {
        let v = if arg.starts_with('/') {
            VPath::parse(arg).ok()?
        } else {
            VPath::parse(&format!("{}/{arg}", self.cwd)).ok()?
        };
        let mut p = self.root.clone();
        p.extend(v.segments());
        Some((v, p))
    }

    fn data(&mut self) -> std::io::Result<TcpStream> {
        let l = self.pasv.take().ok_or_else(|| std::io::Error::other("no PASV"))?;
        Ok(l.accept()?.0)
    }

    fn line(e: &std::fs::DirEntry, mlsd: bool) -> Option<String> {
        let meta = e.metadata().ok()?;
        let name = e.file_name().to_string_lossy().to_string();
        let t = jiff::Timestamp::try_from(meta.modified().ok()?).ok()?;
        if mlsd {
            let kind = if meta.is_dir() { "dir" } else { "file" };
            return Some(format!(
                "type={kind};size={};modify={}; {name}",
                meta.len(),
                t.strftime("%Y%m%d%H%M%S")
            ));
        }
        let kind = if meta.is_dir() { 'd' } else { '-' };
        Some(format!(
            "{kind}rw-r--r-- 1 test test {} {} {name}",
            meta.len(),
            t.strftime("%b %d %H:%M")
        ))
    }

    fn run(mut self, conn: TcpStream) -> std::io::Result<()> {
        let mut out = conn.try_clone()?;
        let mut reader = BufReader::new(conn);
        write!(out, "220 FTPCraft test server\r\n")?;
        let mut line = String::new();
        loop {
            line.clear();
            if reader.read_line(&mut line)? == 0 {
                return Ok(());
            }
            let l = line.trim_end();
            let (cmd, arg) = l.split_once(' ').unwrap_or((l, ""));
            let cmd = cmd.to_ascii_uppercase();
            if !self.logged_in && !matches!(cmd.as_str(), "USER" | "PASS" | "QUIT" | "FEAT" | "OPTS" | "SYST") {
                write!(out, "530 Please log in\r\n")?;
                continue;
            }
            let reply = match cmd.as_str() {
                "USER" => {
                    self.user = arg.to_string();
                    "331 Password required".to_string()
                }
                "PASS" if self.user == USER && arg == PASSWORD => {
                    self.logged_in = true;
                    "230 Logged in".to_string()
                }
                "PASS" => "530 Login incorrect".to_string(),
                "SYST" => "215 UNIX Type: L8".to_string(),
                "FEAT" if self.mlsd => "211-Features:\r\n MLST type*;size*;modify*;\r\n UTF8\r\n211 End".to_string(),
                "FEAT" => "211-Features:\r\n UTF8\r\n211 End".to_string(),
                "OPTS" | "TYPE" | "NOOP" => "200 OK".to_string(),
                "PWD" => format!("257 \"{}\"", self.cwd),
                "CWD" => match self.path(arg) {
                    Some((v, p)) if p.is_dir() => {
                        self.cwd = v;
                        "250 OK".to_string()
                    }
                    _ => "550 No such directory".to_string(),
                },
                "PASV" => {
                    let l = TcpListener::bind("127.0.0.1:0")?;
                    let port = l.local_addr()?.port();
                    self.pasv = Some(l);
                    format!("227 Entering Passive Mode (127,0,0,1,{},{})", port >> 8, port & 0xff)
                }
                "REST" => {
                    self.rest = arg.parse().unwrap_or(0);
                    "350 Restarting".to_string()
                }
                "LIST" | "MLSD" | "NLST" => {
                    self.lists.fetch_add(1, Ordering::Relaxed);
                    let target = arg.split_whitespace().rfind(|a| !a.starts_with('-')).unwrap_or("");
                    let target = if target.is_empty() {
                        self.cwd.to_string()
                    } else {
                        target.to_string()
                    };
                    match self.path(&target) {
                        Some((_, p)) if p.is_dir() => {
                            write!(out, "150 Listing\r\n")?;
                            let mut d = self.data()?;
                            // A client may close the data connection early: answer 426 like a
                            // real server instead of ending the session.
                            let mut sent = true;
                            for e in std::fs::read_dir(p)?.flatten() {
                                if let Some(l) = Self::line(&e, cmd == "MLSD")
                                    && write!(d, "{l}\r\n").is_err()
                                {
                                    sent = false;
                                    break;
                                }
                            }
                            drop(d);
                            if sent {
                                "226 Done".to_string()
                            } else {
                                "426 Connection closed; transfer aborted".to_string()
                            }
                        }
                        _ => "550 No such directory".to_string(),
                    }
                }
                "RETR" => match self.path(arg) {
                    Some((_, p)) if p.is_file() => {
                        let mut f = std::fs::File::open(p)?;
                        f.seek(SeekFrom::Start(std::mem::take(&mut self.rest)))?;
                        write!(out, "150 Sending\r\n")?;
                        let mut d = self.data()?;
                        // Closed early by the client (quick preview, pause): 426 like a real
                        // server, the session goes on.
                        let sent = std::io::copy(&mut f, &mut d).is_ok();
                        drop(d);
                        if sent {
                            "226 Done".to_string()
                        } else {
                            "426 Connection closed; transfer aborted".to_string()
                        }
                    }
                    _ => "550 No such file".to_string(),
                },
                "STOR" | "APPE" => match self.path(arg) {
                    Some((_, p)) => {
                        let append = cmd == "APPE";
                        let mut f = std::fs::OpenOptions::new()
                            .create(true)
                            .write(true)
                            .append(append)
                            .truncate(!append)
                            .open(p)?;
                        write!(out, "150 Receiving\r\n")?;
                        let mut d = self.data()?;
                        let mut buf = Vec::new();
                        d.read_to_end(&mut buf)?;
                        f.write_all(&buf)?;
                        "226 Done".to_string()
                    }
                    None => "553 Bad name".to_string(),
                },
                "MKD" => match self.path(arg) {
                    Some((v, p)) if std::fs::create_dir(&p).is_ok() => format!("257 \"{v}\" created"),
                    _ => "550 Cannot create".to_string(),
                },
                "RMD" => match self.path(arg).map(|(_, p)| std::fs::remove_dir(p)) {
                    Some(Ok(())) => "250 Removed".to_string(),
                    _ => "550 Cannot remove".to_string(),
                },
                "DELE" => match self.path(arg).map(|(_, p)| std::fs::remove_file(p)) {
                    Some(Ok(())) => "250 Deleted".to_string(),
                    _ => "550 Cannot delete".to_string(),
                },
                "RNFR" => {
                    self.rename_from = self.path(arg).map(|(_, p)| p);
                    "350 Ready".to_string()
                }
                "RNTO" => match (self.rename_from.take(), self.path(arg)) {
                    (Some(a), Some((_, b))) if std::fs::rename(&a, &b).is_ok() => "250 Renamed".to_string(),
                    _ => "550 Cannot rename".to_string(),
                },
                // RFC 3659 §7: facts of one path on the control connection.
                "MLST" if self.mlsd => match self.path(arg) {
                    Some((v, p)) => match (
                        std::fs::metadata(&p),
                        p.parent().and_then(|d| std::fs::read_dir(d).ok()),
                    ) {
                        (Ok(_), Some(mut entries)) => {
                            let name = p.file_name().map(|n| n.to_os_string());
                            match entries.find_map(|e| e.ok().filter(|e| Some(e.file_name()) == name)) {
                                Some(e) => match Self::line(&e, true) {
                                    Some(l) => {
                                        let facts = l.split_once(' ').map(|(f, _)| f).unwrap_or("");
                                        format!("250-Listing {v}\r\n {facts} {v}\r\n250 End")
                                    }
                                    None => "550 No such file".to_string(),
                                },
                                None => "550 No such file".to_string(),
                            }
                        }
                        _ => "550 No such file".to_string(),
                    },
                    None => "550 No such file".to_string(),
                },
                "SIZE" => match self.path(arg).and_then(|(_, p)| std::fs::metadata(p).ok()) {
                    Some(m) => format!("213 {}", m.len()),
                    None => "550 No such file".to_string(),
                },
                "SITE" => "200 OK".to_string(),
                "ABOR" => "226 Aborted".to_string(),
                "QUIT" => {
                    write!(out, "221 Bye\r\n")?;
                    return Ok(());
                }
                _ => "502 Not implemented".to_string(),
            };
            write!(out, "{reply}\r\n")?;
        }
    }
}
