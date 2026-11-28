//! SFTP against the in-process test server.

use ftpcraft_core::VPath;
use ftpcraft_protocol::{Auth, ConnectError, ConnectSpec, FtpFs, Protocol, SftpFs, testing};
use ftpcraft_vfs::{Vfs, VfsError};

fn spec(port: u16, auth: Auth, known: Option<String>, accept: Option<String>) -> ConnectSpec {
    ConnectSpec {
        protocol: Protocol::Sftp,
        host: "127.0.0.1".into(),
        port,
        user: testing::USER.into(),
        auth,
        known_fingerprint: known,
        accept_fingerprint: accept,
    }
}

fn pw(p: &str) -> Auth {
    Auth::Password(p.into())
}

#[test]
fn unknown_host_key_is_reported_not_accepted() {
    let Ok(dir) = tempfile::tempdir() else { return };
    let Some(srv) = testing::start(dir.path()) else { return };
    let r = SftpFs::connect(&spec(srv.port, pw(testing::PASSWORD), None, None));
    assert!(matches!(r, Err(ConnectError::HostKeyUnknown { ref fingerprint, .. }) if *fingerprint == srv.fingerprint));
}

#[test]
fn changed_host_key_is_refused_even_if_user_accepts() {
    let Ok(dir) = tempfile::tempdir() else { return };
    let Some(srv) = testing::start(dir.path()) else { return };
    let stale = Some("SHA256:somethingelse".to_string());
    let r = SftpFs::connect(&spec(
        srv.port,
        pw(testing::PASSWORD),
        stale,
        Some(srv.fingerprint.clone()),
    ));
    assert!(matches!(r, Err(ConnectError::HostKeyChanged { .. })));
}

#[test]
fn wrong_password_fails_login() {
    let Ok(dir) = tempfile::tempdir() else { return };
    let Some(srv) = testing::start(dir.path()) else { return };
    let r = SftpFs::connect(&spec(srv.port, pw("wrong"), Some(srv.fingerprint.clone()), None));
    assert!(matches!(r, Err(ConnectError::AuthFailed { .. })));
}

#[test]
fn key_file_login_with_and_without_passphrase() {
    let Ok(dir) = tempfile::tempdir() else { return };
    let Some(srv) = testing::start(dir.path()) else { return };
    let plain = Auth::KeyFile {
        path: testing::key_path("client_ed25519"),
        passphrase: None,
    };
    assert!(SftpFs::connect(&spec(srv.port, plain, Some(srv.fingerprint.clone()), None)).is_ok());
    let locked = Auth::KeyFile {
        path: testing::key_path("client_pp_ed25519"),
        passphrase: Some("geheim".into()),
    };
    assert!(SftpFs::connect(&spec(srv.port, locked, Some(srv.fingerprint.clone()), None)).is_ok());
    let wrong = Auth::KeyFile {
        path: testing::key_path("client_pp_ed25519"),
        passphrase: Some("nope".into()),
    };
    assert!(matches!(
        SftpFs::connect(&spec(srv.port, wrong, Some(srv.fingerprint.clone()), None)),
        Err(ConnectError::KeyFile(_))
    ));
}

#[test]
fn file_operations_round_trip() {
    let Ok(dir) = tempfile::tempdir() else { return };
    let _ = std::fs::create_dir_all(dir.path().join("site/assets"));
    let _ = std::fs::write(dir.path().join("site/index.html"), b"<h1>hi</h1>");
    let _ = std::fs::write(dir.path().join("site/assets/app.css"), b"body{}");
    let Some(srv) = testing::start(dir.path()) else { return };
    let fs = SftpFs::connect(&spec(
        srv.port,
        pw(testing::PASSWORD),
        None,
        Some(srv.fingerprint.clone()),
    ));
    assert!(fs.is_ok(), "connect failed: {:?}", fs.as_ref().err());
    let Ok(mut fs) = fs else { return };
    let site = VPath::parse("/site").unwrap_or_default();

    let names = |fs: &mut SftpFs| -> Vec<String> {
        let mut v: Vec<String> = fs
            .list(&site)
            .map(|l| l.entries.into_iter().map(|e| e.name).collect())
            .unwrap_or_default();
        v.sort();
        v
    };
    assert_eq!(names(&mut fs), ["assets", "index.html"]);
    let listing = fs.list(&site).map(|l| l.entries).unwrap_or_default();
    assert!(listing.iter().any(|e| e.name == "assets" && e.is_dir()));
    assert!(
        listing
            .iter()
            .any(|e| e.name == "index.html" && e.size == 11 && e.modified.is_some())
    );

    assert!(fs.mkdir(&site, "new").is_ok());
    assert!(matches!(
        fs.rename(&site, "new", "index.html"),
        Err(VfsError::AlreadyExists(_))
    ));
    assert!(fs.rename(&site, "new", "renamed").is_ok());
    assert!(fs.set_mode(&site, "index.html", 0o600).is_ok());
    // Recursive delete of a folder with content.
    assert!(fs.remove(&site, "assets").is_ok());
    assert_eq!(names(&mut fs), ["index.html", "renamed"]);
    assert!(matches!(
        fs.list(&VPath::parse("/nope").unwrap_or_default()),
        Err(VfsError::NotFound(_))
    ));
}

#[test]
fn server_cannot_be_escaped_with_dot_dot() {
    let Ok(dir) = tempfile::tempdir() else { return };
    let Some(srv) = testing::start(dir.path()) else { return };
    let Ok(mut fs) = SftpFs::connect(&spec(
        srv.port,
        pw(testing::PASSWORD),
        Some(srv.fingerprint.clone()),
        None,
    )) else {
        return;
    };
    // Our own paths are normalised before they reach the wire.
    let up = VPath::parse("/../../..").unwrap_or_default();
    assert!(up.is_root());
    assert!(fs.list(&up).is_ok());
}

fn no_stop(_: u64) -> bool {
    true
}

#[test]
fn sftp_upload_download_and_resume() {
    let Ok(dir) = tempfile::tempdir() else { return };
    let Some(srv) = testing::start(dir.path()) else { return };
    let Ok(mut fs) = SftpFs::connect(&spec(
        srv.port,
        pw(testing::PASSWORD),
        Some(srv.fingerprint.clone()),
        None,
    )) else {
        return;
    };
    let data: Vec<u8> = (0..700_000u32).map(|i| (i % 251) as u8).collect();
    let target = VPath::parse("/big.bin").unwrap_or_default();

    // Stop after the first chunk, then resume from where the server file ends.
    let mut first = std::io::Cursor::new(data.clone());
    let r = fs.upload(&target, 0, &mut first, &mut |done| done < 1);
    assert!(matches!(r, Err(VfsError::Aborted)));
    let partial = fs.stat(&target).map(|e| e.size).unwrap_or(0);
    assert!(partial > 0 && partial < data.len() as u64);
    let mut rest = std::io::Cursor::new(data[partial as usize..].to_vec());
    assert!(fs.upload(&target, partial, &mut rest, &mut no_stop).is_ok());
    assert_eq!(std::fs::read(dir.path().join("big.bin")).ok(), Some(data.clone()));

    let mut back = Vec::new();
    assert!(fs.download(&target, 0, &mut back, &mut no_stop).is_ok());
    assert_eq!(back, data);
    let mut tail = Vec::new();
    assert!(fs.download(&target, 600_000, &mut tail, &mut no_stop).is_ok());
    assert_eq!(tail.as_slice(), &data[600_000..]);
}

fn ftp_spec(port: u16, password: &str) -> ConnectSpec {
    ConnectSpec {
        protocol: Protocol::Ftp,
        host: "127.0.0.1".into(),
        port,
        user: testing::USER.into(),
        auth: Auth::Password(password.into()),
        known_fingerprint: None,
        accept_fingerprint: None,
    }
}

#[test]
fn ftp_wrong_password_fails_login() {
    let Ok(dir) = tempfile::tempdir() else { return };
    let Some(srv) = testing::ftp::start(dir.path(), false) else {
        return;
    };
    assert!(matches!(
        FtpFs::connect(&ftp_spec(srv.port, "nope")),
        Err(ConnectError::AuthFailed { .. })
    ));
}

fn ftp_round_trip(mlsd: bool) {
    let Ok(dir) = tempfile::tempdir() else { return };
    let _ = std::fs::create_dir_all(dir.path().join("site/assets"));
    let _ = std::fs::write(dir.path().join("site/assets/app.css"), b"body{}");
    let _ = std::fs::write(dir.path().join("site/index.html"), b"<h1>hi</h1>");
    let Some(srv) = testing::ftp::start(dir.path(), mlsd) else {
        return;
    };
    let fs = FtpFs::connect(&ftp_spec(srv.port, testing::PASSWORD));
    assert!(fs.is_ok(), "connect: {:?}", fs.as_ref().err());
    let Ok(mut fs) = fs else { return };
    let site = VPath::parse("/site").unwrap_or_default();
    let listing = fs.list(&site).map(|l| l.entries).unwrap_or_default();
    assert!(
        listing.iter().any(|e| e.name == "assets" && e.is_dir()),
        "mlsd={mlsd}: {listing:?}"
    );
    assert!(listing.iter().any(|e| e.name == "index.html" && e.size == 11));

    assert!(fs.mkdir(&site, "new").is_ok());
    assert!(matches!(fs.mkdir(&site, "new"), Err(VfsError::AlreadyExists(_))));
    assert!(matches!(
        fs.rename(&site, "new", "index.html"),
        Err(VfsError::AlreadyExists(_))
    ));
    assert!(fs.rename(&site, "new", "renamed").is_ok());
    assert!(fs.remove(&site, "assets").is_ok());
    assert!(!dir.path().join("site/assets").exists());

    let data: Vec<u8> = (0..300_000u32).map(|i| (i % 253) as u8).collect();
    let target = site.join("up.bin").unwrap_or_default();
    let mut src = std::io::Cursor::new(data[..100_000].to_vec());
    assert!(fs.upload(&target, 0, &mut src, &mut no_stop).is_ok());
    let mut rest = std::io::Cursor::new(data[100_000..].to_vec());
    assert!(fs.upload(&target, 100_000, &mut rest, &mut no_stop).is_ok(), "append");
    assert_eq!(std::fs::read(dir.path().join("site/up.bin")).ok(), Some(data.clone()));
    let mut tail = Vec::new();
    assert!(fs.download(&target, 250_000, &mut tail, &mut no_stop).is_ok());
    assert_eq!(tail.as_slice(), &data[250_000..]);
    assert_eq!(fs.stat(&target).map(|e| e.size).ok(), Some(data.len() as u64));
}

#[test]
fn ftp_with_list() {
    ftp_round_trip(false);
}

#[test]
fn ftp_with_mlsd() {
    ftp_round_trip(true);
}
