use crate::domains::projects::policies::project::{target_user, validate_id};
use laravel::db;
pub async fn set(actor: u64, org: &str, project: &str, user: &str, role: &str) -> laravel::Result<()> {
    validate_id(org)?;
    validate_id(project)?;
    let target = target_user(user)?;
    laravel::abort_unless(matches!(role, "developer" | "viewer"), 422)?;
    db::transaction(async |tx| {
        let count=db::query!(tx,"INSERT INTO project_memberships(organization_id,project_id,user_id,role) SELECT CAST({org} AS uuid),CAST({project} AS uuid),{target},{role} WHERE EXISTS(SELECT 1 FROM project_memberships a JOIN users u ON u.id=a.user_id WHERE a.organization_id=CAST({org} AS uuid) AND a.project_id=CAST({project} AS uuid) AND a.user_id={actor} AND a.role='owner' AND u.email_verified_at IS NOT NULL) AND EXISTS(SELECT 1 FROM organization_memberships m JOIN users u ON u.id=m.user_id WHERE m.organization_id=CAST({org} AS uuid) AND m.user_id={target} AND u.email_verified_at IS NOT NULL) ON CONFLICT(project_id,user_id) DO UPDATE SET role=EXCLUDED.role WHERE project_memberships.role<>'owner'").update().await?;
        laravel::abort_unless(count==1,404)?;
        db::query!(tx,"DELETE FROM workspace_grants WHERE organization_id=CAST({org} AS uuid) AND project_id=CAST({project} AS uuid) AND user_id={target}").delete().await?;
        Ok(())
    }).await
}
pub async fn remove(actor: u64, org: &str, project: &str, user: &str) -> laravel::Result<()> {
    validate_id(org)?;
    validate_id(project)?;
    let target = target_user(user)?;
    let n=db::query!("DELETE FROM project_memberships m WHERE m.organization_id=CAST({org} AS uuid) AND m.project_id=CAST({project} AS uuid) AND m.user_id={target} AND m.role<>'owner' AND EXISTS(SELECT 1 FROM project_memberships a JOIN users u ON u.id=a.user_id WHERE a.project_id=m.project_id AND a.organization_id=m.organization_id AND a.user_id={actor} AND a.role='owner' AND u.email_verified_at IS NOT NULL)").delete().await?;
    laravel::abort_unless(n == 1, 404)?;
    Ok(())
}
