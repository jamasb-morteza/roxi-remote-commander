use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    db::query!(tx, "ALTER TABLE remote_job_intents
        ADD COLUMN process_observed_stdout text NOT NULL DEFAULT '',
        ADD CONSTRAINT process_observed_stdout_prefix CHECK (
            process_observed_stdout='' OR
            (process_managed AND process_authorized_at IS NOT NULL
              AND operation->>'kind'='start_process'
              AND operation->>'recipe'='workspace_probe_v1'
              AND octet_length(process_observed_stdout)<=26
              AND octet_length(process_observed_stdout)<=CAST(operation->>'output_limit_bytes' AS integer)
              AND starts_with(E'workspace_probe_v1: ready\\n',process_observed_stdout)
              AND (state<>'succeeded' OR starts_with(receipt->>'stdout',process_observed_stdout))) IS TRUE);
        CREATE FUNCTION roxi_preserve_process_output() RETURNS trigger LANGUAGE plpgsql
        SET search_path = pg_catalog, public AS $$ BEGIN
            IF NEW.process_observed_stdout IS DISTINCT FROM OLD.process_observed_stdout AND
                (OLD.state<>'claimed' OR NEW.state<>'claimed'
                 OR OLD.process_authorized_at IS NULL
                 OR OLD.lease_expires_at<=clock_timestamp()
                 OR NOT starts_with(NEW.process_observed_stdout,OLD.process_observed_stdout)
                 OR octet_length(NEW.process_observed_stdout)-octet_length(OLD.process_observed_stdout)>16)
            THEN RAISE EXCEPTION 'Process observed output append rejected'; END IF;
            RETURN NEW;
        END; $$;
        CREATE TRIGGER preserve_process_output BEFORE UPDATE ON remote_job_intents
            FOR EACH ROW EXECUTE FUNCTION roxi_preserve_process_output();").unprepared().await?;
    Ok(())
}
