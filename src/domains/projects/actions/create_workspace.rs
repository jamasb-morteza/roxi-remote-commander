use crate::domains::projects::policies::project::{validate_id, validate_name};
use laravel::{db, prelude::*};
pub async fn execute(actor: u64, org: &str, project: &str, name: &str) -> laravel::Result<String> {
    validate_id(org)?;
    validate_id(project)?;
    let name = validate_name(name)?;
    db::query!("INSERT INTO workspaces(organization_id,project_id,name) SELECT CAST({org} AS uuid),CAST({project} AS uuid),{name} WHERE EXISTS(SELECT 1 FROM project_memberships m JOIN users u ON u.id=m.user_id WHERE m.organization_id=CAST({org} AS uuid) AND m.project_id=CAST({project} AS uuid) AND m.user_id={actor} AND m.role='owner' AND u.email_verified_at IS NOT NULL) RETURNING id::text").scalar::<String>().await?.or_abort(404)
}
