use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    // All filesystem mutations, including directory operations, remain
    // impossible to claim through the ordinary read lane.
    db::query!(tx, "ALTER TABLE remote_job_intents DROP CONSTRAINT mutation_lane_only,
        ADD CONSTRAINT mutation_lane_only CHECK (
            CASE WHEN operation->>'kind' IN ('write_file','edit_file','create_directory','move')
            THEN (CASE WHEN dispatch_id IS NULL THEN NOT mutation_managed AND state IN ('pending_approval','cancelled')
                  ELSE mutation_managed AND managed_session_id IS NOT NULL END)
            ELSE NOT mutation_managed END);").unprepared().await?;
    Ok(())
}
