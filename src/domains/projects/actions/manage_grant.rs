use crate::domains::projects::policies::project::{target_user, validate_id};
use laravel::db;
pub async fn set(
    actor: u64,
    org: &str,
    project: &str,
    binding: &str,
    user: &str,
    capability: &str,
) -> laravel::Result<()> {
    for id in [org, project, binding] {
        validate_id(id)?;
    }
    let target = target_user(user)?;
    laravel::abort_unless(matches!(capability, "read" | "execute" | "write"), 422)?;
    if capability == "write" {
        laravel::abort_unless(laravel::config().app.env.as_str() == "testing", 404)?;
    }
    let owner = crate::domains::projects::policies::project::role(actor, org, project).await?;
    laravel::abort_unless(owner == "owner", 404)?;
    db::transaction(async |tx| {
        let role=db::query!(tx,"SELECT m.role FROM project_memberships m JOIN users u ON u.id=m.user_id WHERE m.organization_id=CAST({org} AS uuid) AND m.project_id=CAST({project} AS uuid) AND m.user_id={target} AND u.email_verified_at IS NOT NULL FOR UPDATE OF m FOR SHARE OF u").scalar::<String>().await?.ok_or_else(||laravel::abort(404))?;
        laravel::abort_if(role=="viewer" && capability!="read",403)?;
        let n=db::query!(tx,"INSERT INTO workspace_grants(organization_id,project_id,binding_id,user_id,capability) SELECT b.organization_id,b.project_id,b.id,{target},{capability} FROM workspace_device_bindings b JOIN devices d ON d.organization_id=b.organization_id AND d.id=b.device_id WHERE b.organization_id=CAST({org} AS uuid) AND b.project_id=CAST({project} AS uuid) AND b.id=CAST({binding} AS uuid) AND b.state='pending' AND d.revoked_at IS NULL AND EXISTS(SELECT 1 FROM project_memberships m JOIN users u ON u.id=m.user_id WHERE m.organization_id=b.organization_id AND m.project_id=b.project_id AND m.user_id={actor} AND m.role='owner' AND u.email_verified_at IS NOT NULL) ON CONFLICT(binding_id,user_id) DO UPDATE SET capability=EXCLUDED.capability").update().await?;
        laravel::abort_unless(n==1,404)?;Ok(())
    }).await
}
pub async fn remove(actor: u64, org: &str, project: &str, binding: &str, user: &str) -> laravel::Result<()> {
    for id in [org, project, binding] {
        validate_id(id)?;
    }
    let target = target_user(user)?;
    let n=db::query!("DELETE FROM workspace_grants g WHERE g.organization_id=CAST({org} AS uuid) AND g.project_id=CAST({project} AS uuid) AND g.binding_id=CAST({binding} AS uuid) AND g.user_id={target} AND EXISTS(SELECT 1 FROM project_memberships m JOIN users u ON u.id=m.user_id WHERE m.organization_id=g.organization_id AND m.project_id=g.project_id AND m.user_id={actor} AND m.role='owner' AND u.email_verified_at IS NOT NULL)").delete().await?;
    laravel::abort_unless(n == 1, 404)?;
    Ok(())
}
