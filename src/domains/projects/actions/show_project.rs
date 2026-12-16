use crate::domains::projects::{models::project::*, policies::project};
use laravel::{db, prelude::*};
pub async fn execute(actor: u64, org: &str, id: &str) -> laravel::Result<ProjectDetail> {
    project::role(actor, org, id).await?;
    let project:ProjectSummary=db::query!("SELECT p.id::text AS id,p.name,m.role FROM projects p JOIN project_memberships m ON m.project_id=p.id AND m.organization_id=p.organization_id WHERE p.organization_id=CAST({org} AS uuid) AND p.id=CAST({id} AS uuid) AND m.user_id={actor}").select_one_as().await?.or_abort(404)?;
    let workspaces=db::query!("SELECT w.id::text AS id,w.name FROM workspaces w WHERE w.organization_id=CAST({org} AS uuid) AND w.project_id=CAST({id} AS uuid) AND EXISTS(SELECT 1 FROM project_memberships m WHERE m.project_id=w.project_id AND m.user_id={actor}) ORDER BY w.name,w.id").select_as().await?;
    let members=db::query!("SELECT m.user_id::text AS user_id,u.name,m.role FROM project_memberships m JOIN users u ON u.id=m.user_id WHERE m.organization_id=CAST({org} AS uuid) AND m.project_id=CAST({id} AS uuid) AND EXISTS(SELECT 1 FROM project_memberships a WHERE a.project_id=m.project_id AND a.user_id={actor}) ORDER BY u.name").select_as().await?;
    let bindings=db::query!("SELECT b.id::text AS id,b.workspace_id::text AS workspace_id,d.display_name AS device_name,b.requested_root,CASE WHEN d.revoked_at IS NOT NULL THEN 'revoked' ELSE b.state END AS state FROM workspace_device_bindings b JOIN devices d ON d.id=b.device_id AND d.organization_id=b.organization_id WHERE b.organization_id=CAST({org} AS uuid) AND b.project_id=CAST({id} AS uuid) AND EXISTS(SELECT 1 FROM project_memberships m WHERE m.project_id=b.project_id AND m.user_id={actor} AND (m.role='owner' OR EXISTS(SELECT 1 FROM workspace_grants g WHERE g.binding_id=b.id AND g.user_id={actor}))) ORDER BY b.created_at").select_as().await?;
    let grants=db::query!("SELECT g.binding_id::text AS binding_id,g.user_id::text AS user_id,g.capability,g.capabilities FROM workspace_grants g WHERE g.organization_id=CAST({org} AS uuid) AND g.project_id=CAST({id} AS uuid) AND EXISTS(SELECT 1 FROM project_memberships m WHERE m.project_id=g.project_id AND m.user_id={actor} AND (m.role='owner' OR g.user_id={actor})) ORDER BY g.binding_id,g.user_id").select_as().await?;
    Ok(ProjectDetail {
        project,
        workspaces,
        members,
        bindings,
        grants,
    })
}
