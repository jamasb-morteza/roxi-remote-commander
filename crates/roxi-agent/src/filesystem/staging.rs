//! Durable identity for an anonymous staging inode, before it acquires a name.
use super::Workspace;
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::{
    ffi::CStr,
    fs::File,
    os::fd::AsRawFd,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct InodeIdentity {
    dev_major: u32,
    dev_minor: u32,
    ino: u64,
    birth_sec: i64,
    birth_nsec: u32,
    mount: u64,
    uid: u32,
    kind: u16,
}
impl InodeIdentity {
    fn stat(dir: i32, name: &CStr) -> Result<(Self, u32)> {
        let mut s: libc::statx = unsafe { std::mem::zeroed() };
        let required = libc::STATX_BASIC_STATS | libc::STATX_BTIME | libc::STATX_MNT_ID;
        if unsafe {
            libc::statx(
                dir,
                name.as_ptr(),
                libc::AT_EMPTY_PATH | libc::AT_SYMLINK_NOFOLLOW,
                required,
                &mut s,
            )
        } != 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
        if s.stx_mask & required != required {
            return Err(Error::Isolation);
        }
        Ok((
            Self {
                dev_major: s.stx_dev_major,
                dev_minor: s.stx_dev_minor,
                ino: s.stx_ino,
                birth_sec: s.stx_btime.tv_sec,
                birth_nsec: s.stx_btime.tv_nsec,
                mount: s.stx_mnt_id,
                uid: s.stx_uid,
                kind: s.stx_mode & libc::S_IFMT as u16,
            },
            s.stx_nlink,
        ))
    }
    pub(crate) fn fd(fd: i32) -> Result<Self> {
        Ok(Self::stat(fd, c"")?.0)
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StageInode {
    pub(crate) name: uuid::Uuid,
    identity: InodeIdentity,
}
impl StageInode {
    pub(crate) fn new(file: &File) -> Result<Self> {
        let (identity, links) = InodeIdentity::stat(file.as_raw_fd(), c"")?;
        if links != 0 || identity.kind != libc::S_IFREG as u16 || identity.uid != unsafe { libc::geteuid() } {
            return Err(Error::Isolation);
        }
        Ok(Self {
            name: uuid::Uuid::new_v4(),
            identity,
        })
    }
    pub(crate) fn filename(&self) -> std::ffi::CString {
        std::ffi::CString::new(format!(".roxi-edit-{}", self.name)).expect("UUID filename")
    }
    pub(crate) fn validate(&self, parent: &InodeIdentity) -> Result<()> {
        if self.name.is_nil()
            || self.identity.kind != libc::S_IFREG as u16
            || self.identity.uid != unsafe { libc::geteuid() }
            || self.identity.mount != parent.mount
            || self.identity.dev_major != parent.dev_major
            || self.identity.dev_minor != parent.dev_minor
        {
            return Err(Error::Isolation);
        }
        Ok(())
    }
    /// Only while the caller owns the directory's cooperative writer lock.
    pub(crate) fn present(&self, dir: &File) -> Result<bool> {
        match InodeIdentity::stat(dir.as_raw_fd(), &self.filename()) {
            Ok((actual, 1)) if actual == self.identity => Ok(true),
            Ok(_) => Err(Error::Conflict),
            Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        }
    }
    pub(crate) fn cleanup(&self, dir: &File) -> Result<()> {
        if self.present(dir)? {
            if unsafe { libc::unlinkat(dir.as_raw_fd(), self.filename().as_ptr(), 0) } != 0 {
                return Err(std::io::Error::last_os_error().into());
            }
        }
        dir.sync_all()?;
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StageRecord {
    pub(crate) root: PathBuf,
    pub(crate) target: String,
    pub(crate) root_identity: InodeIdentity,
    pub(crate) parent_identity: InodeIdentity,
    pub(crate) inode: StageInode,
}
impl StageRecord {
    pub(crate) fn cleanup(&self) -> Result<()> {
        if !self.root.is_absolute() || self.root.canonicalize()? != self.root || self.root == Path::new("/") {
            return Err(Error::Conflict);
        }
        let root = Workspace::open(&self.root)?;
        if InodeIdentity::fd(root.pinned_fd())? != self.root_identity {
            return Err(Error::Conflict);
        }
        let (parent, leaf) = root.mutation_parent(&self.target)?;
        if InodeIdentity::fd(parent.pinned_fd())? != self.parent_identity {
            return Err(Error::Conflict);
        }
        self.inode.validate(&self.parent_identity)?;
        let (dir, _) = parent.parent_for_edit(&leaf)?;
        if InodeIdentity::fd(dir.as_raw_fd())? != self.parent_identity {
            return Err(Error::Conflict);
        }
        self.inode.cleanup(&dir)
    }
}
#[derive(Clone, Copy)]
pub(crate) enum StageEvent<'a> {
    Authorize,
    Prepared(&'a StageInode),
    Linked,
}
