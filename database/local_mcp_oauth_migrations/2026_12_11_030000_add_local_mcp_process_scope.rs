use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    db::query!(tx, "ALTER TABLE mcp_local_account_bindings
        ADD COLUMN can_request_process boolean NOT NULL DEFAULT false,
        ADD CONSTRAINT local_mcp_process_requires_submit CHECK(NOT can_request_process OR can_submit);
        CREATE OR REPLACE FUNCTION roxi_preserve_local_mcp_binding() RETURNS trigger LANGUAGE plpgsql
        SET search_path = pg_catalog, public AS $$ BEGIN
            IF NEW.id<>OLD.id OR NEW.actor_id<>OLD.actor_id OR NEW.organization_id<>OLD.organization_id
                OR NEW.can_submit<>OLD.can_submit OR NEW.can_mutate<>OLD.can_mutate
                OR NEW.can_request_process<>OLD.can_request_process
                OR (OLD.revoked_at IS NOT NULL AND NEW.revoked_at IS DISTINCT FROM OLD.revoked_at)
            THEN RAISE EXCEPTION 'Local MCP binding cannot transfer or reactivate'; END IF;
            RETURN NEW;
        END; $$;").unprepared().await?;
    Ok(())
}
