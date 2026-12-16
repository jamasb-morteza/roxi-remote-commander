use crate::domains::{
    jobs::dto::intent::Intent,
    projects::policies::project::{self, validate_id},
};
use laravel::db;

/// Only the actor's current execute-granted process requests, never host PIDs.
/// Expired claims are projected as unknown, consistently with job status.
pub async fn execute(actor: u64, org: &str, project_id: &str) -> laravel::Result<Vec<Intent>> {
    laravel::abort_unless(crate::config::alpha_web::operations_enabled(), 404)?;
    for id in [org, project_id] {
        validate_id(id)?;
    }
    let role = project::role(actor, org, project_id).await?;
    laravel::abort_unless(matches!(role.as_str(), "owner" | "developer"), 404)?;
    Ok(db::query!("SELECT j.id::text AS id,CASE WHEN j.state='claimed' AND j.lease_expires_at<=clock_timestamp() THEN 'unknown' ELSE j.state END AS state,j.binding_id::text AS binding_id,j.request_id::text AS request_id,j.operation_digest,j.project_target
        FROM remote_job_intents j
        JOIN workspace_device_bindings b ON b.organization_id=j.organization_id AND b.project_id=j.project_id AND b.id=j.binding_id AND b.device_id=j.device_id
        JOIN workspace_grants g ON g.organization_id=b.organization_id AND g.project_id=b.project_id AND g.binding_id=b.id AND g.user_id={actor}
        JOIN project_memberships m ON m.organization_id=j.organization_id AND m.project_id=j.project_id AND m.user_id={actor}
        JOIN organization_memberships om ON om.organization_id=j.organization_id AND om.user_id={actor}
        JOIN users u ON u.id={actor}
        JOIN devices d ON d.id=j.device_id AND d.organization_id=j.organization_id
        JOIN agent_profiles p ON p.id=d.profile_id AND p.organization_id=d.organization_id
        WHERE j.organization_id=CAST({org} AS uuid) AND j.project_id=CAST({project_id} AS uuid)
        AND j.actor_id={actor} AND j.operation->>'kind'='start_process' AND (g.capabilities @> jsonb_build_array('execute') OR g.capability='execute')
        AND m.role IN ('owner','developer') AND u.email_verified_at IS NOT NULL AND b.state='pending'
        AND d.revoked_at IS NULL AND p.revoked_at IS NULL
        ORDER BY j.created_at DESC,j.id DESC LIMIT 100").select_as().await?)
}
