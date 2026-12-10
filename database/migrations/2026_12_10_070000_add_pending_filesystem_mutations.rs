use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    // A write grant never implies arbitrary terminal execution. Until a
    // mutation-specific transport is accepted, even an older Hub cannot
    // transition one of these intents to a claimed or completed job.
    db::query!(tx, "ALTER TABLE workspace_grants DROP CONSTRAINT workspace_grants_capability_check;
        ALTER TABLE workspace_grants ADD CONSTRAINT workspace_grants_capability_check
            CHECK(capability IN ('read','write','execute'));
        ALTER TABLE mcp_pilot_credentials ADD COLUMN can_mutate boolean NOT NULL DEFAULT false,
            ADD CONSTRAINT mcp_pilot_mutation_requires_submit CHECK(NOT can_mutate OR can_submit);
        ALTER TABLE remote_job_intents ADD CONSTRAINT pending_filesystem_mutation_only
            CHECK (operation->>'kind' NOT IN ('write_file','edit_file') OR state IN ('pending_approval','cancelled'));").unprepared().await?;
    Ok(())
}
