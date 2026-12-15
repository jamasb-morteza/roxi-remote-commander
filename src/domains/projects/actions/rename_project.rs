use crate::domains::projects::policies::project::{validate_id, validate_name};
use laravel::{db, prelude::*};

pub async fn execute(actor: u64, org: &str, project: &str, name: &str) -> laravel::Result<()> {
    validate_id(org)?;
    validate_id(project)?;
    let name = validate_name(name)?;
    db::transaction(async |tx| {
        db::query!(
            tx,
            "SELECT m.user_id FROM project_memberships m JOIN users u ON u.id=m.user_id WHERE m.organization_id=CAST({org} AS uuid) AND m.project_id=CAST({project} AS uuid) AND m.user_id={actor} AND m.role='owner' AND u.email_verified_at IS NOT NULL FOR SHARE OF m,u"
        )
        .scalar::<i64>()
        .await?
        .or_abort(404)?;
        let n = db::query!(
            tx,
            "UPDATE projects SET name={name} WHERE organization_id=CAST({org} AS uuid) AND id=CAST({project} AS uuid)"
        )
        .update()
        .await?;
        laravel::abort_unless(n == 1, 404)?;
        Ok(())
    })
    .await
}
