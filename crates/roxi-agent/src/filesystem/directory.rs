use super::{Workspace, staging::InodeIdentity};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    ffi::CString,
    fs::File,
    os::{fd::AsRawFd, unix::fs::MetadataExt},
};

pub const MAX_DIRECTORY_ENTRIES: usize = 96;
pub const MAX_RECURSIVE_DIRECTORY_ENTRIES: usize = 256;
pub const MAX_LIST_DEPTH: u8 = 4;
const MAX_SCAN: usize = 1024;
const MAX_RECURSIVE_SCAN: usize = 4096;
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DirectoryEntry {
    pub name: String,
    pub kind: EntryKind,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    File,
    Directory,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DirectoryListing {
    pub path: String,
    pub entries: Vec<DirectoryEntry>,
    pub truncated: bool,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DirectoryReceipt {
    Created {
        path: String,
    },
    Moved {
        path: String,
        destination: String,
        entry_kind: EntryKind,
    },
}
pub(crate) fn valid_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 4096
        && !path.chars().any(char::is_control)
        && path
            .split('/')
            .all(|c| !c.is_empty() && c != "." && c != ".." && !c.starts_with(".roxi-edit-") && c.len() <= 255)
}
pub(crate) fn valid_move(path: &str, destination: &str) -> bool {
    valid_path(path)
        && valid_path(destination)
        && path != destination
        && !destination
            .strip_prefix(path)
            .is_some_and(|suffix| suffix.starts_with('/'))
}
const MAX_SUBTREE_NODES: usize = 256;
const MAX_SUBTREE_DEPTH: usize = 16;

impl Workspace {
    /// Non-recursive, bounded metadata listing. No link resolution, mount
    /// traversal, file content, hidden Roxi staging entries or special files.
    pub fn list_directory(&self, path: &str) -> Result<DirectoryListing> {
        if path != "." && !valid_path(path) {
            return Err(Error::Invalid);
        }
        let dir = self.open_directory(path)?;
        let mut entries = Vec::new();
        let mut truncated = false;
        for (i, item) in std::fs::read_dir(format!("/proc/self/fd/{}", dir.as_raw_fd()))?.enumerate() {
            if i >= MAX_SCAN || entries.len() >= MAX_DIRECTORY_ENTRIES {
                truncated = true;
                break;
            }
            let item = item?;
            let Ok(name) = item.file_name().into_string() else {
                truncated = true;
                continue;
            };
            if !valid_path(&name) {
                truncated = true;
                continue;
            }
            // Open and classify the entry by FD, with NO_XDEV and NO_SYMLINKS.
            let entry = match self.open_directory_entry(&dir, &name) {
                Ok(f) => f,
                Err(_) => {
                    truncated = true;
                    continue;
                }
            };
            let m = entry.metadata()?;
            let kind = if m.is_dir() {
                EntryKind::Directory
            } else if m.is_file() && m.nlink() == 1 {
                EntryKind::File
            } else {
                truncated = true;
                continue;
            };
            entries.push(DirectoryEntry { name, kind });
        }
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(DirectoryListing {
            path: path.into(),
            entries,
            truncated,
        })
    }

    /// Bounded directory listing with optional recursion depth (1..=4).
    /// Depth 1 matches `list_directory` identically; depth 2..=4 returns sorted
    /// workspace-relative paths under `path` up to MAX_RECURSIVE_DIRECTORY_ENTRIES.
    pub fn list_directory_with_depth(&self, path: &str, depth: u8) -> Result<DirectoryListing> {
        if !(1..=MAX_LIST_DEPTH).contains(&depth) {
            return Err(Error::Invalid);
        }
        if depth == 1 {
            return self.list_directory(path);
        }
        if path != "." && !valid_path(path) {
            return Err(Error::Invalid);
        }
        let dir = self.open_directory(path)?;
        let mut entries = Vec::new();
        let mut scanned = 0usize;
        let mut truncated = false;
        self.collect_directory_recursive(&dir, "", 1, depth, &mut entries, &mut scanned, &mut truncated)?;
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(DirectoryListing {
            path: path.into(),
            entries,
            truncated,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_directory_recursive(
        &self,
        dir: &File,
        prefix: &str,
        current_depth: u8,
        max_depth: u8,
        entries: &mut Vec<DirectoryEntry>,
        scanned: &mut usize,
        truncated: &mut bool,
    ) -> Result<()> {
        let mut names = Vec::new();
        for item in std::fs::read_dir(format!("/proc/self/fd/{}", dir.as_raw_fd()))? {
            if *scanned >= MAX_RECURSIVE_SCAN {
                *truncated = true;
                break;
            }
            *scanned += 1;
            let item = item?;
            let Ok(name) = item.file_name().into_string() else {
                *truncated = true;
                continue;
            };
            if !valid_path(&name) || name.contains('/') {
                *truncated = true;
                continue;
            }
            names.push(name);
        }
        names.sort();
        for name in names {
            if entries.len() >= MAX_RECURSIVE_DIRECTORY_ENTRIES {
                *truncated = true;
                break;
            }
            let entry = match self.open_directory_entry(dir, &name) {
                Ok(f) => f,
                Err(_) => {
                    *truncated = true;
                    continue;
                }
            };
            let m = entry.metadata()?;
            let kind = if m.is_dir() {
                EntryKind::Directory
            } else if m.is_file() && m.nlink() == 1 {
                EntryKind::File
            } else {
                *truncated = true;
                continue;
            };
            let relative = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            if relative.len() > 4096 {
                *truncated = true;
                continue;
            }
            entries.push(DirectoryEntry {
                name: relative.clone(),
                kind,
            });
            if kind == EntryKind::Directory && current_depth < max_depth {
                if let Ok(sub) = self.open_relative_directory(dir, &name) {
                    self.collect_directory_recursive(
                        &sub,
                        &relative,
                        current_depth + 1,
                        max_depth,
                        entries,
                        scanned,
                        truncated,
                    )?;
                } else {
                    *truncated = true;
                }
            }
        }
        Ok(())
    }

    pub(crate) fn create_directory_guarded(
        &self,
        path: &str,
        authorize: impl FnOnce() -> Result<()>,
    ) -> Result<DirectoryReceipt> {
        if !valid_path(path) {
            return Err(Error::Invalid);
        }
        let (dir, leaf) = self.parent_for_edit(path)?;
        ensure_missing(&dir, &leaf)?;
        authorize()?;
        let name = CString::new(leaf).map_err(|_| Error::Invalid)?;
        if unsafe { libc::mkdirat(dir.as_raw_fd(), name.as_ptr(), 0o700) } != 0 {
            return Err(no_overwrite_error());
        }
        (|| -> Result<()> {
            let created = self.open_relative_directory(&dir, name.to_str().map_err(|_| Error::Invalid)?)?;
            let m = created.metadata()?;
            if !m.is_dir() || m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o077 != 0 {
                return Err(Error::Conflict);
            }
            created.sync_all()?;
            dir.sync_all()?;
            Ok(())
        })()
        .map_err(|_| Error::MutationOutcomeUnknown)?;
        Ok(DirectoryReceipt::Created { path: path.into() })
    }

    /// Recursively create missing directory components inside the workspace
    /// (similar to `mkdir -p`), succeeding idempotently if the directory
    /// already exists with safe ownership/permissions. Never follows symlinks
    /// or crosses mounts.
    pub fn create_directory_recursive_local(&self, path: &str) -> Result<DirectoryReceipt> {
        self.create_directory_recursive_guarded(path, || Ok(()))
    }

    pub(crate) fn create_directory_recursive_guarded(
        &self,
        path: &str,
        authorize: impl FnOnce() -> Result<()>,
    ) -> Result<DirectoryReceipt> {
        if !valid_path(path) {
            return Err(Error::Invalid);
        }
        let uid = unsafe { libc::geteuid() };
        let root_dev = self.directory_file().metadata()?.dev();
        let check_dir = |dir: &File| -> Result<()> {
            let m = dir.metadata()?;
            if !m.is_dir() || m.uid() != uid || m.mode() & 0o022 != 0 || m.dev() != root_dev {
                return Err(Error::Isolation);
            }
            Ok(())
        };
        let mut current = self.clone_pinned()?;
        check_dir(current.directory_file())?;
        let parts: Vec<&str> = path.split('/').collect();
        let mut authorized = false;
        let mut authorize = Some(authorize);
        for part in parts {
            match self.open_relative_directory(current.directory_file(), part) {
                Ok(existing) => {
                    check_dir(&existing)?;
                    current = Workspace::from_pinned_fd(existing.into())?;
                }
                Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {
                    if unsafe { libc::flock(current.pinned_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
                        return Err(Error::Conflict);
                    }
                    if !authorized {
                        if let Some(auth) = authorize.take() {
                            auth()?;
                        }
                        authorized = true;
                    }
                    let name = CString::new(part).map_err(|_| Error::Invalid)?;
                    if unsafe { libc::mkdirat(current.pinned_fd(), name.as_ptr(), 0o700) } != 0 {
                        let err = std::io::Error::last_os_error();
                        if err.kind() != std::io::ErrorKind::AlreadyExists {
                            return Err(err.into());
                        }
                    }
                    let next = self
                        .open_relative_directory(current.directory_file(), part)
                        .map_err(|_| Error::Conflict)?;
                    check_dir(&next)?;
                    next.sync_all().map_err(|_| Error::MutationOutcomeUnknown)?;
                    current
                        .directory_file()
                        .sync_all()
                        .map_err(|_| Error::MutationOutcomeUnknown)?;
                    current = Workspace::from_pinned_fd(next.into())?;
                }
                Err(Error::Io(e)) if e.raw_os_error() == Some(libc::ENOTDIR) => return Err(Error::Conflict),
                Err(e) => return Err(e),
            }
        }
        if !authorized {
            if let Some(auth) = authorize.take() {
                auth()?;
            }
        }
        Ok(DirectoryReceipt::Created { path: path.into() })
    }

    pub(crate) fn move_guarded(
        &self,
        destination_parent: Option<&Self>,
        path: &str,
        destination: &str,
        authorize: impl FnOnce() -> Result<()>,
    ) -> Result<DirectoryReceipt> {
        if !valid_path(path)
            || !valid_path(destination)
            || path.contains('/')
            || destination.contains('/')
            || (destination_parent.is_none() && path == destination)
        {
            return Err(Error::Invalid);
        }
        let from_dir = self.directory_file();
        let to_dir = destination_parent.unwrap_or(self).directory_file();
        let first = from_dir.metadata()?;
        let second = to_dir.metadata()?;
        if first.dev() != second.dev() || destination_parent.is_some() && first.ino() == second.ino() {
            return Err(Error::Isolation);
        }
        for dir in [from_dir, to_dir] {
            let m = dir.metadata()?;
            if !m.is_dir() || m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o022 != 0 {
                return Err(Error::Isolation);
            }
        }
        // Nonblocking cooperative locks on both pinned open descriptions,
        // retained by the parent until the worker has been reaped.
        let (first_lock, second_lock) = if first.ino() <= second.ino() {
            (from_dir, to_dir)
        } else {
            (to_dir, from_dir)
        };
        for dir in [first_lock, second_lock] {
            if unsafe { libc::flock(dir.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
                return Err(Error::Conflict);
            }
        }
        ensure_missing(to_dir, destination)?;
        let before = self.subtree(from_dir, path)?;
        let kind = before.get("").ok_or(Error::Isolation)?.kind;
        authorize()?;
        // A changed or unsafe source must never be knowingly moved. Kernel
        // RENAME_NOREPLACE independently protects the destination.
        let current = self.subtree(from_dir, path).map_err(|_| Error::Conflict)?;
        if current != before {
            return Err(Error::Conflict);
        }
        let from = CString::new(path).map_err(|_| Error::Invalid)?;
        let to = CString::new(destination).map_err(|_| Error::Invalid)?;
        if unsafe {
            libc::syscall(
                libc::SYS_renameat2,
                from_dir.as_raw_fd(),
                from.as_ptr(),
                to_dir.as_raw_fd(),
                to.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        } != 0
        {
            return Err(no_overwrite_error());
        }
        (|| -> Result<()> {
            let mut after = self.subtree(to_dir, destination)?;
            // Rename itself may change the root's ctime, not its identity.
            let expected = before.get("").ok_or(Error::Isolation)?;
            after.get_mut("").ok_or(Error::Isolation)?.ctime = expected.ctime;
            if after != before {
                return Err(Error::Conflict);
            }
            from_dir.sync_all()?;
            if destination_parent.is_some() {
                to_dir.sync_all()?;
            }
            Ok(())
        })()
        .map_err(|_| Error::MutationOutcomeUnknown)?;
        Ok(DirectoryReceipt::Moved {
            path: path.into(),
            destination: destination.into(),
            entry_kind: kind,
        })
    }

    fn subtree(&self, parent: &File, name: &str) -> Result<BTreeMap<String, Node>> {
        let mut nodes = BTreeMap::new();
        self.scan_node(parent, name, "", 0, &mut nodes)?;
        Ok(nodes)
    }
    fn scan_node(
        &self,
        parent: &File,
        name: &str,
        relative: &str,
        depth: usize,
        nodes: &mut BTreeMap<String, Node>,
    ) -> Result<()> {
        if depth > MAX_SUBTREE_DEPTH || nodes.len() >= MAX_SUBTREE_NODES || relative.len() > 4096 {
            return Err(Error::Capacity);
        }
        let file = self.open_directory_entry(parent, name)?;
        let node = Node::read(&file)?;
        let kind = node.kind;
        nodes.insert(relative.into(), node.clone());
        if kind == EntryKind::Directory {
            let dir = self.open_relative_directory(parent, name)?;
            if Node::read(&dir)? != node {
                return Err(Error::Conflict);
            }
            for item in std::fs::read_dir(format!("/proc/self/fd/{}", dir.as_raw_fd()))? {
                let child = item?.file_name().into_string().map_err(|_| Error::Invalid)?;
                if !valid_path(&child) || child.contains('/') {
                    return Err(Error::Invalid);
                }
                let relative = if relative.is_empty() {
                    child.clone()
                } else {
                    format!("{relative}/{child}")
                };
                self.scan_node(&dir, &child, &relative, depth + 1, nodes)?;
            }
            if Node::read(&dir)? != node {
                return Err(Error::Conflict);
            }
        }
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct Node {
    identity: InodeIdentity,
    kind: EntryKind,
    mode: u32,
    links: u64,
    size: u64,
    mtime: (i64, i64),
    ctime: (i64, i64),
}
impl Node {
    fn read(file: &File) -> Result<Self> {
        let m = file.metadata()?;
        if m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o7022 != 0 {
            return Err(Error::Isolation);
        }
        let kind = if m.is_dir() {
            EntryKind::Directory
        } else if m.is_file() && m.nlink() == 1 {
            EntryKind::File
        } else {
            return Err(Error::Invalid);
        };
        Ok(Self {
            identity: InodeIdentity::fd(file.as_raw_fd())?,
            kind,
            mode: m.mode(),
            links: m.nlink(),
            size: m.len(),
            mtime: (m.mtime(), m.mtime_nsec()),
            ctime: (m.ctime(), m.ctime_nsec()),
        })
    }
}

fn no_overwrite_error() -> Error {
    let e = std::io::Error::last_os_error();
    if matches!(e.raw_os_error(), Some(libc::EEXIST) | Some(libc::ENOTEMPTY)) {
        Error::Conflict
    } else {
        e.into()
    }
}
fn ensure_missing(dir: &File, name: &str) -> Result<()> {
    let name = CString::new(name).map_err(|_| Error::Invalid)?;
    let mut stat: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstatat(dir.as_raw_fd(), name.as_ptr(), &mut stat, libc::AT_SYMLINK_NOFOLLOW) } == 0 {
        return Err(Error::Conflict);
    }
    let error = std::io::Error::last_os_error();
    if error.kind() != std::io::ErrorKind::NotFound {
        return Err(error.into());
    }
    Ok(())
}
