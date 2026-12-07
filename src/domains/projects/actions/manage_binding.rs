use crate::domains::projects::policies::project::validate_id;
use laravel::{db, prelude::*};
use std::path::{Component, Path};
pub async fn create(
    actor: u64,
    org: &str,
    project: &str,
    workspace: &str,
    device: &str,
    root: &str,
) -> laravel::Result<String> {
    for id in [org, project, workspace, device] {
        validate_id(id)?;
    }
    let path = Path::new(root);
    laravel::abort_if(
        !path.is_absolute()
            || !path.components().any(|c| matches!(c, Component::Normal(_)))
            || root.len() > 4096
            || root.chars().any(char::is_control)
            || path.components().any(|c| matches!(c, Component::ParentDir)),
        422,
    )?;
    db::query!("INSERT INTO workspace_device_bindings(organization_id,project_id,workspace_id,device_id,requested_root) SELECT CAST({org} AS uuid),CAST({project} AS uuid),w.id,d.id,{root} FROM workspaces w JOIN devices d ON d.organization_id=w.organization_id AND d.id=CAST({device} AS uuid) AND d.revoked_at IS NULL WHERE w.id=CAST({workspace} AS uuid) AND w.organization_id=CAST({org} AS uuid) AND w.project_id=CAST({project} AS uuid) AND EXISTS(SELECT 1 FROM project_memberships m JOIN organization_memberships o ON o.organization_id=m.organization_id AND o.user_id=m.user_id JOIN users u ON u.id=m.user_id WHERE m.organization_id=w.organization_id AND m.project_id=w.project_id AND m.user_id={actor} AND m.role='owner' AND o.role IN ('owner','admin') AND u.email_verified_at IS NOT NULL) ON CONFLICT DO NOTHING RETURNING id::text").scalar::<String>().await?.or_abort(404)
}
pub async fn revoke(actor: u64, org: &str, project: &str, binding: &str) -> laravel::Result<()> {
    for id in [org, project, binding] {
        validate_id(id)?;
    }
    let n=db::query!("UPDATE workspace_device_bindings b SET state='revoked' WHERE b.organization_id=CAST({org} AS uuid) AND b.project_id=CAST({project} AS uuid) AND b.id=CAST({binding} AS uuid) AND b.state='pending' AND EXISTS(SELECT 1 FROM project_memberships m JOIN users u ON u.id=m.user_id WHERE m.organization_id=b.organization_id AND m.project_id=b.project_id AND m.user_id={actor} AND m.role='owner' AND u.email_verified_at IS NOT NULL)").update().await?;
    laravel::abort_unless(n == 1, 404)?;
    Ok(())
}
