use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    // One immutable organization per pilot user; removing membership permanently
    // disables the binding, so old grants/codes cannot migrate to a new tenant.
    db::query!(tx, "CREATE TABLE mcp_local_account_bindings (
        id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
        actor_id bigint NOT NULL UNIQUE REFERENCES users(id) ON DELETE CASCADE,
        organization_id uuid NOT NULL REFERENCES organizations(id) ON DELETE RESTRICT,
        can_submit boolean NOT NULL DEFAULT false,
        created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
        revoked_at timestamptz
    );
    CREATE FUNCTION roxi_disable_local_mcp_membership() RETURNS trigger LANGUAGE plpgsql
    SET search_path = pg_catalog, public AS $$ BEGIN
        UPDATE public.mcp_local_account_bindings SET revoked_at=clock_timestamp()
        WHERE organization_id=OLD.organization_id AND actor_id=OLD.user_id AND revoked_at IS NULL;
        RETURN OLD;
    END; $$;
    CREATE TRIGGER roxi_disable_local_mcp_membership BEFORE DELETE ON organization_memberships
    FOR EACH ROW EXECUTE FUNCTION roxi_disable_local_mcp_membership();
    CREATE FUNCTION roxi_preserve_local_mcp_binding() RETURNS trigger LANGUAGE plpgsql
    SET search_path = pg_catalog, public AS $$ BEGIN
        IF NEW.id<>OLD.id OR NEW.actor_id<>OLD.actor_id OR NEW.organization_id<>OLD.organization_id
            OR NEW.can_submit<>OLD.can_submit OR (OLD.revoked_at IS NOT NULL AND NEW.revoked_at IS DISTINCT FROM OLD.revoked_at)
        THEN RAISE EXCEPTION 'Local MCP binding cannot transfer or reactivate'; END IF;
        RETURN NEW;
    END; $$;
    CREATE TRIGGER roxi_preserve_local_mcp_binding BEFORE UPDATE ON mcp_local_account_bindings
    FOR EACH ROW EXECUTE FUNCTION roxi_preserve_local_mcp_binding();").unprepared().await?;
    Ok(())
}
