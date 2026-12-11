use super::{Workspace, staging::InodeIdentity};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::{
    ffi::CString,
    fs::File,
    os::{fd::AsRawFd, unix::fs::MetadataExt},
};

pub const MAX_DIRECTORY_ENTRIES: usize = 96;
const MAX_SCAN: usize = 1024;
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
fn split(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}
pub(crate) fn same_parent(path: &str, destination: &str) -> bool {
    valid_path(path) && valid_path(destination) && path != destination && split(path).0 == split(destination).0
}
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

    pub(crate) fn move_guarded(
        &self,
        path: &str,
        destination: &str,
        authorize: impl FnOnce() -> Result<()>,
    ) -> Result<DirectoryReceipt> {
        if !same_parent(path, destination) {
            return Err(Error::Invalid);
        }
        let (dir, leaf) = self.parent_for_edit(path)?;
        let dest = split(destination).1;
        ensure_missing(&dir, dest)?;
        let source = self.open_directory_entry(&dir, &leaf)?;
        let identity = InodeIdentity::fd(source.as_raw_fd())?;
        let kind = movable(&source)?;
        authorize()?;
        // Recheck the source after the authorization handshake. Destination
        // exclusion is enforced atomically by the kernel, not by this check.
        let current = self.open_directory_entry(&dir, &leaf)?;
        if InodeIdentity::fd(current.as_raw_fd())? != identity || movable(&current)? != kind {
            return Err(Error::Conflict);
        }
        let from = CString::new(leaf).map_err(|_| Error::Invalid)?;
        let to = CString::new(dest).map_err(|_| Error::Invalid)?;
        if unsafe {
            libc::syscall(
                libc::SYS_renameat2,
                dir.as_raw_fd(),
                from.as_ptr(),
                dir.as_raw_fd(),
                to.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        } != 0
        {
            return Err(no_overwrite_error());
        }
        // Side effect happened. Never return a definitive failure if the
        // resulting identity or durable directory sync is uncertain.
        let result = (|| -> Result<()> {
            let moved = self.open_directory_entry(&dir, dest)?;
            if InodeIdentity::fd(moved.as_raw_fd())? != identity {
                return Err(Error::Conflict);
            }
            dir.sync_all()?;
            Ok(())
        })();
        result.map_err(|_| Error::MutationOutcomeUnknown)?;
        Ok(DirectoryReceipt::Moved {
            path: path.into(),
            destination: destination.into(),
            entry_kind: kind,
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
fn movable(file: &File) -> Result<EntryKind> {
    let m = file.metadata()?;
    if m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o7022 != 0 {
        return Err(Error::Isolation);
    }
    if m.is_file() && m.nlink() == 1 {
        return Ok(EntryKind::File);
    }
    if m.is_dir() {
        // Initial move policy allows empty directories only. Recursive
        // subtree relocation needs separate mount/link/authority review.
        let mut entries = std::fs::read_dir(format!("/proc/self/fd/{}", file.as_raw_fd()))?;
        if entries.next().is_none() {
            return Ok(EntryKind::Directory);
        }
        return Err(Error::Conflict);
    }
    Err(Error::Invalid)
}
