//! FTP and FTPS (explicit `AUTH TLS`, or implicit on port 990) via `suppaftp`, as a
//! blocking [`Vfs`]. Passive mode, binary transfers, UTF-8 names.

use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::str::FromStr;
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Utc};
use ftpcraft_core::{Entry, EntryKind, Protocol, VPath, validate_name};
use ftpcraft_vfs::{CHUNK, Listing, MAX_ENTRIES, Progress, Vfs, VfsError};
use suppaftp::list::{File, ListParser, PosixPexQuery};
use suppaftp::types::FileType;
use suppaftp::{FtpError, RustlsConnector, RustlsFtpStream, Status};

use crate::tls::{self, Verifier};
use crate::{Auth, CONNECT_TIMEOUT, ConnectError, ConnectSpec, OP_TIMEOUT};

/// Most entries removed by one recursive delete.
const MAX_DELETE: usize = 1_000_000;

pub struct FtpFs {
    ftp: RustlsFtpStream,
    home: VPath,
    label: String,
    mlsd: bool,
    /// (kind, fingerprint) of the TLS certificate; empty for plain FTP.
    pub server_identity: (String, String),
}

fn tcp(addr: SocketAddr) -> std::io::Result<TcpStream> {
    let s = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT)?;
    s.set_read_timeout(Some(OP_TIMEOUT))?;
    s.set_write_timeout(Some(OP_TIMEOUT))?;
    Ok(s)
}

fn map_ftp(e: FtpError, what: &str) -> VfsError {
    match e {
        FtpError::UnexpectedResponse(r) => {
            let text = String::from_utf8_lossy(&r.body).trim().to_string();
            match r.status {
                Status::FileUnavailable
                    if text.to_lowercase().contains("exist") && !text.to_lowercase().contains("not") =>
                {
                    VfsError::AlreadyExists(what.to_string())
                }
                Status::FileUnavailable => VfsError::NotFound(format!("{what} ({text})")),
                Status::NotLoggedIn => VfsError::PermissionDenied(format!("{what} ({text})")),
                _ => VfsError::Io(format!("{what}: {text}")),
            }
        }
        other => VfsError::Io(format!("{what}: {other}")),
    }
}

fn mode_of(f: &File) -> Option<u32> {
    let mut m = 0u32;
    for (i, who) in [PosixPexQuery::Owner, PosixPexQuery::Group, PosixPexQuery::Others]
        .into_iter()
        .enumerate()
    {
        let shift = 6 - 3 * i as u32;
        let bits = u32::from(f.can_read(who)) * 4 + u32::from(f.can_write(who)) * 2 + u32::from(f.can_execute(who));
        m |= bits << shift;
    }
    // MLSD lines without permissions parse as 0; show nothing rather than "---------".
    (m != 0).then_some(m)
}

fn entry(f: &File) -> Entry {
    let kind = if f.is_symlink() {
        EntryKind::Symlink
    } else if f.is_directory() {
        EntryKind::Dir
    } else {
        EntryKind::File
    };
    Entry {
        name: f.name().to_string(),
        kind,
        size: if kind == EntryKind::File { f.size() as u64 } else { 0 },
        modified: Some(DateTime::<Utc>::from(f.modified())),
        mode: mode_of(f),
        link_to_dir: false,
        hidden: false,
    }
}

impl FtpFs {
    pub fn connect(spec: &ConnectSpec) -> Result<Self, ConnectError> {
        let password = match &spec.auth {
            Auth::Password(p) => p.clone(),
            _ => return Err(ConnectError::Protocol("FTP only supports password login".into())),
        };
        let addr = (spec.host.as_str(), spec.port)
            .to_socket_addrs()
            .map_err(|e| ConnectError::Network(e.to_string()))?
            .next()
            .ok_or_else(|| ConnectError::Network("host not found".into()))?;
        let stream = tcp(addr).map_err(|e| match e.kind() {
            std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => ConnectError::Timeout,
            _ => ConnectError::Network(e.to_string()),
        })?;

        let secure = spec.protocol == Protocol::Ftps;
        let seen: tls::Seen = Arc::new(Mutex::new(None));
        let classify = |e: FtpError, seen: &tls::Seen| -> ConnectError {
            let shown = seen.lock().ok().and_then(|s| s.clone());
            match (e, shown) {
                (FtpError::SecureError(_), Some((kind, fp))) if kind == tls::KIND_PINNED => {
                    match &spec.known_fingerprint {
                        Some(expected) if *expected != fp => ConnectError::HostKeyChanged {
                            key_type: kind,
                            expected: expected.clone(),
                            got: fp,
                        },
                        _ => ConnectError::HostKeyUnknown {
                            key_type: kind,
                            fingerprint: fp,
                        },
                    }
                }
                (FtpError::UnexpectedResponse(r), _) if r.status == Status::NotLoggedIn => ConnectError::AuthFailed {
                    methods: vec!["password".into()],
                },
                (FtpError::ConnectionError(e), _) if e.kind() == std::io::ErrorKind::TimedOut => ConnectError::Timeout,
                (e, _) => ConnectError::Protocol(e.to_string()),
            }
        };
        let connector = || -> Result<RustlsConnector, ConnectError> {
            let v = Verifier::new(
                spec.known_fingerprint.clone(),
                spec.accept_fingerprint.clone(),
                seen.clone(),
            )
            .map_err(ConnectError::Protocol)?;
            Ok(RustlsConnector::from(
                tls::client_config(v).map_err(ConnectError::Protocol)?,
            ))
        };

        let implicit = secure && spec.port == 990;
        let ftp = if implicit {
            RustlsFtpStream::connect_secure_implicit_with_stream(stream, connector()?, &spec.host)
                .map_err(|e| classify(e, &seen))?
        } else {
            let plain = RustlsFtpStream::connect_with_stream(stream).map_err(|e| classify(e, &seen))?;
            if secure {
                plain
                    .into_secure(connector()?, &spec.host)
                    .map_err(|e| classify(e, &seen))?
            } else {
                plain
            }
        };
        // Data connections with timeouts; also works for servers that announce a private IP.
        let mut ftp = ftp.passive_stream_builder(|addr| tcp(addr).map_err(FtpError::ConnectionError));
        ftp.set_passive_nat_workaround(true);
        ftp.login(spec.user.as_str(), password.as_str())
            .map_err(|e| classify(e, &seen))?;
        ftp.transfer_type(FileType::Binary).map_err(|e| classify(e, &seen))?;
        let mlsd = ftp
            .feat()
            .map(|f| f.keys().any(|k| k.eq_ignore_ascii_case("MLST")))
            .unwrap_or(false);
        let _ = ftp.opts("UTF8", Some("ON"));
        let home = ftp.pwd().ok().and_then(|p| VPath::parse(&p).ok()).unwrap_or_default();
        let server_identity = seen.lock().ok().and_then(|s| s.clone()).unwrap_or_default();
        let scheme = if secure { "ftps" } else { "ftp" };
        Ok(Self {
            ftp,
            home,
            label: format!("{scheme}://{}@{}:{}", spec.user, spec.host, spec.port),
            mlsd,
            server_identity,
        })
    }

    fn find(&mut self, dir: &VPath, name: &str) -> ftpcraft_vfs::Result<Option<Entry>> {
        Ok(self.list(dir)?.entries.into_iter().find(|e| e.name == name))
    }
}

impl Vfs for FtpFs {
    fn label(&self) -> &str {
        &self.label
    }

    fn home(&self) -> VPath {
        self.home.clone()
    }

    fn list(&mut self, dir: &VPath) -> ftpcraft_vfs::Result<Listing> {
        let p = dir.to_string();
        let lines = if self.mlsd {
            self.ftp.mlsd(Some(&p))
        } else {
            self.ftp.list(Some(&p))
        }
        .map_err(|e| map_ftp(e, &p))?;
        let mut out = Listing::default();
        for line in lines {
            if out.entries.len() >= MAX_ENTRIES {
                out.truncated = true;
                break;
            }
            let parsed = if self.mlsd {
                ListParser::parse_mlsd(&line)
            } else {
                File::from_str(&line)
            };
            let Ok(f) = parsed else { continue };
            let name = f.name().to_string();
            if name == "." || name == ".." || validate_name(&name).is_err() {
                continue;
            }
            out.entries.push(entry(&f));
        }
        Ok(out)
    }

    fn mkdir(&mut self, dir: &VPath, name: &str) -> ftpcraft_vfs::Result<()> {
        let p = dir.join(name)?.to_string();
        if self.find(dir, name)?.is_some() {
            return Err(VfsError::AlreadyExists(p));
        }
        self.ftp.mkdir(&p).map_err(|e| map_ftp(e, &p))
    }

    fn rename(&mut self, dir: &VPath, from: &str, to: &str) -> ftpcraft_vfs::Result<()> {
        let a = dir.join(from)?.to_string();
        let b = dir.join(to)?.to_string();
        // Never overwrite silently.
        if self.find(dir, to)?.is_some() {
            return Err(VfsError::AlreadyExists(b));
        }
        self.ftp.rename(&a, &b).map_err(|e| map_ftp(e, &a))
    }

    fn remove(&mut self, dir: &VPath, name: &str) -> ftpcraft_vfs::Result<()> {
        let Some(top) = self.find(dir, name)? else {
            return Err(VfsError::NotFound(dir.join(name)?.to_string()));
        };
        // Iterative post-order walk: no recursion to blow up on hostile trees.
        let mut stack = vec![(dir.join(name)?, top.kind == EntryKind::Dir, false)];
        let mut count = 0usize;
        while let Some((path, is_dir, expanded)) = stack.pop() {
            count += 1;
            if count > MAX_DELETE {
                return Err(VfsError::Io("too many entries".into()));
            }
            let p = path.to_string();
            if is_dir && !expanded {
                stack.push((path.clone(), true, true));
                for e in self.list(&path)?.entries {
                    stack.push((path.join(&e.name)?, e.kind == EntryKind::Dir, false));
                }
            } else if is_dir {
                self.ftp.rmdir(&p).map_err(|e| map_ftp(e, &p))?;
            } else {
                self.ftp.rm(&p).map_err(|e| map_ftp(e, &p))?;
            }
        }
        Ok(())
    }

    fn set_mode(&mut self, dir: &VPath, name: &str, mode: u32) -> ftpcraft_vfs::Result<()> {
        let p = dir.join(name)?.to_string();
        self.ftp
            .site(format!("CHMOD {:o} {p}", mode & 0o7777))
            .map(|_| ())
            .map_err(|e| map_ftp(e, &p))
    }

    fn stat(&mut self, path: &VPath) -> ftpcraft_vfs::Result<Entry> {
        let (Some(parent), Some(name)) = (path.parent(), path.name()) else {
            return Ok(Entry {
                name: "/".into(),
                kind: EntryKind::Dir,
                size: 0,
                modified: None,
                mode: None,
                link_to_dir: false,
                hidden: false,
            });
        };
        self.find(&parent, name)?
            .ok_or_else(|| VfsError::NotFound(path.to_string()))
    }

    fn upload(
        &mut self,
        to: &VPath,
        offset: u64,
        src: &mut dyn std::io::Read,
        progress: Progress<'_>,
    ) -> ftpcraft_vfs::Result<u64> {
        let p = to.to_string();
        // Resume = append to what is already there.
        let stream = if offset > 0 {
            self.ftp.append_with_stream(&p)
        } else {
            self.ftp.put_with_stream(&p)
        };
        let mut stream = stream.map_err(|e| map_ftp(e, &p))?;
        let io = |e: std::io::Error| VfsError::Io(format!("{p}: {e}"));
        let mut buf = vec![0u8; CHUNK];
        let mut total = 0u64;
        loop {
            let n = src.read(&mut buf).map_err(io)?;
            if n == 0 {
                break;
            }
            std::io::Write::write_all(&mut stream, &buf[..n]).map_err(io)?;
            total += n as u64;
            if !progress(total) {
                let _ = self.ftp.abort(stream);
                return Err(VfsError::Aborted);
            }
        }
        std::io::Write::flush(&mut stream).map_err(io)?;
        stream.finish().map_err(|e| map_ftp(e, &p))?;
        Ok(total)
    }

    fn download(
        &mut self,
        from: &VPath,
        offset: u64,
        dst: &mut dyn std::io::Write,
        progress: Progress<'_>,
    ) -> ftpcraft_vfs::Result<u64> {
        let p = from.to_string();
        if offset > 0 {
            let off = usize::try_from(offset).map_err(|_| VfsError::Invalid("offset".into()))?;
            self.ftp.resume_transfer(off).map_err(|e| map_ftp(e, &p))?;
        }
        let mut stream = self.ftp.retr_as_stream(&p).map_err(|e| map_ftp(e, &p))?;
        let io = |e: std::io::Error| VfsError::Io(format!("{p}: {e}"));
        let mut buf = vec![0u8; CHUNK];
        let mut total = 0u64;
        loop {
            let n = std::io::Read::read(&mut stream, &mut buf).map_err(io)?;
            if n == 0 {
                break;
            }
            dst.write_all(&buf[..n]).map_err(io)?;
            total += n as u64;
            if !progress(total) {
                let _ = self.ftp.abort(stream);
                return Err(VfsError::Aborted);
            }
        }
        dst.flush().map_err(io)?;
        stream.finish().map_err(|e| map_ftp(e, &p))?;
        Ok(total)
    }
}
