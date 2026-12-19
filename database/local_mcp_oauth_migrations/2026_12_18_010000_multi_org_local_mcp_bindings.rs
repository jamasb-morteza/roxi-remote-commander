use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    // Allow a verified user to enable local MCP access across multiple
    // organizations independently, while preserving immutable historical
    // bindings (revoked rows stay immutable and keep FK integrity for jobs).
    db::query!(
        tx,
        "ALTER TABLE mcp_local_account_bindings
            DROP CONSTRAINT IF EXISTS mcp_local_account_bindings_actor_id_key;
        CREATE UNIQUE INDEX IF NOT EXISTS mcp_local_account_bindings_active_actor_org_idx
            ON mcp_local_account_bindings (actor_id, organization_id)
            WHERE revoked_at IS NULL;
        CREATE OR REPLACE FUNCTION roxi_fence_local_mcp_grant() RETURNS trigger LANGUAGE plpgsql
        SET search_path = pg_catalog, public AS $$ BEGIN
            IF current_setting('transaction_isolation') <> 'read committed' THEN
                RAISE EXCEPTION 'Local MCP grant admission requires READ COMMITTED';
            END IF;
            IF NEW.holder_type <> 'user' THEN
                RAISE EXCEPTION 'Local MCP requires a user grant';
            END IF;
            PERFORM id FROM public.mcp_local_account_bindings
                WHERE actor_id=NEW.holder_id AND revoked_at IS NULL ORDER BY id FOR UPDATE;
            IF NOT FOUND THEN
                RAISE EXCEPTION 'Local MCP account binding unavailable';
            END IF;
            IF (SELECT count(*) FROM public.oauth_grants
                WHERE holder_type='user' AND holder_id=NEW.holder_id
                  AND expires_at>clock_timestamp()) >= 5 THEN
                RAISE EXCEPTION 'Local MCP concurrent grant limit reached' USING ERRCODE='23514';
            END IF;
            RETURN NEW;
        END; $$;"
    )
    .unprepared()
    .await?;
    Ok(())
}
