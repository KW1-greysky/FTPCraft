//! A small SSH + SFTP server for tests (feature `test-server`). It serves a local folder,
//! accepts user `test` with password `secret` or the key in `client_ed25519`.
//!
//! The keys in this folder were generated with `ssh-keygen` for FTPCraft's tests only;
//! they protect nothing. The `.ppk` files are the same two client keys converted with
//! PuTTYgen 0.83 (format 3, and `_v2` for format 2; passphrase `geheim` as above).

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use ftpcraft_core::VPath;

pub mod ftp;
use russh::keys::HashAlg;
use russh::server::{Auth, ChannelOpenHandle, Msg, Server as _, Session, VerifiedPublicKey};
use russh::{Channel, ChannelId};
use russh_sftp::protocol::{
    Attrs, Data, File, FileAttributes, Handle, Name, OpenFlags, SftpHandle, SftpString, Status, StatusCode,
};
use tokio::sync::Mutex;

pub const USER: &str = "test";
pub const PASSWORD: &str = "secret";
const SERVER_KEY: &str = include_str!("server_ed25519");
const CLIENT_PUB: &str = include_str!("client_ed25519.pub");
const CLIENT_PP_PUB: &str = include_str!("client_pp_ed25519.pub");

/// Path of a test client key file (`client_ed25519` or `client_pp_ed25519`, passphrase `geheim`).
pub fn key_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src/testing").join(name)
}

pub struct TestServer {
    pub port: u16,
    /// `SHA256:…` of the server key.
    pub fingerprint: String,
    pub key_type: String,
    _runtime: tokio::runtime::Runtime,
}

/// Start a server for `root` on a free port of 127.0.0.1.
pub fn start(root: &Path) -> Option<TestServer> {
    start_on(root, 0)
}

/// Like [`start`], but every write takes `delay` (to test pausing mid-transfer).
pub fn start_slow(root: &Path, delay: Duration) -> Option<TestServer> {
    start_inner(root, 0, delay)
}

/// Start a server for `root` on `port` of 127.0.0.1 (0 = any free port).
pub fn start_on(root: &Path, port: u16) -> Option<TestServer> {
    start_inner(root, port, Duration::ZERO)
}

fn start_inner(root: &Path, port: u16, delay: Duration) -> Option<TestServer> {
    let key = russh::keys::decode_secret_key(SERVER_KEY, None).ok()?;
    let fingerprint = key.public_key().fingerprint(HashAlg::Sha256).to_string();
    let key_type = key.algorithm().to_string();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .ok()?;
    let listener = rt.block_on(tokio::net::TcpListener::bind(("127.0.0.1", port))).ok()?;
    let port = listener.local_addr().ok()?.port();
    let config = Arc::new(russh::server::Config {
        auth_rejection_time: Duration::from_millis(10),
        auth_rejection_time_initial: Some(Duration::ZERO),
        keys: vec![key],
        ..Default::default()
    });
    let root = root.to_path_buf();
    rt.spawn(async move {
        let mut server = Server { root, delay };
        let _ = server.run_on_socket(config, &listener).await;
    });
    Some(TestServer {
        port,
        fingerprint,
        key_type,
        _runtime: rt,
    })
}

fn allowed_keys() -> Vec<russh::keys::PublicKey> {
    [CLIENT_PUB, CLIENT_PP_PUB]
        .iter()
        .filter_map(|k| russh::keys::PublicKey::from_openssh(k.trim()).ok())
        .collect()
}

#[derive(Clone)]
struct Server {
    root: PathBuf,
    delay: Duration,
}

impl russh::server::Server for Server {
    type Handler = Ssh;

    fn new_client(&mut self, _: Option<SocketAddr>) -> Ssh {
        Ssh {
            delay: self.delay,
            root: self.root.clone(),
            channels: Arc::new(Mutex::new(HashMap::new())),
        }
    }
}

struct Ssh {
    delay: Duration,
    root: PathBuf,
    channels: Arc<Mutex<HashMap<ChannelId, Channel<Msg>>>>,
}

impl russh::server::Handler for Ssh {
    type Error = russh::Error;

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        Ok(if user == USER && password == PASSWORD {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }

    async fn auth_publickey(&mut self, user: &str, key: VerifiedPublicKey<'_>) -> Result<Auth, Self::Error> {
        let ok = user == USER && allowed_keys().iter().any(|k| k.key_data() == key.public_key.key_data());
        Ok(if ok { Auth::Accept } else { Auth::reject() })
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        self.channels.lock().await.insert(channel.id(), channel);
        reply.accept().await;
        Ok(())
    }

    async fn channel_eof(&mut self, channel: ChannelId, session: &mut Session) -> Result<(), Self::Error> {
        session.close(channel)?;
        Ok(())
    }

    async fn subsystem_request(&mut self, id: ChannelId, name: &str, session: &mut Session) -> Result<(), Self::Error> {
        let channel = self.channels.lock().await.remove(&id);
        match channel {
            Some(channel) if name == "sftp" => {
                session.channel_success(id)?;
                let handler = Sftp {
                    root: self.root.clone(),
                    dirs: HashMap::new(),
                    files: HashMap::new(),
                    next: 0,
                    delay: self.delay,
                };
                russh_sftp::server::run(channel.into_stream(), handler).await;
            }
            _ => session.channel_failure(id)?,
        }
        Ok(())
    }
}

struct Sftp {
    root: PathBuf,
    /// Open directory handles: path, already listed.
    dirs: HashMap<String, (PathBuf, bool)>,
    files: HashMap<String, std::fs::File>,
    next: u64,
    delay: Duration,
}

fn ok(id: u32) -> Status {
    Status {
        id,
        status_code: StatusCode::Ok,
        error_message: "Ok".into(),
        language_tag: "en-US".into(),
    }
}

fn io(e: std::io::Error) -> StatusCode {
    match e.kind() {
        std::io::ErrorKind::NotFound => StatusCode::NoSuchFile,
        std::io::ErrorKind::PermissionDenied => StatusCode::PermissionDenied,
        _ => StatusCode::Failure,
    }
}

impl Sftp {
    /// Map an SFTP path into the served folder; `..` can't escape it.
    fn local(&self, p: &SftpString) -> Result<PathBuf, StatusCode> {
        let vp = VPath::parse(p.as_str()).map_err(|_| StatusCode::BadMessage)?;
        let mut out = self.root.clone();
        out.extend(vp.segments());
        Ok(out)
    }
}

impl russh_sftp::server::Handler for Sftp {
    type Error = StatusCode;

    fn unimplemented(&self) -> Self::Error {
        StatusCode::OpUnsupported
    }

    async fn realpath(&mut self, id: u32, path: SftpString) -> Result<Name, Self::Error> {
        let vp = VPath::parse(path.as_str()).map_err(|_| StatusCode::BadMessage)?;
        Ok(Name {
            id,
            files: vec![File::new(vp.to_string(), FileAttributes::empty())],
        })
    }

    async fn opendir(&mut self, id: u32, path: SftpString) -> Result<Handle, Self::Error> {
        let local = self.local(&path)?;
        if !local.is_dir() {
            return Err(StatusCode::NoSuchFile);
        }
        self.next += 1;
        let h = format!("d{}", self.next);
        self.dirs.insert(h.clone(), (local, false));
        Ok(Handle { id, handle: h.into() })
    }

    async fn readdir(&mut self, id: u32, handle: SftpHandle) -> Result<Name, Self::Error> {
        let key = String::from_utf8_lossy(handle.as_bytes()).to_string();
        let Some((dir, done)) = self.dirs.get_mut(&key) else {
            return Err(StatusCode::Failure);
        };
        if *done {
            return Err(StatusCode::Eof);
        }
        *done = true;
        let mut files = Vec::new();
        for e in std::fs::read_dir(&*dir).map_err(io)?.flatten() {
            if let Ok(meta) = std::fs::symlink_metadata(e.path()) {
                files.push(File::new(
                    e.file_name().to_string_lossy().to_string(),
                    FileAttributes::from(&meta),
                ));
            }
        }
        Ok(Name { id, files })
    }

    async fn open(
        &mut self,
        id: u32,
        filename: SftpString,
        flags: OpenFlags,
        _attrs: FileAttributes,
    ) -> Result<Handle, Self::Error> {
        let path = self.local(&filename)?;
        let opts: std::fs::OpenOptions = flags.into();
        let file = opts.open(path).map_err(io)?;
        self.next += 1;
        let h = format!("f{}", self.next);
        self.files.insert(h.clone(), file);
        Ok(Handle { id, handle: h.into() })
    }

    async fn read(&mut self, id: u32, handle: SftpHandle, offset: u64, len: u32) -> Result<Data, Self::Error> {
        use std::io::{Read, Seek, SeekFrom};
        let f = self
            .files
            .get_mut(String::from_utf8_lossy(handle.as_bytes()).as_ref())
            .ok_or(StatusCode::Failure)?;
        f.seek(SeekFrom::Start(offset)).map_err(io)?;
        let mut buf = vec![0u8; len.min(256 * 1024) as usize];
        let n = f.read(&mut buf).map_err(io)?;
        if n == 0 {
            return Err(StatusCode::Eof);
        }
        buf.truncate(n);
        Ok(Data { id, data: buf })
    }

    async fn write(&mut self, id: u32, handle: SftpHandle, offset: u64, data: Vec<u8>) -> Result<Status, Self::Error> {
        use std::io::{Seek, SeekFrom, Write};
        if !self.delay.is_zero() {
            tokio::time::sleep(self.delay).await;
        }
        let f = self
            .files
            .get_mut(String::from_utf8_lossy(handle.as_bytes()).as_ref())
            .ok_or(StatusCode::Failure)?;
        f.seek(SeekFrom::Start(offset)).map_err(io)?;
        f.write_all(&data).map_err(io)?;
        Ok(ok(id))
    }

    async fn fstat(&mut self, id: u32, handle: SftpHandle) -> Result<Attrs, Self::Error> {
        let f = self
            .files
            .get(String::from_utf8_lossy(handle.as_bytes()).as_ref())
            .ok_or(StatusCode::Failure)?;
        let meta = f.metadata().map_err(io)?;
        Ok(Attrs {
            id,
            attrs: FileAttributes::from(&meta),
        })
    }

    async fn close(&mut self, id: u32, handle: SftpHandle) -> Result<Status, Self::Error> {
        self.files.remove(String::from_utf8_lossy(handle.as_bytes()).as_ref());
        self.dirs
            .remove(&String::from_utf8_lossy(handle.as_bytes()).to_string());
        Ok(ok(id))
    }

    async fn stat(&mut self, id: u32, path: SftpString) -> Result<Attrs, Self::Error> {
        let meta = std::fs::metadata(self.local(&path)?).map_err(io)?;
        Ok(Attrs {
            id,
            attrs: FileAttributes::from(&meta),
        })
    }

    async fn lstat(&mut self, id: u32, path: SftpString) -> Result<Attrs, Self::Error> {
        let meta = std::fs::symlink_metadata(self.local(&path)?).map_err(io)?;
        Ok(Attrs {
            id,
            attrs: FileAttributes::from(&meta),
        })
    }

    async fn mkdir(&mut self, id: u32, path: SftpString, _attrs: FileAttributes) -> Result<Status, Self::Error> {
        std::fs::create_dir(self.local(&path)?).map_err(io)?;
        Ok(ok(id))
    }

    async fn rmdir(&mut self, id: u32, path: SftpString) -> Result<Status, Self::Error> {
        std::fs::remove_dir(self.local(&path)?).map_err(io)?;
        Ok(ok(id))
    }

    async fn remove(&mut self, id: u32, path: SftpString) -> Result<Status, Self::Error> {
        std::fs::remove_file(self.local(&path)?).map_err(io)?;
        Ok(ok(id))
    }

    async fn rename(&mut self, id: u32, from: SftpString, to: SftpString) -> Result<Status, Self::Error> {
        std::fs::rename(self.local(&from)?, self.local(&to)?).map_err(io)?;
        Ok(ok(id))
    }

    async fn setstat(&mut self, id: u32, path: SftpString, attrs: FileAttributes) -> Result<Status, Self::Error> {
        #[cfg(unix)]
        if let Some(mode) = attrs.permissions {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(self.local(&path)?, std::fs::Permissions::from_mode(mode & 0o7777)).map_err(io)?;
        }
        #[cfg(not(unix))]
        let _ = (path, attrs);
        Ok(ok(id))
    }
}
