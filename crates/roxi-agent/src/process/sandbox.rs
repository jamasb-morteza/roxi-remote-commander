//! Explicit local operator pilot only. The host's Podman configuration and
//! pinned image are trusted; no remote shell or writable project mounts.
//! Developer execution uses a bounded private snapshot, never a live host bind.
use crate::{Error, Result};
use serde::Serialize;
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::Command,
    sync::watch,
    task::JoinHandle,
    time::timeout,
};
use uuid::Uuid;
mod admission;
mod managed_output;
mod snapshot;
pub use admission::{SandboxCapabilities, SlotStatus, capabilities as sandbox_capabilities, slots as sandbox_slots};
pub(crate) use managed_output::DeveloperOutput;
const CAP: usize = 32768;
const OUTPUT_BUDGET: usize = 1024 * 1024;
const COMMAND_TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Termination {
    Exited,
    Cancelled,
    Deadline,
    OutputLimit,
    OomKilled,
    RuntimeStopped,
}
#[derive(Debug, Serialize)]
pub struct SandboxReceipt {
    pub run_id: Uuid,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub truncated: bool,
    pub elapsed_ms: u64,
    pub outer_timeout: bool,
    pub io_limit_verified: bool,
    pub persistent_storage_quota_verified: bool,
    pub termination: Termination,
    pub cleanup_verified: bool,
    pub output_limit_bytes: usize,
    pub scratch_limit_bytes: u64,
}
fn pinned_image(value: &str) -> bool {
    value
        .strip_prefix("sha256:")
        .is_some_and(|id| id.len() == 64 && id.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f')))
}
fn valid_entry(value: &str) -> bool {
    value.starts_with('/')
        && value.len() <= 1024
        && !value.chars().any(char::is_control)
        && value[1..].split('/').all(|c| !c.is_empty() && c != "." && c != "..")
}
struct Captured {
    bytes: Vec<u8>,
    cut: bool,
}
async fn capture(mut stream: impl AsyncRead + Unpin, cap: usize, budget: usize) -> Result<Captured> {
    let mut buf = [0; 4096];
    let mut bytes = Vec::new();
    let mut cut = false;
    let mut total = 0usize;
    loop {
        let n = stream.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        total = total.checked_add(n).ok_or(Error::Capacity)?;
        if total > budget {
            return Err(Error::Capacity);
        }
        let keep = n.min(cap.saturating_sub(bytes.len()));
        bytes.extend_from_slice(&buf[..keep]);
        cut |= keep < n;
    }
    Ok(Captured { bytes, cut })
}
fn text(bytes: Vec<u8>) -> (String, bool) {
    let invalid = std::str::from_utf8(&bytes).is_err();
    let mut text = String::from_utf8_lossy(&bytes).into_owned();
    let mut end = text.len().min(CAP);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let cut = end < text.len();
    text.truncate(end);
    (text, cut || invalid)
}
fn podman() -> Command {
    let mut cmd = Command::new("/usr/bin/podman");
    cmd.arg("--remote=false").stdin(Stdio::null()).kill_on_drop(true);
    cmd
}
async fn bounded_command(cmd: &mut Command, limit: usize) -> Result<Vec<u8>> {
    let mut child = cmd.stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    let stdout = child.stdout.take().ok_or(Error::Transport)?;
    let result = timeout(COMMAND_TIMEOUT, async {
        tokio::try_join!(async { Ok(child.wait().await?) }, capture(stdout, limit, limit))
    })
    .await;
    match result {
        Ok(Ok((status, out))) if status.success() && !out.cut => Ok(out.bytes),
        _ => {
            let _ = child.kill().await;
            Err(Error::Isolation)
        }
    }
}
async fn remove(name: &str) -> Result<()> {
    bounded_command(podman().args(["rm", "-f", "--ignore", name]), 4096).await?;
    let status = timeout(
        COMMAND_TIMEOUT,
        podman()
            .args(["container", "exists", name])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status(),
    )
    .await
    .map_err(|_| Error::Transport)??;
    if status.code() != Some(1) {
        return Err(Error::Isolation);
    }
    Ok(())
}
struct Plan {
    root: PathBuf,
    image: String,
    entry: String,
    args: Vec<String>,
    seconds: u64,
    snapshot: Option<crate::filesystem::Workspace>,
}
impl Plan {
    fn new(root: &Path, image: &str, entry: &str, args: &[String], seconds: u64) -> Result<Self> {
        if unsafe { libc::geteuid() } == 0
            || !pinned_image(image)
            || !valid_entry(entry)
            || !(1..=30).contains(&seconds)
            || args.len() > 64
            || args.iter().any(|a| a.len() > 4096 || a.contains('\0'))
            || args.iter().map(|a| a.len()).sum::<usize>() > 16384
            || !root.is_absolute()
        {
            return Err(Error::Invalid);
        }
        let root = std::fs::canonicalize(root)?;
        let path = root.to_str().ok_or(Error::Invalid)?;
        if !root.is_dir()
            || root == Path::new("/")
            || path.contains(':')
            || path.contains(',')
            || path.chars().any(char::is_control)
        {
            return Err(Error::Invalid);
        }
        Ok(Self {
            root,
            image: image.into(),
            entry: entry.into(),
            args: args.to_vec(),
            seconds,
            snapshot: None,
        })
    }
    fn prepare_developer(mut self) -> Result<Self> {
        self.snapshot = Some(crate::filesystem::Workspace::open(&self.root)?);
        Ok(self)
    }
    fn create(&self, name: &str, mount: &Path, output: Option<&DeveloperOutput>) -> Command {
        let mut cmd = podman();
        cmd.args([
            "create",
            "--pull=never",
            "--network=none",
            "--read-only",
            "--read-only-tmpfs=false",
            "--cap-drop=all",
            "--security-opt=no-new-privileges",
            "--pids-limit=16",
            "--memory=128m",
            "--memory-swap=128m",
            "--cpus=0.25",
            "--ipc=private",
            "--pid=private",
            "--uts=private",
            "--cgroupns=private",
            "--cgroups=enabled",
            "--http-proxy=false",
            "--image-volume=ignore",
            "--no-healthcheck",
            "--systemd=false",
            "--log-driver=none",
            "--shm-size=8m",
            "--tmpfs",
            "/tmp:rw,noexec,nosuid,nodev,size=16m",
            "--workdir=/workspace",
            "--stop-timeout=1",
        ])
        .arg(format!("--name={name}"))
        .arg(format!("--timeout={}", self.seconds))
        .arg("--mount")
        .arg(format!(
            "type=bind,source={},target=/workspace,ro,bind-propagation=private,bind-nonrecursive",
            mount.display()
        ));
        if self.snapshot.is_some() {
            cmd.args([
                "--tmpfs",
                "/build:rw,exec,nosuid,nodev,size=32m",
                "--env",
                "HOME=/tmp",
                "--env",
                "PATH=/usr/bin:/bin",
            ]);
        }
        if let Some(output) = output {
            cmd.arg("--label")
                .arg(format!("io.roxi.managed-proof={}", output.proof));
        }
        cmd.arg("--entrypoint")
            .arg(&self.entry)
            .arg(&self.image)
            .args(&self.args);
        cmd
    }
}
/// Dropping the local handle requests cancellation, but the runtime owner
/// remains alive until cleanup. A process crash leaves the admission marker.
pub struct SandboxJob {
    cancel: watch::Sender<bool>,
    task: Option<JoinHandle<Result<SandboxReceipt>>>,
}
impl SandboxJob {
    pub(crate) fn cancellation(&self) -> watch::Sender<bool> {
        self.cancel.clone()
    }
    pub fn cancel(&self) {
        self.cancel.send_replace(true);
    }
    pub async fn wait(mut self) -> Result<SandboxReceipt> {
        self.task
            .as_mut()
            .ok_or(Error::Conflict)?
            .await
            .map_err(|_| Error::Isolation)?
    }
    /// First Ctrl-C requests cancellation and waits for verified cleanup.
    pub async fn wait_interruptible(mut self) -> Result<SandboxReceipt> {
        let cancel = self.cancel.clone();
        let task = self.task.as_mut().ok_or(Error::Conflict)?;
        tokio::select! {
            result = &mut *task => result.map_err(|_| Error::Isolation)?,
            signal = tokio::signal::ctrl_c() => {
                cancel.send_replace(true);
                let result = task.await.map_err(|_| Error::Isolation)?;
                signal?;
                result
            }
        }
    }
}
impl Drop for SandboxJob {
    fn drop(&mut self) {
        self.cancel();
    }
}
pub fn start_local(root: &Path, image: &str, entry: &str, args: &[String], seconds: u64) -> Result<SandboxJob> {
    let plan = Plan::new(root, image, entry, args, seconds)?;
    spawn_plan(plan)
}
/// Exact local execution consent. The snapshot pins workspace identity, not
/// an immutable revision of every source file. Image ID and argv are literal.
#[derive(Debug, Serialize)]
pub struct DeveloperApproval {
    pub body: serde_json::Value,
    pub digest: String,
}
/// Never call this from remote dispatch before its independent admission gate.
pub fn start_developer_local(
    root: &Path,
    image: &str,
    entry: &str,
    args: &[String],
    seconds: u64,
    approve: impl FnOnce(&DeveloperApproval) -> Result<()>,
) -> Result<SandboxJob> {
    // Refuse ambiguous aliases for developer approval; the root is selected
    // locally and the pinned identity is displayed before starting anything.
    if root.canonicalize()? != root {
        return Err(Error::Invalid);
    }
    let plan = Plan::new(root, image, entry, args, seconds)?.prepare_developer()?;
    let pinned = plan.snapshot.as_ref().ok_or(Error::Isolation)?;
    let body = serde_json::json!({
        "contract": "roxi-local-developer-v1",
        "root": plan.root,
        "root_identity": pinned.lease_identity()?,
        "root_mount": pinned.lease_mount_id()?,
        "image": plan.image,
        "executable": plan.entry,
        "argv": plan.args,
        "runtime_seconds": plan.seconds,
        "workspace": "bounded_readonly_snapshot",
        "network": "none",
        "scratch_bytes": 48 * 1024 * 1024,
    });
    let digest = hex::encode(ring::digest::digest(
        &ring::digest::SHA256,
        &serde_json::to_vec(&body).map_err(|_| Error::Invalid)?,
    ));
    approve(&DeveloperApproval { body, digest })?;
    spawn_plan(plan)
}
/// Only created from the already pinned and locally approved managed root.
pub(crate) struct ManagedSandbox(Plan);
impl ManagedSandbox {
    pub(crate) fn prepare(
        root: &Path,
        pinned: &crate::filesystem::Workspace,
        spec: &crate::jobs::process::ExecutableSpec,
        seconds: u64,
    ) -> Result<Self> {
        if !spec.valid() || root.canonicalize()? != root {
            return Err(Error::Invalid);
        }
        let mut plan = Plan::new(root, &spec.image, &spec.entry, &spec.argv, seconds)?;
        plan.snapshot = Some(pinned.clone_pinned()?);
        Ok(Self(plan))
    }
    pub(crate) fn start(self, output: DeveloperOutput) -> SandboxJob {
        let (cancel, rx) = watch::channel(false);
        SandboxJob {
            cancel,
            task: Some(tokio::spawn(run(self.0, rx, Some(output)))),
        }
    }
}
fn spawn_plan(plan: Plan) -> Result<SandboxJob> {
    let (cancel, rx) = watch::channel(false);
    let task = tokio::spawn(run(plan, rx, None));
    Ok(SandboxJob {
        cancel,
        task: Some(task),
    })
}
pub async fn run_local(root: &Path, image: &str, entry: &str, args: &[String], seconds: u64) -> Result<SandboxReceipt> {
    start_local(root, image, entry, args, seconds)?.wait().await
}
async fn container_exists(id: &str) -> Result<bool> {
    let status = timeout(
        COMMAND_TIMEOUT,
        podman()
            .args(["container", "exists", id])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status(),
    )
    .await
    .map_err(|_| Error::Transport)??;
    match status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(Error::Isolation),
    }
}
async fn verify_container(id: &str, name: &str, proof: Option<&str>) -> Result<()> {
    let format = if proof.is_some() {
        r#"{{.Name}}|{{index .Config.Labels "io.roxi.managed-proof"}}"#
    } else {
        "{{.Name}}"
    };
    let identity = bounded_command(podman().args(["container", "inspect", "--format", format, id]), 4096).await?;
    let expected = match proof {
        Some(proof) => format!("{name}|{proof}"),
        None => name.to_owned(),
    };
    if std::str::from_utf8(&identity).map_err(|_| Error::Isolation)?.trim() != expected {
        return Err(Error::Isolation);
    }
    Ok(())
}
/// The exclusive journal is held by the restarted owner. A known immutable
/// container ID can be removed; ambiguous create is deliberately fenced.
pub(crate) async fn recover_managed_sandboxes(journal: &crate::journal::Journal) -> Result<()> {
    for record in journal.sandbox_runtimes().await? {
        let slot = admission::Slot::recover(record.run)?;
        let name = format!("roxi-local-pilot-{}", record.run);
        match (record.phase.as_str(), record.container.as_deref()) {
            ("staging", None) => {
                if container_exists(&name).await? {
                    return Err(Error::Isolation);
                }
            }
            ("created", Some(id)) if id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()) => {
                if container_exists(id).await? {
                    verify_container(id, &name, Some(&record.proof)).await?;
                    remove(id).await?;
                }
                if container_exists(&name).await? {
                    return Err(Error::Isolation);
                }
            }
            _ => return Err(Error::Isolation),
        }
        admission::clean_work_dir(record.run)?;
        if let Some(slot) = slot {
            slot.release()?;
        }
        journal
            .clear_sandbox_runtime(record.job, &record.proof, record.run)
            .await?;
    }
    Ok(())
}
async fn clear_runtime(output: Option<&DeveloperOutput>, run: Uuid) -> Result<()> {
    if let Some(output) = output {
        output
            .journal
            .clear_sandbox_runtime(output.job, &output.proof, run)
            .await?;
    }
    Ok(())
}
fn cancelled_before_create(run_id: Uuid, developer: bool) -> SandboxReceipt {
    SandboxReceipt {
        run_id,
        exit_code: None,
        stdout: String::new(),
        stderr: String::new(),
        truncated: false,
        elapsed_ms: 0,
        outer_timeout: false,
        io_limit_verified: false,
        persistent_storage_quota_verified: false,
        termination: Termination::Cancelled,
        cleanup_verified: true,
        output_limit_bytes: OUTPUT_BUDGET * 2,
        scratch_limit_bytes: if developer { 48 * 1024 * 1024 } else { 16 * 1024 * 1024 },
    }
}
async fn run(plan: Plan, mut cancel: watch::Receiver<bool>, output: Option<DeveloperOutput>) -> Result<SandboxReceipt> {
    let run_id = Uuid::new_v4();
    let name = format!("roxi-local-pilot-{run_id}");
    if let Some(output) = output.as_ref() {
        output
            .journal
            .record_sandbox_runtime(output.job, &output.proof, run_id)
            .await?;
    }
    let slot = match admission::Slot::acquire(run_id) {
        Ok(slot) => slot,
        Err(error) => {
            // A partial slot-marker write may have happened. Keep the staging
            // record for restart recovery rather than forgetting its identity.
            return Err(error);
        }
    };
    // Failure before creating a container is safe to release.
    let admitted = async { admission::capabilities().await?.admit(&plan.root) }.await;
    if let Err(e) = admitted {
        slot.release()?;
        clear_runtime(output.as_ref(), run_id).await?;
        return Err(e);
    }
    if *cancel.borrow() {
        slot.release()?;
        clear_runtime(output.as_ref(), run_id).await?;
        return Ok(cancelled_before_create(run_id, plan.snapshot.is_some()));
    }
    // Validate the selected local image before reserving any runtime object.
    let actual = bounded_command(
        podman().args(["image", "inspect", "--format", "{{.Id}}", &plan.image]),
        4096,
    )
    .await;
    if !actual.as_ref().is_ok_and(|b| {
        std::str::from_utf8(b).is_ok_and(|id| {
            let id = id.trim();
            id.strip_prefix("sha256:").unwrap_or(id) == plan.image.strip_prefix("sha256:").unwrap_or("")
        })
    }) {
        slot.release()?;
        clear_runtime(output.as_ref(), run_id).await?;
        return Err(Error::Isolation);
    }
    let work_dir = admission::work_dir(run_id)?;
    let started = Instant::now();
    let staged = work_dir.join("workspace");
    let mount = if let Some(workspace) = plan.snapshot.as_ref() {
        let dest = staged.clone();
        let result = match workspace.clone_pinned() {
            Ok(pinned) => tokio::task::spawn_blocking(move || snapshot::copy(&pinned, &dest))
                .await
                .map_err(|_| Error::Isolation)
                .and_then(|r| r),
            Err(error) => Err(error),
        };
        if let Err(error) = result {
            std::fs::remove_dir_all(&work_dir)?;
            slot.release()?;
            clear_runtime(output.as_ref(), run_id).await?;
            return Err(error);
        }
        if *cancel.borrow() {
            std::fs::remove_dir_all(&work_dir)?;
            slot.release()?;
            clear_runtime(output.as_ref(), run_id).await?;
            return Ok(cancelled_before_create(run_id, plan.snapshot.is_some()));
        }
        staged.as_path()
    } else {
        plan.root.as_path()
    };
    // Do not retry an ambiguous create. A marker survives if cleanup is uncertain.
    if let Some(output) = output.as_ref() {
        output
            .journal
            .advance_sandbox_runtime(output.job, &output.proof, run_id, None)
            .await?;
    }
    let create = bounded_command(plan.create(&name, mount, output.as_ref()).current_dir(&work_dir), 4096).await;
    if create.is_err() {
        // A failed or timed-out create is ambiguous. Attempt exact-name cleanup
        // but retain the fence for operator review, even if it appears absent.
        let _ = remove(&name).await;
        return Err(Error::Isolation);
    }
    let id = String::from_utf8(create.unwrap()).map_err(|_| Error::Isolation)?;
    let id = id.trim();
    if id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        let _ = remove(&name).await;
        return Err(Error::Isolation);
    }
    verify_container(id, &name, output.as_ref().map(|o| o.proof.as_str())).await?;
    if let Some(output) = output.as_ref() {
        output
            .journal
            .advance_sandbox_runtime(output.job, &output.proof, run_id, Some(id))
            .await?;
    }
    // Once created, use the immutable container ID, not a caller-selected name.
    let result = match output.as_ref() {
        Some(output) => managed_output::execute(id, &mut cancel, plan.seconds, &work_dir, output).await,
        None => execute(id, &mut cancel, plan.seconds, &work_dir).await,
    };
    remove(id).await?;
    // Only this runner's private UUID-named directory, after confirmed cleanup.
    std::fs::remove_dir_all(&work_dir)?;
    slot.release()?;
    clear_runtime(output.as_ref(), run_id).await?;
    let (exit, stdout, stderr, truncated, termination) = result?;
    Ok(SandboxReceipt {
        run_id,
        exit_code: exit,
        stdout,
        stderr,
        truncated,
        elapsed_ms: started.elapsed().as_millis() as u64,
        outer_timeout: termination == Termination::Deadline,
        io_limit_verified: false,
        persistent_storage_quota_verified: false,
        termination,
        cleanup_verified: true,
        output_limit_bytes: OUTPUT_BUDGET * 2,
        scratch_limit_bytes: if plan.snapshot.is_some() {
            48 * 1024 * 1024
        } else {
            16 * 1024 * 1024
        },
    })
}
type Outcome = (Option<i32>, String, String, bool, Termination);
async fn execute(id: &str, cancel: &mut watch::Receiver<bool>, seconds: u64, work_dir: &Path) -> Result<Outcome> {
    if *cancel.borrow() {
        return Ok((None, String::new(), String::new(), false, Termination::Cancelled));
    }
    let mut child = podman()
        .args(["start", "--attach", id])
        .current_dir(work_dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdout = child.stdout.take().ok_or(Error::Transport)?;
    let stderr = child.stderr.take().ok_or(Error::Transport)?;
    let result = tokio::select! {
        biased;
        _=cancel.changed()=>Err(Termination::Cancelled),
        r=timeout(Duration::from_secs(seconds+8),async{
            tokio::try_join!(async{Ok(child.wait().await?)},capture(stdout,CAP,OUTPUT_BUDGET),capture(stderr,CAP,OUTPUT_BUDGET))
        })=>match r{
            Ok(Ok(v))=>Ok(v),Ok(Err(Error::Capacity))=>Err(Termination::OutputLimit),
            Ok(Err(_))=>return Err(Error::Transport),Err(_)=>Err(Termination::Deadline),
        },
    };
    match result {
        Err(reason) => {
            let _ = child.kill().await;
            Ok((
                None,
                String::new(),
                String::new(),
                reason == Termination::OutputLimit,
                reason,
            ))
        }
        Ok((_status, out, err)) => {
            // Podman start's exit status is not always the workload exit code.
            // Read the retained container's terminal state before removing it.
            let bytes=bounded_command(podman().args(["container","inspect","--format",r#"{"running":{{json .State.Running}},"exit":{{json .State.ExitCode}},"oom":{{json .State.OOMKilled}},"status":{{json .State.Status}}}"#,id]),4096).await?;
            #[derive(serde::Deserialize)]
            struct State {
                running: bool,
                exit: i32,
                oom: bool,
                status: String,
            }
            let state: State = serde_json::from_slice(&bytes).map_err(|_| Error::Isolation)?;
            if state.running || state.status != "exited" {
                return Err(Error::Isolation);
            }
            let (stdout, a) = text(out.bytes);
            let (stderr, b) = text(err.bytes);
            // Native timeout may be indistinguishable from a SIGKILL by exit
            // code alone. Label only the outer deadline as Deadline.

            Ok((
                (state.exit >= 0).then_some(state.exit),
                stdout,
                stderr,
                out.cut || err.cut || a || b,
                if state.oom {
                    Termination::OomKilled
                } else if state.exit < 0 {
                    Termination::RuntimeStopped
                } else {
                    Termination::Exited
                },
            ))
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn input_contract_rejects_mutable_images_and_invalid_entrypoints() {
        assert!(pinned_image(&format!("sha256:{}", "ab".repeat(32))));
        assert!(!pinned_image("localhost/image:latest"));
        assert!(!pinned_image("sha256:xyz"));
        assert!(valid_entry("/usr/bin/cargo"));
        assert!(!valid_entry("cargo"));
        assert!(!valid_entry("/../bin/sh"));
        assert!(!valid_entry("/"));
        assert!(!valid_entry("/bin/\nsh"));
    }
    #[tokio::test]
    async fn bounded_capture_stops_excessive_stream() {
        let data = vec![b'x'; OUTPUT_BUDGET + 1];
        assert!(matches!(
            capture(&data[..], CAP, OUTPUT_BUDGET).await,
            Err(Error::Capacity)
        ));
        let data = vec![b'x'; CAP + 1];
        let out = capture(&data[..], CAP, OUTPUT_BUDGET).await.unwrap();
        assert!(out.cut);
        assert_eq!(out.bytes.len(), CAP);
    }
}
