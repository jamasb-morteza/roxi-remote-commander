//! Per-UID admission for the local sandbox runner. A crash leaves a fenced
//! slot, not a reusable slot with an unconfirmed container still running.
use crate::{Error, Result, resources};
use serde::Serialize;
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub const SLOTS: usize = 2;
const DISK_RESERVE: u64 = 2 * 1024 * 1024 * 1024;
const MEMORY_RESERVE: u64 = 512 * 1024 * 1024;

#[derive(Debug, Serialize)]
pub struct SandboxCapabilities {
    pub rootless: bool,
    pub cgroup_v2: bool,
    pub systemd_manager: bool,
    pub cpu: bool,
    pub memory: bool,
    pub pids: bool,
    pub io_controller: bool,
    pub io_limit_verified: bool,
    pub persistent_storage_quota_verified: bool,
    pub writable_workspace_enabled: bool,
    pub max_concurrent: usize,
    pub graph_root_disk_available_bytes: Option<u64>,
    pub host_memory_available_bytes: Option<u64>,
}
#[derive(serde::Deserialize)]
struct Info {
    version: String,
    manager: String,
    rootless: bool,
    controllers: Vec<String>,
    graph_root: String,
}

pub async fn capabilities() -> Result<SandboxCapabilities> {
    if unsafe { libc::geteuid() } == 0 {
        return Err(Error::Isolation);
    }
    // Query only the local runtime; don't accept remote Podman backends.
    let out=super::bounded_command(super::podman().args(["info","--format",r#"{"version":{{json .Host.CgroupsVersion}},"manager":{{json .Host.CgroupManager}},"rootless":{{json .Host.Security.Rootless}},"controllers":{{json .Host.CgroupControllers}},"graph_root":{{json .Store.GraphRoot}}}"#]),65536).await?;
    let info: Info = serde_json::from_slice(&out).map_err(|_| Error::Isolation)?;
    let graph = Path::new(&info.graph_root);
    if !graph.is_absolute() || !graph.is_dir() {
        return Err(Error::Isolation);
    }
    let sample = resources::sample_own(graph)?;
    let has = |c: &str| info.controllers.iter().any(|v| v == c);
    Ok(SandboxCapabilities {
        rootless: info.rootless,
        cgroup_v2: info.version == "v2",
        systemd_manager: info.manager == "systemd",
        cpu: has("cpu"),
        memory: has("memory"),
        pids: has("pids"),
        io_controller: has("io"),
        io_limit_verified: false,
        persistent_storage_quota_verified: false,
        writable_workspace_enabled: false,
        max_concurrent: SLOTS,
        graph_root_disk_available_bytes: sample.disk_available_bytes,
        host_memory_available_bytes: sample.host_memory_available_bytes,
    })
}
impl SandboxCapabilities {
    pub(super) fn admit(&self, root: &Path) -> Result<()> {
        if !self.rootless || !self.cgroup_v2 || !self.systemd_manager || !self.cpu || !self.memory || !self.pids {
            return Err(Error::Isolation);
        }
        let sample = resources::sample_own(root)?;
        if sample.disk_available_bytes.is_none_or(|v| v < DISK_RESERVE)
            || self.graph_root_disk_available_bytes.is_none_or(|v| v < DISK_RESERVE)
            || self
                .host_memory_available_bytes
                .is_none_or(|v| v < MEMORY_RESERVE + SLOTS as u64 * 128 * 1024 * 1024)
        {
            return Err(Error::Capacity);
        }
        Ok(())
    }
    /// A read-only pilot does not establish I/O or persistent write quotas.
    pub fn admit_full_isolation(&self) -> Result<()> {
        if !(self.rootless
            && self.cgroup_v2
            && self.systemd_manager
            && self.cpu
            && self.memory
            && self.pids
            && self.io_controller
            && self.io_limit_verified
            && self.persistent_storage_quota_verified
            && self.writable_workspace_enabled)
        {
            return Err(Error::Isolation);
        }
        Ok(())
    }
}

fn private_dir(path: &Path) -> Result<()> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_dir() || m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o077 != 0 {
        return Err(Error::Isolation);
    }
    Ok(())
}
// Some managed Linux hosts expose only search permission on the runtime
// parent (0711). It must still be owned by this UID, not be a symlink,
// and deny listing and modification to other users. Actual slot directories
// and files retain the stricter private_dir / 0600 requirements.
fn runtime_parent(path: &Path) -> Result<()> {
    let m = fs::symlink_metadata(path)?;
    if !m.is_dir() || m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o066 != 0 {
        return Err(Error::Isolation);
    }
    Ok(())
}
fn slot_dir() -> Result<PathBuf> {
    let runtime = PathBuf::from(format!("/run/user/{}", unsafe { libc::geteuid() }));
    runtime_parent(&runtime)?;
    let dir = runtime.join("roxi-sandbox-slots");
    use std::os::unix::fs::DirBuilderExt;
    match fs::DirBuilder::new().mode(0o700).create(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e.into()),
    }
    private_dir(&dir)?;
    Ok(dir)
}
/// Contain runtime helper artifacts in a unique private working directory.
pub(super) fn work_dir(run: Uuid) -> Result<PathBuf> {
    use std::os::unix::fs::DirBuilderExt;
    let dir = slot_dir()?.join(format!("run-{run}"));
    fs::DirBuilder::new().mode(0o700).create(&dir)?;
    private_dir(&dir)?;
    Ok(dir)
}
pub(super) fn clean_work_dir(run: Uuid) -> Result<()> {
    let dir = slot_dir()?.join(format!("run-{run}"));
    match fs::symlink_metadata(&dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
        Ok(_) => {
            private_dir(&dir)?;
            fs::remove_dir_all(&dir)?;
            Ok(())
        }
    }
}
pub(super) struct Slot {
    file: File,
}
impl Slot {
    pub(super) fn acquire(run: Uuid) -> Result<Self> {
        Self::acquire_in(&slot_dir()?, run)
    }
    fn acquire_in(dir: &Path, run: Uuid) -> Result<Self> {
        private_dir(dir)?;
        for i in 0..SLOTS {
            let mut file = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
                .open(dir.join(format!("slot-{i}")))?;
            let m = file.metadata()?;
            if !m.is_file() || m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o077 != 0 || m.nlink() != 1 {
                return Err(Error::Isolation);
            }
            if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
                let e = std::io::Error::last_os_error();
                if e.raw_os_error() == Some(libc::EWOULDBLOCK) {
                    continue;
                }
                return Err(e.into());
            }
            // A nonempty marker survives process death. Do not guess whether a
            // previous container is dead, or delete it by a broad name filter.
            if file.metadata()?.len() != 0 {
                continue;
            }
            file.write_all(run.to_string().as_bytes())?;
            file.sync_all()?;
            File::open(dir)?.sync_all()?;
            return Ok(Self { file });
        }
        Err(Error::Capacity)
    }
    /// Only reacquire the exact durable run marker. Never clear a sibling
    /// slot or a slot that still has a live owner.
    pub(super) fn recover(run: Uuid) -> Result<Option<Self>> {
        let dir = slot_dir()?;
        for i in 0..SLOTS {
            let mut file = match OpenOptions::new()
                .read(true)
                .write(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
                .open(dir.join(format!("slot-{i}")))
            {
                Ok(file) => file,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e.into()),
            };
            let m = file.metadata()?;
            if !m.is_file() || m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o077 != 0 || m.nlink() != 1 {
                return Err(Error::Isolation);
            }
            let lock = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
            let mut marker = String::new();
            (&mut file).take(37).read_to_string(&mut marker)?;
            if Uuid::parse_str(&marker).ok() != Some(run) {
                continue;
            }
            if lock != 0 {
                return Err(Error::Conflict);
            }
            return Ok(Some(Self { file }));
        }
        Ok(None)
    }
    pub(super) fn release(self) -> Result<()> {
        self.file.set_len(0)?;
        self.file.sync_all()?;
        Ok(())
    }
}
#[derive(Debug, Serialize)]
pub struct SlotStatus {
    pub slot: usize,
    pub run_id: Option<Uuid>,
    pub occupied_or_fenced: bool,
}
pub fn slots() -> Result<Vec<SlotStatus>> {
    let dir = slot_dir()?;
    let mut result = Vec::new();
    for i in 0..SLOTS {
        let path = dir.join(format!("slot-{i}"));
        let mut file = match OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
            .open(path)
        {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                result.push(SlotStatus {
                    slot: i,
                    run_id: None,
                    occupied_or_fenced: false,
                });
                continue;
            }
            Err(e) => return Err(e.into()),
        };
        let m = file.metadata()?;
        if !m.is_file() || m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o077 != 0 || m.nlink() != 1 {
            return Err(Error::Isolation);
        }
        file.seek(SeekFrom::Start(0))?;
        let mut marker = String::new();
        (&mut file).take(37).read_to_string(&mut marker)?;
        let occupied_or_fenced =
            !marker.is_empty() || unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0;
        result.push(SlotStatus {
            slot: i,
            run_id: Uuid::parse_str(&marker).ok(),
            occupied_or_fenced,
        });
    }
    Ok(result)
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    #[test]
    fn search_only_runtime_parent_does_not_relax_private_slot_permissions() {
        let temp = tempfile::tempdir().unwrap();
        for mode in [0o700, 0o711, 0o710] {
            fs::set_permissions(temp.path(), fs::Permissions::from_mode(mode)).unwrap();
            assert!(runtime_parent(temp.path()).is_ok());
        }
        assert!(private_dir(temp.path()).is_err());
        for mode in [0o755, 0o730, 0o702, 0o744, 0o777] {
            fs::set_permissions(temp.path(), fs::Permissions::from_mode(mode)).unwrap();
            assert!(runtime_parent(temp.path()).is_err());
        }
        fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let link = temp.path().join("link");
        std::os::unix::fs::symlink(temp.path(), &link).unwrap();
        assert!(runtime_parent(&link).is_err());
        let child = temp.path().join("slots");
        fs::create_dir(&child).unwrap();
        fs::set_permissions(&child, fs::Permissions::from_mode(0o711)).unwrap();
        assert!(Slot::acquire_in(&child, Uuid::new_v4()).is_err());
    }
    #[test]
    fn slots_are_bounded_and_crash_markers_fail_closed() {
        let temp = tempfile::tempdir().unwrap();
        fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let a = Slot::acquire_in(temp.path(), Uuid::new_v4()).unwrap();
        let b = Slot::acquire_in(temp.path(), Uuid::new_v4()).unwrap();
        assert!(matches!(
            Slot::acquire_in(temp.path(), Uuid::new_v4()),
            Err(Error::Capacity)
        ));
        drop(a); // simulate lost owner; no proof of cleanup
        assert!(matches!(
            Slot::acquire_in(temp.path(), Uuid::new_v4()),
            Err(Error::Capacity)
        ));
        b.release().unwrap();
        let c = Slot::acquire_in(temp.path(), Uuid::new_v4()).unwrap();
        c.release().unwrap();
    }
}
