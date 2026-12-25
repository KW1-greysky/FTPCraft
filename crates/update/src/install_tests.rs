use super::*;

type TestResult = Result<(), Box<dyn std::error::Error>>;

const NEW: Version = Version([9, 0, 0]);

fn plist() -> String {
    format!("{BUNDLE_ID}<key>CFBundleShortVersionString</key><string>0.9.0</string>")
}

/// A `.tar.gz` of regular files; `links` are added as symlinks.
fn archive(files: &[(&str, &str, u32)], links: &[(&str, &str)]) -> Vec<u8> {
    let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut tar = tar::Builder::new(gz);
    for (path, text, mode) in files {
        let mut header = tar::Header::new_gnu();
        header.set_size(text.len() as u64);
        header.set_mode(*mode);
        // Written raw, so that tests can put in paths the library would refuse.
        if let Some(old) = header.as_old_mut().name.get_mut(..path.len()) {
            old.copy_from_slice(path.as_bytes());
        }
        header.set_cksum();
        assert!(tar.append(&header, text.as_bytes()).is_ok());
    }
    for (path, to) in links {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Symlink);
        header.set_size(0);
        assert!(tar.append_link(&mut header, path, to).is_ok());
    }
    tar.into_inner().and_then(|gz| gz.finish()).unwrap_or_default()
}

fn asset(bytes: &[u8]) -> Asset {
    Asset {
        name: "x.tar.gz".into(),
        size: bytes.len() as u64,
        sha256: Sha256::digest(bytes).into(),
    }
}

struct Place {
    _tmp: tempfile::TempDir,
    app: PathBuf,
    config: PathBuf,
}

/// An installed "old" app and its config folder.
fn place() -> Result<Place, Box<dyn std::error::Error>> {
    let tmp = tempfile::tempdir()?;
    let app = tmp.path().join("FTPCraft.app");
    std::fs::create_dir_all(app.join("Contents"))?;
    std::fs::write(app.join("Contents/Info.plist"), plist())?;
    std::fs::write(app.join("version"), "old")?;
    let config = tmp.path().join("config");
    std::fs::create_dir_all(&config)?;
    std::fs::write(config.join("sites.json"), "mine")?;
    Ok(Place { app, config, _tmp: tmp })
}

fn new_app() -> Vec<u8> {
    archive(
        &[
            ("FTPCraft.app/version", "new", 0o644),
            ("FTPCraft.app/Contents/MacOS/ftpcraft", "program", 0o755),
        ],
        &[],
    )
}

fn try_stage(p: &Place, bytes: &[u8], asset: &Asset, ok: bool) -> Result<Staged, InstallError> {
    stage(&p.app, &p.config, NEW, asset, bytes, &AtomicBool::new(false), |_| ok)
}

fn staged(p: &Place) -> Result<Staged, Box<dyn std::error::Error>> {
    let bytes = new_app();
    try_stage(p, &bytes, &asset(&bytes), true).map_err(|e| format!("{e:?}").into())
}

fn leftovers(p: &Place) -> usize {
    let Some(parent) = p.app.parent() else { return 99 };
    let Ok(entries) = std::fs::read_dir(parent) else {
        return 99;
    };
    entries
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(PREFIX))
        .count()
}

fn version_at(app: &Path) -> String {
    std::fs::read_to_string(app.join("version")).unwrap_or_default()
}

#[test]
fn a_good_archive_is_unpacked_next_to_the_app() -> TestResult {
    let p = place()?;
    let staged = staged(&p)?;
    assert_eq!(version_at(&staged.dir.join(APP_NAME)), "new");
    assert_eq!(version_at(&p.app), "old");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let program = staged.dir.join("FTPCraft.app/Contents/MacOS/ftpcraft");
        let mode = std::fs::metadata(program)?.permissions().mode() & 0o777;
        assert_eq!(mode, 0o755);
    }
    drop(staged);
    assert_eq!(leftovers(&p), 0, "given up: nothing stays");
    Ok(())
}

#[test]
fn wrong_size_hash_or_a_failed_check_leave_nothing() -> TestResult {
    let p = place()?;
    let bytes = new_app();
    let good = asset(&bytes);
    let mut short = good.clone();
    short.size -= 1;
    let mut long = good.clone();
    long.size += 1;
    let mut other = good.clone();
    other.sha256[0] ^= 1;
    for bad in [short, long, other] {
        assert_eq!(try_stage(&p, &bytes, &bad, true).err(), Some(InstallError::Mismatch));
    }
    assert_eq!(try_stage(&p, &bytes, &good, false).err(), Some(InstallError::Broken));
    assert_eq!(leftovers(&p), 0);
    Ok(())
}

#[test]
fn receiving_stops_at_the_announced_size_and_on_cancel() {
    let bytes = new_app();
    let mut wanted = asset(&bytes);
    let get = |a: &Asset, cancel: bool| {
        receive(a, &mut &bytes[..], &AtomicU64::new(0), &AtomicBool::new(cancel))
    };
    assert_eq!(get(&wanted, false), Ok(bytes.clone()));
    assert_eq!(get(&wanted, true), Err(InstallError::Cancelled));
    wanted.size -= 1;
    assert_eq!(get(&wanted, false), Err(InstallError::Mismatch));
}

#[test]
fn archives_reaching_outside_or_with_links_are_refused() -> TestResult {
    let p = place()?;
    let cases = [
        archive(&[("FTPCraft.app/../evil", "x", 0o644)], &[]),
        archive(&[("evil", "x", 0o644)], &[]),
        archive(&[("/tmp/evil", "x", 0o644)], &[]),
        archive(&[], &[("FTPCraft.app/link", "/etc")]),
        b"not an archive".to_vec(),
    ];
    for bytes in cases {
        let got = try_stage(&p, &bytes, &asset(&bytes), true);
        assert_eq!(got.err(), Some(InstallError::Archive));
    }
    assert_eq!(leftovers(&p), 0);
    assert!(!p.app.with_file_name("evil").exists());
    Ok(())
}

#[test]
fn cancelling_during_the_check_gives_nothing_to_install() -> TestResult {
    let p = place()?;
    let bytes = new_app();
    let cancel = AtomicBool::new(false);
    let got = stage(&p.app, &p.config, NEW, &asset(&bytes), &bytes, &cancel, |_| {
        cancel.store(true, Ordering::Relaxed);
        true
    });
    assert_eq!(got.err(), Some(InstallError::Cancelled));
    assert_eq!(leftovers(&p), 0);
    Ok(())
}

#[test]
fn a_newer_app_on_disk_is_not_downgraded() -> TestResult {
    let p = place()?;
    let newer = plist().replace("0.9.0", "9.0.0");
    std::fs::write(p.app.join("Contents/Info.plist"), newer)?;
    let bytes = new_app();
    let got = try_stage(&p, &bytes, &asset(&bytes), true);
    assert_eq!(got.err(), Some(InstallError::AlreadyThere));
    Ok(())
}

#[test]
fn only_one_window_installs_at_a_time() -> TestResult {
    let p = place()?;
    let _first = staged(&p)?;
    let bytes = new_app();
    assert_eq!(
        try_stage(&p, &bytes, &asset(&bytes), true).err(),
        Some(InstallError::Busy)
    );
    // Nor does another instance's cleanup take the files away, whatever its config folder.
    cleanup(&p.app);
    assert_eq!(leftovers(&p), 1);
    Ok(())
}

#[test]
fn a_copied_handle_does_not_keep_the_lock() -> TestResult {
    let p = place()?;
    let Ok(held) = lock(&p.config) else {
        return Err("not locked".into());
    };
    // What a process started at the wrong moment holds until it runs its own program.
    let _copy = held.0.try_clone()?;
    drop(held);
    assert!(lock(&p.config).is_ok());
    Ok(())
}

/// A new version that has ended or not.
#[cfg(target_os = "macos")]
struct Fake {
    ended: bool,
}

#[cfg(target_os = "macos")]
impl Started for Fake {
    fn ended(&mut self) -> bool {
        self.ended
    }
}

#[cfg(target_os = "macos")]
fn text(path: PathBuf) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

#[cfg(target_os = "macos")]
#[test]
fn a_confirmed_version_stays_and_the_previous_one_is_kept_until_later() -> TestResult {
    let p = place()?;
    let outcome = apply_with(staged(&p)?, |_, file| {
        assert!(confirm(file));
        Ok(Box::new(Fake { ended: false }))
    });
    assert_eq!(outcome, Outcome::New);
    assert_eq!(version_at(&p.app), "new");
    assert_eq!(leftovers(&p), 1);
    cleanup(&p.app);
    assert_eq!(leftovers(&p), 0);
    Ok(())
}

#[cfg(target_os = "macos")]
#[test]
fn a_version_that_ends_unconfirmed_is_taken_back_and_nothing_is_lost() -> TestResult {
    let p = place()?;
    let config = p.config.clone();
    let outcome = apply_with(staged(&p)?, move |_, _| {
        std::fs::write(config.join("sites.json"), "spoiled")?;
        Ok(Box::new(Fake { ended: true }))
    });
    assert_eq!(outcome, Outcome::Old);
    assert_eq!(version_at(&p.app), "old");
    assert_eq!(text(p.config.join("sites.json")), "mine");
    assert_eq!(text(p.config.join("sites.json.before-rollback")), "spoiled");
    Ok(())
}

#[cfg(target_os = "macos")]
#[test]
fn a_version_that_cannot_be_started_is_taken_back() -> TestResult {
    let p = place()?;
    let outcome = apply_with(staged(&p)?, |_, _| Err(std::io::ErrorKind::NotFound.into()));
    assert_eq!(outcome, Outcome::Old);
    assert_eq!(version_at(&p.app), "old");
    Ok(())
}

#[cfg(target_os = "macos")]
#[test]
fn if_the_way_back_fails_the_previous_version_survives() -> TestResult {
    let p = place()?;
    let moved = p.app.with_file_name("moved.app");
    let to = moved.clone();
    let outcome = apply_with(staged(&p)?, move |app, _| {
        // The user moves the app away while it starts.
        std::fs::rename(app, to)?;
        Ok(Box::new(Fake { ended: true }))
    });
    let Outcome::Stuck(old) = outcome else {
        return Err(format!("{outcome:?}").into());
    };
    assert_eq!(version_at(&old), "old");
    let rescued = rescue(&p.app, &old);
    assert_eq!(rescued, p.app);
    cleanup(&p.app);
    assert_eq!(version_at(&p.app), "old");
    Ok(())
}

#[test]
fn confirmations_are_only_written_into_update_folders() -> TestResult {
    let tmp = tempfile::tempdir()?;
    let elsewhere = tmp.path().join(CONFIRM_FILE);
    assert!(confirm(&elsewhere));
    assert!(!elsewhere.exists());
    let dir = tmp.path().join(format!("{PREFIX}1"));
    assert!(!confirm(&dir.join(CONFIRM_FILE)), "no folder yet: try again");
    std::fs::create_dir(&dir)?;
    confirm(&dir.join("other"));
    assert!(confirm(&dir.join(CONFIRM_FILE)));
    assert!(confirm(&dir.join(CONFIRM_FILE)));
    assert!(!dir.join("other").exists());
    assert!(dir.join(CONFIRM_FILE).exists());
    announce(&dir.join(CONFIRM_FILE));
    assert!(alive(&dir.join(PID_FILE)) || !cfg!(unix));
    Ok(())
}

#[test]
fn only_a_packaged_bundle_of_ours_is_replaced() -> TestResult {
    let tmp = tempfile::tempdir()?;
    let exe = tmp.path().join("FTPCraft.app/Contents/MacOS/ftpcraft");
    std::fs::create_dir_all(tmp.path().join("FTPCraft.app/Contents/MacOS"))?;
    assert_eq!(bundle_of(&exe), None, "no Info.plist");
    let plist = tmp.path().join("FTPCraft.app/Contents/Info.plist");
    std::fs::write(&plist, "<string>someone.else</string>")?;
    assert_eq!(bundle_of(&exe), None);
    std::fs::write(&plist, BUNDLE_ID)?;
    assert_eq!(bundle_of(&exe), Some(tmp.path().join("FTPCraft.app")));
    assert_eq!(bundle_of(&tmp.path().join("target/debug/ftpcraft")), None);
    Ok(())
}

/// With a real archive of `script/package-macos.sh`:
/// `FTPCRAFT_TEST_ARCHIVE=dist/….tar.gz cargo test -p ftpcraft-update -- --ignored`
#[cfg(target_os = "macos")]
#[test]
#[ignore = "needs a packaged app"]
fn a_packaged_app_passes_every_check() -> TestResult {
    let path = std::env::var_os("FTPCRAFT_TEST_ARCHIVE").ok_or("FTPCRAFT_TEST_ARCHIVE is not set")?;
    // Cargo runs tests in the crate's folder.
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let bytes = std::fs::read(root.join(path))?;
    let version = Version::parse(env!("CARGO_PKG_VERSION")).ok_or("version")?;
    let p = place()?;
    let older = plist().replace("0.9.0", "0.0.1");
    std::fs::write(p.app.join("Contents/Info.plist"), older)?;
    let staged = stage(
        &p.app,
        &p.config,
        version,
        &asset(&bytes),
        &bytes,
        &AtomicBool::new(false),
        |new| check_bundle(new, version),
    )
    .map_err(|e| format!("{e:?}"))?;
    let outcome = apply_with(staged, |_, file| {
        confirm(file);
        Ok(Box::new(Fake { ended: false }))
    });
    assert_eq!(outcome, Outcome::New);
    assert_eq!(installed_version(&p.app), Some(version));
    assert_eq!(bundle_of(&p.app.join("Contents/MacOS/ftpcraft")), Some(p.app.clone()));
    Ok(())
}
