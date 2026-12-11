use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    db::query!(tx, "ALTER TABLE remote_job_intents
        ADD COLUMN process_control_request text,
        ADD COLUMN process_continue_requested boolean NOT NULL DEFAULT false,
        ADD CONSTRAINT process_control_scope CHECK (
            process_control_request IS NULL OR
            (process_managed AND process_authorized_at IS NOT NULL
              AND operation->>'kind'='start_process' AND operation->>'recipe'='workspace_probe_hold_v1'
              AND process_control_request IN ('continue','stop')
              AND state IN ('claimed','succeeded','failed','cancelled','unknown')) IS TRUE),
        ADD CONSTRAINT process_continue_boundary CHECK (
            (NOT process_continue_requested OR process_control_request IN ('continue','stop')) IS TRUE
            AND (process_control_request IS DISTINCT FROM 'continue' OR process_continue_requested)
            AND (operation->>'recipe' IS DISTINCT FROM 'workspace_probe_hold_v1' OR state<>'succeeded' OR process_continue_requested)),
        DROP CONSTRAINT process_observed_stdout_prefix,
        ADD CONSTRAINT process_observed_stdout_prefix CHECK (
            process_observed_stdout='' OR
            (process_managed AND process_authorized_at IS NOT NULL
              AND operation->>'kind'='start_process'
              AND operation->>'recipe' IN ('workspace_probe_v1','workspace_probe_hold_v1')
              AND octet_length(process_observed_stdout)<=26
              AND octet_length(process_observed_stdout)<=CAST(operation->>'output_limit_bytes' AS integer)
              AND starts_with(E'workspace_probe_v1: ready\\n',process_observed_stdout)
              AND (state<>'succeeded' OR starts_with(receipt->>'stdout',process_observed_stdout))) IS TRUE);
        CREATE FUNCTION roxi_preserve_process_control() RETURNS trigger LANGUAGE plpgsql
        SET search_path = pg_catalog, public AS $$ BEGIN
            IF NEW.process_continue_requested IS DISTINCT FROM OLD.process_continue_requested AND
                (OLD.process_continue_requested OR NEW.process_control_request IS DISTINCT FROM 'continue'
                 OR OLD.state<>'claimed' OR NEW.state<>'claimed' OR OLD.process_authorized_at IS NULL
                 OR OLD.lease_expires_at<=clock_timestamp() OR OLD.process_observed_stdout='')
            THEN RAISE EXCEPTION 'Process continue provenance is immutable'; END IF;
            IF NEW.process_control_request IS DISTINCT FROM OLD.process_control_request AND
                (OLD.state<>'claimed' OR NEW.state<>'claimed'
                 OR OLD.process_authorized_at IS NULL
                 OR OLD.lease_expires_at<=clock_timestamp()
                 OR OLD.process_control_request='stop'
                 OR NEW.process_control_request IS NULL
                 OR (NEW.process_control_request='continue' AND OLD.process_observed_stdout=''))
            THEN RAISE EXCEPTION 'Process control transition rejected'; END IF;
            RETURN NEW;
        END; $$;
        CREATE TRIGGER preserve_process_control BEFORE UPDATE ON remote_job_intents
            FOR EACH ROW EXECUTE FUNCTION roxi_preserve_process_control();
        ALTER TABLE remote_job_intent_events DROP CONSTRAINT remote_job_intent_events_event_check,
          ADD CONSTRAINT remote_job_intent_events_event_check CHECK(event IN
          ('created','cancelled','claimed','succeeded','failed','unknown','cancel_requested','mutation_commit_authorized','process_authorized','process_continue_requested','process_stop_requested'));").unprepared().await?;
    Ok(())
}
