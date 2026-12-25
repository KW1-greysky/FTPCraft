//! Replace the running macOS app with a downloaded one.
//!
//! The archive is only trusted as far as the signed manifest goes: size and SHA-256 must match.
//! It is unpacked entry by entry into a private folder next to the app, the two bundles are
//! exchanged in one atomic step, and the old one comes back if the new one ends before it has
//! shown its window.

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use crate::{Asset, Version};

/// Set by the packaging script only, so a development build never replaces itself.
pub const PACKAGED: bool = option_env!("FTPCRAFT_SELF_UPDATE").is_some();
const BUNDLE_ID: &str = "<string>io.github.kw1-greysky.ftpcraft</string>";
/// The only thing an archive may contain.
const APP_NAME: &str = "FTPCraft.app";
const PREFIX: &str = ".ftpcraft-update-";
const DIR_LOCK: &str = "lock";
const CONFIRM_FILE: &str = "confirmed";
const PID_FILE: &str = "pid";
const MAX_ARCHIVE: u64 = 200 * 1024 * 1024;
const MAX_UNPACKED: u64 = 500 * 1024 * 1024;
const MAX_ENTRIES: usize = 200;
/// Longest wait for `--version` of the new program (macOS may check it first).
const VERSION_WAIT: Duration = Duration::from_secs(60);
/// Started with this and a file name: write the file once the window is up.
pub const CONFIRM_ARG: &str = "--update-confirm";
/// Started with this: the update did not work and the old version is back.
pub const FAILED_ARG: &str = "--update-failed";
/// Config files a new version must not be able to spoil.
const CONFIG: [&str; 4] = ["sites.json", "settings.json", "vault.json", "known_hosts"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstallError {
    Io(String),
    Network(String),
    Cancelled,
    /// Size or SHA-256 differ from the signed manifest.
    Mismatch,
    /// The archive contains something that does not belong into the app.
    Archive,
    /// The new app fails the signature or version check.
    Broken,
    /// Another FTPCraft is installing.
    Busy,
    /// The app on disk is already this version or newer.
    AlreadyThere,
}

fn io(e: std::io::Error) -> InstallError {
    InstallError::Io(e.to_string())
}

/// The app that can be replaced: a packaged build in its bundle, in a folder we may write to.
pub fn target(exe: &Path) -> Option<PathBuf> {
    (cfg!(target_os = "macos") && PACKAGED).then(|| bundle_of(exe)).flatten()
}

fn bundle_of(exe: &Path) -> Option<PathBuf> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let app = contents.parent()?;
    let in_bundle = macos.ends_with("Contents/MacOS") && app.extension().is_some_and(|e| e == "app");
    // Started from where macOS copied a quarantined app: read-only and gone afterwards.
    if !in_bundle || app.components().any(|c| c.as_os_str() == "AppTranslocation") {
        return None;
    }
    let plist = std::fs::read_to_string(contents.join("Info.plist")).ok()?;
    if !plist.contains(BUNDLE_ID) {
        return None;
    }
    // Writable? (Not on a disk image, and not for every user of /Applications.)
    let probe = app.parent()?.join(format!("{PREFIX}probe-{}", std::process::id()));
    std::fs::create_dir(&probe).ok()?;
    std::fs::remove_dir(&probe).ok()?;
    // Moving a folder also needs the right to write to it (another account's app).
    #[cfg(target_os = "macos")]
    rustix::fs::access(app, rustix::fs::Access::WRITE_OK).ok()?;
    Some(app.to_path_buf())
}

/// A locked file, unlocked explicitly: a process started meanwhile may still hold a copy of
/// the handle for a moment, and closing ours alone would leave the lock in place until then.
#[derive(Debug)]
struct Lock(File);

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// Held while installing, so two windows do not get in each other's way.
fn lock(config: &Path) -> Result<Lock, InstallError> {
    std::fs::create_dir_all(config).map_err(io)?;
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(config.join("update.lock"))
        .map_err(io)?;
    file.try_lock().map_err(|_| InstallError::Busy)?;
    Ok(Lock(file))
}

#[cfg(unix)]
fn private_dir(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().mode(0o700).create(path)
}

#[cfg(not(unix))]
fn private_dir(path: &Path) -> std::io::Result<()> {
    std::fs::create_dir(path)
}

/// Remove what earlier updates left next to `app` (the previous version among it).
pub fn cleanup(app: &Path) {
    let Some(entries) = app.parent().and_then(|p| std::fs::read_dir(p).ok()) else {
        return;
    };
    for entry in entries.flatten() {
        let ours = entry.file_name().to_str().is_some_and(|n| n.starts_with(PREFIX));
        // `file_type` does not follow links.
        if !ours || !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        // In use while its lock is held, whatever config folder the other instance has.
        let free = match OpenOptions::new().write(true).open(entry.path().join(DIR_LOCK)) {
            Ok(f) => f.try_lock().is_ok(),
            // No lock yet: it may just be being made.
            Err(_) => entry
                .metadata()
                .and_then(|m| m.modified())
                .is_ok_and(|t| t.elapsed().is_ok_and(|age| age > Duration::from_secs(60 * 60))),
        };
        if free {
            // What cannot be removed now is tried again next time.
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// The version of the bundle at `app`, from its `Info.plist`.
fn installed_version(app: &Path) -> Option<Version> {
    let plist = std::fs::read_to_string(app.join("Contents/Info.plist")).ok()?;
    let after = plist.split_once("<key>CFBundleShortVersionString</key>")?.1;
    let value = after.split_once("<string>")?.1.split_once("</string>")?.0;
    Version::parse(value)
}

/// Another window or a disk image may have installed something newer meanwhile.
fn still_older(app: &Path, version: Version) -> bool {
    installed_version(app).is_some_and(|v| v < version)
}

/// A downloaded and checked new version, ready to be exchanged.
#[derive(Debug)]
pub struct Staged {
    app: PathBuf,
    dir: PathBuf,
    config: PathBuf,
    version: Version,
    /// From here on the folder holds the previous version and is never removed by `drop`.
    exchanged: bool,
    _lock: Lock,
    _dir_lock: Lock,
}

impl Drop for Staged {
    /// Given up before the exchange: nothing of it stays.
    fn drop(&mut self) {
        if !self.exchanged {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

/// Read the whole archive, watching size and the user's "cancel". No lock is held meanwhile,
/// so a hanging connection blocks nothing.
pub fn receive(
    asset: &Asset,
    source: &mut dyn Read,
    done: &AtomicU64,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, InstallError> {
    if asset.size > MAX_ARCHIVE {
        return Err(InstallError::Mismatch);
    }
    let mut bytes = Vec::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(InstallError::Cancelled);
        }
        let n = source.read(&mut buf).map_err(|e| InstallError::Network(e.to_string()))?;
        if n == 0 {
            return Ok(bytes);
        }
        if (bytes.len() + n) as u64 > asset.size {
            return Err(InstallError::Mismatch);
        }
        bytes.extend_from_slice(buf.get(..n).unwrap_or_default());
        done.store(bytes.len() as u64, Ordering::Relaxed);
    }
}

/// Write the archive into a new private folder next to `app`, check it and unpack it.
/// `check` gets the unpacked bundle and has the last word.
pub fn stage(
    app: &Path,
    config: &Path,
    version: Version,
    asset: &Asset,
    bytes: &[u8],
    cancel: &AtomicBool,
    check: impl FnOnce(&Path) -> bool,
) -> Result<Staged, InstallError> {
    let lock = lock(config)?;
    if !still_older(app, version) {
        return Err(InstallError::AlreadyThere);
    }
    let cancelled = || match cancel.load(Ordering::Relaxed) {
        true => Err(InstallError::Cancelled),
        false => Ok(()),
    };
    cancelled()?;
    let parent = app.parent().ok_or(InstallError::Archive)?;
    let dir = parent.join(format!("{PREFIX}{}", std::process::id()));
    // A folder of this name can only be left over, unless its lock is held.
    if dir.exists() {
        std::fs::remove_dir_all(&dir).map_err(io)?;
    }
    private_dir(&dir).map_err(io)?;
    let dir_lock = File::create(dir.join(DIR_LOCK)).map_err(io)?;
    dir_lock.try_lock().map_err(|_| InstallError::Busy)?;
    let dir_lock = Lock(dir_lock);
    // From here on, dropping `staged` removes the folder again.
    let staged = Staged {
        app: app.to_path_buf(),
        dir,
        config: config.to_path_buf(),
        version,
        exchanged: false,
        _lock: lock,
        _dir_lock: dir_lock,
    };
    fill(&staged.dir, asset, bytes)?;
    cancelled()?;
    if !check(&staged.dir.join(APP_NAME)) {
        return Err(InstallError::Broken);
    }
    cancelled()?;
    Ok(staged)
}

fn fill(dir: &Path, asset: &Asset, bytes: &[u8]) -> Result<(), InstallError> {
    if bytes.len() as u64 != asset.size || Sha256::digest(bytes).as_slice() != asset.sha256 {
        return Err(InstallError::Mismatch);
    }
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(dir.join("download"))
        .map_err(io)?;
    file.write_all(bytes).map_err(io)?;
    // Unpack from the very file that was written, not from its path.
    file.rewind().map_err(io)?;
    unpack(file, dir)
}

/// Only plain files and folders below `FTPCraft.app/`.
fn unpack(archive: File, dir: &Path) -> Result<(), InstallError> {
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(archive));
    let mut total = 0u64;
    for (count, entry) in tar.entries().map_err(|_| InstallError::Archive)?.enumerate() {
        let mut entry = entry.map_err(|_| InstallError::Archive)?;
        let path = entry.path().map_err(|_| InstallError::Archive)?.into_owned();
        let inside = path.components().all(|c| matches!(c, Component::Normal(_))) && path.starts_with(APP_NAME);
        total = total.saturating_add(entry.size());
        if !inside || count >= MAX_ENTRIES || total > MAX_UNPACKED {
            return Err(InstallError::Archive);
        }
        let out = dir.join(&path);
        let kind = entry.header().entry_type();
        if kind.is_dir() {
            std::fs::create_dir_all(&out).map_err(io)?;
        } else if kind.is_file() {
            if let Some(parent) = out.parent() {
                std::fs::create_dir_all(parent).map_err(io)?;
            }
            let mut file = OpenOptions::new().write(true).create_new(true).open(&out).map_err(io)?;
            std::io::copy(&mut entry, &mut file).map_err(io)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let executable = entry.header().mode().is_ok_and(|m| m & 0o111 != 0);
                let mode = if executable { 0o755 } else { 0o644 };
                file.set_permissions(std::fs::Permissions::from_mode(mode)).map_err(io)?;
            }
        } else {
            // Links and devices have no business in the app.
            return Err(InstallError::Archive);
        }
    }
    Ok(())
}

/// The new bundle carries an intact (ad hoc) signature and starts as `version`.
pub fn check_bundle(app: &Path, version: Version) -> bool {
    let signed = std::process::Command::new("/usr/bin/codesign")
        .args(["--verify", "--deep", "--strict"])
        .arg(app)
        .status()
        .is_ok_and(|s| s.success());
    signed && starts_as(&app.join("Contents/MacOS/ftpcraft"), version)
}

fn starts_as(program: &Path, version: Version) -> bool {
    use std::process::{Command, Stdio};
    let Ok(mut child) = Command::new(program)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut out = String::new();
                let read = child.stdout.take().map(|o| o.take(200).read_to_string(&mut out));
                return status.success()
                    && read.is_some_and(|r| r.is_ok())
                    && out.trim() == format!("ftpcraft {version}");
            }
            Ok(None) if started.elapsed() < VERSION_WAIT => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

/// Save the config files; a missing one is fine.
fn save_config(from: &Path, to: &Path) -> std::io::Result<()> {
    for name in CONFIG {
        match std::fs::read(from.join(name)) {
            Ok(bytes) => write_private(&to.join(name), &bytes)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Put changed files back, one by one. What is there now is kept as `<name>.before-rollback`,
/// so nothing is lost; `false` = at least one file could not be restored.
fn restore_config(backup: &Path, config: &Path) -> bool {
    let mut all = true;
    for name in CONFIG {
        let Ok(saved) = std::fs::read(backup.join(name)) else {
            continue;
        };
        let target = config.join(name);
        let done = match std::fs::read(&target) {
            Ok(now) if now == saved => Ok(()),
            Ok(now) => write_private(&config.join(format!("{name}.before-rollback")), &now)
                .and_then(|()| write_private(&target, &saved)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => write_private(&target, &saved),
            Err(e) => Err(e),
        };
        all &= done.is_ok();
    }
    all
}

/// Atomic and readable by the user only.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("restore-tmp");
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    std::fs::rename(tmp, path)
}

/// Exchange two folders in one step: there is always an app at either path.
#[cfg(target_os = "macos")]
fn exchange(a: &Path, b: &Path) -> std::io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    Ok(renameat_with(CWD, a, CWD, b, RenameFlags::EXCHANGE)?)
}

#[cfg(not(target_os = "macos"))]
fn exchange(_: &Path, _: &Path) -> std::io::Result<()> {
    Err(std::io::ErrorKind::Unsupported.into())
}

/// How the new version does.
pub trait Started {
    /// Has it ended? (It may run for a long time before it confirms.)
    fn ended(&mut self) -> bool;
}

/// `open -W` ends when the app it started ends, or when `open` itself has trouble.
struct Open {
    child: std::process::Child,
    pid_file: PathBuf,
}

/// Is the process that wrote its number into `pid_file` still there?
fn alive(pid_file: &Path) -> bool {
    let pid = std::fs::read_to_string(pid_file)
        .ok()
        .and_then(|t| t.trim().parse::<u32>().ok());
    pid.is_some_and(|pid| {
        std::process::Command::new("/bin/kill")
            .args(["-0", &pid.to_string()])
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    })
}

impl Started for Open {
    fn ended(&mut self) -> bool {
        match self.child.try_wait() {
            Ok(None) => false,
            _ => !alive(&self.pid_file),
        }
    }
}

impl Drop for Open {
    /// Stops waiting; the app itself keeps running.
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn open(app: &Path, args: &[OsString], wait: bool) -> std::io::Result<std::process::Child> {
    let mut command = std::process::Command::new("/usr/bin/open");
    command.arg("-n");
    if wait {
        command.arg("-W");
    }
    // Keep using the same config folder, if one was chosen.
    if let Some(dir) = std::env::var_os("FTPCRAFT_CONFIG_DIR") {
        let mut var = OsString::from("FTPCRAFT_CONFIG_DIR=");
        var.push(dir);
        command.arg("--env").arg(var);
    }
    command.arg(app).arg("--args").args(args).spawn()
}

/// What is in place after [`apply_with`].
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    New,
    Old,
    /// The exchange back failed; the previous version is at this path.
    Stuck(PathBuf),
}

/// A rollback later than this leaves the config alone: by then the user may have changed it.
const RESTORE_WITHIN: Duration = Duration::from_secs(120);

/// Exchange the apps, start the new one and wait until it confirms or ends. Call after the
/// window is closed, with the options the program was started with. The old version is
/// started again if anything goes wrong.
pub fn apply(staged: Staged, keep_args: &[OsString]) {
    let app = staged.app.clone();
    let outcome = apply_with(staged, |app, confirm| {
        let mut args = keep_args.to_vec();
        args.extend([CONFIRM_ARG.into(), confirm.as_os_str().to_owned()]);
        Ok(Box::new(Open {
            child: open(app, &args, true)?,
            pid_file: confirm.with_file_name(PID_FILE),
        }) as Box<dyn Started>)
    });
    let mut args = keep_args.to_vec();
    args.push(FAILED_ARG.into());
    // Nothing left to tell anyone if even starting fails.
    match outcome {
        Outcome::New => {}
        Outcome::Old => {
            let _ = open(&app, &args, false);
        }
        Outcome::Stuck(old) => {
            let _ = open(&rescue(&app, &old), &args, false);
        }
    }
}

/// Bring the previous version somewhere it can be seen and is never cleaned up.
fn rescue(app: &Path, old: &Path) -> PathBuf {
    let visible = if app.exists() {
        app.with_file_name("FTPCraft (previous).app")
    } else {
        app.to_path_buf()
    };
    if !visible.exists() && std::fs::rename(old, &visible).is_ok() {
        visible
    } else {
        old.to_path_buf()
    }
}

fn apply_with(
    mut staged: Staged,
    start: impl FnOnce(&Path, &Path) -> std::io::Result<Box<dyn Started>>,
) -> Outcome {
    let backup = staged.dir.join("config");
    let new = staged.dir.join(APP_NAME);
    let previous = staged.dir.join("previous");
    let confirm = staged.dir.join(CONFIRM_FILE);
    if !still_older(&staged.app, staged.version)
        || private_dir(&backup).is_err()
        || save_config(&staged.config, &backup).is_err()
        || exchange(&staged.app, &new).is_err()
    {
        return Outcome::Old;
    }
    staged.exchanged = true;
    // Without `.app`, so macOS does not list it as a second FTPCraft.
    let old = if std::fs::rename(&new, &previous).is_ok() {
        previous
    } else {
        new
    };
    let started = Instant::now();
    if let Ok(mut running) = start(&staged.app, &confirm) {
        loop {
            // Look for the end first: a confirmation written just before it still counts.
            let ended = running.ended();
            // Without its folder nothing can be confirmed or taken back any more.
            if confirm.exists() || !staged.dir.exists() {
                return Outcome::New;
            }
            if ended {
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    if exchange(&staged.app, &old).is_err() {
        return Outcome::Stuck(old);
    }
    if started.elapsed() < RESTORE_WITHIN && !restore_config(&backup, &staged.config) {
        // Keep the saved files where the next cleanup does not take them.
        let _ = std::fs::rename(&backup, staged.config.join("update-backup"));
    }
    Outcome::Old
}

/// The update folder a `--update-confirm` path points into, if it is one.
fn confirm_dir(path: &Path) -> Option<&Path> {
    let dir = path.parent()?;
    let ours = path.file_name().is_some_and(|n| n == CONFIRM_FILE)
        && dir
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with(PREFIX));
    ours.then_some(dir)
}

/// First thing the new version does: say which process it is, so it is not taken for gone.
pub fn announce(confirm: &Path) {
    if let Some(dir) = confirm_dir(confirm) {
        // Without it, only the end of `open` counts.
        let _ = std::fs::write(dir.join(PID_FILE), std::process::id().to_string());
    }
}

/// Tell the waiting old version that the window works. Writes only into an update folder.
/// `false`: not written, try again.
pub fn confirm(path: &Path) -> bool {
    confirm_dir(path).is_none_or(|_| {
        match OpenOptions::new().write(true).create_new(true).open(path) {
            Ok(_) => true,
            Err(e) => e.kind() == std::io::ErrorKind::AlreadyExists,
        }
    })
}

#[cfg(test)]
#[path = "install_tests.rs"]
mod tests;
