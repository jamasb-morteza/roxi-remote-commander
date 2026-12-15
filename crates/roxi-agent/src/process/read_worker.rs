//! Fixed native read/search worker. No arbitrary program, shell, credentials or
//! remote-selected executable. Parent retains its workspace lease until reaping.
pub(super) mod channel;
pub(super) mod confinement;
use crate::{
    Error, Result,
    filesystem::Workspace,
    jobs::read::{Operation, PreparedRead, execute_operation},
    journal::{Receipt, TerminalState},
    profiles::Store,
    resources::{self, KernelLimits},
};
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Write},
    os::{
        fd::{FromRawFd, OwnedFd, RawFd},
        unix::{fs::MetadataExt, net::UnixStream, process::CommandExt},
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use uuid::Uuid;
pub(super) const CPU: &str = "25000 100000";
pub(super) const MEMORY: &str = "134217728";
pub(super) const PID_LIMIT: &str = "16";
pub(super) const WALL: Duration = Duration::from_secs(10);

#[derive(Clone)]
pub struct NativeReadBackend {
    binary: PathBuf,
    fenced: Arc<AtomicBool>,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    operation: Operation,
    device: u64,
    inode: u64,
    mount: u64,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    pub pid: u32,
    pub limits: KernelLimits,
    pub landlock_abi: i64,
    pub filesystem_denial_verified: bool,
    pub network_denial_verified: bool,
    pub process_creation_denial_verified: bool,
}
#[derive(Debug)]
pub(crate) struct WorkerResult {
    pub receipt: Receipt,
    pub evidence: Option<Evidence>,
}
impl NativeReadBackend {
    pub fn new(binary: &Path) -> Result<Self> {
        if unsafe { libc::geteuid() } == 0 || !binary.is_absolute() {
            return Err(Error::Isolation);
        }
        let binary = binary.canonicalize()?;
        verify_binary(&binary)?;
        confinement::landlock_abi()?;
        let uid = unsafe { libc::geteuid() };
        let dir = PathBuf::from(format!("/sys/fs/cgroup/user.slice/user-{uid}.slice/user@{uid}.service"));
        let controllers = std::fs::read_to_string(dir.join("cgroup.controllers"))?;
        if !["cpu", "memory", "pids"]
            .iter()
            .all(|c| controllers.split_whitespace().any(|v| v == *c))
        {
            return Err(Error::Isolation);
        }
        Ok(Self {
            binary,
            fenced: Arc::new(AtomicBool::new(false)),
        })
    }
    pub(crate) fn is_fenced(&self) -> bool {
        self.fenced.load(Ordering::Acquire)
    }
    pub(crate) fn run(
        &self,
        prepared: PreparedRead,
        owner: &Store,
        deadline: Instant,
        cancel: impl Fn() -> bool,
    ) -> Result<WorkerResult> {
        let (operation, workspace) = prepared.into_worker_parts();
        self.run_operation(operation, workspace, owner.worker_lock_fd(), deadline, cancel, |_| {
            Ok(())
        })
    }
    fn run_operation(
        &self,
        operation: Operation,
        workspace: Workspace,
        owner_lock: RawFd,
        deadline: Instant,
        cancel: impl Fn() -> bool,
        ready: impl FnOnce(&Evidence) -> Result<()>,
    ) -> Result<WorkerResult> {
        if self.is_fenced() {
            return Err(Error::Isolation);
        }
        verify_binary(&self.binary)?;
        let deadline = deadline.min(Instant::now() + WALL);
        let check = || {
            if cancel() || Instant::now() >= deadline {
                Err(Error::Conflict)
            } else {
                Ok(())
            }
        };
        if check().is_err() {
            return Ok(cancelled_result());
        }
        let (device, inode) = workspace.lease_identity()?;
        let input = Input {
            operation,
            device,
            inode,
            mount: workspace.lease_mount_id()?,
        };
        let (mut socket, child_socket) = UnixStream::pair()?;
        socket.set_read_timeout(Some(Duration::from_millis(50)))?;
        socket.set_write_timeout(Some(Duration::from_secs(1)))?;
        let unit = format!("roxi-read-{}.scope", Uuid::new_v4());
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
            .arg("native-read-worker")
            .arg(parent.to_string())
            .arg(&unit)
            .stdin(Stdio::from(OwnedFd::from(child_socket)))
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // This child is the scope launcher, which execs the fixed worker in
        // place. Parent death is inherited across non-privileged exec.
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
        let result = (|| -> Result<WorkerResult> {
            channel::send_fds(&socket, [workspace.pinned_fd(), owner_lock])?;
            channel::write_frame(&mut socket, &input, channel::REQUEST_MAX)?;
            let evidence: Evidence = channel::read_frame(&mut socket, channel::REQUEST_MAX, &check)?;
            verify(&evidence, &scope_path, child.id())?;
            ready(&evidence)?;
            check()?;
            socket.write_all(&[1])?;
            let receipt: Receipt = channel::read_frame(&mut socket, channel::RESPONSE_MAX, &check)?;
            receipt.validate()?;
            if receipt.state == TerminalState::Cancelled {
                return Err(Error::Isolation);
            }
            // The response is not proof of termination.
            loop {
                if let Some(status) = child.try_wait()? {
                    if !status.success() {
                        return Err(Error::Isolation);
                    }
                    break;
                }
                check()?;
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(WorkerResult {
                receipt,
                evidence: Some(evidence),
            })
        })();
        if result.is_err() {
            // Wait even if kill is delayed by uninterruptible I/O. Never
            // release the scheduler lease while the process can still run.
            if terminate(&mut child).is_err() {
                self.fenced.store(true, Ordering::Release);
                return Err(Error::Isolation);
            }
        }
        if empty_scope(&scope_path).is_err() {
            self.fenced.store(true, Ordering::Release);
            return Err(Error::Isolation);
        }
        match result {
            Err(Error::Conflict) => Ok(cancelled_result()),
            Err(_) if check().is_err() => Ok(cancelled_result()),
            other => other,
        }
    }
}
pub(super) fn verify_binary(binary: &Path) -> Result<()> {
    let uid = unsafe { libc::geteuid() };
    let m = std::fs::symlink_metadata(binary)?;
    if !m.is_file() || m.mode() & 0o022 != 0 || m.mode() & 0o111 == 0 || ![0, uid].contains(&m.uid()) {
        return Err(Error::Isolation);
    }
    // Trusted local owner or root, including the root-owned sticky /tmp.
    // Never launch through a directory another ordinary UID can replace.
    for path in binary.ancestors().skip(1) {
        let m = std::fs::symlink_metadata(path)?;
        if !m.is_dir()
            || ![0, uid].contains(&m.uid())
            || (m.mode() & 0o022 != 0 && !(m.uid() == 0 && m.mode() & 0o1000 != 0))
        {
            return Err(Error::Isolation);
        }
    }
    Ok(())
}
fn cancelled_result() -> WorkerResult {
    WorkerResult {
        receipt: Receipt {
            state: TerminalState::Cancelled,
            exit_code: None,
            stdout: String::new(),
            stderr: "Native worker cancelled or deadline expired".into(),
            truncated: false,
        },
        evidence: None,
    }
}
pub(super) fn empty_scope(path: &Path) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match std::fs::read_to_string(path.join("cgroup.events")) {
            Ok(v) if v.lines().any(|l| l == "populated 0") => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Ok(_) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => return Err(Error::Isolation),
        }
    }
}

pub(super) fn terminate(child: &mut Child) -> Result<()> {
    if child.try_wait()?.is_none() {
        let _ = child.kill();
        child.wait()?;
    }
    Ok(())
}
pub(super) fn verify(e: &Evidence, expected_path: &Path, pid: u32) -> Result<()> {
    if e.pid != pid
        || e.landlock_abi < 4
        || !e.filesystem_denial_verified
        || !e.network_denial_verified
        || !e.process_creation_denial_verified
        || Path::new(&e.limits.cgroup_path) != expected_path
    {
        return Err(Error::Isolation);
    }
    // Read the live kernel values independently of the child's report.
    let path = Path::new(&e.limits.cgroup_path);
    if !path.starts_with("/sys/fs/cgroup") || path.canonicalize()? != path {
        return Err(Error::Isolation);
    }
    let expected = [
        ("cpu.max", CPU),
        ("memory.max", MEMORY),
        ("memory.swap.max", "0"),
        ("pids.max", PID_LIMIT),
    ];
    for (key, value) in expected {
        if std::fs::read_to_string(path.join(key))?.trim() != value {
            return Err(Error::Isolation);
        }
    }
    let member = std::fs::read_to_string(format!("/proc/{pid}/cgroup"))?;
    let relative = path.strip_prefix("/sys/fs/cgroup").map_err(|_| Error::Isolation)?;
    if !member.lines().any(|l| l.strip_prefix("0::/") == relative.to_str()) {
        return Err(Error::Isolation);
    }
    let status = std::fs::read_to_string(format!("/proc/{pid}/status"))?;
    let has = |key: &str, value: &str| {
        status
            .lines()
            .any(|l| l.split_once(':').is_some_and(|(k, v)| k == key && v.trim() == value))
    };
    if !has("NoNewPrivs", "1") || !has("Seccomp", "2") {
        return Err(Error::Isolation);
    }
    Ok(())
}
/// Called before Tokio starts; the worker is single-threaded and does not open
/// any credentials or journals. The inherited socket is the only result lane.
#[doc(hidden)]
pub fn child(parent: u32, unit: &str) -> Result<()> {
    if parent == 0
        || !unit.starts_with("roxi-read-")
        || !unit.ends_with(".scope")
        || unit.len() != 52
        || unsafe { libc::geteuid() } == 0
    {
        return Err(Error::Isolation);
    }
    let valid = unit
        .strip_prefix("roxi-read-")
        .and_then(|s| s.strip_suffix(".scope"))
        .and_then(|s| Uuid::parse_str(s).ok());
    if valid.is_none() {
        return Err(Error::Isolation);
    }
    if unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) } != 0
        || unsafe { libc::getppid() } != parent as i32
    {
        return Err(Error::Isolation);
    }
    if unsafe { libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, 0u32) } != 0 {
        return Err(Error::Isolation);
    }
    let mut socket = unsafe { UnixStream::from_raw_fd(0) };
    let [directory, owner_lock] = channel::recv_fds(&socket)?;
    let root = Workspace::from_pinned_fd(directory)?;
    let lock = std::fs::File::from(owner_lock);
    let m = lock.metadata()?;
    if !m.is_file() || m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o077 != 0 || m.nlink() != 1 {
        return Err(Error::Isolation);
    }
    // Do not drop the lock in a userspace destructor. The kernel closes it
    // during task exit. The worker has no journal or private key FD.
    std::mem::forget(lock);
    let input: Input = channel::read_frame(&mut socket, channel::REQUEST_MAX, || Ok(()))?;
    if root.lease_identity()? != (input.device, input.inode) || root.lease_mount_id()? != input.mount {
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
    // File I/O on the inherited connected socket uses read/write, rather
    // than permitting any socket syscalls in the confined worker.
    let mut socket = std::fs::File::from(OwnedFd::from(socket));
    let limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    if unsafe { libc::setrlimit(libc::RLIMIT_CORE, &limit) } != 0 {
        return Err(Error::Isolation);
    }
    let landlock_abi = if matches!(
        &input.operation,
        Operation::ListDirectory { .. } | Operation::SearchFiles { .. } | Operation::GetRepoBrief { .. }
    ) {
        confinement::apply_listing(root.pinned_fd())?
    } else {
        confinement::apply(root.pinned_fd())?
    };
    // Fixed safe negative probes, no external target or process is created.
    let filesystem_denial_verified = std::fs::File::open("/proc/self/status").is_err();
    let network_denial_verified = unsafe { libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0) } < 0
        && std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM);
    // Probe a forbidden clone with invalid arguments: seccomp must return EPERM.
    let process_creation_denial_verified = unsafe { libc::syscall(libc::SYS_clone, libc::CLONE_THREAD, 0, 0, 0, 0) }
        < 0
        && std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM);
    if !filesystem_denial_verified || !network_denial_verified || !process_creation_denial_verified {
        return Err(Error::Isolation);
    }
    let evidence = Evidence {
        pid: std::process::id(),
        limits,
        landlock_abi,
        filesystem_denial_verified,
        network_denial_verified,
        process_creation_denial_verified,
    };
    channel::write_frame(&mut socket, &evidence, channel::REQUEST_MAX)?;
    let mut go = [0];
    socket.read_exact(&mut go)?;
    if go != [1] {
        return Err(Error::Authentication);
    }
    let receipt = execute_operation(&input.operation, &root);
    channel::write_frame(&mut socket, &receipt, channel::RESPONSE_MAX)?;
    Ok(())
}

#[cfg(test)]
mod tests;
