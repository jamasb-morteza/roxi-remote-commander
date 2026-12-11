use crate::domains::{jobs::dto::read_lease::ReadReceipt, projects::policies::project::validate_id};
use laravel::{db, prelude::*};
use serde::Serialize;

#[derive(Debug, Serialize, db::FromRow)]
pub struct Status {
    pub id: String,
    pub state: String,
    pub cancellation_requested: bool,
    pub project_target: serde_json::Value,
    #[serde(skip)]
    receipt_json: Option<String>,
}
pub async fn status(actor: u64, org: &str, project: &str, id: &str) -> laravel::Result<Status> {
    load(actor, org, project, id, false).await
}
async fn load(actor: u64, org: &str, project: &str, id: &str, include_receipt: bool) -> laravel::Result<Status> {
    for v in [org, project, id] {
        validate_id(v)?;
    }
    db::query!("SELECT j.id::text AS id,CASE WHEN j.state='claimed' AND j.lease_expires_at<=clock_timestamp() THEN 'unknown' ELSE j.state END AS state,
        j.cancel_requested_at IS NOT NULL AS cancellation_requested,j.project_target,
        CASE WHEN {include_receipt} AND j.state IN ('succeeded','failed') THEN j.receipt::text ELSE NULL END AS receipt_json
        FROM remote_job_intents j JOIN workspace_device_bindings b ON b.organization_id=j.organization_id AND b.project_id=j.project_id AND b.id=j.binding_id AND b.device_id=j.device_id
        JOIN workspace_grants g ON g.organization_id=b.organization_id AND g.project_id=b.project_id AND g.binding_id=b.id AND g.user_id={actor}
        JOIN project_memberships m ON m.organization_id=j.organization_id AND m.project_id=j.project_id AND m.user_id={actor}
        JOIN organization_memberships om ON om.organization_id=j.organization_id AND om.user_id={actor}
        JOIN users u ON u.id=m.user_id JOIN devices d ON d.id=j.device_id AND d.organization_id=j.organization_id
        LEFT JOIN agent_profiles p ON p.id=d.profile_id AND p.organization_id=d.organization_id
        WHERE j.organization_id=CAST({org} AS uuid) AND j.project_id=CAST({project} AS uuid) AND j.id=CAST({id} AS uuid) AND j.actor_id={actor}
        AND j.project_target IS NOT NULL AND u.email_verified_at IS NOT NULL AND b.state='pending' AND d.revoked_at IS NULL AND p.revoked_at IS NULL
        AND (g.capability='read' OR (g.capability IN ('execute','write') AND m.role IN ('owner','developer'))) AND (j.operation->>'kind' IS DISTINCT FROM 'start_process' OR
        (g.capability='execute' AND m.role IN ('owner','developer')))").select_one_as().await?.or_abort(404)
}

#[derive(Debug, Serialize)]
pub struct ResultPage {
    pub status: Status,
    pub receipt: Option<ReadReceipt>,
}
pub async fn result(actor: u64, org: &str, project: &str, id: &str) -> laravel::Result<ResultPage> {
    // State, receipt and current grant are read in one authorized snapshot.
    let mut status = load(actor, org, project, id, true).await?;
    let receipt = if matches!(status.state.as_str(), "succeeded" | "failed") {
        let body = status.receipt_json.take().or_abort(500)?;
        let receipt: ReadReceipt = serde_json::from_str(&body).map_err(|_| laravel::abort(500))?;
        receipt.validate().map_err(|_| laravel::abort(500))?;
        Some(receipt)
    } else {
        None
    };
    Ok(ResultPage { status, receipt })
}
