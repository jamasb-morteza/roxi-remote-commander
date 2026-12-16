//! Discover bounded pending jobs for the authenticated mTLS device session.
use crate::domains::{
    connections::dto::session::SessionIdentity,
    jobs::{actions::managed_read::lock_session, dto::managed_ops::PendingJob},
};
use laravel::db;

pub(crate) async fn execute(s: &SessionIdentity, peer: &str) -> laravel::Result<Vec<PendingJob>> {
    laravel::abort_unless(crate::config::alpha_web::operations_enabled(), 404)?;
    db::transaction(async |tx| {
        let p = lock_session(tx, s, peer).await?;
        let org = &p.organization_id;
        let device = &p.device_id;
        let rows: Vec<PendingJob> = db::query!(
            tx,
            "SELECT j.id::text AS job_id,
                CASE
                    WHEN j.operation->>'kind' IN ('read_file','read_multiple_files','get_file_info','get_repo_brief','get_code_outline','read_symbol','search_files','list_directory') THEN 'read'
                    WHEN j.operation->>'kind' IN ('write_file','edit_file','apply_batch_edits','create_directory','move') THEN 'mutation'
                    ELSE 'process'
                END AS lane,
                j.project_id::text AS project_id,
                b.workspace_id::text AS workspace_id,
                j.binding_id::text AS binding_id
            FROM remote_job_intents j
            JOIN workspace_device_bindings b ON b.organization_id=j.organization_id AND b.project_id=j.project_id AND b.id=j.binding_id AND b.device_id=j.device_id
            JOIN workspace_grants g ON g.binding_id=b.id AND g.organization_id=b.organization_id AND g.project_id=b.project_id AND g.user_id=j.actor_id
            JOIN project_memberships m ON m.organization_id=j.organization_id AND m.project_id=j.project_id AND m.user_id=j.actor_id
            JOIN organization_memberships om ON om.organization_id=j.organization_id AND om.user_id=j.actor_id
            JOIN users u ON u.id=j.actor_id
            JOIN devices d ON d.id=j.device_id AND d.organization_id=j.organization_id
            LEFT JOIN project_machine_context mc ON mc.organization_id=j.organization_id AND mc.project_id=j.project_id AND mc.device_id=j.device_id
            WHERE j.organization_id=CAST({org} AS uuid)
              AND j.device_id=CAST({device} AS uuid)
              AND j.state='pending_approval'
              AND j.dispatch_id IS NULL
              AND j.created_at>clock_timestamp()-interval '24 hours'
              AND b.state='pending'
              AND u.email_verified_at IS NOT NULL
              AND d.revoked_at IS NULL
              AND (
                (j.operation->>'kind' IN ('read_file','read_multiple_files','get_file_info','get_repo_brief','get_code_outline','read_symbol','search_files','list_directory'))
                OR (j.operation->>'kind' IN ('write_file','edit_file','apply_batch_edits','create_directory','move')
                    AND (g.capabilities @> jsonb_build_array('write') OR g.capability='write') AND m.role IN ('owner','developer')
                    AND mc.environment IN ('development','testing')
                    AND j.project_target->>'environment' IN ('development','testing'))
                OR (j.operation->>'kind'='start_process'
                    AND (g.capabilities @> jsonb_build_array('execute') OR g.capability='execute') AND m.role IN ('owner','developer')
                    AND mc.environment IN ('development','testing')
                    AND j.project_target->>'environment' IN ('development','testing')
                    AND j.process_oauth_binding_id IS NOT NULL
                    AND j.process_oauth_grant_id IS NOT NULL)
              )
            ORDER BY j.created_at ASC, j.id ASC
            LIMIT 8"
        )
        .select_as()
        .await?;
        Ok(rows)
    })
    .await
}
