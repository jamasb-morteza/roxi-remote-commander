use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "ALTER TABLE workspace_grants
            ADD COLUMN IF NOT EXISTS capabilities jsonb NOT NULL DEFAULT '[\"read\"]'::jsonb,
            DROP CONSTRAINT IF EXISTS workspace_grants_capabilities_check,
            ADD CONSTRAINT workspace_grants_capabilities_check CHECK (
                jsonb_typeof(capabilities) = 'array'
                AND jsonb_array_length(capabilities) BETWEEN 1 AND 3
                AND capabilities <@ '[\"read\",\"write\",\"execute\"]'::jsonb
            )"
    )
    .unprepared()
    .await?;

    db::query!(
        tx,
        "UPDATE workspace_grants
            SET capabilities = CASE
                WHEN capability = 'read' THEN '[\"read\"]'::jsonb
                WHEN capability = 'write' THEN '[\"read\",\"write\"]'::jsonb
                WHEN capability = 'execute' THEN '[\"read\",\"execute\"]'::jsonb
                ELSE '[\"read\"]'::jsonb
            END
            WHERE capabilities = '[\"read\"]'::jsonb AND capability <> 'read'"
    )
    .unprepared()
    .await?;

    Ok(())
}
