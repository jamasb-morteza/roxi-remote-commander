use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    // A future process transport must deliberately replace this fence after
    // operation-specific execution acceptance. Existing lanes cannot claim it.
    db::query!(tx, "ALTER TABLE mcp_pilot_credentials ADD COLUMN can_request_process boolean NOT NULL DEFAULT false,
        ADD CONSTRAINT process_pilot_scope CHECK(NOT can_request_process OR (can_submit AND NOT can_mutate));
        ALTER TABLE remote_job_intents ADD CONSTRAINT process_pending_only CHECK (
            operation->>'kind' IS DISTINCT FROM 'start_process' OR (
                project_target IS NOT NULL AND state IN ('pending_approval','cancelled')
                AND dispatch_id IS NULL AND claimed_at IS NULL AND lease_expires_at IS NULL
                AND managed_session_id IS NULL AND cancel_requested_at IS NULL
                AND receipt IS NULL AND receipt_digest IS NULL AND NOT mutation_managed
                AND mutation_commit_at IS NULL AND mutation_cancelled_failure_digest IS NULL
            ));
        CREATE FUNCTION roxi_preserve_pending_process() RETURNS trigger LANGUAGE plpgsql
        SET search_path = pg_catalog, public AS $$ BEGIN
            IF OLD.operation->>'kind'='start_process' OR NEW.operation->>'kind'='start_process' THEN
                IF NEW.operation IS DISTINCT FROM OLD.operation
                    OR NEW.operation_digest IS DISTINCT FROM OLD.operation_digest
                    OR NEW.id IS DISTINCT FROM OLD.id
                    OR NEW.organization_id IS DISTINCT FROM OLD.organization_id
                    OR NEW.project_id IS DISTINCT FROM OLD.project_id
                    OR NEW.binding_id IS DISTINCT FROM OLD.binding_id
                    OR NEW.device_id IS DISTINCT FROM OLD.device_id
                    OR NEW.actor_id IS DISTINCT FROM OLD.actor_id
                    OR NEW.request_id IS DISTINCT FROM OLD.request_id
                    OR NEW.created_at IS DISTINCT FROM OLD.created_at
                    OR (OLD.state='cancelled' AND (NEW.state IS DISTINCT FROM OLD.state
                        OR NEW.finished_at IS DISTINCT FROM OLD.finished_at))
                THEN RAISE EXCEPTION 'Pending process identity is immutable'; END IF;
            END IF;
            RETURN NEW;
        END; $$;
        CREATE TRIGGER preserve_pending_process BEFORE UPDATE ON remote_job_intents
            FOR EACH ROW EXECUTE FUNCTION roxi_preserve_pending_process();").unprepared().await?;
    Ok(())
}
