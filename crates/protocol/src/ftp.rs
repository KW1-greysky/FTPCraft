//! FTP and FTPS (explicit `AUTH TLS`, or implicit on port 990) via `suppaftp`, as a
//! blocking [`Vfs`]. Passive mode, binary transfers, UTF-8 names.

use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::str::FromStr;
use std::sync::{Arc, Mutex};

use ftpcraft_core::{Entry, EntryKind, Protocol, VPath, validate_name};
use ftpcraft_vfs::{CHUNK, Listing, MAX_ENTRIES, Progress, Vfs, VfsError};
use suppaftp::list::{File, ListParser, PosixPexQuery};
use suppaftp::types::FileType;
use suppaftp::{FtpError, RustlsConnector, RustlsFtpStream, Status};

use crate::tls::{self, Verifier};
use crate::{Auth, CONNECT_TIMEOUT, ConnectError, ConnectSpec, OP_TIMEOUT};

/// Most entries removed by one recursive delete.
const MAX_DELETE: usize = 1_000_000;
/// Longest line of a directory listing we accept (real ones are far below 1 KiB).
const MAX_LIST_LINE: u64 = 64 * 1024;

pub struct FtpFs {
    ftp: RustlsFtpStream,
    home: VPath,
    label: String,
    mlsd: bool,
    /// (kind, fingerprint) of the TLS certificate; empty for plain FTP.
    pub server_identity: (String, String),
    /// Last folder listed by `find` (servers without MLST): a folder upload with resume asks
    /// for every file, and listing the folder each time made that quadratic. Dropped after
    /// [`FIND_CACHE_TTL`] and on every change we make.
    find_cache: Option<(VPath, std::time::Instant, Vec<Entry>)>,
}

/// How long `find` may reuse a folder listing.
const FIND_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(5);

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
        modified: jiff::Timestamp::try_from(f.modified()).ok(),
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
            find_cache: None,
        })
    }

    /// `LIST`/`MLSD` read line by line from the data connection, so a hostile server cannot
    /// make us hold more than `max` entries (the library's `list` collects everything first).
    /// Overlong lines end the listing as well. When cut short, the transfer is aborted.
    #[doc(hidden)]
    pub fn list_max(&mut self, dir: &VPath, max: usize) -> ftpcraft_vfs::Result<Listing> {
        use std::io::{BufRead, Read};
        let p = dir.to_string();
        let cmd = if self.mlsd {
            format!("MLSD {p}")
        } else {
            format!("LIST {p}")
        };
        let (_, stream) = self
            .ftp
            .custom_data_command(cmd, &[Status::AboutToSend, Status::AlreadyOpen])
            .map_err(|e| map_ftp(e, &p))?;
        let mut reader = std::io::BufReader::new(stream);
        let mut out = Listing {
            zoneless_times: !self.mlsd,
            ..Listing::default()
        };
        let mut line = Vec::new();
        let read = loop {
            line.clear();
            match (&mut reader).take(MAX_LIST_LINE).read_until(b'\n', &mut line) {
                Ok(0) => break Ok(()),
                Ok(_) => {}
                Err(e) => break Err(VfsError::Io(format!("{p}: {e}"))),
            }
            if !line.ends_with(b"\n") && line.len() as u64 >= MAX_LIST_LINE {
                out.truncated = true;
                break Ok(());
            }
            let text = String::from_utf8_lossy(&line);
            let text = text.trim_end_matches(['\r', '\n']);
            if text.is_empty() {
                continue;
            }
            if out.entries.len() >= max {
                out.truncated = true;
                break Ok(());
            }
            let parsed = if self.mlsd {
                ListParser::parse_mlsd(text)
            } else {
                File::from_str(text)
            };
            let Ok(f) = parsed else { continue };
            let name = f.name().to_string();
            if name == "." || name == ".." || validate_name(&name).is_err() {
                continue;
            }
            out.entries.push(entry(&f));
        };
        // Close the data connection and read exactly one completion reply: 226 if the server
        // had already sent everything, 426 if we cut it off. (ABOR is not used here: after a
        // complete listing the server answers it with a second reply, and the control
        // connection would be one reply out of step from then on.)
        let finished = reader.into_inner().finish();
        if !out.truncated && read.is_ok() {
            finished.map_err(|e| map_ftp(e, &p))?;
        }
        read.map(|()| out)
    }

    fn find(&mut self, dir: &VPath, name: &str) -> ftpcraft_vfs::Result<Option<Entry>> {
        let fresh = matches!(&self.find_cache, Some((d, at, _)) if d == dir && at.elapsed() < FIND_CACHE_TTL);
        if !fresh {
            let entries = self.list(dir)?.entries;
            self.find_cache = Some((dir.clone(), std::time::Instant::now(), entries));
        }
        Ok(self
            .find_cache
            .as_ref()
            .and_then(|(_, _, entries)| entries.iter().find(|e| e.name == name).cloned()))
    }

    fn upload_stream(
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

    /// Does `dir/name` exist? `MLST` when the server has it, else the (cached) folder listing.
    fn lookup(&mut self, dir: &VPath, name: &str) -> ftpcraft_vfs::Result<Option<Entry>> {
        match self.mlst(&dir.join(name)?, name) {
            Some(Ok(e)) => Ok(Some(e)),
            Some(Err(VfsError::NotFound(_))) => Ok(None),
            Some(Err(e)) => Err(e),
            None => self.find(dir, name),
        }
    }

    /// After we changed something on the server. A finished upload with a known size updates
    /// the cached entry (so resumed folder uploads stay linear); anything else drops the cache,
    /// so a later `stat` never sees an old size (resuming from a wrong offset would corrupt
    /// the file).
    fn changed(&mut self, path: Option<(&VPath, u64)>) {
        let Some((path, size)) = path else {
            self.find_cache = None;
            return;
        };
        let (Some(parent), Some(name)) = (path.parent(), path.name()) else {
            self.find_cache = None;
            return;
        };
        match &mut self.find_cache {
            Some((d, _, entries)) if *d == parent => match entries.iter_mut().find(|e| e.name == name) {
                Some(e) => e.size = size,
                None => entries.push(Entry {
                    name: name.to_string(),
                    kind: EntryKind::File,
                    size,
                    modified: Some(jiff::Timestamp::now()),
                    mode: None,
                    link_to_dir: false,
                    hidden: false,
                }),
            },
            _ => {}
        }
    }

    /// One path via `MLST` (RFC 3659), if the server has it: no folder listing needed.
    /// `None` = not available or not understood (then the caller lists the folder).
    fn mlst(&mut self, path: &VPath, name: &str) -> Option<ftpcraft_vfs::Result<Entry>> {
        if !self.mlsd {
            return None;
        }
        let p = path.to_string();
        match self.ftp.mlst(Some(&p)) {
            Ok(line) => {
                let f = ListParser::parse_mlst(&line).ok()?;
                let mut e = entry(&f);
                e.name = name.to_string();
                Some(Ok(e))
            }
            Err(FtpError::UnexpectedResponse(r)) if r.status == Status::FileUnavailable => {
                Some(Err(VfsError::NotFound(p)))
            }
            Err(_) => None,
        }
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
        self.list_max(dir, MAX_ENTRIES)
    }

    fn mkdir(&mut self, dir: &VPath, name: &str) -> ftpcraft_vfs::Result<()> {
        let p = dir.join(name)?.to_string();
        if self.lookup(dir, name)?.is_some() {
            return Err(VfsError::AlreadyExists(p));
        }
        let r = self.ftp.mkdir(&p).map(|_| ()).map_err(|e| map_ftp(e, &p));
        self.changed(None);
        r
    }

    fn rename(&mut self, dir: &VPath, from: &str, to: &str) -> ftpcraft_vfs::Result<()> {
        let a = dir.join(from)?.to_string();
        let b = dir.join(to)?.to_string();
        // Never overwrite silently.
        if self.lookup(dir, to)?.is_some() {
            return Err(VfsError::AlreadyExists(b));
        }
        let r = self.ftp.rename(&a, &b).map_err(|e| map_ftp(e, &a));
        self.changed(None);
        r
    }

    fn remove(&mut self, dir: &VPath, name: &str) -> ftpcraft_vfs::Result<()> {
        self.changed(None);
        let Some(top) = self.lookup(dir, name)? else {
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

    fn remove_one(&mut self, dir: &VPath, name: &str, is_dir: bool) -> ftpcraft_vfs::Result<()> {
        let p = dir.join(name)?.to_string();
        self.changed(None);
        let r = if is_dir { self.ftp.rmdir(&p) } else { self.ftp.rm(&p) };
        r.map_err(|e| map_ftp(e, &p))
    }

    fn set_mode(&mut self, dir: &VPath, name: &str, mode: u32) -> ftpcraft_vfs::Result<()> {
        let p = dir.join(name)?.to_string();
        self.changed(None);
        self.ftp
            .site(format!("CHMOD {:o} {p}", mode & 0o7777))
            .map(|_| ())
            .map_err(|e| map_ftp(e, &p))
    }

    fn keepalive(&mut self) -> ftpcraft_vfs::Result<()> {
        self.ftp.noop().map_err(|e| map_ftp(e, "NOOP"))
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
        if let Some(r) = self.mlst(path, name) {
            return r;
        }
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
        let r = self.upload_stream(to, offset, src, progress);
        match &r {
            // The new size is exactly known.
            Ok(n) => self.changed(Some((to, offset + n))),
            // Unknown how much arrived: the next stat must ask the server.
            Err(_) => self.changed(None),
        }
        r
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
