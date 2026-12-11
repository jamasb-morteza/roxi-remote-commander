use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    // The local OAuth schema is optional. Retain the origin IDs even after
    // grant deletion, rather than coupling core migrations to that schema.
    // Absence of either ID is never sufficient for future managed execution.
    db::query!(tx, "ALTER TABLE remote_job_intents
        ADD COLUMN process_oauth_binding_id uuid,
        ADD COLUMN process_oauth_grant_id bigint,
        ADD CONSTRAINT process_oauth_origin CHECK (
          (process_oauth_binding_id IS NULL AND process_oauth_grant_id IS NULL)
          OR (operation->>'kind' IS NOT DISTINCT FROM 'start_process' AND process_oauth_binding_id IS NOT NULL
              AND process_oauth_grant_id IS NOT NULL AND process_oauth_grant_id>0));
        CREATE FUNCTION roxi_preserve_process_oauth_origin() RETURNS trigger LANGUAGE plpgsql
        SET search_path = pg_catalog, public AS $$ BEGIN
            IF NEW.process_oauth_binding_id IS DISTINCT FROM OLD.process_oauth_binding_id
                OR NEW.process_oauth_grant_id IS DISTINCT FROM OLD.process_oauth_grant_id
            THEN RAISE EXCEPTION 'Process OAuth origin is immutable'; END IF;
            RETURN NEW;
        END; $$;
        CREATE TRIGGER preserve_process_oauth_origin BEFORE UPDATE ON remote_job_intents
            FOR EACH ROW EXECUTE FUNCTION roxi_preserve_process_oauth_origin();").unprepared().await?;
    Ok(())
}
