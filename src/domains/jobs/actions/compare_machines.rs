//! Multi-machine Hub-side comparison (`compare_machines`).
//! Fan-out mode submits a single `get_repo_brief` or `get_file_info` job to 2..=5
//! machines in one MCP call; collect mode aggregates completed receipts and computes
//! drift across machines (branch, commit, revision, file size).
use super::{create_project_intent, get_project_job};
use crate::domains::{
    jobs::dto::intent::Operation,
    projects::{actions::project_context, dto::context::TargetSelector},
};
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

#[derive(Debug, Serialize)]
pub struct CompareTargetResult {
    pub machine: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub job_id: Option<String>,
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct CompareFanoutResponse {
    pub phase: &'static str,
    pub kind: String,
    pub path: String,
    pub targets: Vec<CompareTargetResult>,
    pub job_ids: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct ComparedMachineSnapshot {
    pub job_id: String,
    pub machine: String,
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head_commit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stack: Option<Vec<String>>,
}

#[derive(Debug, Serialize)]
pub struct CompareAggregateResponse {
    pub phase: &'static str,
    pub all_completed: bool,
    pub in_sync: bool,
    pub differences: Vec<String>,
    pub machines: Vec<ComparedMachineSnapshot>,
}

pub async fn fanout(
    actor: u64,
    org: &str,
    project: &str,
    machines: Option<Vec<String>>,
    workspace: Option<String>,
    request_id: &str,
    kind: &str,
    path: Option<String>,
) -> laravel::Result<CompareFanoutResponse> {
    laravel::abort_unless(crate::config::alpha_web::operations_enabled(), 404)?;
    let base_uuid = Uuid::parse_str(request_id).map_err(|_| laravel::abort(422))?;
    laravel::abort_if(base_uuid.is_nil(), 422)?;
    laravel::abort_unless(matches!(kind, "repo_brief" | "file_info"), 422)?;
    let target_path = path.unwrap_or_else(|| ".".into());

    let selected: Vec<String> = match machines {
        Some(list) => {
            laravel::abort_unless(!list.is_empty() && list.len() <= 5, 422)?;
            list
        }
        None => {
            let ctx = project_context::get(actor, org, project).await?;
            let list: Vec<String> = ctx
                .machines
                .into_iter()
                .filter(|m| m.online)
                .take(5)
                .map(|m| m.alias.unwrap_or_else(|| format!("id:{}", m.device_id)))
                .collect();
            laravel::abort_unless(!list.is_empty(), 409)?;
            list
        }
    };

    let mut targets = Vec::with_capacity(selected.len());
    let mut job_ids = Vec::new();
    for (idx, machine) in selected.into_iter().enumerate() {
        let mut bytes = *base_uuid.as_bytes();
        bytes[15] = bytes[15].wrapping_add(idx as u8);
        bytes[14] = bytes[14].wrapping_add((idx as u8).wrapping_mul(31));
        let per_req = Uuid::from_bytes(bytes).to_string();
        let op = if kind == "file_info" {
            Operation::GetFileInfo {
                path: target_path.clone(),
            }
        } else {
            Operation::GetRepoBrief {
                path: target_path.clone(),
                max_depth: Some(1),
            }
        };
        match create_project_intent::execute(
            actor,
            org,
            project,
            TargetSelector {
                machine: machine.clone(),
                workspace: workspace.clone(),
            },
            per_req,
            op,
        )
        .await
        {
            Ok(submitted) => {
                job_ids.push(submitted.intent.id.clone());
                targets.push(CompareTargetResult {
                    machine,
                    job_id: Some(submitted.intent.id),
                    state: submitted.intent.state,
                    error: None,
                });
            }
            Err(err) => {
                targets.push(CompareTargetResult {
                    machine,
                    job_id: None,
                    state: "rejected".into(),
                    error: Some(format!("status {}", err.status().as_u16())),
                });
            }
        }
    }
    Ok(CompareFanoutResponse {
        phase: "submitted",
        kind: kind.into(),
        path: target_path,
        targets,
        job_ids,
    })
}

pub async fn collect(
    actor: u64,
    org: &str,
    project_id: &str,
    job_ids: &[String],
) -> laravel::Result<CompareAggregateResponse> {
    laravel::abort_unless(!job_ids.is_empty() && job_ids.len() <= 5, 422)?;
    let mut snapshots = Vec::with_capacity(job_ids.len());
    let mut all_completed = true;
    for jid in job_ids {
        let res = get_project_job::mcp_result(actor, org, project_id, jid, false).await?;
        let machine = res
            .status
            .project_target
            .get("alias")
            .and_then(|v| v.as_str())
            .or_else(|| res.status.project_target.get("display_name").and_then(|v| v.as_str()))
            .unwrap_or("unknown")
            .to_owned();
        if !matches!(
            res.status.state.as_str(),
            "succeeded" | "failed" | "cancelled" | "unknown"
        ) {
            all_completed = false;
        }
        let parsed: Option<Value> = res
            .receipt
            .as_ref()
            .filter(|r| r.state == "succeeded")
            .and_then(|r| serde_json::from_str(&r.stdout).ok());
        let branch = parsed
            .as_ref()
            .and_then(|v| v.pointer("/git/branch"))
            .and_then(|v| v.as_str())
            .map(ToOwned::to_owned);
        let head_commit = parsed
            .as_ref()
            .and_then(|v| v.pointer("/git/head_commit"))
            .and_then(|v| v.as_str())
            .map(ToOwned::to_owned);
        let revision = parsed
            .as_ref()
            .and_then(|v| v.get("revision"))
            .and_then(|v| v.as_str())
            .map(ToOwned::to_owned);
        let bytes = parsed.as_ref().and_then(|v| v.get("bytes")).and_then(|v| v.as_u64());
        let stack = parsed.as_ref().and_then(|v| v.get("stack")).and_then(|v| {
            v.as_array().map(|arr| {
                arr.iter()
                    .filter_map(|item| item.as_str().map(ToOwned::to_owned))
                    .collect()
            })
        });
        snapshots.push(ComparedMachineSnapshot {
            job_id: jid.clone(),
            machine,
            state: res.status.state,
            branch,
            head_commit,
            revision,
            bytes,
            stack,
        });
    }

    let mut differences = Vec::new();
    if all_completed && snapshots.len() >= 2 {
        let first = &snapshots[0];
        for other in &snapshots[1..] {
            if first.state != other.state {
                differences.push(format!(
                    "state mismatch: {}={} vs {}={}",
                    first.machine, first.state, other.machine, other.state
                ));
            }
            if first.branch != other.branch {
                differences.push(format!(
                    "branch mismatch: {}={:?} vs {}={:?}",
                    first.machine, first.branch, other.machine, other.branch
                ));
            }
            if first.head_commit != other.head_commit {
                differences.push(format!(
                    "commit mismatch: {}={:?} vs {}={:?}",
                    first.machine, first.head_commit, other.machine, other.head_commit
                ));
            }
            if first.revision != other.revision {
                differences.push(format!(
                    "file revision mismatch: {}={:?} vs {}={:?}",
                    first.machine, first.revision, other.machine, other.revision
                ));
            }
            if first.bytes != other.bytes {
                differences.push(format!(
                    "file size mismatch: {}={:?} vs {}={:?}",
                    first.machine, first.bytes, other.machine, other.bytes
                ));
            }
        }
    }
    let in_sync = all_completed && snapshots.iter().all(|s| s.state == "succeeded") && differences.is_empty();

    Ok(CompareAggregateResponse {
        phase: "compared",
        all_completed,
        in_sync,
        differences,
        machines: snapshots,
    })
}
