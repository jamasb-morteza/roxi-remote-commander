//! Bounded, trusted in-process diagnostic pool. This is not a remote job executor.
use super::{Admission, Limits, Request, Scheduler};
use crate::{Error, Result};
use serde::Serialize;
use std::time::{Duration, Instant};
use tokio::task::JoinSet;
use uuid::Uuid;
#[derive(Clone, Copy)]
pub struct Probe {
    pub request: Request,
    pub delay_ms: u64,
}
#[derive(Debug, Serialize)]
pub struct ProbeReceipt {
    pub job_id: Uuid,
    pub profile_id: Uuid,
    pub project_id: Uuid,
    pub started_ms: u64,
    pub finished_ms: u64,
}
/// Diagnostic fixture only. No shell, filesystem mutations, commands or external scripts.
/// All input is trusted local test metadata; do not expose this entrypoint through MCP.
pub async fn run(limits: Limits, probes: Vec<Probe>) -> Result<Vec<ProbeReceipt>> {
    if probes.len() > 128
        || probes
            .iter()
            .any(|p| p.delay_ms > 250 || p.request.lane != super::Lane::Read)
    {
        return Err(Error::Invalid);
    }
    let mut scheduler = Scheduler::new(limits)?;
    let mut delays = std::collections::BTreeMap::new();
    for p in probes {
        scheduler.enqueue(p.request)?;
        delays.insert(p.request.id, p.delay_ms);
    }
    let started = Instant::now();
    let mut tasks = JoinSet::new();
    let mut completed = Vec::new();
    // Synthetic admission only for bounded, trusted in-process timers. Never used for remote jobs.
    let diagnostic_admission = Admission {
        isolation_verified: true,
        disk_free: None,
        memory_available: Some(0),
        min_memory_available: 0,
    };
    loop {
        while let Some(req) = scheduler.take(diagnostic_admission) {
            let delay = delays.remove(&req.id).ok_or(Error::Conflict)?;
            tasks.spawn(async move {
                let begin = started.elapsed().as_millis() as u64;
                tokio::time::sleep(Duration::from_millis(delay)).await;
                (
                    req,
                    ProbeReceipt {
                        job_id: req.id,
                        profile_id: req.scope.profile,
                        project_id: req.scope.project,
                        started_ms: begin,
                        finished_ms: started.elapsed().as_millis() as u64,
                    },
                )
            });
        }
        if let Some(result) = tasks.join_next().await {
            let (req, receipt) = result.map_err(|_| Error::Transport)?;
            scheduler.finish(req.scope, req.id)?;
            completed.push(receipt);
        } else if scheduler.queued() == 0 {
            return Ok(completed);
        } else {
            return Err(Error::Capacity);
        }
    }
}
