//! Native, typed local mutation pilot. No shell, arbitrary program, remote
//! dispatch, or inherited credentials. The only writable tree is the pinned
//! parent directory of the locally approved file.
use super::read_worker::{
    CPU, Evidence, MEMORY, PID_LIMIT, WALL, channel, confinement, empty_scope, terminate, verify, verify_binary,
};
use crate::{
    Error, Result,
    filesystem::{
        Mutation, MutationReceipt, Workspace,
        staging::{InodeIdentity, StageEvent, StageInode, StageRecord},
    },
    journal::{Receipt, TerminalState},
    profiles::Store,
    resources,
};
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::{fs::MetadataExt, net::UnixStream, process::CommandExt},
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, AtomicU8, Ordering},
    time::{Duration, Instant},
};
use uuid::Uuid;

const PAYLOAD_MAX: usize = 65536;

#[derive(Default)]
pub struct MutationControl(AtomicU8);
impl MutationControl {
    /// Cancellation is accepted only before the irreversible authorization
    /// boundary. A caller must not report a post-boundary job as cancelled.
    pub fn cancel(&self) -> Result<()> {
        match self.0.compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) | Err(1) => Ok(()),
            Err(_) => Err(Error::Conflict),
        }
    }
    pub(crate) fn is_cancelled(&self) -> bool {
        self.cancelled()
    }
    fn cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire) == 1
    }
    fn reserve_commit(&self) -> Result<()> {
        self.0
            .compare_exchange(0, 2, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| ())
            .map_err(|_| Error::Conflict)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum StageProgress {
    Reserved,
    Linked,
    Cleared,
}

pub struct NativeMutationBackend {
    binary: PathBuf,
    fenced: AtomicBool,
}
pub(crate) struct PreparedMutation {
    root_path: PathBuf,
    root: Workspace,
    parent: Workspace,
    destination_parent: Option<Workspace>,
    destination_identity: Option<(u64, u64, u64)>,
    operation: Mutation,
    leaf_operation: Mutation,
    identity: (u64, u64),
    mount: u64,
}
impl PreparedMutation {
    pub(crate) fn new(root: &Path, operation: Mutation, owner: &Store, binary: &Path) -> Result<Self> {
        operation.validate_paths()?;
        if serde_json::to_vec(&operation).map_err(|_| Error::Invalid)?.len() > PAYLOAD_MAX {
            return Err(Error::Capacity);
        }
        let root_path = root.canonicalize()?;
        if root_path != root || root_path == Path::new("/") {
            return Err(Error::Isolation);
        }
        let state = owner.root().canonicalize()?;
        if state.starts_with(&root_path) || root_path.starts_with(&state) || binary.starts_with(&root_path) {
            return Err(Error::Isolation);
        }
        // The operator must supply an unambiguous, non-shared-writable root.
        let uid = unsafe { libc::geteuid() };
        for ancestor in root_path.ancestors() {
            let m = std::fs::symlink_metadata(ancestor)?;
            if !m.is_dir()
                || ![0, uid].contains(&m.uid())
                || (m.mode() & 0o022 != 0 && !(m.uid() == 0 && m.mode() & 0o1000 != 0))
            {
                return Err(Error::Isolation);
            }
        }
        let root = Workspace::open(&root_path)?;
        let (parent, leaf) = root.mutation_parent(operation.path())?;
        let identity = parent.lease_identity()?;
        let mount = parent.lease_mount_id()?;
        let (destination_parent, destination_identity) = if let Mutation::Move { destination, .. } = &operation {
            let (target, _) = root.mutation_parent(destination)?;
            let id = target.lease_identity()?;
            let target_mount = target.lease_mount_id()?;
            if id.0 != identity.0 || target_mount != mount {
                return Err(Error::Isolation);
            }
            let same_path =
                operation.path().rsplit_once('/').map(|(p, _)| p) == destination.rsplit_once('/').map(|(p, _)| p);
            if same_path != (id == identity) {
                return Err(Error::Conflict);
            }
            if same_path {
                (None, None)
            } else {
                (Some(target), Some((id.0, id.1, target_mount)))
            }
        } else {
            (None, None)
        };
        let leaf_operation = operation.clone().with_leaf(leaf);
        Ok(Self {
            root_path,
            root,
            parent,
            destination_parent,
            destination_identity,
            operation,
            leaf_operation,
            identity,
            mount,
        })
    }
    pub(crate) fn matches_workspace(&self, workspace: &Workspace) -> Result<()> {
        if self.root.lease_identity()? != workspace.lease_identity()?
            || self.root.lease_mount_id()? != workspace.lease_mount_id()?
        {
            return Err(Error::Conflict);
        }
        Ok(())
    }
    pub(crate) fn revalidate(&self) -> Result<()> {
        if self.root_path.canonicalize()? != self.root_path {
            return Err(Error::Conflict);
        }
        let root = Workspace::open(&self.root_path)?;
        if root.lease_identity()? != self.root.lease_identity()?
            || root.lease_mount_id()? != self.root.lease_mount_id()?
        {
            return Err(Error::Conflict);
        }
        let (parent, _) = root.mutation_parent(self.operation.path())?;
        if parent.lease_identity()? != self.identity || parent.lease_mount_id()? != self.mount {
            return Err(Error::Conflict);
        }
        if let Mutation::Move { destination, .. } = &self.operation {
            let (target, _) = root.mutation_parent(destination)?;
            let id = target.lease_identity()?;
            let mount = target.lease_mount_id()?;
            let expected = self
                .destination_identity
                .unwrap_or((self.identity.0, self.identity.1, self.mount));
            if (id.0, id.1, mount) != expected {
                return Err(Error::Conflict);
            }
        }
        Ok(())
    }
    pub(crate) fn digest(&self, profile: Uuid, job: crate::journal::JobIdentity) -> Result<String> {
        let mut body = serde_json::json!({
            "domain":"roxi-native-mutation-v1",
            "profile":profile,"job":job.id,"project":job.project_id,
            "workspace":job.workspace_id,"actor":job.actor_id,
            "root":self.root_path,"root_identity":self.root.lease_identity()?,
            "root_mount":self.root.lease_mount_id()?,
            "parent_identity":self.identity,"parent_mount":self.mount,"operation":self.operation
        });
        if let Some(identity) = self.destination_identity {
            body["destination_identity"] = serde_json::json!(identity);
        }
        let bytes = serde_json::to_vec(&body).map_err(|_| Error::Invalid)?;
        Ok(hex::encode(ring::digest::digest(&ring::digest::SHA256, &bytes)))
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    operation: Mutation,
    device: u64,
    inode: u64,
    mount: u64,
    destination_identity: Option<(u64, u64, u64)>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct MutationEvidence {
    common: Evidence,
    owner_lock_denial_verified: bool,
}
#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Reply {
    CommitReady,
    StagePrepared { inode: StageInode },
    StageLinked,
    Applied { receipt: MutationReceipt },
    Rejected { reason: Failure },
    Unknown,
}
#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Failure {
    Conflict,
    Invalid,
    Capacity,
    Isolation,
    Io,
}

pub(crate) fn rejected(reason: &str) -> Receipt {
    Receipt {
        state: TerminalState::Failed,
        exit_code: Some(1),
        stdout: String::new(),
        stderr: reason.into(),
        truncated: false,
    }
}
pub(crate) fn cancelled() -> Receipt {
    Receipt {
        state: TerminalState::Cancelled,
        exit_code: None,
        stdout: String::new(),
        stderr: "Mutation cancelled before commit authorization".into(),
        truncated: false,
    }
}
impl NativeMutationBackend {
    pub fn new(binary: &Path) -> Result<Self> {
        if unsafe { libc::geteuid() } == 0 || !binary.is_absolute() {
            return Err(Error::Isolation);
        }
        let binary = binary.canonicalize()?;
        verify_binary(&binary)?;
        confinement::landlock_abi()?;
        let uid = unsafe { libc::geteuid() };
        let dir = format!("/sys/fs/cgroup/user.slice/user-{uid}.slice/user@{uid}.service/cgroup.controllers");
        let controllers = std::fs::read_to_string(dir)?;
        if !["cpu", "memory", "pids"]
            .iter()
            .all(|c| controllers.split_whitespace().any(|v| v == *c))
        {
            return Err(Error::Isolation);
        }
        Ok(Self {
            binary,
            fenced: AtomicBool::new(false),
        })
    }
    pub(crate) fn fence(&self) {
        self.fenced.store(true, Ordering::Release);
    }
    pub(crate) fn is_fenced(&self) -> bool {
        self.fenced.load(Ordering::Acquire)
    }
    pub(crate) fn prepare(&self, root: &Path, op: Mutation, store: &Store) -> Result<PreparedMutation> {
        if self.fenced.load(Ordering::Acquire) {
            return Err(Error::Isolation);
        }
        // Reserve headroom independently of product request-count quota.
        for path in [root, store.root()] {
            let sample = resources::sample_own(path)?;
            if sample.disk_available_bytes.is_none_or(|v| v < 2 * 1024 * 1024 * 1024)
                || sample.host_memory_available_bytes.is_none_or(|v| v < 768 * 1024 * 1024)
            {
                return Err(Error::Capacity);
            }
        }
        PreparedMutation::new(root, op, store, &self.binary)
    }
    #[cfg(test)]
    pub(crate) fn run(
        &self,
        prepared: PreparedMutation,
        owner: &Store,
        control: &MutationControl,
        deadline: Instant,
        authorize: impl FnOnce(&Evidence) -> Result<()>,
    ) -> Result<Receipt> {
        self.run_checked(prepared, owner, control, deadline, || Ok(()), authorize, |_, _| Ok(()))
    }
    pub(crate) fn run_checked(
        &self,
        prepared: PreparedMutation,
        owner: &Store,
        control: &MutationControl,
        deadline: Instant,
        check: impl FnMut() -> Result<()>,
        authorize: impl FnOnce(&Evidence) -> Result<()>,
        staging: impl FnMut(&StageRecord, StageProgress) -> Result<()>,
    ) -> Result<Receipt> {
        self.run_guarded(
            prepared,
            owner,
            control,
            deadline,
            check,
            authorize,
            |_| Ok(()),
            staging,
        )
    }
    #[cfg(test)]
    fn run_inner(
        &self,
        prepared: PreparedMutation,
        owner: &Store,
        control: &MutationControl,
        deadline: Instant,
        authorize: impl FnOnce(&Evidence) -> Result<()>,
        released: impl FnOnce(&Evidence) -> Result<()>,
    ) -> Result<Receipt> {
        self.run_guarded(
            prepared,
            owner,
            control,
            deadline,
            || Ok(()),
            authorize,
            released,
            |_, _| Ok(()),
        )
    }
    fn run_guarded(
        &self,
        prepared: PreparedMutation,
        owner: &Store,
        control: &MutationControl,
        deadline: Instant,
        mut authority: impl FnMut() -> Result<()>,
        authorize: impl FnOnce(&Evidence) -> Result<()>,
        released: impl FnOnce(&Evidence) -> Result<()>,
        mut staging: impl FnMut(&StageRecord, StageProgress) -> Result<()>,
    ) -> Result<Receipt> {
        if self.fenced.load(Ordering::Acquire) {
            return Err(Error::Isolation);
        }
        verify_binary(&self.binary)?;
        let deadline = deadline.min(Instant::now() + WALL);
        let mut precheck = || {
            if control.cancelled() || Instant::now() >= deadline {
                Err(Error::Conflict)
            } else {
                authority()?;
                if control.cancelled() || Instant::now() >= deadline {
                    Err(Error::Conflict)
                } else {
                    Ok(())
                }
            }
        };
        let postcheck = || {
            if Instant::now() >= deadline {
                Err(Error::MutationOutcomeUnknown)
            } else {
                Ok(())
            }
        };
        if let Err(e) = precheck() {
            return if control.cancelled() || Instant::now() >= deadline {
                Ok(cancelled())
            } else {
                Err(e)
            };
        }
        prepared.revalidate()?;
        let input = Input {
            operation: prepared.leaf_operation.clone(),
            device: prepared.identity.0,
            inode: prepared.identity.1,
            mount: prepared.mount,
            destination_identity: prepared.destination_identity,
        };
        let (mut socket, child_socket) = UnixStream::pair()?;
        socket.set_read_timeout(Some(Duration::from_millis(50)))?;
        socket.set_write_timeout(Some(Duration::from_secs(1)))?;
        let unit = format!("roxi-mutation-{}.scope", Uuid::new_v4());
        let parent = std::process::id();
        let uid = unsafe { libc::geteuid() };
        let scope_path = PathBuf::from(format!(
            "/sys/fs/cgroup/user.slice/user-{uid}.slice/user@{uid}.service/app.slice/{unit}"
        ));
        let mut cmd = Command::new("/usr/bin/systemd-run");
        cmd.env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("XDG_RUNTIME_DIR", format!("/run/user/{uid}"))
            .env("DBUS_SESSION_BUS_ADDRESS", format!("unix:path=/run/user/{uid}/bus"))
            .args(["--user", "--scope", "--quiet", "--collect"])
            .arg(format!("--unit={unit}"))
            .args([
                "-p",
                "CPUQuota=25%",
                "-p",
                "MemoryMax=128M",
                "-p",
                "MemorySwapMax=0",
                "-p",
                "TasksMax=16",
                "-p",
                "RuntimeMaxSec=10s",
                "-p",
                "TimeoutStopSec=1s",
                "-p",
                "KillMode=control-group",
            ])
            .arg(&self.binary)
            .arg("native-mutation-worker")
            .arg(parent.to_string())
            .arg(&unit)
            .stdin(Stdio::from(OwnedFd::from(child_socket)))
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        unsafe {
            cmd.pre_exec(move || {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) != 0 || libc::getppid() != parent as i32
                {
                    return Err(std::io::Error::other("parent gone"));
                }
                Ok(())
            });
        }
        let mut child = cmd.spawn()?;
        let mut released_gate = false;
        let mut stage: Option<StageRecord> = None;
        let result = (|| -> Result<Receipt> {
            channel::write_frame(&mut socket, &input, channel::REQUEST_MAX)?;
            if let Some(destination) = &prepared.destination_parent {
                channel::send_fds(
                    &socket,
                    [
                        prepared.parent.pinned_fd(),
                        owner.worker_lock_fd(),
                        destination.pinned_fd(),
                    ],
                )?;
            } else {
                channel::send_fds(&socket, [prepared.parent.pinned_fd(), owner.worker_lock_fd()])?;
            }
            let evidence: MutationEvidence = channel::read_frame(&mut socket, channel::REQUEST_MAX, &mut precheck)?;
            verify(&evidence.common, &scope_path, child.id())?;
            if !evidence.owner_lock_denial_verified {
                return Err(Error::Isolation);
            }
            // The child may read/validate, but cannot create staging files
            // until the second gate is durably authorized.
            precheck()?;
            socket.write_all(&[1])?;
            let first: Reply = channel::read_frame(&mut socket, channel::RESPONSE_MAX, &mut precheck)?;
            let reply = match first {
                Reply::CommitReady => {
                    precheck()?;
                    prepared.revalidate()?;
                    control.reserve_commit()?;
                    authorize(&evidence.common)?;
                    postcheck()?;
                    prepared.revalidate()?;
                    // A partial/failed socket write may still have released GO.
                    released_gate = true;
                    socket.write_all(&[1])?;
                    let is_file = matches!(
                        &prepared.operation,
                        Mutation::WriteFile { .. } | Mutation::EditFile { .. }
                    );
                    let mut released = Some(released);
                    if !is_file {
                        released.take().unwrap()(&evidence.common)?;
                    }
                    let first: Reply = channel::read_frame(&mut socket, channel::RESPONSE_MAX, postcheck)?;
                    if let Reply::StagePrepared { inode } = first {
                        if !matches!(
                            &prepared.operation,
                            Mutation::WriteFile { .. } | Mutation::EditFile { .. }
                        ) {
                            return Err(Error::Isolation);
                        }

                        prepared.revalidate()?;
                        let record = StageRecord {
                            root: prepared.root_path.clone(),
                            target: prepared.operation.path().into(),
                            root_identity: InodeIdentity::fd(prepared.root.pinned_fd())?,
                            parent_identity: InodeIdentity::fd(prepared.parent.pinned_fd())?,
                            inode,
                        };
                        record.inode.validate(&record.parent_identity)?;
                        // No name exists until this proof is durably recorded.
                        staging(&record, StageProgress::Reserved)?;
                        stage = Some(record);
                        postcheck()?;
                        socket.write_all(&[1])?;
                        let linked: Reply = channel::read_frame(&mut socket, channel::RESPONSE_MAX, postcheck)?;
                        match linked {
                            Reply::StageLinked => {
                                prepared.revalidate()?;
                                staging(stage.as_ref().unwrap(), StageProgress::Linked)?;
                                postcheck()?;
                                socket.write_all(&[1])?;
                                released.take().ok_or(Error::Isolation)?(&evidence.common)?;
                                channel::read_frame(&mut socket, channel::RESPONSE_MAX, postcheck)?
                            }
                            Reply::Rejected { .. } | Reply::Unknown => linked,
                            _ => return Err(Error::Isolation),
                        }
                    } else {
                        first
                    }
                }
                Reply::Rejected { .. } => first,
                _ => return Err(Error::Isolation),
            };
            let receipt = match reply {
                Reply::Applied { mut receipt } if released_gate => {
                    if matches!(&prepared.operation, Mutation::Move { .. }) {
                        prepared.revalidate()?;
                    }
                    receipt.bind_paths(&input.operation, &prepared.operation)?;
                    Receipt {
                        state: TerminalState::Succeeded,
                        exit_code: Some(0),
                        stdout: serde_json::to_string(&receipt).map_err(|_| Error::Invalid)?,
                        stderr: String::new(),
                        truncated: false,
                    }
                }
                Reply::Rejected { reason } => rejected(match reason {
                    Failure::Conflict => "Mutation conflict",
                    Failure::Invalid => "Invalid mutation",
                    Failure::Capacity => "Mutation capacity exceeded",
                    Failure::Isolation => "Mutation isolation denied",
                    Failure::Io => "Mutation I/O failed before authorization",
                }),
                Reply::Unknown if released_gate => return Err(Error::MutationOutcomeUnknown),
                _ => return Err(Error::Isolation),
            };
            receipt.validate()?;
            loop {
                if let Some(status) = child.try_wait()? {
                    if !status.success() {
                        return Err(Error::Isolation);
                    }
                    break;
                }
                postcheck()?;
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(receipt)
        })();
        if result.is_err() && terminate(&mut child).is_err() {
            self.fenced.store(true, Ordering::Release);
            return Err(Error::MutationOutcomeUnknown);
        }
        if empty_scope(&scope_path).is_err() {
            self.fenced.store(true, Ordering::Release);
            return Err(Error::MutationOutcomeUnknown);
        }
        if let Some(record) = stage {
            if record
                .cleanup()
                .and_then(|_| staging(&record, StageProgress::Cleared))
                .is_err()
            {
                self.fence();
                return Err(Error::MutationOutcomeUnknown);
            }
        }
        match result {
            Err(_) if released_gate => Err(Error::MutationOutcomeUnknown),
            // Once commit authorization was reserved, even a late pre-GO
            // deadline must not claim a cancellation accepted by the Hub.
            Err(_) if control.0.load(Ordering::Acquire) == 2 && Instant::now() >= deadline => {
                Err(Error::MutationOutcomeUnknown)
            }
            Err(_) if control.cancelled() || Instant::now() >= deadline => Ok(cancelled()),
            other => other,
        }
    }
}

/// Internal child entry point, before Tokio is started.
#[doc(hidden)]
pub fn child(parent: u32, unit: &str) -> Result<()> {
    if parent == 0
        || unsafe { libc::geteuid() } == 0
        || unit
            .strip_prefix("roxi-mutation-")
            .and_then(|s| s.strip_suffix(".scope"))
            .and_then(|s| Uuid::parse_str(s).ok())
            .is_none()
    {
        return Err(Error::Isolation);
    }
    if unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) } != 0
        || unsafe { libc::getppid() } != parent as i32
        || unsafe { libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, 0u32) } != 0
    {
        return Err(Error::Isolation);
    }
    let mut socket = unsafe { UnixStream::from_raw_fd(0) };
    let input: Input = channel::read_frame(&mut socket, channel::REQUEST_MAX, || Ok(()))?;
    let (directory, owner_lock, destination) = if input.destination_identity.is_some() {
        if !matches!(&input.operation, Mutation::Move { .. }) {
            return Err(Error::Isolation);
        }
        let [source, lock, dest] = channel::recv_fds::<3>(&socket)?;
        (source, lock, Some(Workspace::from_pinned_fd(dest)?))
    } else {
        let [source, lock] = channel::recv_fds::<2>(&socket)?;
        (source, lock, None)
    };
    let root = Workspace::from_pinned_fd(directory)?;
    if let Some(dest) = &destination {
        let (dev, ino) = dest.lease_identity()?;
        let mount = dest.lease_mount_id()?;
        if input.destination_identity != Some((dev, ino, mount))
            || dev != input.device
            || mount != input.mount
            || ino == input.inode
        {
            return Err(Error::Isolation);
        }
    }
    let lock = std::fs::File::from(owner_lock);
    let lock_fd = lock.as_raw_fd();
    let m = lock.metadata()?;
    if !m.is_file() || m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o077 != 0 || m.nlink() != 1 {
        return Err(Error::Isolation);
    }
    std::mem::forget(lock);
    if root.lease_identity()? != (input.device, input.inode)
        || root.lease_mount_id()? != input.mount
        || input.operation.path().contains('/')
        || input.operation.path().starts_with(".roxi-edit-")
        || serde_json::to_vec(&input.operation).map_err(|_| Error::Invalid)?.len() > PAYLOAD_MAX
    {
        return Err(Error::Isolation);
    }
    let limits = resources::kernel_limits()?;
    if !limits.cgroup_path.ends_with(&format!("/{unit}"))
        || limits.cpu_max.as_deref() != Some(CPU)
        || limits.memory_max.as_deref() != Some(MEMORY)
        || limits.swap_max.as_deref() != Some("0")
        || limits.pids_max.as_deref() != Some(PID_LIMIT)
    {
        return Err(Error::Isolation);
    }
    let mut socket = std::fs::File::from(OwnedFd::from(socket));
    let limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    if unsafe { libc::setrlimit(libc::RLIMIT_CORE, &limit) } != 0 {
        return Err(Error::Isolation);
    }
    if let Mutation::Move {
        path,
        destination: leaf,
    } = &input.operation
    {
        if !crate::filesystem::valid_directory_path(path)
            || !crate::filesystem::valid_directory_path(leaf)
            || leaf.contains('/')
            || (destination.is_none() && path == leaf)
        {
            return Err(Error::Invalid);
        }
    } else {
        input.operation.validate_paths()?;
    }
    let policy = match &input.operation {
        Mutation::CreateDirectory { .. } => confinement::Policy::CreateDirectory,
        Mutation::Move { .. } => confinement::Policy::Move,
        _ => confinement::Policy::FileMutation,
    };
    let landlock_abi = if policy == confinement::Policy::Move {
        confinement::apply_move(
            root.pinned_fd(),
            destination.as_ref().map(Workspace::pinned_fd),
            lock_fd,
        )?
    } else {
        confinement::apply_mutation(root.pinned_fd(), lock_fd, policy)?
    };
    let denied = || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM);
    if policy == confinement::Policy::Move {
        let source = root.pinned_fd();
        let target = destination.as_ref().map(Workspace::pinned_fd).unwrap_or(source);
        // Empty names cannot cause a side effect even if the policy is broken.
        // EPERM, rather than ENOENT, attests the syscall argument filter.
        let rejected = |from: i32, to: i32, flags: u32| unsafe {
            libc::syscall(libc::SYS_renameat2, from, c"".as_ptr(), to, c"".as_ptr(), flags) < 0 && denied()
        };
        // A missing close guard would destroy only this worker's private
        // descriptor; abort before GO in that case.
        for fd in [source, target, lock_fd] {
            if unsafe { libc::close(fd) } == 0 || !denied() {
                return Err(Error::Isolation);
            }
        }
        if !rejected(source, target, 0)
            || !rejected(source, target, libc::RENAME_EXCHANGE)
            || !rejected(lock_fd, target, libc::RENAME_NOREPLACE)
            || !rejected(source, lock_fd, libc::RENAME_NOREPLACE)
            || (source != target && !rejected(target, source, libc::RENAME_NOREPLACE))
        {
            return Err(Error::Isolation);
        }
    }

    let filesystem_denial_verified = std::fs::File::open("/proc/self/status").is_err();
    let network_denial_verified = unsafe { libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0) } < 0 && denied();
    let process_creation_denial_verified =
        unsafe { libc::syscall(libc::SYS_clone, libc::CLONE_THREAD, 0, 0, 0, 0) } < 0 && denied();
    // Zero-length write cannot modify the lock; seccomp must reject it.
    let lock_write = unsafe { libc::write(lock_fd, std::ptr::null(), 0) } < 0 && denied();
    let lock_path = format!("/proc/self/fd/{lock_fd}");
    let lock_reopen = std::fs::OpenOptions::new().write(true).open(lock_path).is_err();
    let owner_lock_denial_verified = lock_write && lock_reopen;
    if !filesystem_denial_verified
        || !network_denial_verified
        || !process_creation_denial_verified
        || !owner_lock_denial_verified
    {
        return Err(Error::Isolation);
    }
    let evidence = MutationEvidence {
        common: Evidence {
            pid: std::process::id(),
            limits,
            landlock_abi,
            filesystem_denial_verified,
            network_denial_verified,
            process_creation_denial_verified,
        },
        owner_lock_denial_verified,
    };
    channel::write_frame(&mut socket, &evidence, channel::REQUEST_MAX)?;
    let mut go = [0];
    socket.read_exact(&mut go)?;
    if go != [1] {
        return Err(Error::Authentication);
    }
    let mut authorized = false;
    let result = input.operation.apply_guarded(&root, destination.as_ref(), |event| {
        let reply = match event {
            StageEvent::Authorize => Reply::CommitReady,
            StageEvent::Prepared(inode) => Reply::StagePrepared { inode: inode.clone() },
            StageEvent::Linked => Reply::StageLinked,
        };
        channel::write_frame(&mut socket, &reply, channel::RESPONSE_MAX)?;
        socket.read_exact(&mut go)?;
        if go != [1] {
            return Err(Error::Authentication);
        }
        if matches!(event, StageEvent::Authorize) {
            authorized = true;
        }
        Ok(())
    });
    let reply = match result {
        Ok(receipt) if authorized => Reply::Applied { receipt },
        Err(Error::Conflict) => Reply::Rejected {
            reason: Failure::Conflict,
        },
        Err(Error::Invalid) => Reply::Rejected {
            reason: Failure::Invalid,
        },
        Err(Error::Capacity) => Reply::Rejected {
            reason: Failure::Capacity,
        },
        Err(Error::Isolation) => Reply::Rejected {
            reason: Failure::Isolation,
        },
        Err(Error::MutationOutcomeUnknown) => Reply::Unknown,
        Err(_) if authorized => Reply::Unknown,
        Err(_) => Reply::Rejected { reason: Failure::Io },
        _ => Reply::Unknown,
    };
    channel::write_frame(&mut socket, &reply, channel::RESPONSE_MAX)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::journal::{JobIdentity, Journal};
    use std::{fs, os::unix::fs::PermissionsExt};

    fn setup() -> (tempfile::TempDir, Store, PathBuf, NativeMutationBackend) {
        let tmp = tempfile::tempdir().unwrap();
        fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let root = tmp.path().join("workspace");
        fs::create_dir(&root).unwrap();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(root.join("file"), "original").unwrap();
        fs::set_permissions(root.join("file"), fs::Permissions::from_mode(0o600)).unwrap();
        let store = Store::open(&tmp.path().join("state")).unwrap();
        let binary = PathBuf::from(std::env::var_os("ROXI_NATIVE_QA_BINARY").expect("explicit QA binary"));
        let backend = NativeMutationBackend::new(&binary).unwrap();
        (tmp, store, root, backend)
    }
    fn replacement(root: &Path) -> Mutation {
        Mutation::WriteFile {
            path: "file".into(),
            expected_revision: Some(Workspace::open(root).unwrap().read("file").unwrap().revision),
            content: "changed".into(),
            mode: None,
        }
    }
    fn identity() -> JobIdentity {
        JobIdentity {
            id: Uuid::new_v4(),
            project_id: Uuid::new_v4(),
            workspace_id: Uuid::new_v4(),
            actor_id: 1,
        }
    }
    fn rt() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    #[test]
    fn cancellation_control_has_one_winner() {
        let c = MutationControl::default();
        c.cancel().unwrap();
        assert!(c.reserve_commit().is_err());
        let c = MutationControl::default();
        c.reserve_commit().unwrap();
        assert!(c.cancel().is_err());
        assert!(c.reserve_commit().is_err());
    }

    #[test]
    #[ignore = "requires real delegated systemd and Landlock"]
    fn worker_death_and_root_replacement_before_go_do_not_mutate() {
        let (_tmp, store, root, backend) = setup();
        let prepared = backend.prepare(&root, replacement(&root), &store).unwrap();
        let result = backend.run(
            prepared,
            &store,
            &MutationControl::default(),
            Instant::now() + WALL,
            |e| {
                assert_eq!(fs::read_to_string(root.join("file"))?, "original");
                assert_eq!(unsafe { libc::kill(e.pid as i32, libc::SIGKILL) }, 0);
                Err(Error::Transport)
            },
        );
        assert!(matches!(result, Err(Error::Transport)), "{result:?}");
        assert_eq!(fs::read_to_string(root.join("file")).unwrap(), "original");
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        let prepared = backend.prepare(&root, replacement(&root), &store).unwrap();
        let old = root.with_extension("old");
        let result = backend.run(
            prepared,
            &store,
            &MutationControl::default(),
            Instant::now() + WALL,
            |_| {
                fs::rename(&root, &old)?;
                fs::create_dir(&root)?;
                fs::set_permissions(&root, fs::Permissions::from_mode(0o700))?;
                fs::write(root.join("file"), "replacement")?;
                Ok(())
            },
        );
        assert!(matches!(result, Err(Error::Conflict)));
        assert_eq!(fs::read_to_string(old.join("file")).unwrap(), "original");
        assert_eq!(fs::read_to_string(root.join("file")).unwrap(), "replacement");
        assert_eq!(fs::read_dir(&old).unwrap().count(), 1);
    }

    #[test]
    #[ignore = "requires real delegated systemd and Landlock"]
    fn lost_post_commit_receipt_is_unknown_and_never_replayed() {
        let (_tmp, store, root, backend) = setup();
        let profile = store.create("https://example.test", "Mutation fault QA").unwrap().id;
        let job = identity();
        let runtime = rt();
        let journal = runtime
            .block_on(Journal::open_mutation(&store.profile_dir(profile), profile))
            .unwrap();
        let prepared = backend.prepare(&root, replacement(&root), &store).unwrap();
        let digest = prepared.digest(profile, job).unwrap();
        runtime.block_on(async {
            journal.accept_new(job, &digest).await.unwrap();
            journal.mark_running(job).await.unwrap();
        });
        let control = MutationControl::default();
        let result = backend.run_inner(
            prepared,
            &store,
            &control,
            Instant::now() + WALL,
            |_| {
                runtime.block_on(journal.authorize_mutation(job, &digest))?;
                assert!(runtime.block_on(journal.mutation_authorized(job))?);
                assert_eq!(fs::read_to_string(root.join("file"))?, "original");
                Ok(())
            },
            |_| {
                assert!(control.cancel().is_err());
                let deadline = Instant::now() + Duration::from_secs(3);
                while fs::read_to_string(root.join("file"))? != "changed" {
                    if Instant::now() >= deadline {
                        return Err(Error::Transport);
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                // Discard the real worker response after observing the rename.
                Err(Error::Transport)
            },
        );
        assert!(matches!(result, Err(Error::MutationOutcomeUnknown)), "{result:?}");
        assert_eq!(fs::read_to_string(root.join("file")).unwrap(), "changed");
        runtime.block_on(async {
            // The same recovery used by the local owner handles a lost parent
            // before the terminal receipt can be durably stored.
            journal.close().await;
            let journal = Journal::open_mutation(&store.profile_dir(profile), profile)
                .await
                .unwrap();
            assert_eq!(journal.recover_after_process_restart().await.unwrap(), 1);
            assert!(journal.mutation_authorized(job).await.unwrap());
            assert_eq!(journal.unknown_jobs().await.unwrap(), vec![job]);
            assert!(journal.receipt(job).await.unwrap().is_none());
            assert!(journal.accept_new(job, &digest).await.is_err());
            assert_eq!(journal.recover_after_process_restart().await.unwrap(), 0);
            assert!(journal.unreconciled_receipts().await.unwrap().is_empty());
        });
    }
    #[test]
    #[ignore = "requires real delegated systemd and Landlock"]
    fn directory_move_races_and_unknown_after_go() {
        let (_tmp, store, root, backend) = setup();
        let mv = || Mutation::Move {
            path: "file".into(),
            destination: "moved".into(),
        };
        let prepared = backend.prepare(&root, mv(), &store).unwrap();
        let r = backend
            .run(
                prepared,
                &store,
                &MutationControl::default(),
                Instant::now() + WALL,
                |_| {
                    fs::write(root.join("moved"), "competing destination")?;
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(r.state, TerminalState::Failed);
        assert_eq!(fs::read_to_string(root.join("file")).unwrap(), "original");
        assert_eq!(fs::read_to_string(root.join("moved")).unwrap(), "competing destination");
        fs::remove_file(root.join("moved")).unwrap();
        let prepared = backend.prepare(&root, mv(), &store).unwrap();
        let r = backend
            .run(
                prepared,
                &store,
                &MutationControl::default(),
                Instant::now() + WALL,
                |_| {
                    fs::rename(root.join("file"), root.join("old"))?;
                    fs::write(root.join("file"), "replacement")?;
                    fs::set_permissions(root.join("file"), fs::Permissions::from_mode(0o600))?;
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(r.state, TerminalState::Failed);
        assert!(!root.join("moved").exists());
        assert_eq!(fs::read_to_string(root.join("old")).unwrap(), "original");
        assert_eq!(fs::read_to_string(root.join("file")).unwrap(), "replacement");
        // An actual successful mkdir followed by lost worker response is unknown,
        // never a retryable failure.
        let profile = store.create("https://example.test", "Directory crash QA").unwrap().id;
        let job = identity();
        let runtime = rt();
        let journal = runtime
            .block_on(Journal::open_mutation(&store.profile_dir(profile), profile))
            .unwrap();
        let prepared = backend
            .prepare(
                &root,
                Mutation::CreateDirectory {
                    path: "created".into(),
                    recursive: None,
                },
                &store,
            )
            .unwrap();
        let digest = prepared.digest(profile, job).unwrap();
        runtime.block_on(async {
            journal.accept_new(job, &digest).await.unwrap();
            journal.mark_running(job).await.unwrap();
        });
        let r = backend.run_inner(
            prepared,
            &store,
            &MutationControl::default(),
            Instant::now() + WALL,
            |_| runtime.block_on(journal.authorize_mutation(job, &digest)),
            |_| {
                let end = Instant::now() + Duration::from_secs(3);
                while !root.join("created").is_dir() {
                    if Instant::now() >= end {
                        return Err(Error::Transport);
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(Error::Transport)
            },
        );
        assert!(matches!(r, Err(Error::MutationOutcomeUnknown)));
        assert!(root.join("created").is_dir());
        runtime.block_on(async {
            journal.close().await;
            let j = Journal::open_mutation(&store.profile_dir(profile), profile)
                .await
                .unwrap();
            assert_eq!(j.recover_after_process_restart().await.unwrap(), 1);
            assert!(j.mutation_authorized(job).await.unwrap());
            assert!(j.accept_new(job, &digest).await.is_err());
            assert_eq!(j.unknown_jobs().await.unwrap(), vec![job]);
        });
    }

    #[test]
    #[ignore = "requires real delegated systemd and Landlock"]
    fn cross_parent_move_revalidates_both_parents_and_tree_and_recovers_unknown() {
        let (_tmp, store, root, backend) = setup();
        for path in ["source", "target", "source/tree"] {
            fs::create_dir(root.join(path)).unwrap();
            fs::set_permissions(root.join(path), fs::Permissions::from_mode(0o700)).unwrap();
        }
        let source = root.join("source/tree/child");
        fs::write(&source, "original").unwrap();
        fs::set_permissions(&source, fs::Permissions::from_mode(0o600)).unwrap();
        let mv = || Mutation::Move {
            path: "source/tree".into(),
            destination: "target/tree".into(),
        };
        let prepared = backend.prepare(&root, mv(), &store).unwrap();
        let old_target = root.join("old-target");
        let r = backend.run(
            prepared,
            &store,
            &MutationControl::default(),
            Instant::now() + WALL,
            |_| {
                fs::rename(root.join("target"), &old_target)?;
                fs::create_dir(root.join("target"))?;
                fs::set_permissions(root.join("target"), fs::Permissions::from_mode(0o700))?;
                Ok(())
            },
        );
        assert!(matches!(r, Err(Error::Conflict)), "{r:?}");
        assert!(source.is_file() && !old_target.join("tree").exists() && !root.join("target/tree").exists());
        let prepared = backend.prepare(&root, mv(), &store).unwrap();
        let r = backend
            .run(
                prepared,
                &store,
                &MutationControl::default(),
                Instant::now() + WALL,
                |_| {
                    fs::write(&source, "changed after scan")?;
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(r.state, TerminalState::Failed);
        assert!(source.is_file() && !root.join("target/tree").exists());
        let prepared = backend.prepare(&root, mv(), &store).unwrap();
        let r = backend
            .run(
                prepared,
                &store,
                &MutationControl::default(),
                Instant::now() + WALL,
                |_| {
                    fs::create_dir(root.join("target/tree"))?;
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(r.state, TerminalState::Failed);
        assert!(source.is_file() && root.join("target/tree").is_dir());
        fs::remove_dir(root.join("target/tree")).unwrap();
        let prepared = backend.prepare(&root, mv(), &store).unwrap();
        let old_source = root.join("old-source");
        let r = backend.run(
            prepared,
            &store,
            &MutationControl::default(),
            Instant::now() + WALL,
            |_| {
                fs::rename(root.join("source"), &old_source)?;
                fs::create_dir(root.join("source"))?;
                fs::set_permissions(root.join("source"), fs::Permissions::from_mode(0o700))?;
                Ok(())
            },
        );
        assert!(matches!(r, Err(Error::Conflict)), "{r:?}");
        assert!(old_source.join("tree/child").is_file() && !root.join("target/tree").exists());
        fs::remove_dir(root.join("source")).unwrap();
        fs::rename(old_source, root.join("source")).unwrap();

        let profile = store
            .create("https://example.test", "Cross-parent fault QA")
            .unwrap()
            .id;
        let job = identity();
        let runtime = rt();
        let journal = runtime
            .block_on(Journal::open_mutation(&store.profile_dir(profile), profile))
            .unwrap();
        let prepared = backend.prepare(&root, mv(), &store).unwrap();
        let digest = prepared.digest(profile, job).unwrap();
        runtime.block_on(async {
            journal.accept_new(job, &digest).await.unwrap();
            journal.mark_running(job).await.unwrap();
        });
        let r = backend.run_inner(
            prepared,
            &store,
            &MutationControl::default(),
            Instant::now() + WALL,
            |_| runtime.block_on(journal.authorize_mutation(job, &digest)),
            |_| {
                let end = Instant::now() + Duration::from_secs(3);
                while !root.join("target/tree/child").is_file() {
                    if Instant::now() >= end {
                        return Err(Error::Transport);
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(Error::Transport)
            },
        );
        assert!(matches!(r, Err(Error::MutationOutcomeUnknown)));
        assert!(!root.join("source/tree").exists());
        assert_eq!(
            fs::read_to_string(root.join("target/tree/child")).unwrap(),
            "changed after scan"
        );
        runtime.block_on(async {
            journal.close().await;
            let j = Journal::open_mutation(&store.profile_dir(profile), profile)
                .await
                .unwrap();
            assert_eq!(j.recover_after_process_restart().await.unwrap(), 1);
            assert!(j.mutation_authorized(job).await.unwrap());
            assert!(j.accept_new(job, &digest).await.is_err());
            assert_eq!(j.unknown_jobs().await.unwrap(), vec![job]);
        });
    }

    #[test]
    #[ignore = "helper only; invoked by native_mutation_parent_crash"]
    fn mutation_crash_helper() {
        let base = PathBuf::from(std::env::var_os("ROXI_MUTATION_CRASH_QA").expect("private fixture"));
        let ids = fs::read_to_string(base.join("identity")).unwrap();
        let ids: Vec<_> = ids.lines().map(|s| Uuid::parse_str(s).unwrap()).collect();
        let profile = ids[0];
        let job = JobIdentity {
            id: ids[1],
            project_id: ids[2],
            workspace_id: ids[3],
            actor_id: 1,
        };
        let store = Store::open(&base.join("state")).unwrap();
        let root = base.join("workspace");
        let binary = PathBuf::from(std::env::var_os("ROXI_NATIVE_QA_BINARY").unwrap());
        let backend = NativeMutationBackend::new(&binary).unwrap();
        let prepared = backend.prepare(&root, replacement(&root), &store).unwrap();
        let digest = prepared.digest(profile, job).unwrap();
        let runtime = rt();
        let journal = runtime
            .block_on(Journal::open_mutation(&store.profile_dir(profile), profile))
            .unwrap();
        runtime.block_on(async {
            journal.accept_new(job, &digest).await.unwrap();
            journal.mark_running(job).await.unwrap();
        });
        let after_link = std::env::var_os("ROXI_MUTATION_CRASH_LINKED").is_some();
        let evidence = std::cell::RefCell::new(None::<Evidence>);
        let ready = |e: &Evidence, stage: Option<&StageRecord>| -> Result<()> {
            fs::write(base.join("ready.tmp"), serde_json::to_vec(&(e, stage)).unwrap())?;
            fs::rename(base.join("ready.tmp"), base.join("ready"))?;
            std::thread::sleep(Duration::from_secs(8));
            Err(Error::Transport)
        };
        let _ = backend.run_checked(
            prepared,
            &store,
            &MutationControl::default(),
            Instant::now() + WALL,
            || Ok(()),
            |e| {
                runtime.block_on(journal.authorize_mutation(job, &digest))?;
                if !after_link {
                    return ready(e, None);
                }
                *evidence.borrow_mut() = Some(serde_json::from_slice(&serde_json::to_vec(e).unwrap()).unwrap());
                Ok(())
            },
            |record, phase| match phase {
                StageProgress::Reserved => runtime.block_on(journal.record_stage(job, record)),
                StageProgress::Linked => ready(evidence.borrow().as_ref().unwrap(), Some(record)),
                StageProgress::Cleared => runtime.block_on(journal.clear_stage(job, record)),
            },
        );
    }

    #[test]
    #[ignore = "requires real delegated systemd and Landlock"]
    fn native_mutation_parent_crash() {
        crash_case("before_go");
    }
    #[test]
    #[ignore = "requires real delegated systemd and Landlock"]
    fn native_mutation_linked_stage_crash_recovers_exact_inode() {
        crash_case("linked");
        crash_case("replaced_name");
        crash_case("replaced_root");
    }
    fn crash_case(mode: &str) {
        let (tmp, store, root, _backend) = setup();
        let profile = store
            .create("https://example.test", "Mutation crash fixture")
            .unwrap()
            .id;
        let job = identity();
        fs::write(
            tmp.path().join("identity"),
            format!("{profile}\n{}\n{}\n{}", job.id, job.project_id, job.workspace_id),
        )
        .unwrap();
        drop(store);
        let mut command = Command::new(std::env::current_exe().unwrap());
        if mode != "before_go" {
            command.env("ROXI_MUTATION_CRASH_LINKED", "1");
        } else {
            command.env_remove("ROXI_MUTATION_CRASH_LINKED");
        }
        let mut parent = command
            .args([
                "--ignored",
                "--exact",
                "process::mutation_worker::tests::mutation_crash_helper",
            ])
            .env("ROXI_MUTATION_CRASH_QA", tmp.path())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(6);
        let (evidence, stage): (Evidence, Option<StageRecord>) = loop {
            if let Ok(data) = fs::read(tmp.path().join("ready")) {
                break serde_json::from_slice(&data).unwrap();
            }
            if Instant::now() > deadline || parent.try_wait().unwrap().is_some() {
                let _ = parent.kill();
                let _ = parent.wait();
                panic!("mutation crash fixture did not reach commit fence");
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let locked = matches!(Store::open(&tmp.path().join("state")), Err(Error::Conflict));
        let child_exists = Path::new(&format!("/proc/{}/status", evidence.pid)).exists();
        parent.kill().unwrap();
        parent.wait().unwrap();
        assert!(locked && child_exists);
        let deadline = Instant::now() + Duration::from_secs(5);
        let recovered = loop {
            match Store::open(&tmp.path().join("state")) {
                Ok(s) => break s,
                Err(Error::Conflict) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
                other => panic!("mutation Store recovery failed: {}", other.err().unwrap()),
            }
        };
        empty_scope(Path::new(&evidence.limits.cgroup_path)).unwrap();
        assert_eq!(fs::read_to_string(root.join("file")).unwrap(), "original");
        let decoy = root.join(".roxi-edit-unrelated");
        fs::write(&decoy, "unrelated").unwrap();
        let named = stage
            .as_ref()
            .map(|record| root.join(record.inode.filename().to_str().unwrap()));
        if let Some(path) = &named {
            assert_eq!(fs::read_to_string(path).unwrap(), "changed");
            if mode == "replaced_name" {
                fs::rename(path, root.join("moved-original-stage")).unwrap();
                fs::write(path, "replacement").unwrap();
            }
            if mode == "replaced_root" {
                fs::rename(&root, root.with_extension("old")).unwrap();
                fs::create_dir(&root).unwrap();
                fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
                fs::write(path, "replacement root").unwrap();
            }
        } else {
            assert_eq!(mode, "before_go");
        }
        let runtime = rt();
        runtime.block_on(async {
            let journal = Journal::open_mutation(&recovered.profile_dir(profile), profile)
                .await
                .unwrap();
            assert_eq!(journal.recover_after_process_restart().await.unwrap(), 1);
            if mode == "replaced_name" || mode == "replaced_root" {
                assert!(journal.recover_staging().await.is_err());
                assert_eq!(
                    fs::read_to_string(named.as_ref().unwrap()).unwrap(),
                    if mode == "replaced_name" {
                        "replacement"
                    } else {
                        "replacement root"
                    }
                );
                if mode == "replaced_root" {
                    let old = root.with_extension("old");
                    assert_eq!(
                        fs::read_to_string(old.join(named.as_ref().unwrap().file_name().unwrap())).unwrap(),
                        "changed"
                    );
                }
            } else {
                assert_eq!(
                    journal.recover_staging().await.unwrap(),
                    if mode == "linked" { 1 } else { 0 }
                );
                assert_eq!(journal.recover_staging().await.unwrap(), 0);
                if let Some(path) = &named {
                    assert!(!path.exists());
                }
                assert_eq!(fs::read_to_string(&decoy).unwrap(), "unrelated");
                assert_eq!(fs::read_to_string(root.join("file")).unwrap(), "original");
            }
            assert!(journal.mutation_authorized(job).await.unwrap());
            assert_eq!(journal.unknown_jobs().await.unwrap(), vec![job]);
            assert!(journal.receipt(job).await.unwrap().is_none());
            assert!(journal.accept_new(job, &"00".repeat(32)).await.is_err());
            assert_eq!(journal.recover_after_process_restart().await.unwrap(), 0);
            journal.close().await;
        });
    }
}
