//! Fixed native workspace probe. This is a subprocess, not a command shell.
//! No caller-controlled executable, arguments, stdin, environment or network.
use super::read_worker::{self, CPU, Evidence, MEMORY, PID_LIMIT, WALL, channel, confinement};
use crate::{
    Error, Result,
    filesystem::Workspace,
    jobs::process::{
        MANIFEST_FILES, MANIFEST_RECORD_BYTES, MANIFEST_REPORT_BYTES, PreparedProcess, manifest_record,
        valid_manifest_record, valid_manifest_report,
    },
    journal::{Receipt, TerminalState},
    profiles::Store,
    resources,
};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{Read, Write},
    os::{
        fd::{FromRawFd, OwnedFd},
        unix::{fs::MetadataExt, net::UnixStream, process::CommandExt},
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use uuid::Uuid;

const PROBE: &str = "workspace_probe_v1: ready\n";
const DIAGNOSTIC: &str = "workspace_probe_v1: diagnostic\n";
#[derive(Default)]
pub struct ProcessControl {
    cancelled: AtomicBool,
    resumed: AtomicBool,
    #[cfg(feature = "qa-pre-go")]
    qa_gate: std::sync::Mutex<Option<QaReadyGate>>,
}
#[cfg(feature = "qa-pre-go")]
struct QaReadyGate {
    entered: tokio::sync::oneshot::Sender<u32>,
    release: std::sync::mpsc::Receiver<()>,
}
impl ProcessControl {
    /// Local acceptance harness only; never exposed through Agent control IPC.
    #[cfg(feature = "qa-pre-go")]
    pub fn qa_pause_at_ready(
        &self,
        entered: tokio::sync::oneshot::Sender<u32>,
        release: std::sync::mpsc::Receiver<()>,
    ) {
        let mut gate = self.qa_gate.lock().unwrap();
        assert!(gate.is_none());
        *gate = Some(QaReadyGate { entered, release });
    }
    #[cfg(feature = "qa-pre-go")]
    fn qa_wait_at_ready(&self, pid: u32) -> Result<()> {
        let gate = self.qa_gate.lock().map_err(|_| Error::Conflict)?.take();
        if let Some(gate) = gate {
            gate.entered.send(pid).map_err(|_| Error::Conflict)?;
            gate.release
                .recv_timeout(Duration::from_secs(5))
                .map_err(|_| Error::Conflict)?;
        }
        Ok(())
    }
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }
    pub(crate) fn resume(&self) {
        self.resumed.store(true, Ordering::Release);
    }
    fn resumed(&self) -> bool {
        self.resumed.load(Ordering::Acquire)
    }
    pub(crate) fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
}
#[derive(Debug, PartialEq, Eq, Serialize)]
pub(crate) struct ExecutableIdentity {
    path: PathBuf,
    device: u64,
    inode: u64,
    size: u64,
    ctime: i64,
    ctime_nsec: i64,
    mode: u32,
}
impl ExecutableIdentity {
    fn from_metadata(path: &Path, m: &std::fs::Metadata) -> Result<Self> {
        if path.to_str().is_none()
            || !m.is_file()
            || m.mode() & 0o7022 != 0
            || m.mode() & 0o111 == 0
            || ![0, unsafe { libc::geteuid() }].contains(&m.uid())
        {
            return Err(Error::Isolation);
        }
        Ok(Self {
            path: path.into(),
            device: m.dev(),
            inode: m.ino(),
            size: m.len(),
            ctime: m.ctime(),
            ctime_nsec: m.ctime_nsec(),
            mode: m.mode(),
        })
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct OutputChunk {
    stderr: bool,
    cursor: u32,
    data: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    device: u64,
    inode: u64,
    mount: u64,
    output_limit_bytes: u32,
    hold_for_interaction: bool,
    dual_stream: bool,
    manifest_check: bool,
}

pub(crate) struct NativeProcessBackend {
    binary: PathBuf,
    fenced: AtomicBool,
}
impl NativeProcessBackend {
    pub(crate) fn new(binary: &Path) -> Result<Self> {
        // Reuse the same platform/delegation preflight as the native read lane.
        read_worker::NativeReadBackend::new(binary)?;
        let binary = binary.canonicalize()?;
        let backend = Self {
            binary,
            fenced: AtomicBool::new(false),
        };
        backend.identity()?;
        Ok(backend)
    }
    pub(crate) fn is_fenced(&self) -> bool {
        self.fenced.load(Ordering::Acquire)
    }
    pub(crate) fn fence(&self) {
        self.fenced.store(true, Ordering::Release);
    }
    pub(crate) fn identity(&self) -> Result<ExecutableIdentity> {
        read_worker::verify_binary(&self.binary)?;
        ExecutableIdentity::from_metadata(&self.binary, &std::fs::metadata(&self.binary)?)
    }
    pub(crate) fn run(
        &self,
        prepared: PreparedProcess,
        store: &Store,
        expected: &ExecutableIdentity,
        control: &ProcessControl,
        ready: impl FnOnce(&Evidence) -> Result<()>,
    ) -> Result<Receipt> {
        self.run_streaming(prepared, store, expected, control, ready, |_, _, _| Ok(()))
    }

    pub(crate) fn run_streaming(
        &self,
        prepared: PreparedProcess,
        store: &Store,
        expected: &ExecutableIdentity,
        control: &ProcessControl,
        ready: impl FnOnce(&Evidence) -> Result<()>,
        mut observed: impl FnMut(bool, u32, &str) -> Result<()>,
    ) -> Result<Receipt> {
        if prepared.request.executable().is_some() {
            return Err(Error::Invalid);
        }
        let (_, runtime, output) = prepared.request.parameters();
        if self.fenced.load(Ordering::Acquire) {
            return Err(Error::Isolation);
        }
        if control.cancelled() {
            return Ok(terminal(TerminalState::Cancelled, "Cancelled", output));
        }
        prepared.revalidate()?;
        if self.identity()? != *expected {
            return Err(Error::Isolation);
        }
        for path in [store.root(), &self.binary] {
            let sample = resources::sample_own(path)?;
            if sample.disk_available_bytes.is_none_or(|v| v < 2 * 1024 * 1024 * 1024)
                || sample.host_memory_available_bytes.is_none_or(|v| v < 768 * 1024 * 1024)
            {
                return Err(Error::Capacity);
            }
        }
        let (device, inode) = prepared.cwd.lease_identity()?;
        let input = Input {
            device,
            inode,
            mount: prepared.cwd.lease_mount_id()?,
            output_limit_bytes: output,
            hold_for_interaction: prepared.request.holds_for_interaction(),
            dual_stream: prepared.request.dual_stream(),
            manifest_check: prepared.request.manifest_check(),
        };
        let (mut socket, peer) = UnixStream::pair()?;
        socket.set_read_timeout(Some(Duration::from_millis(10)))?;
        socket.set_write_timeout(Some(Duration::from_secs(1)))?;
        let unit = format!("roxi-process-{}.scope", Uuid::new_v4());
        let parent = std::process::id();
        let uid = unsafe { libc::geteuid() };
        let scope = PathBuf::from(format!(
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
            .arg("native-process-probe")
            .arg(parent.to_string())
            .arg(&unit)
            .stdin(Stdio::from(OwnedFd::from(peer)))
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
        // Command owns the peer Stdio even after spawn. Drop it so the
        // child's disappearance is EOF, not a misleading timeout.
        drop(cmd);
        let startup = Instant::now() + WALL;
        let mut deadline = startup;
        let mut released = false;
        let outcome = (|| -> Result<Receipt> {
            let check = || {
                if control.cancelled() || Instant::now() >= startup {
                    Err(Error::Conflict)
                } else {
                    Ok(())
                }
            };
            channel::send_fds(&socket, [prepared.cwd.pinned_fd(), store.worker_lock_fd()])?;
            channel::write_frame(&mut socket, &input, channel::REQUEST_MAX)?;
            let evidence: Evidence = channel::read_frame(&mut socket, channel::REQUEST_MAX, check)?;
            read_worker::verify(&evidence, &scope, child.id())?;
            let actual = std::fs::metadata(format!("/proc/{}/exe", child.id()))?;
            if ExecutableIdentity::from_metadata(&self.binary, &actual)? != *expected || self.identity()? != *expected {
                return Err(Error::Isolation);
            }
            let actual_cwd = std::fs::metadata(format!("/proc/{}/cwd", child.id()))?;
            if !actual_cwd.is_dir() || (actual_cwd.dev(), actual_cwd.ino()) != (input.device, input.inode) {
                return Err(Error::Isolation);
            }
            prepared.revalidate()?;
            #[cfg(feature = "qa-pre-go")]
            {
                control.qa_wait_at_ready(evidence.pid)?;
                check()?;
            }
            ready(&evidence)?;
            check()?;
            prepared.revalidate()?;
            deadline = startup.min(Instant::now() + Duration::from_millis(runtime as u64));
            released = true;
            socket.write_all(&[1])?;
            let check = || {
                if control.cancelled() || Instant::now() >= deadline {
                    Err(Error::Conflict)
                } else {
                    Ok(())
                }
            };
            // The child sends only the bounded recipe's actual output. The
            // parent validates every contiguous fragment before publishing it.
            let expected_output = if input.manifest_check {
                let mut stdout = String::with_capacity(MANIFEST_REPORT_BYTES);
                for i in 0..MANIFEST_FILES.len() {
                    let chunk: OutputChunk = channel::read_frame(&mut socket, channel::REQUEST_MAX, check)?;
                    if chunk.stderr
                        || chunk.cursor as usize != i * MANIFEST_RECORD_BYTES
                        || !valid_manifest_record(chunk.cursor as usize, &chunk.data)
                    {
                        return Err(Error::Isolation);
                    }
                    observed(false, chunk.cursor, &chunk.data)?;
                    stdout.push_str(&chunk.data);
                }
                if !valid_manifest_report(&stdout) {
                    return Err(Error::Isolation);
                }
                Receipt {
                    state: TerminalState::Succeeded,
                    exit_code: Some(0),
                    stdout,
                    stderr: String::new(),
                    truncated: false,
                }
            } else {
                recipe_receipt(output, input.dual_stream)
            };
            if !input.manifest_check {
                for (stderr, bytes) in [
                    (false, expected_output.stdout.as_bytes()),
                    (true, expected_output.stderr.as_bytes()),
                ] {
                    let mut cursor = 0usize;
                    for expected_chunk in bytes.chunks(16) {
                        let chunk: OutputChunk = channel::read_frame(&mut socket, channel::REQUEST_MAX, check)?;
                        if chunk.stderr != stderr
                            || chunk.cursor as usize != cursor
                            || chunk.data.as_bytes() != expected_chunk
                        {
                            return Err(Error::Isolation);
                        }
                        observed(stderr, chunk.cursor, &chunk.data)?;
                        cursor += chunk.data.len();
                        if input.hold_for_interaction && cursor == expected_chunk.len() {
                            while !control.resumed() {
                                check()?;
                                if child.try_wait()?.is_some() {
                                    return Err(Error::Isolation);
                                }
                                std::thread::sleep(Duration::from_millis(10));
                            }
                            check()?;
                            // A distinct fixed protocol byte, never caller input.
                            socket.write_all(&[2])?;
                        }
                    }
                }
            }
            let receipt: Receipt = channel::read_frame(&mut socket, channel::RESPONSE_MAX, check)?;
            receipt.validate()?;
            if receipt != expected_output {
                return Err(Error::Isolation);
            }
            loop {
                check()?;
                if let Some(status) = child.try_wait()? {
                    if !status.success() {
                        return Err(Error::Isolation);
                    }
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(receipt)
        })();
        if outcome.is_err() && read_worker::terminate(&mut child).is_err() {
            self.fenced.store(true, Ordering::Release);
            return Err(Error::ProcessOutcomeUnknown);
        }
        if read_worker::empty_scope(&scope).is_err() {
            self.fenced.store(true, Ordering::Release);
            return Err(Error::ProcessOutcomeUnknown);
        }
        match outcome {
            Ok(r) => Ok(r),
            Err(_) if control.cancelled() => Ok(terminal(TerminalState::Cancelled, "Cancelled", output)),
            Err(Error::Conflict) if Instant::now() >= deadline => {
                Ok(terminal(TerminalState::Failed, "Deadline exceeded", output))
            }
            Err(_) if !released => Ok(terminal(TerminalState::Failed, "Probe refused", output)),
            Err(_) => Err(Error::ProcessOutcomeUnknown),
        }
    }
}
fn bounded(value: &str, limit: u32) -> (String, bool) {
    // All probe and terminal messages are fixed ASCII.
    let len = value.len().min(limit as usize);
    (value[..len].into(), len < value.len())
}
#[cfg(test)]
fn probe_receipt(output: u32) -> Receipt {
    recipe_receipt(output, false)
}
fn recipe_receipt(output: u32, dual: bool) -> Receipt {
    let (stdout, truncated) = bounded(PROBE, output);
    let (stderr, stderr_truncated) = bounded(if dual { DIAGNOSTIC } else { "" }, output - stdout.len() as u32);
    Receipt {
        state: TerminalState::Succeeded,
        exit_code: Some(0),
        stdout,
        stderr,
        truncated: truncated || stderr_truncated,
    }
}
pub(crate) fn terminal(state: TerminalState, reason: &str, output: u32) -> Receipt {
    let (stderr, truncated) = bounded(reason, output);
    Receipt {
        state,
        exit_code: None,
        stdout: String::new(),
        stderr,
        truncated,
    }
}

/// Internal fixed entry point, before Tokio and without credentials/journal.
#[doc(hidden)]
pub fn child(parent: u32, unit: &str) -> Result<()> {
    if parent == 0
        || unsafe { libc::geteuid() } == 0
        || unit
            .strip_prefix("roxi-process-")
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
    let [directory, owner_lock] = channel::recv_fds(&socket)?;
    let cwd = Workspace::from_pinned_fd(directory)?;
    let lock = File::from(owner_lock);
    let m = lock.metadata()?;
    if !m.is_file() || m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o077 != 0 || m.nlink() != 1 {
        return Err(Error::Isolation);
    }
    std::mem::forget(lock);
    let input: Input = channel::read_frame(&mut socket, channel::REQUEST_MAX, || Ok(()))?;
    if !(1..=32768).contains(&input.output_limit_bytes)
        || cwd.lease_identity()? != (input.device, input.inode)
        || cwd.lease_mount_id()? != input.mount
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
    let limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    if unsafe { libc::setrlimit(libc::RLIMIT_CORE, &limit) } != 0 || unsafe { libc::fchdir(cwd.pinned_fd()) } != 0 {
        return Err(Error::Isolation);
    }
    let mut socket = File::from(OwnedFd::from(socket));
    if input.manifest_check
        && (input.dual_stream || input.hold_for_interaction || input.output_limit_bytes < MANIFEST_REPORT_BYTES as u32)
    {
        return Err(Error::Invalid);
    }
    let landlock_abi = if input.manifest_check {
        confinement::apply(cwd.pinned_fd())?
    } else {
        confinement::apply_probe(cwd.pinned_fd())?
    };
    let filesystem_denial_verified =
        File::open("/proc/self/status").is_err() && (input.manifest_check || File::open(".").is_err());
    let network_denial_verified = unsafe { libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0) } < 0
        && std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM);
    let process_creation_denial_verified = unsafe { libc::syscall(libc::SYS_clone, libc::CLONE_THREAD, 0, 0, 0, 0) }
        < 0
        && std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM);
    if !filesystem_denial_verified || !network_denial_verified || !process_creation_denial_verified {
        return Err(Error::Isolation);
    }
    channel::write_frame(
        &mut socket,
        &Evidence {
            pid: std::process::id(),
            limits,
            landlock_abi,
            filesystem_denial_verified,
            network_denial_verified,
            process_creation_denial_verified,
        },
        channel::REQUEST_MAX,
    )?;
    let mut go = [0];
    socket.read_exact(&mut go)?;
    if go != [1] {
        return Err(Error::Authentication);
    }
    if cwd.lease_identity()? != (input.device, input.inode) {
        return Err(Error::Isolation);
    }
    if input.manifest_check {
        let mut stdout = String::with_capacity(MANIFEST_REPORT_BYTES);
        for name in MANIFEST_FILES {
            let state = match cwd.read(name) {
                Ok(page) => {
                    if serde_json::from_str::<serde_json::Value>(&page.content).is_ok_and(|v| v.is_object()) {
                        "valid"
                    } else {
                        "invalid"
                    }
                }
                Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => "missing",
                Err(_) => "refused",
            };
            let data = manifest_record(name, state);
            channel::write_frame(
                &mut socket,
                &OutputChunk {
                    stderr: false,
                    cursor: stdout.len() as u32,
                    data: data.clone(),
                },
                channel::REQUEST_MAX,
            )?;
            stdout.push_str(&data);
        }
        let receipt = Receipt {
            state: TerminalState::Succeeded,
            exit_code: Some(0),
            stdout,
            stderr: String::new(),
            truncated: false,
        };
        channel::write_frame(&mut socket, &receipt, channel::RESPONSE_MAX)?;
        return Ok(());
    }
    let receipt = recipe_receipt(input.output_limit_bytes, input.dual_stream);
    for (stderr, bytes) in [(false, receipt.stdout.as_bytes()), (true, receipt.stderr.as_bytes())] {
        for (index, chunk) in bytes.chunks(16).enumerate() {
            channel::write_frame(
                &mut socket,
                &OutputChunk {
                    stderr,
                    cursor: (index * 16) as u32,
                    data: std::str::from_utf8(chunk).map_err(|_| Error::Invalid)?.into(),
                },
                channel::REQUEST_MAX,
            )?;
            if input.hold_for_interaction && index == 0 {
                let mut resume = [0];
                socket.read_exact(&mut resume)?;
                if resume != [2] {
                    return Err(Error::Authentication);
                }
            }
        }
    }
    channel::write_frame(&mut socket, &receipt, channel::RESPONSE_MAX)?;
    Ok(())
}

#[cfg(test)]
mod tests;
