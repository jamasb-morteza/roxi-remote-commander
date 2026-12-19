//! Discover active workspace bindings assigned to the authenticated mTLS device session.
//! Used by `roxi allow` so owners can authorize folders interactively without copying UUIDs.
use crate::domains::{
    connections::dto::session::SessionIdentity,
    jobs::{actions::managed_read::lock_session, dto::managed_ops::DeviceBinding},
};
use laravel::db;

pub(crate) async fn execute(s: &SessionIdentity, peer: &str) -> laravel::Result<Vec<DeviceBinding>> {
    laravel::abort_unless(crate::config::alpha_web::operations_enabled(), 404)?;
    db::transaction(async |tx| {
        let p = lock_session(tx, s, peer).await?;
        let org = &p.organization_id;
        let device = &p.device_id;
        let rows: Vec<DeviceBinding> = db::query!(
            tx,
            "SELECT
                o.id::text AS organization_id,
                o.name AS organization_name,
                p.id::text AS project_id,
                p.name AS project_name,
                w.id::text AS workspace_id,
                w.name AS workspace_name,
                b.id::text AS binding_id,
                b.requested_root
            FROM workspace_device_bindings b
            JOIN organizations o ON o.id=b.organization_id
            JOIN workspaces w ON w.organization_id=b.organization_id AND w.project_id=b.project_id AND w.id=b.workspace_id
            JOIN projects p ON p.organization_id=b.organization_id AND p.id=b.project_id
            JOIN devices d ON d.organization_id=b.organization_id AND d.id=b.device_id
            WHERE b.organization_id=CAST({org} AS uuid)
              AND b.device_id=CAST({device} AS uuid)
              AND b.state='pending'
              AND d.revoked_at IS NULL
            ORDER BY o.name ASC, p.name ASC, w.name ASC, b.created_at ASC
            LIMIT 64"
        )
        .select_as()
        .await?;
        Ok(rows)
    })
    .await
}
