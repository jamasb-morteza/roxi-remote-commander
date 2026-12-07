//! Local fixed diagnostic subprocesses, not a general command runner.
//! OS unit resource limits do not establish filesystem security for untrusted jobs.
use crate::{
    Error, Result,
    resources::{self, KernelLimits, Sample},
};
use serde::{Deserialize, Serialize};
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
const MAX_CAPTURE: usize = 32768;
#[derive(Debug, Serialize, Deserialize)]
pub struct WorkerObservation {
    pub sample: Sample,
    pub limits: KernelLimits,
}
#[derive(Debug, Serialize)]
pub struct DiagnosticRun {
    pub worker_id: Uuid,
    pub project_id: Uuid,
    pub elapsed_ms: u64,
    pub started_ms: u64,
    pub finished_ms: u64,
    pub observation: WorkerObservation,
    pub stderr_bytes: usize,
}
async fn capture(mut reader: impl AsyncRead + Unpin) -> Result<(Vec<u8>, bool)> {
    let mut buffer = [0; 4096];
    let mut bytes = Vec::new();
    let mut truncated = false;
    loop {
        let n = reader.read(&mut buffer).await?;
        if n == 0 {
            break;
        }
        let keep = n.min(MAX_CAPTURE.saturating_sub(bytes.len()));
        bytes.extend_from_slice(&buffer[..keep]);
        truncated |= keep < n;
    }
    Ok((bytes, truncated))
}
pub async fn child() -> Result<()> {
    // Fixed short operation, no command arguments, writes or descendants.
    tokio::time::sleep(Duration::from_millis(150)).await;
    println!(
        "{}",
        serde_json::to_string(&WorkerObservation {
            sample: resources::sample_own(Path::new("/"))?,
            limits: resources::kernel_limits()?
        })
        .map_err(|_| Error::Invalid)?
    );
    Ok(())
}
async fn one(project: Uuid, start: Instant) -> Result<DiagnosticRun> {
    let id = Uuid::new_v4();
    let unit = format!("roxi-qa-worker-{id}.service");
    let binary = std::env::current_exe()?;
    let began = start.elapsed().as_millis() as u64;
    let timer = Instant::now();
    let mut child = Command::new("/usr/bin/systemd-run")
        .args(["--user", "--wait", "--pipe", "--collect", "--quiet"])
        .arg(format!("--unit={unit}"))
        .args([
            "-p",
            "CPUQuota=20%",
            "-p",
            "MemoryHigh=48M",
            "-p",
            "MemoryMax=96M",
            "-p",
            "MemorySwapMax=0",
            "-p",
            "TasksMax=8",
            "-p",
            "NoNewPrivileges=yes",
            "-p",
            "RuntimeMaxSec=5s",
            "-p",
            "TimeoutStopSec=1s",
            "-p",
            "KillMode=control-group",
        ])
        .arg(binary)
        .arg("diagnostic-child")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let stdout = child.stdout.take().ok_or(Error::Transport)?;
    let stderr = child.stderr.take().ok_or(Error::Transport)?;
    let result = timeout(Duration::from_secs(12), async {
        tokio::try_join!(async { Ok(child.wait().await?) }, capture(stdout), capture(stderr))
    })
    .await;
    let (status, (out, cut_out), (err, cut_err)) = match result {
        Ok(Ok(v)) => v,
        _ => {
            // Unit name is generated here and never supplied by a caller.
            let _ = timeout(
                Duration::from_secs(5),
                Command::new("/usr/bin/systemctl")
                    .args(["--user", "stop", &unit])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status(),
            )
            .await;
            return Err(Error::Transport);
        }
    };
    if !status.success() || cut_out || cut_err {
        return Err(Error::Isolation);
    }
    let mut observation: WorkerObservation = serde_json::from_slice(&out).map_err(|_| Error::Isolation)?;
    let l = &observation.limits;
    if !l.cgroup_path.ends_with(&format!("/{unit}"))
        || l.cpu_max.as_deref() != Some("20000 100000")
        || l.memory_max.as_deref() != Some("100663296")
        || l.memory_high.as_deref() != Some("50331648")
        || l.swap_max.as_deref() != Some("0")
        || l.pids_max.as_deref() != Some("8")
        || observation.sample.cgroup_path != l.cgroup_path
    {
        return Err(Error::Isolation);
    }
    observation.sample.scope = "trusted_diagnostic_worker_cgroup".into();
    Ok(DiagnosticRun {
        worker_id: id,
        project_id: project,
        elapsed_ms: timer.elapsed().as_millis() as u64,
        started_ms: began,
        finished_ms: start.elapsed().as_millis() as u64,
        observation,
        stderr_bytes: err.len(),
    })
}
/// Run a maximum of four bounded units in parallel. No input from MCP or network.
pub async fn run_pool(concurrency: usize) -> Result<Vec<DiagnosticRun>> {
    if !(1..=4).contains(&concurrency) {
        return Err(Error::Invalid);
    }
    let host = resources::sample_own(Path::new("/"))?;
    if host.disk_available_bytes.is_none_or(|v| v < 2 * 1024 * 1024 * 1024)
        || host.host_memory_available_bytes.is_none_or(|v| v < 512 * 1024 * 1024)
    {
        return Err(Error::Capacity);
    }
    let start = Instant::now();
    let projects = (0..4).map(|_| Uuid::new_v4()).collect::<Vec<_>>();
    let mut tasks = tokio::task::JoinSet::new();
    let mut result = Vec::new();
    for p in projects {
        if tasks.len() >= concurrency {
            result.push(
                tasks
                    .join_next()
                    .await
                    .ok_or(Error::Transport)?
                    .map_err(|_| Error::Transport)??,
            );
        }
        tasks.spawn(one(p, start));
    }
    while let Some(r) = tasks.join_next().await {
        result.push(r.map_err(|_| Error::Transport)??);
    }
    Ok(result)
}
