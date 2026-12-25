//! SFTP over SSH (`russh` + `russh-sftp`), wrapped as a blocking [`Vfs`].

use std::future::Future;
use std::sync::{Arc, Mutex};

use ftpcraft_core::{Entry, EntryKind, VPath, validate_name};
use ftpcraft_vfs::{CHUNK, Listing, MAX_ENTRIES, Progress, Vfs, VfsError};
use russh::client;
use russh::keys::{HashAlg, PrivateKeyWithHashAlg, PublicKeyOrCertificate};
use russh_sftp::client::error::Error as SftpError;
use russh_sftp::client::{RawSftpSession, SftpSession};
use russh_sftp::protocol::OpenFlags;
use russh_sftp::protocol::{FileAttributes, StatusCode};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::runtime::Runtime;

use crate::{Auth, CONNECT_TIMEOUT, ConnectError, ConnectSpec, OP_TIMEOUT};

/// Most entries removed by one recursive delete.
const MAX_DELETE: usize = 1_000_000;
/// Symlinks per listing whose target we check (is it a folder?).
const MAX_LINK_CHECKS: usize = 1_000;
/// Symlink target checks in flight at once.
const LINK_CHECKS_PARALLEL: usize = 32;

type Seen = Arc<Mutex<Option<(String, String)>>>;

struct Client {
    known: Option<String>,
    accept: Option<String>,
    /// (key type, fingerprint) the server presented.
    seen: Seen,
}

impl client::Handler for Client {
    type Error = russh::Error;

    async fn check_server_key(&mut self, key: &PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        let (key_type, fp) = match key {
            PublicKeyOrCertificate::PublicKey { key, .. } => (
                key.algorithm().to_string(),
                key.fingerprint(HashAlg::Sha256).to_string(),
            ),
            PublicKeyOrCertificate::Certificate(c) => (
                c.algorithm().to_string(),
                c.public_key().fingerprint(HashAlg::Sha256).to_string(),
            ),
        };
        if let Ok(mut s) = self.seen.lock() {
            *s = Some((key_type, fp.clone()));
        }
        // Only a stored key or the exact key the user just confirmed is accepted.
        Ok(self.known.as_deref() == Some(fp.as_str())
            || (self.known.is_none() && self.accept.as_deref() == Some(fp.as_str())))
    }
}

pub struct SftpFs {
    rt: Runtime,
    // Keeps the SSH connection open as long as the file system lives.
    handle: client::Handle<Client>,
    sftp: SftpSession,
    /// Second SFTP channel on the same connection, for listings: its low-level READDIR lets us
    /// stop at [`MAX_ENTRIES`] (the high-level `read_dir` collects everything a server sends)
    /// and ask for symlink targets in parallel. `None` until first used; `Some(None)` if the
    /// server allows only one channel (then the high-level path is used).
    lister: Option<Option<Arc<RawSftpSession>>>,
    home: VPath,
    label: String,
    /// Key type and fingerprint of the server, for display and `known_hosts`.
    pub host_key: (String, String),
}

fn map_sftp(e: SftpError, what: &str) -> VfsError {
    match e {
        SftpError::Status(st) => match st.status_code {
            StatusCode::NoSuchFile => VfsError::NotFound(what.to_string()),
            StatusCode::PermissionDenied => VfsError::PermissionDenied(what.to_string()),
            StatusCode::OpUnsupported => VfsError::Unsupported("operation"),
            _ if st.error_message.is_empty() => VfsError::Io(format!("{what}: {:?}", st.status_code)),
            _ => VfsError::Io(format!("{what}: {}", st.error_message)),
        },
        SftpError::Timeout => VfsError::Io(format!("{what}: timed out")),
        other => VfsError::Io(format!("{what}: {other}")),
    }
}

fn entry(name: String, attrs: &FileAttributes, link_to_dir: bool) -> Entry {
    let kind = if attrs.is_symlink() {
        EntryKind::Symlink
    } else if attrs.is_dir() {
        EntryKind::Dir
    } else {
        EntryKind::File
    };
    Entry {
        name,
        kind,
        size: if kind == EntryKind::File {
            attrs.size.unwrap_or(0)
        } else {
            0
        },
        modified: attrs
            .mtime
            .and_then(|t| jiff::Timestamp::from_second(i64::from(t)).ok()),
        mode: attrs.permissions.map(|p| p & 0o7777),
        link_to_dir,
        hidden: false,
    }
}

impl SftpFs {
    /// Connect, check the host key, log in and open the SFTP subsystem.
    pub fn connect(spec: &ConnectSpec) -> Result<Self, ConnectError> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| ConnectError::Network(e.to_string()))?;
        let seen: Seen = Arc::new(Mutex::new(None));
        let handler = Client {
            known: spec.known_fingerprint.clone(),
            accept: spec.accept_fingerprint.clone(),
            seen: seen.clone(),
        };
        let result = rt.block_on(async {
            tokio::time::timeout(CONNECT_TIMEOUT, connect_inner(spec, handler))
                .await
                .unwrap_or(Err(ConnectError::Timeout))
        });
        let host_key = seen.lock().ok().and_then(|s| s.clone());
        match result {
            Ok((handle, sftp, home)) => Ok(Self {
                rt,
                handle,
                sftp,
                lister: None,
                home,
                label: format!("sftp://{}@{}:{}", spec.user, spec.host, spec.port),
                host_key: host_key.unwrap_or_default(),
            }),
            // A rejected key shows up as a generic error; classify it from what we saw.
            Err(e) => match host_key {
                Some((key_type, fp)) if !accepted(spec, &fp) => Err(match &spec.known_fingerprint {
                    Some(expected) => ConnectError::HostKeyChanged {
                        key_type,
                        expected: expected.clone(),
                        got: fp,
                    },
                    None => ConnectError::HostKeyUnknown {
                        key_type,
                        fingerprint: fp,
                    },
                }),
                _ => Err(e),
            },
        }
    }

    /// Whether listings run on their own, limited channel (for tests and diagnostics).
    pub fn has_listing_channel(&mut self) -> bool {
        self.lister().is_some()
    }

    /// [`Vfs::list`] with another entry limit than [`MAX_ENTRIES`] (tests).
    #[doc(hidden)]
    pub fn list_max(&mut self, dir: &VPath, max: usize) -> ftpcraft_vfs::Result<Listing> {
        let path = dir.to_string();
        let raw = self.lister();
        let sftp = &self.sftp;
        self.run(&path, async {
            let mut truncated = false;
            let mut items: Vec<(String, FileAttributes)> = Vec::new();
            match &raw {
                // Read packet by packet and stop at the limit: a hostile server cannot make us
                // hold more than `max` entries (+ one packet) in memory.
                Some(raw) => {
                    let handle = raw.opendir(path.clone()).await?.handle;
                    let result = loop {
                        match raw.readdir(handle.clone()).await {
                            Ok(name) => {
                                for f in name.files {
                                    if items.len() >= max {
                                        truncated = true;
                                        break;
                                    }
                                    items.push((f.filename.to_string(), f.attrs));
                                }
                                if truncated {
                                    break Ok(());
                                }
                            }
                            Err(SftpError::Status(st)) if st.status_code == StatusCode::Eof => break Ok(()),
                            Err(e) => break Err(e),
                        }
                    };
                    let _ = raw.close(handle).await;
                    result?;
                }
                // Server allows only one channel: the library collects the whole folder.
                None => {
                    for e in sftp.read_dir(path.clone()).await? {
                        if items.len() >= max {
                            truncated = true;
                            break;
                        }
                        items.push((e.file_name().to_string(), e.metadata()));
                    }
                }
            }
            items.retain(|(name, _)| name != "." && name != ".." && validate_name(name).is_ok());

            // Symlinks: is the target a folder (then it opens like one)? Asked in parallel.
            let base = path.trim_end_matches('/').to_string();
            let links: Vec<usize> = items
                .iter()
                .enumerate()
                .filter(|(_, (_, a))| a.is_symlink())
                .map(|(i, _)| i)
                .take(MAX_LINK_CHECKS)
                .collect();
            let mut to_dir = vec![false; items.len()];
            match &raw {
                Some(raw) => {
                    for chunk in links.chunks(LINK_CHECKS_PARALLEL) {
                        let mut set = tokio::task::JoinSet::new();
                        for &i in chunk {
                            let raw = raw.clone();
                            let target = format!("{base}/{}", items[i].0);
                            set.spawn(async move { (i, raw.stat(target).await.map(|a| a.attrs.is_dir())) });
                        }
                        while let Some(Ok((i, r))) = set.join_next().await {
                            to_dir[i] = r.unwrap_or(false);
                        }
                    }
                }
                None => {
                    for &i in &links {
                        let target = format!("{base}/{}", items[i].0);
                        to_dir[i] = sftp.metadata(target).await.map(|m| m.is_dir()).unwrap_or(false);
                    }
                }
            }
            let entries = items
                .into_iter()
                .zip(to_dir)
                .map(|((name, attrs), dir)| entry(name, &attrs, dir))
                .collect();
            Ok(Listing {
                entries,
                truncated,
                zoneless_times: false,
            })
        })
    }

    /// The listing channel, opened on first use.
    fn lister(&mut self) -> Option<Arc<RawSftpSession>> {
        if self.lister.is_none() {
            let handle = &self.handle;
            let opened = self.rt.block_on(async {
                tokio::time::timeout(OP_TIMEOUT, async {
                    let channel = handle.channel_open_session().await.ok()?;
                    channel.request_subsystem(true, "sftp").await.ok()?;
                    let raw = RawSftpSession::new(channel.into_stream());
                    raw.init().await.ok()?;
                    Some(Arc::new(raw))
                })
                .await
                .ok()
                .flatten()
            });
            self.lister = Some(opened);
        }
        self.lister.clone().flatten()
    }

    fn run<T>(&self, what: &str, fut: impl Future<Output = Result<T, SftpError>>) -> ftpcraft_vfs::Result<T> {
        self.rt.block_on(async {
            match tokio::time::timeout(OP_TIMEOUT, fut).await {
                Ok(r) => r.map_err(|e| map_sftp(e, what)),
                Err(_) => Err(VfsError::Io(format!("{what}: timed out"))),
            }
        })
    }

    async fn remove_tree(sftp: &SftpSession, path: String) -> Result<(), SftpError> {
        // Iterative post-order walk: no recursion depth to blow up on hostile trees.
        let mut stack = vec![(path, false)];
        let mut count = 0usize;
        while let Some((p, expanded)) = stack.pop() {
            count += 1;
            if count > MAX_DELETE {
                return Err(SftpError::UnexpectedBehavior("too many entries".into()));
            }
            let meta = sftp.symlink_metadata(p.clone()).await?;
            if meta.is_dir() && !expanded {
                stack.push((p.clone(), true));
                for e in sftp.read_dir(p.clone()).await? {
                    let name = e.file_name().to_string();
                    if name != "." && name != ".." && validate_name(&name).is_ok() {
                        stack.push((format!("{}/{name}", p.trim_end_matches('/')), false));
                    }
                }
            } else if meta.is_dir() {
                sftp.remove_dir(p).await?;
            } else {
                sftp.remove_file(p).await?;
            }
        }
        Ok(())
    }
}

fn accepted(spec: &ConnectSpec, fp: &str) -> bool {
    spec.known_fingerprint.as_deref() == Some(fp)
        || (spec.known_fingerprint.is_none() && spec.accept_fingerprint.as_deref() == Some(fp))
}

/// Try every key of the running SSH agent.
async fn agent_auth(handle: &mut client::Handle<Client>, user: &str) -> Result<client::AuthResult, ConnectError> {
    #[cfg(unix)]
    let agent = russh::keys::agent::client::AgentClient::connect_env().await;
    #[cfg(windows)]
    let agent = russh::keys::agent::client::AgentClient::connect_named_pipe(r"\\.\pipe\openssh-ssh-agent").await;
    let mut agent = match agent {
        Ok(a) => a,
        Err(e) => return Err(ConnectError::Agent(e.to_string())),
    };
    let ids = agent
        .request_identities()
        .await
        .map_err(|e| ConnectError::Agent(e.to_string()))?;
    if ids.is_empty() {
        return Err(ConnectError::Agent("the agent has no keys".into()));
    }
    let hash = handle.best_supported_rsa_hash().await.ok().flatten().flatten();
    let mut last = client::AuthResult::Failure {
        remaining_methods: russh::MethodSet::empty(),
        partial_success: false,
    };
    for id in ids {
        let key = id.public_key().into_owned();
        if let Ok(r) = handle.authenticate_publickey_with(user, key, hash, &mut agent).await {
            if r.success() {
                return Ok(r);
            }
            last = r;
        }
    }
    Ok(last)
}

async fn connect_inner(
    spec: &ConnectSpec,
    handler: Client,
) -> Result<(client::Handle<Client>, SftpSession, VPath), ConnectError> {
    let config = Arc::new(client::Config {
        keepalive_interval: Some(std::time::Duration::from_secs(30)),
        keepalive_max: 3,
        ..Default::default()
    });
    let mut handle = client::connect(config, (spec.host.as_str(), spec.port), handler)
        .await
        .map_err(|e| ConnectError::Network(e.to_string()))?;
    let proto = |e: russh::Error| ConnectError::Protocol(e.to_string());
    let auth = match &spec.auth {
        Auth::Password(pw) => handle.authenticate_password(&spec.user, pw).await.map_err(proto)?,
        Auth::Agent => agent_auth(&mut handle, &spec.user).await?,
        Auth::KeyFile { path, passphrase } => {
            let key = crate::keys::load(path, passphrase.as_deref())?;
            let hash = handle.best_supported_rsa_hash().await.ok().flatten().flatten();
            handle
                .authenticate_publickey(&spec.user, PrivateKeyWithHashAlg::new(Arc::new(key), hash))
                .await
                .map_err(proto)?
        }
    };
    if let client::AuthResult::Failure { remaining_methods, .. } = auth {
        return Err(ConnectError::AuthFailed {
            methods: vec![format!("{remaining_methods:?}")],
        });
    }
    let channel = handle
        .channel_open_session()
        .await
        .map_err(|e| ConnectError::Protocol(e.to_string()))?;
    channel
        .request_subsystem(true, "sftp")
        .await
        .map_err(|e| ConnectError::Protocol(e.to_string()))?;
    let sftp = SftpSession::new(channel.into_stream())
        .await
        .map_err(|e| ConnectError::Protocol(e.to_string()))?;
    let home = sftp
        .canonicalize(".")
        .await
        .map(|p| p.to_string())
        .unwrap_or_else(|_| "/".into());
    Ok((handle, sftp, VPath::parse(&home).unwrap_or_default()))
}

impl Vfs for SftpFs {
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
        let sftp = &self.sftp;
        self.run(&p, async { sftp.create_dir(p.clone()).await })
    }

    fn create_file(&mut self, dir: &VPath, name: &str) -> ftpcraft_vfs::Result<()> {
        validate_name(name)?;
        let p = dir.join(name)?.to_string();
        let sftp = &self.sftp;
        // Checked first for a clear message; EXCLUDE makes the server refuse a file that
        // appeared in between.
        if self.run(&p, async { sftp.try_exists(p.clone()).await })? {
            return Err(VfsError::AlreadyExists(p));
        }
        let flags = OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::EXCLUDE;
        self.rt.block_on(async {
            let mut file = tokio::time::timeout(OP_TIMEOUT, sftp.open_with_flags(p.clone(), flags))
                .await
                .map_err(|_| VfsError::Io(format!("{p}: timed out")))?
                .map_err(|e| map_sftp(e, &p))?;
            tokio::time::timeout(OP_TIMEOUT, file.shutdown())
                .await
                .map_err(|_| VfsError::Io(format!("{p}: timed out")))?
                .map_err(|e| VfsError::Io(format!("{p}: {e}")))
        })
    }

    fn rename(&mut self, dir: &VPath, from: &str, to: &str) -> ftpcraft_vfs::Result<()> {
        let a = dir.join(from)?.to_string();
        let b = dir.join(to)?.to_string();
        let sftp = &self.sftp;
        // Never overwrite silently.
        if self.run(&b, async { sftp.try_exists(b.clone()).await })? {
            return Err(VfsError::AlreadyExists(b));
        }
        self.run(&a, async { sftp.rename(a.clone(), b.clone()).await })
    }

    fn remove(&mut self, dir: &VPath, name: &str) -> ftpcraft_vfs::Result<()> {
        let p = dir.join(name)?.to_string();
        let sftp = &self.sftp;
        self.run(&p, Self::remove_tree(sftp, p.clone()))
    }

    fn remove_one(&mut self, dir: &VPath, name: &str, is_dir: bool) -> ftpcraft_vfs::Result<()> {
        let p = dir.join(name)?.to_string();
        let sftp = &self.sftp;
        self.run(&p, async {
            if is_dir {
                sftp.remove_dir(p.clone()).await
            } else {
                sftp.remove_file(p.clone()).await
            }
        })
    }

    fn is_link(&mut self, path: &VPath) -> ftpcraft_vfs::Result<bool> {
        let p = path.to_string();
        let sftp = &self.sftp;
        self.run(&p, async { Ok(sftp.symlink_metadata(p.clone()).await?.is_symlink()) })
    }

    fn set_mode(&mut self, dir: &VPath, name: &str, mode: u32) -> ftpcraft_vfs::Result<()> {
        let p = dir.join(name)?.to_string();
        let sftp = &self.sftp;
        let attrs = FileAttributes {
            permissions: Some(mode & 0o7777),
            ..FileAttributes::empty()
        };
        self.run(&p, async { sftp.set_metadata(p.clone(), attrs).await })
    }

    fn stat(&mut self, path: &VPath) -> ftpcraft_vfs::Result<Entry> {
        let p = path.to_string();
        let sftp = &self.sftp;
        let attrs = self.run(&p, async { sftp.symlink_metadata(p.clone()).await })?;
        Ok(entry(path.name().unwrap_or("/").to_string(), &attrs, false))
    }

    /// A real SFTP round trip. (The runtime only runs inside `block_on`, so the SSH
    /// keepalive configured at connect is not sent between operations on its own.)
    fn keepalive(&mut self) -> ftpcraft_vfs::Result<()> {
        let sftp = &self.sftp;
        self.run("keepalive", async { sftp.canonicalize(".").await })
            .map(|_| ())
    }

    fn upload(
        &mut self,
        to: &VPath,
        offset: u64,
        src: &mut dyn std::io::Read,
        progress: Progress<'_>,
    ) -> ftpcraft_vfs::Result<u64> {
        let p = to.to_string();
        let sftp = &self.sftp;
        let io = |e: std::io::Error| VfsError::Io(format!("{p}: {e}"));
        self.rt.block_on(async {
            let flags = if offset == 0 {
                OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::TRUNCATE
            } else {
                OpenFlags::WRITE | OpenFlags::CREATE
            };
            let mut file = sftp
                .open_with_flags(p.clone(), flags)
                .await
                .map_err(|e| map_sftp(e, &p))?;
            if offset > 0 {
                file.seek(std::io::SeekFrom::Start(offset)).await.map_err(io)?;
            }
            let mut buf = vec![0u8; CHUNK];
            let mut total = 0u64;
            loop {
                let n = src.read(&mut buf).map_err(io)?;
                if n == 0 {
                    break;
                }
                tokio::time::timeout(OP_TIMEOUT, file.write_all(&buf[..n]))
                    .await
                    .map_err(|_| VfsError::Io(format!("{p}: timed out")))?
                    .map_err(io)?;
                total += n as u64;
                if !progress(total) {
                    let _ = file.shutdown().await;
                    return Err(VfsError::Aborted);
                }
            }
            file.shutdown().await.map_err(io)?;
            Ok(total)
        })
    }

    fn download(
        &mut self,
        from: &VPath,
        offset: u64,
        dst: &mut dyn std::io::Write,
        progress: Progress<'_>,
    ) -> ftpcraft_vfs::Result<u64> {
        let p = from.to_string();
        let sftp = &self.sftp;
        let io = |e: std::io::Error| VfsError::Io(format!("{p}: {e}"));
        self.rt.block_on(async {
            let mut file = sftp
                .open_with_flags(p.clone(), OpenFlags::READ)
                .await
                .map_err(|e| map_sftp(e, &p))?;
            if offset > 0 {
                file.seek(std::io::SeekFrom::Start(offset)).await.map_err(io)?;
            }
            let mut buf = vec![0u8; CHUNK];
            let mut total = 0u64;
            loop {
                let n = tokio::time::timeout(OP_TIMEOUT, file.read(&mut buf))
                    .await
                    .map_err(|_| VfsError::Io(format!("{p}: timed out")))?
                    .map_err(io)?;
                if n == 0 {
                    break;
                }
                dst.write_all(&buf[..n]).map_err(io)?;
                total += n as u64;
                if !progress(total) {
                    return Err(VfsError::Aborted);
                }
            }
            dst.flush().map_err(io)?;
            Ok(total)
        })
    }
}
