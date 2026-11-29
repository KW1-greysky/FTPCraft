//! What an agent may do. Everything not allowed here is refused, and refusals say why.

use std::path::{Path, PathBuf};

use ftpcraft_core::VPath;

#[derive(Clone, Debug, Default)]
pub struct Policy {
    /// Local folders the agent may read (upload sources, listings). Canonical paths.
    pub read_roots: Vec<PathBuf>,
    /// Local folders the agent may write into (download targets). Canonical paths.
    pub write_roots: Vec<PathBuf>,
    /// Saved servers the agent may use, by id or name. Empty = none.
    pub allowed_sites: Vec<String>,
    /// Remote paths must stay below this folder.
    pub remote_root: VPath,
    /// Only look and download; no changes on the server.
    pub read_only: bool,
    /// Allow deleting and overwriting.
    pub allow_destructive: bool,
    /// Environment variable holding the server password (if not in the keychain).
    pub password_env: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Denied(pub String);

impl Policy {
    /// Canonicalise roots; fails if a root doesn't exist.
    pub fn with_roots(mut self, read: &[PathBuf], write: &[PathBuf]) -> Result<Self, String> {
        let canon = |p: &PathBuf| std::fs::canonicalize(p).map_err(|e| format!("{}: {e}", p.display()));
        self.read_roots = read.iter().map(canon).collect::<Result<_, _>>()?;
        self.write_roots = write.iter().map(canon).collect::<Result<_, _>>()?;
        if self.read_roots.is_empty() || self.write_roots.is_empty() {
            return Err("both --automation-read-root and --automation-write-root are required".into());
        }
        Ok(self)
    }

    /// Resolve `path` (following links) and check it lies inside one of `roots`.
    /// A path that doesn't exist yet is checked through its parent.
    fn inside(path: &Path, roots: &[PathBuf], what: &str) -> Result<PathBuf, Denied> {
        let resolved = match std::fs::canonicalize(path) {
            Ok(p) => p,
            Err(_) => {
                let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
                    return Err(Denied(format!("{what} path is not allowed: {}", path.display())));
                };
                let parent = std::fs::canonicalize(parent)
                    .map_err(|_| Denied(format!("{what} folder does not exist: {}", parent.display())))?;
                parent.join(name)
            }
        };
        if roots.iter().any(|r| resolved.starts_with(r)) {
            Ok(resolved)
        } else {
            Err(Denied(format!(
                "{what} path is outside the allowed folders: {}",
                path.display()
            )))
        }
    }

    /// Local path the agent wants to read. Write roots count as readable too.
    pub fn local_read(&self, path: &Path) -> Result<PathBuf, Denied> {
        let roots: Vec<PathBuf> = self.read_roots.iter().chain(&self.write_roots).cloned().collect();
        Self::inside(path, &roots, "local")
    }

    /// Local path the agent wants to write to.
    pub fn local_write(&self, path: &Path) -> Result<PathBuf, Denied> {
        Self::inside(path, &self.write_roots, "local target")
    }

    /// Normalise a remote path and check it stays below the remote root.
    pub fn remote(&self, path: &str) -> Result<VPath, Denied> {
        let p = VPath::parse(path).map_err(|e| Denied(e.to_string()))?;
        if p.segments().starts_with(self.remote_root.segments()) {
            Ok(p)
        } else {
            Err(Denied(format!("remote path is outside {}: {p}", self.remote_root)))
        }
    }

    pub fn site_allowed(&self, id: u32, name: &str) -> bool {
        self.allowed_sites
            .iter()
            .any(|a| a == &id.to_string() || a.eq_ignore_ascii_case(name))
    }

    pub fn change(&self, what: &str) -> Result<(), Denied> {
        if self.read_only {
            Err(Denied(format!("{what} is not allowed: started with --read-only")))
        } else {
            Ok(())
        }
    }

    pub fn destructive(&self, what: &str) -> Result<(), Denied> {
        self.change(what)?;
        if self.allow_destructive {
            Ok(())
        } else {
            Err(Denied(format!(
                "{what} is not allowed: start with --allow-destructive to delete or overwrite"
            )))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy(read: &Path, write: &Path) -> Option<Policy> {
        Policy::default()
            .with_roots(&[read.to_path_buf()], &[write.to_path_buf()])
            .ok()
    }

    #[test]
    fn roots_are_required() {
        assert!(Policy::default().with_roots(&[], &[]).is_err());
    }

    #[test]
    fn local_paths_cannot_escape_the_roots() {
        let (Ok(read), Ok(write), Ok(other)) = (tempfile::tempdir(), tempfile::tempdir(), tempfile::tempdir()) else {
            return;
        };
        let Some(p) = policy(read.path(), write.path()) else {
            return;
        };
        let _ = std::fs::write(read.path().join("a.txt"), b"x");
        let _ = std::fs::write(other.path().join("secret.txt"), b"x");
        assert!(p.local_read(&read.path().join("a.txt")).is_ok());
        assert!(
            p.local_read(
                &read
                    .path()
                    .join("../")
                    .join(other.path().file_name().unwrap_or_default())
                    .join("secret.txt")
            )
            .is_err()
        );
        assert!(
            p.local_write(&read.path().join("a.txt")).is_err(),
            "read root is not writable"
        );
        assert!(
            p.local_write(&write.path().join("new.bin")).is_ok(),
            "new files inside the write root"
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_out_of_a_root_are_refused() {
        let (Ok(read), Ok(write), Ok(other)) = (tempfile::tempdir(), tempfile::tempdir(), tempfile::tempdir()) else {
            return;
        };
        let Some(p) = policy(read.path(), write.path()) else {
            return;
        };
        let _ = std::fs::write(other.path().join("secret.txt"), b"x");
        let _ = std::os::unix::fs::symlink(other.path(), read.path().join("link"));
        assert!(p.local_read(&read.path().join("link/secret.txt")).is_err());
    }

    #[test]
    fn remote_root_is_enforced_after_normalising() {
        let p = Policy {
            remote_root: VPath::parse("/www").unwrap_or_default(),
            ..Default::default()
        };
        assert!(p.remote("/www/html/index.html").is_ok());
        assert!(p.remote("/www/../etc/passwd").is_err());
        assert!(p.remote("/etc").is_err());
    }

    #[test]
    fn read_only_and_destructive_switches() {
        let ro = Policy {
            read_only: true,
            allow_destructive: true,
            ..Default::default()
        };
        assert!(ro.change("upload").is_err() && ro.destructive("delete").is_err());
        let normal = Policy::default();
        assert!(normal.change("upload").is_ok() && normal.destructive("delete").is_err());
    }
}
