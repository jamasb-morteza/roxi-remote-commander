//! Local operator pilot, not a remote execution authorization boundary.
//! Rootless Podman with a pinned local image, no network, read-only workspace,
//! bounded tmpfs/output and resource limits. Host container configuration is trusted.
use crate::{Error, Result, resources};
use serde::Serialize;
use std::{
    path::Path,
    process::Stdio,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::Command,
    time::timeout,
};
use uuid::Uuid;
const CAP: usize = 32768;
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
async fn capture(mut stream: impl AsyncRead + Unpin) -> Result<(Vec<u8>, bool)> {
    let mut buf = [0; 4096];
    let mut bytes = Vec::new();
    let mut cut = false;
    loop {
        let n = stream.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        let keep = n.min(CAP.saturating_sub(bytes.len()));
        bytes.extend_from_slice(&buf[..keep]);
        cut |= keep < n;
    }
    Ok((bytes, cut))
}
fn text(bytes: Vec<u8>) -> (String, bool) {
    let invalid = std::str::from_utf8(&bytes).is_err();
    let mut text = String::from_utf8_lossy(&bytes).into_owned();
    let mut end = text.len().min(CAP);
    while !text.is_char_boundary(end) {
        end -= 1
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
async fn remove(name: &str) -> Result<()> {
    let status = timeout(
        Duration::from_secs(8),
        podman()
            .args(["rm", "-f", "--ignore", name])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status(),
    )
    .await
    .map_err(|_| Error::Transport)??;
    if !status.success() {
        return Err(Error::Transport);
    }
    Ok(())
}
/// Only for an explicit local operator. Never connect this function to the MCP gateway
/// until independent identities, device approval and actual I/O/storage enforcement exist.
pub async fn run_local(root: &Path, image: &str, entry: &str, args: &[String], seconds: u64) -> Result<SandboxReceipt> {
    if unsafe { libc::geteuid() } == 0
        || !pinned_image(image)
        || !valid_entry(entry)
        || !(1..=30).contains(&seconds)
        || args.len() > 64
        || args.iter().any(|a| a.len() > 4096 || a.contains('\0'))
        || args.iter().map(|a| a.len()).sum::<usize>() > 16384
    {
        return Err(Error::Invalid);
    }
    if !root.is_absolute() {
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
    // Check local resource headroom. This does not claim per-project filesystem quotas.
    let sample = resources::sample_own(&root)?;
    if sample.disk_available_bytes.is_none_or(|v| v < 2 * 1024 * 1024 * 1024)
        || sample.host_memory_available_bytes.is_none_or(|v| v < 512 * 1024 * 1024)
    {
        return Err(Error::Capacity);
    }
    let run_id = Uuid::new_v4();
    let name = format!("roxi-local-pilot-{run_id}");
    let started = Instant::now();
    let mut cmd = podman();
    cmd.args([
        "run",
        "--rm",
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
        "--http-proxy=false",
        "--image-volume=ignore",
        "--no-healthcheck",
        "--systemd=false",
        "--log-driver=none",
        "--shm-size=8m",
        "--tmpfs",
        "/tmp:rw,noexec,nosuid,nodev,size=16m",
        "--workdir=/workspace",
    ])
    .arg(format!("--name={name}"))
    .arg(format!("--timeout={seconds}"))
    .arg("--volume")
    .arg(format!("{path}:/workspace:ro"))
    .arg("--entrypoint")
    .arg(entry)
    .arg(image)
    .args(args)
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let mut child = cmd.spawn()?;
    let stdout = child.stdout.take().ok_or(Error::Transport)?;
    let stderr = child.stderr.take().ok_or(Error::Transport)?;
    let result = timeout(Duration::from_secs(seconds + 10), async {
        tokio::try_join!(async { Ok(child.wait().await?) }, capture(stdout), capture(stderr))
    })
    .await;
    let (exit, out, err, cut, outer_timeout) = match result {
        Ok(Ok((status, (out, cut_out), (err, cut_err)))) => (status.code(), out, err, cut_out || cut_err, false),
        Ok(Err(e)) => {
            let _ = child.kill().await;
            remove(&name).await?;
            return Err(e);
        }
        Err(_) => {
            let _ = child.kill().await;
            (None, Vec::new(), Vec::new(), true, true)
        }
    };
    remove(&name).await?;
    let (stdout, a) = text(out);
    let (stderr, b) = text(err);
    Ok(SandboxReceipt {
        run_id,
        exit_code: exit,
        stdout,
        stderr,
        truncated: cut || a || b,
        elapsed_ms: started.elapsed().as_millis() as u64,
        outer_timeout,
        io_limit_verified: false,
    })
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
}
