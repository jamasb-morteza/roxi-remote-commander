//! Cooperative admission leases for operator-approved roots. Not a sandbox.
use super::Scope;
use crate::{Error, Result, filesystem::Workspace};
use std::{
    collections::BTreeMap,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};
use uuid::Uuid;

type Identity = (u64, u64);
type Key = (Scope, Uuid);

struct Root {
    path: PathBuf,
    pinned: Workspace,
    ancestry: Vec<Identity>,
    mount: u64,
}
impl Root {
    fn open(path: &Path) -> Result<Self> {
        if !path.is_absolute() {
            return Err(Error::Invalid);
        }
        let path = path.canonicalize()?;
        let pinned = Workspace::open(&path)?;
        let mount = pinned.lease_mount_id()?;
        // A subtree mount can hide the true ancestors of an alias. Fail closed
        // instead of claiming that comparing names or root inode alone is sufficient.
        let info = std::fs::read_to_string("/proc/self/mountinfo")?;
        let full_root = info.lines().any(|line| {
            let fields: Vec<_> = line.split_whitespace().take(5).collect();
            fields.len() == 5 && fields[0].parse::<u64>().ok() == Some(mount) && fields[3] == "/"
        });
        if !full_root {
            return Err(Error::Isolation);
        }
        let ancestry = Self::ancestors(&path)?;
        if ancestry.first().copied() != Some(pinned.lease_identity()?) {
            return Err(Error::Conflict);
        }
        Ok(Self {
            path,
            pinned,
            ancestry,
            mount,
        })
    }
    fn ancestors(path: &Path) -> Result<Vec<Identity>> {
        path.ancestors()
            .map(|p| {
                let m = std::fs::symlink_metadata(p)?;
                if !m.is_dir() {
                    return Err(Error::Conflict);
                }
                Ok((m.dev(), m.ino()))
            })
            .collect()
    }
    fn current(&self) -> bool {
        // Reopen through the no-symlink workspace resolver. A renamed, replaced
        // or remounted approval must not dispatch against a different root.
        (|| -> Result<bool> {
            if self.path.canonicalize()? != self.path {
                return Ok(false);
            }
            let current = Self::open(&self.path)?;
            Ok(current.mount == self.mount
                && current.pinned.lease_identity()? == self.pinned.lease_identity()?
                && current.ancestry == self.ancestry)
        })()
        .unwrap_or(false)
    }
    fn overlaps(&self, other: &Self) -> bool {
        self.path.starts_with(&other.path)
            || other.path.starts_with(&self.path)
            || self.ancestry.contains(&other.ancestry[0])
            || other.ancestry.contains(&self.ancestry[0])
    }
}

#[derive(Default)]
pub(super) struct Workspaces {
    roots: BTreeMap<Key, Root>,
}
impl Workspaces {
    pub fn register(&mut self, scope: Scope, id: Uuid, path: &Path) -> Result<()> {
        if scope.profile.is_nil() || scope.project.is_nil() || id.is_nil() {
            return Err(Error::Invalid);
        }
        if self.roots.contains_key(&(scope, id)) {
            return Err(Error::Conflict);
        }
        if self.roots.len() >= 256 {
            return Err(Error::Capacity);
        }
        self.roots.insert((scope, id), Root::open(path)?);
        Ok(())
    }
    pub fn remove(&mut self, scope: Scope, id: Uuid) -> Result<()> {
        self.roots.remove(&(scope, id)).map(|_| ()).ok_or(Error::Invalid)
    }
    pub fn current(&self, scope: Scope, id: Uuid) -> bool {
        self.roots.get(&(scope, id)).is_some_and(Root::current)
    }
    pub fn approved(&self, scope: Scope, id: Uuid, path: &Path) -> Result<Workspace> {
        let root = self.roots.get(&(scope, id)).ok_or(Error::Authentication)?;
        if root.path != path || !root.current() {
            return Err(Error::Authentication);
        }
        root.pinned.clone_pinned()
    }
    pub fn conflicts(&self, a: super::Request, b: super::Request) -> bool {
        match (
            self.roots.get(&(a.scope, a.workspace)),
            self.roots.get(&(b.scope, b.workspace)),
        ) {
            (Some(a), Some(b)) => a.overlaps(b),
            _ => true,
        }
    }
}
