use crate::domains::projects::policies::project::{validate_id, validate_name};
use laravel::{db, prelude::*};
pub async fn execute(actor: u64, org: &str, name: &str) -> laravel::Result<String> {
    validate_id(org)?;
    let name = validate_name(name)?;
    db::transaction(async |tx| {
        db::query!(tx,"SELECT m.user_id FROM organization_memberships m JOIN users u ON u.id=m.user_id WHERE m.organization_id=CAST({org} AS uuid) AND m.user_id={actor} AND m.role='owner' AND u.email_verified_at IS NOT NULL FOR SHARE OF m,u").scalar::<i64>().await?.or_abort(404)?;
        let id=db::query!(tx,"INSERT INTO projects(organization_id,name) VALUES (CAST({org} AS uuid),{name}) RETURNING id::text").scalar::<String>().await?.or_abort(500)?;
        db::query!(tx,"INSERT INTO project_memberships(organization_id,project_id,user_id,role) VALUES (CAST({org} AS uuid),CAST({id} AS uuid),{actor},'owner')").insert().await?;
        Ok(id)
    }).await
}
