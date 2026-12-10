use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    // The upstream library counts grants before inserting them. Different
    // authorization codes have different locks, so the count alone can race.
    // The local binding is a durable per-account lock, held through COMMIT.
    db::query!(tx, "CREATE FUNCTION roxi_fence_local_mcp_grant() RETURNS trigger LANGUAGE plpgsql
    SET search_path = pg_catalog, public AS $$ BEGIN
        IF current_setting('transaction_isolation') <> 'read committed' THEN
            RAISE EXCEPTION 'Local MCP grant admission requires READ COMMITTED';
        END IF;
        IF NEW.holder_type <> 'user' THEN
            RAISE EXCEPTION 'Local MCP requires a user grant';
        END IF;
        PERFORM id FROM public.mcp_local_account_bindings
            WHERE actor_id=NEW.holder_id AND revoked_at IS NULL FOR UPDATE;
        IF NOT FOUND THEN
            RAISE EXCEPTION 'Local MCP account binding unavailable';
        END IF;
        IF (SELECT count(*) FROM public.oauth_grants
            WHERE holder_type='user' AND holder_id=NEW.holder_id
              AND expires_at>clock_timestamp()) >= 5 THEN
            RAISE EXCEPTION 'Local MCP concurrent grant limit reached' USING ERRCODE='23514';
        END IF;
        RETURN NEW;
    END; $$;
    CREATE TRIGGER roxi_fence_local_mcp_grant BEFORE INSERT ON oauth_grants
    FOR EACH ROW EXECUTE FUNCTION roxi_fence_local_mcp_grant();").unprepared().await?;
    Ok(())
}
