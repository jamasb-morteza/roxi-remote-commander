//! Strict, bounded staging from pinned inodes. The runtime mount refers only
//! to our private directory; the original workspace is never mounted.
use crate::{Error, Result, filesystem::Workspace};
use std::{
    fs::{self, File, Metadata, OpenOptions},
    io::{self, Read},
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    },
    path::Path,
};
const MAX_BYTES: u64 = 64 * 1024 * 1024;
const MAX_ENTRIES: usize = 4096;
const MAX_DEPTH: usize = 32;

fn stable(a: &Metadata, b: &Metadata) -> bool {
    a.dev() == b.dev()
        && a.ino() == b.ino()
        && a.mode() == b.mode()
        && a.nlink() == b.nlink()
        && a.len() == b.len()
        && a.mtime() == b.mtime()
        && a.mtime_nsec() == b.mtime_nsec()
        && a.ctime() == b.ctime()
        && a.ctime_nsec() == b.ctime_nsec()
}

pub(super) fn copy(workspace: &Workspace, dest: &Path) -> Result<()> {
    let dir = workspace.open_directory(".")?;
    let mut budget = (MAX_ENTRIES, MAX_BYTES);
    stage(workspace, &dir, dest, 0, &mut budget)
}

fn stage(workspace: &Workspace, dir: &File, dest: &Path, depth: usize, budget: &mut (usize, u64)) -> Result<()> {
    if depth > MAX_DEPTH {
        return Err(Error::Capacity);
    }
    let before = dir.metadata()?;
    fs::create_dir(dest)?;
    fs::set_permissions(dest, fs::Permissions::from_mode(0o700))?;
    for item in fs::read_dir(format!("/proc/self/fd/{}", dir.as_raw_fd()))? {
        budget.0 = budget.0.checked_sub(1).ok_or(Error::Capacity)?;
        let name = item?.file_name();
        let name = name.to_str().ok_or(Error::Invalid)?;
        let target = dest.join(name);
        let entry = workspace.open_directory_entry(dir, name)?;
        let metadata = entry.metadata()?;
        if metadata.is_dir() {
            let child = workspace.open_relative_directory(dir, name)?;
            if !stable(&metadata, &child.metadata()?) {
                return Err(Error::Conflict);
            }
            stage(workspace, &child, &target, depth + 1, budget)?;
        } else if metadata.is_file() && metadata.nlink() == 1 {
            budget.1 = budget.1.checked_sub(metadata.len()).ok_or(Error::Capacity)?;
            let source = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC)
                .open(format!("/proc/self/fd/{}", entry.as_raw_fd()))?;
            if !stable(&metadata, &source.metadata()?) {
                return Err(Error::Conflict);
            }
            let mut output = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&target)?;
            let copied = io::copy(&mut (&source).take(metadata.len() + 1), &mut output)?;
            if copied != metadata.len() || !stable(&metadata, &source.metadata()?) {
                return Err(Error::Conflict);
            }
            // Preserve only owner execute permission, never setuid/setgid.
            output.set_permissions(fs::Permissions::from_mode(0o600 | (metadata.mode() & 0o100)))?;
        } else {
            return Err(Error::Isolation);
        }
    }
    if !stable(&before, &dir.metadata()?) {
        return Err(Error::Conflict);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pinned_root_does_not_follow_replacement() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("marker"), "original").unwrap();
        let workspace = Workspace::open(&root).unwrap();
        fs::rename(&root, temp.path().join("old")).unwrap();
        fs::create_dir(&root).unwrap();
        fs::write(root.join("marker"), "replacement").unwrap();
        let staged = temp.path().join("staged");
        copy(&workspace, &staged).unwrap();
        assert_eq!(fs::read_to_string(staged.join("marker")).unwrap(), "original");
    }
    #[test]
    fn rejects_symlinks_hardlinks_and_oversized_files() {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        fs::create_dir(&root).unwrap();
        let file = root.join("file");
        fs::write(&file, "fixture").unwrap();
        let workspace = Workspace::open(&root).unwrap();
        let link = root.join("link");
        symlink(&file, &link).unwrap();
        assert!(copy(&workspace, &temp.path().join("a")).is_err());
        fs::remove_file(&link).unwrap();
        fs::hard_link(&file, &link).unwrap();
        assert!(copy(&workspace, &temp.path().join("b")).is_err());
        fs::remove_file(&link).unwrap();
        File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_len(MAX_BYTES + 1)
            .unwrap();
        assert!(matches!(copy(&workspace, &temp.path().join("c")), Err(Error::Capacity)));
    }
}
