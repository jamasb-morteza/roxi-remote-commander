use crate::domains::{jobs::dto::read_lease::ReadReceipt, projects::policies::project::validate_id};
use laravel::{db, prelude::*};
use serde::Serialize;

#[derive(Debug, Serialize, db::FromRow)]
pub struct Status {
    pub id: String,
    pub state: String,
    pub cancellation_requested: bool,
    pub process_control_request: Option<String>,
    pub project_target: serde_json::Value,
    #[serde(skip)]
    receipt_json: Option<String>,
    #[serde(skip)]
    pub(super) observed_stdout: String,
    #[serde(skip)]
    pub(super) observed_stderr: String,
    #[serde(skip)]
    pub(super) dual_stream: bool,
    #[serde(skip)]
    pub(super) manifest_check: bool,
    #[serde(skip)]
    pub(super) executable: bool,
    #[serde(skip)]
    pub(super) process_output_limit: i32,
}
#[derive(Clone, Copy)]
enum ProcessFilter {
    Any,
    Only,
    Exclude,
}

pub async fn status(actor: u64, org: &str, project: &str, id: &str) -> laravel::Result<Status> {
    load(actor, org, project, id, false, ProcessFilter::Any).await
}
async fn load(
    actor: u64,
    org: &str,
    project: &str,
    id: &str,
    include_receipt: bool,
    process: ProcessFilter,
) -> laravel::Result<Status> {
    for v in [org, project, id] {
        validate_id(v)?;
    }
    let process_only = matches!(process, ProcessFilter::Only);
    let exclude_process = matches!(process, ProcessFilter::Exclude);
    db::query!("SELECT j.id::text AS id,CASE WHEN j.state='claimed' AND j.lease_expires_at<=clock_timestamp() THEN 'unknown' ELSE j.state END AS state,
        j.cancel_requested_at IS NOT NULL AS cancellation_requested,j.process_control_request,j.project_target,
        CASE WHEN {process_only} THEN j.process_observed_stdout ELSE '' END AS observed_stdout,
        CASE WHEN {process_only} THEN j.process_observed_stderr ELSE '' END AS observed_stderr,
        COALESCE(j.operation->>'kind'='start_process' AND j.operation->>'recipe'='workspace_probe_dual_v1',false) AS dual_stream,
        COALESCE(j.operation->>'kind'='start_process' AND j.operation->>'recipe'='workspace_manifest_check_v1',false) AS manifest_check,
        COALESCE(j.operation->>'kind'='start_process' AND j.operation->>'recipe' IN ('workspace_executable_v1','owner_shell_v1','verify_v1','git_ops_v1','patch_verify_v1','service_inspect_v1'),false) AS executable,
        CASE WHEN j.operation->>'kind'='start_process' THEN CAST(j.operation->>'output_limit_bytes' AS integer) ELSE 0 END AS process_output_limit,
        CASE WHEN {include_receipt} AND j.state IN ('succeeded','failed') THEN j.receipt::text ELSE NULL END AS receipt_json
        FROM remote_job_intents j JOIN workspace_device_bindings b ON b.organization_id=j.organization_id AND b.project_id=j.project_id AND b.id=j.binding_id AND b.device_id=j.device_id
        JOIN workspace_grants g ON g.organization_id=b.organization_id AND g.project_id=b.project_id AND g.binding_id=b.id AND g.user_id={actor}
        JOIN project_memberships m ON m.organization_id=j.organization_id AND m.project_id=j.project_id AND m.user_id={actor}
        JOIN organization_memberships om ON om.organization_id=j.organization_id AND om.user_id={actor}
        JOIN users u ON u.id=m.user_id JOIN devices d ON d.id=j.device_id AND d.organization_id=j.organization_id
        LEFT JOIN agent_profiles p ON p.id=d.profile_id AND p.organization_id=d.organization_id
        WHERE j.organization_id=CAST({org} AS uuid) AND j.project_id=CAST({project} AS uuid) AND j.id=CAST({id} AS uuid) AND j.actor_id={actor}
        AND (NOT {process_only} OR (j.operation->>'kind'='start_process' AND p.id IS NOT NULL))
        AND (NOT {exclude_process} OR j.operation->>'kind' IS DISTINCT FROM 'start_process')
        AND j.project_target IS NOT NULL AND u.email_verified_at IS NOT NULL AND b.state='pending' AND d.revoked_at IS NULL AND p.revoked_at IS NULL
        AND (g.capabilities @> jsonb_build_array('read') OR g.capability='read' OR ((g.capabilities @> jsonb_build_array('execute') OR g.capabilities @> jsonb_build_array('write') OR g.capability IN ('execute','write')) AND m.role IN ('owner','developer'))) AND (j.operation->>'kind' IS DISTINCT FROM 'start_process' OR
        ((g.capabilities @> jsonb_build_array('execute') OR g.capability='execute') AND m.role IN ('owner','developer')))").select_one_as().await?.or_abort(404)
}

#[derive(Debug, Serialize)]
pub struct ResultPage {
    pub status: Status,
    pub receipt: Option<ReadReceipt>,
}
pub async fn result(actor: u64, org: &str, project: &str, id: &str) -> laravel::Result<ResultPage> {
    // State, receipt and current grant are read in one authorized snapshot.
    decode_result(load(actor, org, project, id, true, ProcessFilter::Any).await?)
}

pub(super) async fn process_result(actor: u64, org: &str, project: &str, id: &str) -> laravel::Result<ResultPage> {
    decode_result(load(actor, org, project, id, true, ProcessFilter::Only).await?)
}

pub async fn mcp_result(
    actor: u64,
    org: &str,
    project: &str,
    id: &str,
    can_read_process: bool,
) -> laravel::Result<ResultPage> {
    let process = if can_read_process {
        ProcessFilter::Any
    } else {
        ProcessFilter::Exclude
    };
    decode_result(load(actor, org, project, id, true, process).await?)
}

fn decode_result(mut status: Status) -> laravel::Result<ResultPage> {
    let receipt = if matches!(status.state.as_str(), "succeeded" | "failed") {
        let body = status.receipt_json.take().or_abort(500)?;
        let receipt: ReadReceipt = serde_json::from_str(&body).map_err(|_| laravel::abort(500))?;
        if status.executable {
            crate::domains::jobs::dto::process::validate_executable_receipt(
                &receipt,
                status.process_output_limit as usize,
            )
            .map_err(|_| laravel::abort(500))?;
        } else if status.manifest_check && receipt.state == "succeeded" {
            laravel::abort_unless(
                receipt.exit_code == 0
                    && receipt.stderr.is_empty()
                    && !receipt.truncated
                    && crate::domains::jobs::dto::process::valid_manifest_report(&receipt.stdout),
                500,
            )?;
        } else if status.dual_stream && receipt.state == "succeeded" {
            let (out, err, truncated) = crate::domains::jobs::dto::process::expected_streams(
                crate::domains::jobs::dto::process::ProcessRecipe::WorkspaceProbeDualV1,
                status.process_output_limit as usize,
            );
            laravel::abort_unless(
                receipt.exit_code == 0
                    && receipt.stdout == out
                    && receipt.stderr == err
                    && receipt.truncated == truncated,
                500,
            )?;
        } else {
            receipt.validate().map_err(|_| laravel::abort(500))?;
        }
        Some(receipt)
    } else {
        None
    };
    Ok(ResultPage { status, receipt })
}
