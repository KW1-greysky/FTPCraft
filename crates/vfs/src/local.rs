//! The local disk.

use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;

use ftpcraft_core::{Entry, EntryKind, VPath, validate_local_name, validate_name};

use crate::{Listing, MAX_ENTRIES, Result, Vfs, VfsError};

#[derive(Debug, Default)]
pub struct LocalFs;

impl LocalFs {
    pub fn new() -> Self {
        Self
    }

    /// `VPath` → OS path. On Windows the first segment is the drive (`C:`).
    pub fn to_os(path: &VPath) -> PathBuf {
        if cfg!(windows) {
            let mut segs = path.segments().iter();
            let mut p = match segs.next() {
                Some(drive) => PathBuf::from(format!("{drive}\\")),
                None => PathBuf::from("C:\\"),
            };
            p.extend(segs);
            p
        } else {
            let mut p = PathBuf::from("/");
            p.extend(path.segments());
            p
        }
    }

    /// [`LocalFs::to_os`], but refuses segments that are path syntax on this system (on
    /// Windows e.g. `..\x` or `C:\x` coming from a server name), so a path can never point
    /// outside where its segments say. Every disk access goes through this.
    pub fn os_checked(path: &VPath) -> Result<PathBuf> {
        let mut segs = path.segments().iter();
        if cfg!(windows)
            && let Some(drive) = segs.next()
        {
            let b = drive.as_bytes();
            if !(b.len() == 2 && b[0].is_ascii_alphabetic() && b[1] == b':') {
                return Err(VfsError::Invalid(format!("not a drive: {drive}")));
            }
        }
        for s in segs {
            validate_local_name(s)?;
        }
        Ok(Self::to_os(path))
    }

    pub fn from_os(path: &std::path::Path) -> Result<VPath> {
        let text = path.to_string_lossy();
        // Windows "verbatim" paths from canonicalize(): \\?\C:\x → C:\x
        let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
        Ok(VPath::parse(text)?)
    }
}

fn map_err(e: std::io::Error, what: &str) -> VfsError {
    match e.kind() {
        ErrorKind::NotFound => VfsError::NotFound(what.to_string()),
        ErrorKind::AlreadyExists => VfsError::AlreadyExists(what.to_string()),
        ErrorKind::PermissionDenied => VfsError::PermissionDenied(what.to_string()),
        ErrorKind::NotADirectory => VfsError::NotADirectory(what.to_string()),
        _ => VfsError::Io(format!("{what}: {e}")),
    }
}

#[cfg(windows)]
fn hidden_attr(m: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    // FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM
    m.file_attributes() & 0x6 != 0
}

#[cfg(not(windows))]
fn hidden_attr(_: &fs::Metadata) -> bool {
    false
}

#[cfg(unix)]
fn mode_of(m: &fs::Metadata) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt;
    Some(m.permissions().mode() & 0o7777)
}

#[cfg(not(unix))]
fn mode_of(_: &fs::Metadata) -> Option<u32> {
    None
}

impl Vfs for LocalFs {
    fn label(&self) -> &str {
        "local"
    }

    fn home(&self) -> VPath {
        let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
        home.and_then(|h| Self::from_os(std::path::Path::new(&h)).ok())
            .unwrap_or_default()
    }

    fn list(&mut self, dir: &VPath) -> Result<Listing> {
        // Windows has no single root: "/" lists the drives.
        if cfg!(windows) && dir.is_root() {
            let entries = (b'A'..=b'Z')
                .map(|l| format!("{}:", char::from(l)))
                .filter(|d| fs::metadata(format!("{d}\\")).is_ok())
                .map(|d| Entry {
                    name: d,
                    kind: EntryKind::Dir,
                    size: 0,
                    modified: None,
                    mode: None,
                    link_to_dir: false,
                    hidden: false,
                })
                .collect();
            return Ok(Listing {
                entries,
                truncated: false,
                zoneless_times: false,
            });
        }
        let os = Self::os_checked(dir)?;
        let what = dir.to_string();
        let rd = fs::read_dir(&os).map_err(|e| map_err(e, &what))?;
        let mut out = Listing::default();
        for item in rd {
            if out.entries.len() >= MAX_ENTRIES {
                out.truncated = true;
                break;
            }
            let Ok(item) = item else { continue };
            let name = item.file_name().to_string_lossy().to_string();
            if validate_name(&name).is_err() {
                continue;
            }
            let Ok(meta) = item.metadata() else { continue };
            let ft = meta.file_type();
            let (kind, link_to_dir) = if ft.is_symlink() {
                (
                    EntryKind::Symlink,
                    fs::metadata(item.path()).map(|m| m.is_dir()).unwrap_or(false),
                )
            } else if ft.is_dir() {
                (EntryKind::Dir, false)
            } else {
                (EntryKind::File, false)
            };
            out.entries.push(Entry {
                name,
                kind,
                size: if ft.is_file() { meta.len() } else { 0 },
                modified: meta.modified().ok().and_then(|t| jiff::Timestamp::try_from(t).ok()),
                mode: mode_of(&meta),
                link_to_dir,
                hidden: hidden_attr(&meta),
            });
        }
        Ok(out)
    }

    fn mkdir(&mut self, dir: &VPath, name: &str) -> Result<()> {
        let p = dir.join(name)?;
        fs::create_dir(Self::os_checked(&p)?).map_err(|e| map_err(e, &p.to_string()))
    }

    fn create_file(&mut self, dir: &VPath, name: &str) -> Result<()> {
        let p = dir.join(name)?;
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(Self::os_checked(&p)?)
            .map(|_| ())
            .map_err(|e| map_err(e, &p.to_string()))
    }

    fn rename(&mut self, dir: &VPath, from: &str, to: &str) -> Result<()> {
        let a = dir.join(from)?;
        let b = dir.join(to)?;
        let (oa, ob) = (Self::os_checked(&a)?, Self::os_checked(&b)?);
        // Never overwrite silently.
        if fs::symlink_metadata(&ob).is_ok() {
            return Err(VfsError::AlreadyExists(b.to_string()));
        }
        fs::rename(oa, ob).map_err(|e| map_err(e, &a.to_string()))
    }

    fn remove(&mut self, dir: &VPath, name: &str) -> Result<()> {
        let p = dir.join(name)?;
        let os = Self::os_checked(&p)?;
        let meta = fs::symlink_metadata(&os).map_err(|e| map_err(e, &p.to_string()))?;
        // A symlink is removed itself, never the folder it points to.
        let r = if meta.file_type().is_dir() {
            fs::remove_dir_all(&os)
        } else {
            fs::remove_file(&os)
        };
        r.map_err(|e| map_err(e, &p.to_string()))
    }

    fn remove_one(&mut self, dir: &VPath, name: &str, is_dir: bool) -> Result<()> {
        let p = dir.join(name)?;
        let os = Self::os_checked(&p)?;
        let r = if is_dir {
            fs::remove_dir(&os)
        } else {
            fs::remove_file(&os)
        };
        r.map_err(|e| map_err(e, &p.to_string()))
    }

    /// Regular files only: opening a named pipe or device would block or never end.
    fn download(
        &mut self,
        from: &VPath,
        offset: u64,
        dst: &mut dyn std::io::Write,
        progress: crate::Progress<'_>,
    ) -> Result<u64> {
        use std::io::{Seek, SeekFrom};
        let p = from.to_string();
        let os = Self::os_checked(from)?;
        let meta = fs::metadata(&os).map_err(|e| map_err(e, &p))?;
        if !meta.is_file() {
            return Err(VfsError::Invalid(format!("not a file: {p}")));
        }
        let mut f = fs::File::open(&os).map_err(|e| map_err(e, &p))?;
        if offset > 0 {
            f.seek(SeekFrom::Start(offset)).map_err(|e| map_err(e, &p))?;
        }
        crate::copy_with_progress(&mut f, dst, progress)
    }

    #[cfg(unix)]
    fn set_mode(&mut self, dir: &VPath, name: &str, mode: u32) -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let p = dir.join(name)?;
        fs::set_permissions(Self::os_checked(&p)?, fs::Permissions::from_mode(mode & 0o7777))
            .map_err(|e| map_err(e, &p.to_string()))
    }

    #[cfg(not(unix))]
    fn set_mode(&mut self, _dir: &VPath, _name: &str, _mode: u32) -> Result<()> {
        Err(VfsError::Unsupported("permissions"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> Option<(tempfile::TempDir, VPath)> {
        let d = tempfile::tempdir().ok()?;
        let p = LocalFs::from_os(d.path()).ok()?;
        Some((d, p))
    }

    #[test]
    fn mkdir_rename_remove_round_trip() {
        let Some((_guard, dir)) = tmp() else { return };
        let mut fs = LocalFs::new();
        assert!(fs.mkdir(&dir, "a").is_ok());
        assert!(fs.rename(&dir, "a", "b").is_ok());
        let names: Vec<String> = fs
            .list(&dir)
            .map(|l| l.entries.into_iter().map(|e| e.name).collect())
            .unwrap_or_default();
        assert!(names.contains(&"b".to_string()) && !names.contains(&"a".to_string()));
        assert!(fs.remove(&dir, "b").is_ok());
        assert!(fs.list(&dir).map(|l| l.entries.is_empty()).unwrap_or(false));
    }

    #[test]
    fn windows_verbatim_prefix_is_dropped() {
        let p = LocalFs::from_os(std::path::Path::new(r"\\?\C:\Users\me")).unwrap_or_default();
        assert_eq!(p.segments(), ["C:", "Users", "me"]);
    }

    /// A server name like `..\x` must not leave the folder on Windows (runs in Windows CI).
    #[cfg(windows)]
    #[test]
    fn backslash_names_cannot_leave_the_folder_on_windows() {
        let Some((guard, dir)) = tmp() else { return };
        let _ = std::fs::create_dir_all(guard.path().join("inner"));
        let Ok(inner) = dir.join("inner") else { return };
        let mut fs = LocalFs::new();
        assert!(fs.mkdir(&inner, r"..\escaped").is_err());
        assert!(fs.mkdir(&inner, r"C:\escaped").is_err());
        assert!(!guard.path().join("escaped").exists());
        assert!(LocalFs::os_checked(&inner.join("nul.txt").unwrap_or_default()).is_err());
    }

    #[test]
    fn download_reads_files_but_not_folders() {
        let Some((guard, dir)) = tmp() else { return };
        let _ = std::fs::write(guard.path().join("a.txt"), b"hello");
        let _ = std::fs::create_dir(guard.path().join("sub"));
        let mut fs = LocalFs::new();
        let mut out = Vec::new();
        let file = dir.join("a.txt").unwrap_or_default();
        assert_eq!(fs.download(&file, 1, &mut out, &mut |_| true).ok(), Some(4));
        assert_eq!(out, b"ello");
        let sub = dir.join("sub").unwrap_or_default();
        assert!(matches!(
            fs.download(&sub, 0, &mut Vec::new(), &mut |_| true),
            Err(VfsError::Invalid(_))
        ));
    }

    #[test]
    fn rename_never_overwrites() {
        let Some((_guard, dir)) = tmp() else { return };
        let mut fs = LocalFs::new();
        let _ = fs.mkdir(&dir, "a");
        let _ = fs.mkdir(&dir, "b");
        assert!(matches!(fs.rename(&dir, "a", "b"), Err(VfsError::AlreadyExists(_))));
    }

    #[cfg(unix)]
    #[test]
    fn removing_a_symlink_keeps_its_target() {
        let Some((_guard, dir)) = tmp() else { return };
        let mut fs = LocalFs::new();
        let _ = fs.mkdir(&dir, "target");
        let _ = std::fs::write(LocalFs::to_os(&dir).join("target").join("keep.txt"), b"x");
        let _ = std::os::unix::fs::symlink(LocalFs::to_os(&dir).join("target"), LocalFs::to_os(&dir).join("link"));
        assert!(fs.remove(&dir, "link").is_ok());
        assert!(LocalFs::to_os(&dir).join("target").join("keep.txt").exists());
    }
}
