use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    db::query!(tx, "ALTER TABLE remote_job_intents
        ADD COLUMN process_managed boolean NOT NULL DEFAULT false,
        ADD COLUMN process_authorized_at timestamptz,
        ADD COLUMN process_cancelled_failure_digest char(64),
        DROP CONSTRAINT process_pending_only,
        ADD CONSTRAINT process_lane_only CHECK (
          CASE WHEN operation->>'kind'='start_process' THEN
            project_target IS NOT NULL AND NOT mutation_managed AND mutation_commit_at IS NULL
            AND mutation_cancelled_failure_digest IS NULL AND
            (CASE WHEN dispatch_id IS NULL THEN NOT process_managed
                AND state IN ('pending_approval','cancelled') AND managed_session_id IS NULL
                AND claimed_at IS NULL AND lease_expires_at IS NULL AND cancel_requested_at IS NULL
              ELSE process_managed AND managed_session_id IS NOT NULL
                AND state IN ('claimed','succeeded','failed','unknown','cancelled')
                AND claimed_at IS NOT NULL AND lease_expires_at IS NOT NULL
                AND process_oauth_binding_id IS NOT NULL AND process_oauth_grant_id IS NOT NULL END)
          ELSE NOT process_managed END),
        ADD CONSTRAINT process_go_boundary CHECK (
            (process_authorized_at IS NULL OR (process_managed AND state IN ('claimed','succeeded','failed','cancelled','unknown')
              AND cancel_requested_at IS NULL AND process_authorized_at>=claimed_at AND process_authorized_at<=lease_expires_at))
            AND (NOT process_managed OR state<>'succeeded' OR process_authorized_at IS NOT NULL)),
        ADD CONSTRAINT process_cancelled_failure CHECK (
          process_cancelled_failure_digest IS NULL OR (process_managed AND state='cancelled'
            AND cancel_requested_at IS NOT NULL AND process_authorized_at IS NULL));
        CREATE FUNCTION roxi_preserve_process_lane() RETURNS trigger LANGUAGE plpgsql
        SET search_path = pg_catalog, public AS $$ BEGIN
            IF OLD.process_managed AND (NOT NEW.process_managed
                OR NEW.dispatch_id IS DISTINCT FROM OLD.dispatch_id
                OR NEW.managed_session_id IS DISTINCT FROM OLD.managed_session_id
                OR NEW.claimed_at IS DISTINCT FROM OLD.claimed_at
                OR NEW.lease_expires_at IS DISTINCT FROM OLD.lease_expires_at)
            THEN RAISE EXCEPTION 'Process dispatch identity is immutable'; END IF;
            IF OLD.process_authorized_at IS NOT NULL AND NEW.process_authorized_at IS DISTINCT FROM OLD.process_authorized_at
            THEN RAISE EXCEPTION 'Process release authorization is immutable'; END IF;
            IF OLD.process_managed AND OLD.cancel_requested_at IS NOT NULL
                AND NEW.cancel_requested_at IS DISTINCT FROM OLD.cancel_requested_at
            THEN RAISE EXCEPTION 'Process cancellation is immutable'; END IF;
            IF OLD.process_managed AND OLD.state IN ('succeeded','failed','unknown','cancelled')
                AND (NEW.state IS DISTINCT FROM OLD.state OR NEW.receipt IS DISTINCT FROM OLD.receipt
                    OR NEW.receipt_digest IS DISTINCT FROM OLD.receipt_digest OR NEW.finished_at IS DISTINCT FROM OLD.finished_at
                    OR NEW.process_cancelled_failure_digest IS DISTINCT FROM OLD.process_cancelled_failure_digest
                    OR NEW.process_authorized_at IS DISTINCT FROM OLD.process_authorized_at
                    OR NEW.cancel_requested_at IS DISTINCT FROM OLD.cancel_requested_at)
            THEN RAISE EXCEPTION 'Terminal process outcome is immutable'; END IF;
            RETURN NEW;
        END; $$;
        CREATE TRIGGER preserve_process_lane BEFORE UPDATE ON remote_job_intents
            FOR EACH ROW EXECUTE FUNCTION roxi_preserve_process_lane();
        ALTER TABLE remote_job_intent_events DROP CONSTRAINT remote_job_intent_events_event_check,
          ADD CONSTRAINT remote_job_intent_events_event_check CHECK(event IN
          ('created','cancelled','claimed','succeeded','failed','unknown','cancel_requested','mutation_commit_authorized','process_authorized'));").unprepared().await?;
    Ok(())
}
