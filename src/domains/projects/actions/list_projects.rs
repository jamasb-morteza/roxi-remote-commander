use crate::domains::projects::{models::project::ProjectSummary, policies::project::validate_id};
use laravel::db;
pub async fn execute(actor: u64, org: &str) -> laravel::Result<Vec<ProjectSummary>> {
    validate_id(org)?;
    Ok(db::query!("SELECT p.id::text AS id,p.name,m.role FROM projects p JOIN project_memberships m ON m.project_id=p.id AND m.organization_id=p.organization_id WHERE p.organization_id=CAST({org} AS uuid) AND m.user_id={actor} ORDER BY p.name,p.id").select_as().await?)
}
