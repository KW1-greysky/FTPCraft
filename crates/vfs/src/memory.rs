//! In-memory file system for the demo mode and tests.

use ftpcraft_core::{Entry, EntryKind, VPath, validate_name};

use crate::{Listing, Result, Vfs, VfsError};

#[derive(Clone, Debug, PartialEq)]
pub struct MemNode {
    pub entry: Entry,
    pub children: Vec<MemNode>,
}

impl MemNode {
    pub fn dir(name: &str, modified: Option<jiff::Timestamp>, children: Vec<MemNode>) -> Self {
        Self {
            entry: Entry {
                name: name.into(),
                kind: EntryKind::Dir,
                size: 0,
                modified,
                mode: Some(0o755),
                link_to_dir: false,
                hidden: false,
            },
            children,
        }
    }

    pub fn file(name: &str, size: u64, modified: Option<jiff::Timestamp>) -> Self {
        Self {
            entry: Entry {
                name: name.into(),
                kind: EntryKind::File,
                size,
                modified,
                mode: Some(0o644),
                link_to_dir: false,
                hidden: false,
            },
            children: Vec::new(),
        }
    }

    /// Size of a file, or of everything inside a folder.
    pub fn total_size(&self) -> u64 {
        if self.entry.kind == EntryKind::Dir {
            self.children.iter().map(MemNode::total_size).sum()
        } else {
            self.entry.size
        }
    }
}

#[derive(Clone, Debug)]
pub struct MemoryFs {
    label: String,
    home: VPath,
    root: MemNode,
}

impl MemoryFs {
    pub fn new(label: &str, home: VPath, children: Vec<MemNode>) -> Self {
        Self {
            label: label.into(),
            home,
            root: MemNode::dir("", None, children),
        }
    }

    fn node(&self, path: &VPath) -> Option<&MemNode> {
        let mut n = &self.root;
        for seg in path.segments() {
            n = n
                .children
                .iter()
                .find(|c| c.entry.kind == EntryKind::Dir && &c.entry.name == seg)?;
        }
        Some(n)
    }

    fn dir_mut(&mut self, path: &VPath) -> Result<&mut MemNode> {
        let mut n = &mut self.root;
        for seg in path.segments() {
            n = n
                .children
                .iter_mut()
                .find(|c| c.entry.kind == EntryKind::Dir && &c.entry.name == seg)
                .ok_or_else(|| VfsError::NotFound(path.to_string()))?;
        }
        Ok(n)
    }

    /// Copy of an entry (with everything below it).
    pub fn export(&self, dir: &VPath, name: &str) -> Option<MemNode> {
        self.node(dir)?.children.iter().find(|c| c.entry.name == name).cloned()
    }

    /// Insert or replace an entry.
    pub fn import(&mut self, dir: &VPath, node: MemNode) -> Result<()> {
        validate_name(&node.entry.name)?;
        let d = self.dir_mut(dir)?;
        d.children.retain(|c| c.entry.name != node.entry.name);
        d.children.push(node);
        Ok(())
    }
}

impl Vfs for MemoryFs {
    fn label(&self) -> &str {
        &self.label
    }

    fn home(&self) -> VPath {
        self.home.clone()
    }

    fn list(&mut self, dir: &VPath) -> Result<Listing> {
        let n = self.node(dir).ok_or_else(|| VfsError::NotFound(dir.to_string()))?;
        Ok(Listing {
            entries: n.children.iter().map(|c| c.entry.clone()).collect(),
            truncated: false,
            zoneless_times: false,
        })
    }

    fn mkdir(&mut self, dir: &VPath, name: &str) -> Result<()> {
        validate_name(name)?;
        let d = self.dir_mut(dir)?;
        if d.children.iter().any(|c| c.entry.name == name) {
            return Err(VfsError::AlreadyExists(name.into()));
        }
        d.children
            .push(MemNode::dir(name, Some(jiff::Timestamp::now()), Vec::new()));
        Ok(())
    }

    fn create_file(&mut self, dir: &VPath, name: &str) -> Result<()> {
        validate_name(name)?;
        let d = self.dir_mut(dir)?;
        if d.children.iter().any(|c| c.entry.name == name) {
            return Err(VfsError::AlreadyExists(name.into()));
        }
        d.children.push(MemNode::file(name, 0, Some(jiff::Timestamp::now())));
        Ok(())
    }

    fn rename(&mut self, dir: &VPath, from: &str, to: &str) -> Result<()> {
        validate_name(to)?;
        let d = self.dir_mut(dir)?;
        if d.children.iter().any(|c| c.entry.name == to) {
            return Err(VfsError::AlreadyExists(to.into()));
        }
        let n = d
            .children
            .iter_mut()
            .find(|c| c.entry.name == from)
            .ok_or_else(|| VfsError::NotFound(from.into()))?;
        n.entry.name = to.into();
        Ok(())
    }

    fn remove(&mut self, dir: &VPath, name: &str) -> Result<()> {
        let d = self.dir_mut(dir)?;
        let before = d.children.len();
        d.children.retain(|c| c.entry.name != name);
        if d.children.len() == before {
            return Err(VfsError::NotFound(name.into()));
        }
        Ok(())
    }

    fn remove_one(&mut self, dir: &VPath, name: &str, is_dir: bool) -> Result<()> {
        let path = dir.join(name)?;
        if self.stat(&path)?.kind == ftpcraft_core::EntryKind::Dir {
            if !is_dir {
                return Err(VfsError::Io(format!("{path}: is a folder")));
            }
            if !self.list(&path)?.entries.is_empty() {
                return Err(VfsError::Io(format!("{path}: not empty")));
            }
        }
        self.remove(dir, name)
    }

    fn set_mode(&mut self, dir: &VPath, name: &str, mode: u32) -> Result<()> {
        let d = self.dir_mut(dir)?;
        let n = d
            .children
            .iter_mut()
            .find(|c| c.entry.name == name)
            .ok_or_else(|| VfsError::NotFound(name.into()))?;
        n.entry.mode = Some(mode & 0o7777);
        Ok(())
    }

    fn stat(&mut self, path: &VPath) -> Result<Entry> {
        let (Some(parent), Some(name)) = (path.parent(), path.name()) else {
            return Ok(self.root.entry.clone());
        };
        self.node(&parent)
            .and_then(|d| d.children.iter().find(|c| c.entry.name == name))
            .map(|c| c.entry.clone())
            .ok_or_else(|| VfsError::NotFound(path.to_string()))
    }

    /// Files have a size but no content here: downloads deliver that many zero bytes.
    fn download(
        &mut self,
        from: &VPath,
        offset: u64,
        dst: &mut dyn std::io::Write,
        progress: crate::Progress<'_>,
    ) -> Result<u64> {
        let size = self.stat(from)?.size;
        let mut left = size.saturating_sub(offset);
        let zeros = vec![0u8; crate::CHUNK];
        let mut done = 0u64;
        while left > 0 {
            let n = left.min(crate::CHUNK as u64) as usize;
            dst.write_all(&zeros[..n]).map_err(|e| VfsError::Io(e.to_string()))?;
            done += n as u64;
            left -= n as u64;
            if !progress(done) {
                return Err(VfsError::Aborted);
            }
        }
        Ok(done)
    }

    fn as_memory_mut(&mut self) -> Option<&mut MemoryFs> {
        Some(self)
    }
}
