use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    // The existing pending-only fence is replaced by a lane-specific fence.
    // Ordinary read claim SQL cannot satisfy this constraint.
    db::query!(tx, "ALTER TABLE remote_job_intents
        ADD COLUMN mutation_managed boolean NOT NULL DEFAULT false,
        ADD COLUMN mutation_commit_at timestamptz,
        DROP CONSTRAINT pending_filesystem_mutation_only,
        ADD CONSTRAINT mutation_lane_only CHECK (
            CASE WHEN operation->>'kind' IN ('write_file','edit_file')
            THEN (CASE WHEN dispatch_id IS NULL THEN NOT mutation_managed AND state IN ('pending_approval','cancelled')
                  ELSE mutation_managed AND managed_session_id IS NOT NULL END)
            ELSE NOT mutation_managed END),
        ADD CONSTRAINT mutation_commit_boundary CHECK (
            (mutation_commit_at IS NULL OR (mutation_managed AND state IN ('claimed','succeeded','failed','unknown')
              AND cancel_requested_at IS NULL AND mutation_commit_at>=claimed_at AND mutation_commit_at<=lease_expires_at))
            AND (NOT mutation_managed OR state<>'succeeded' OR mutation_commit_at IS NOT NULL));
        CREATE FUNCTION roxi_preserve_mutation_boundary() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN
            IF OLD.mutation_managed AND (NOT NEW.mutation_managed OR NEW.dispatch_id IS DISTINCT FROM OLD.dispatch_id
              OR NEW.managed_session_id IS DISTINCT FROM OLD.managed_session_id) THEN
                RAISE EXCEPTION 'mutation lane identity is immutable';
            END IF;
            IF OLD.mutation_commit_at IS NOT NULL AND NEW.mutation_commit_at IS DISTINCT FROM OLD.mutation_commit_at THEN
                RAISE EXCEPTION 'mutation commit authorization is immutable';
            END IF;
            RETURN NEW;
        END; $$;
        CREATE TRIGGER preserve_mutation_boundary BEFORE UPDATE ON remote_job_intents
            FOR EACH ROW EXECUTE FUNCTION roxi_preserve_mutation_boundary();
        ALTER TABLE remote_job_intent_events DROP CONSTRAINT remote_job_intent_events_event_check,
            ADD CONSTRAINT remote_job_intent_events_event_check CHECK(event IN
            ('created','cancelled','claimed','succeeded','failed','unknown','cancel_requested','mutation_commit_authorized'));").unprepared().await?;
    Ok(())
}
