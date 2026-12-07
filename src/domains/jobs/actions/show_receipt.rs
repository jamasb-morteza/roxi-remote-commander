use crate::domains::{jobs::dto::read_lease::ReadReceipt, projects::policies::project::validate_id};
use laravel::{db, prelude::*};
pub async fn execute(actor: u64, org: &str, project: &str, id: &str) -> laravel::Result<ReadReceipt> {
    for v in [org, project, id] {
        validate_id(v)?;
    }
    let body=db::query!("SELECT j.receipt::text FROM remote_job_intents j JOIN workspace_device_bindings b ON b.organization_id=j.organization_id AND b.project_id=j.project_id AND b.id=j.binding_id AND b.device_id=j.device_id JOIN workspace_grants g ON g.organization_id=b.organization_id AND g.project_id=b.project_id AND g.binding_id=b.id AND g.user_id={actor} JOIN project_memberships m ON m.organization_id=j.organization_id AND m.project_id=j.project_id AND m.user_id={actor} JOIN users u ON u.id=m.user_id JOIN devices d ON d.id=j.device_id AND d.organization_id=j.organization_id WHERE j.organization_id=CAST({org} AS uuid) AND j.project_id=CAST({project} AS uuid) AND j.id=CAST({id} AS uuid) AND j.actor_id={actor} AND j.state IN ('succeeded','failed') AND j.receipt IS NOT NULL AND u.email_verified_at IS NOT NULL AND b.state='pending' AND d.revoked_at IS NULL").scalar::<String>().await?.or_abort(404)?;
    serde_json::from_str(&body).map_err(|_| laravel::abort(500))
}
