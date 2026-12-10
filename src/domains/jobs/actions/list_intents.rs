use crate::domains::{jobs::dto::intent::Intent, projects::policies::project};
use laravel::db;
pub async fn execute(actor: u64, org: &str, project_id: &str) -> laravel::Result<Vec<Intent>> {
    project::role(actor, org, project_id).await?;
    Ok(db::query!("SELECT j.id::text AS id,CASE WHEN j.state='claimed' AND j.lease_expires_at<=clock_timestamp() THEN 'unknown' ELSE j.state END AS state,j.binding_id::text AS binding_id,j.request_id::text AS request_id,j.operation_digest,j.project_target FROM remote_job_intents j JOIN project_memberships m ON m.organization_id=j.organization_id AND m.project_id=j.project_id AND m.user_id={actor} JOIN users u ON u.id=m.user_id WHERE j.organization_id=CAST({org} AS uuid) AND j.project_id=CAST({project_id} AS uuid) AND j.actor_id={actor} AND u.email_verified_at IS NOT NULL ORDER BY j.created_at DESC,j.id DESC LIMIT 100").select_as().await?)
}
