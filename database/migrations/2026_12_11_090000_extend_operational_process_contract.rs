use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    db::query!(tx, "CREATE FUNCTION roxi_manifest_report_prefix(value text) RETURNS boolean
      LANGUAGE plpgsql IMMUTABLE STRICT SET search_path=pg_catalog AS $$
      DECLARE names text[]:=ARRAY['composer.json','composer.lock','package.json','package-lock.json'];
      i integer; record text;
      BEGIN
        IF octet_length(value)>128 OR octet_length(value)%32<>0 OR octet_length(value)<>length(value) THEN RETURN false; END IF;
        FOR i IN 1..(length(value)/32) LOOP
          record:=substring(value FROM (i-1)*32+1 FOR 32);
          IF NOT EXISTS(SELECT 1 FROM unnest(ARRAY['valid','missing','invalid','refused']) s
            WHERE record=rpad(names[i],23,' ')||' '||lpad(s,7,' ')||E'\\n') THEN RETURN false; END IF;
        END LOOP;
        RETURN true;
      END; $$;
      ALTER TABLE remote_job_intents DROP CONSTRAINT process_observed_stdout_prefix,
        ADD CONSTRAINT process_observed_stdout_prefix CHECK (
          process_observed_stdout='' OR
          (process_managed AND process_authorized_at IS NOT NULL AND operation->>'kind'='start_process'
            AND ((operation->>'recipe' IN ('workspace_probe_v1','workspace_probe_hold_v1','workspace_probe_dual_v1')
              AND starts_with(E'workspace_probe_v1: ready\\n',process_observed_stdout))
              OR (operation->>'recipe'='workspace_manifest_check_v1' AND roxi_manifest_report_prefix(process_observed_stdout)))
            AND octet_length(process_observed_stdout)<=CAST(operation->>'output_limit_bytes' AS integer)
            AND (state<>'succeeded' OR starts_with(receipt->>'stdout',process_observed_stdout))) IS TRUE),
        ADD CONSTRAINT manifest_process_receipt CHECK (
          operation->>'recipe' IS DISTINCT FROM 'workspace_manifest_check_v1' OR
          (CAST(operation->>'output_limit_bytes' AS integer)>=128 AND
            (state<>'succeeded' OR (octet_length(receipt->>'stdout')=128 AND roxi_manifest_report_prefix(receipt->>'stdout')
             AND receipt->>'stderr'='' AND receipt->>'exit_code'='0' AND receipt->>'truncated'='false'))) IS TRUE),
        DROP CONSTRAINT process_control_scope,
        ADD CONSTRAINT process_control_scope CHECK (
          process_control_request IS NULL OR (process_managed AND process_authorized_at IS NOT NULL
            AND operation->>'kind'='start_process'
            AND ((operation->>'recipe'='workspace_probe_hold_v1' AND process_control_request IN ('continue','stop'))
              OR (operation->>'recipe'='workspace_manifest_check_v1' AND process_control_request='stop'))
            AND state IN ('claimed','succeeded','failed','cancelled','unknown')) IS TRUE);
      CREATE OR REPLACE FUNCTION roxi_preserve_process_output() RETURNS trigger LANGUAGE plpgsql
      SET search_path=pg_catalog,public AS $$ BEGIN
        IF (NEW.process_observed_stdout IS DISTINCT FROM OLD.process_observed_stdout OR NEW.process_observed_stderr IS DISTINCT FROM OLD.process_observed_stderr)
          AND (OLD.state<>'claimed' OR NEW.state<>'claimed' OR OLD.process_authorized_at IS NULL
            OR OLD.lease_expires_at<=clock_timestamp()
            OR NOT starts_with(NEW.process_observed_stdout,OLD.process_observed_stdout)
            OR NOT starts_with(NEW.process_observed_stderr,OLD.process_observed_stderr)
            OR octet_length(NEW.process_observed_stdout)-octet_length(OLD.process_observed_stdout)
              +octet_length(NEW.process_observed_stderr)-octet_length(OLD.process_observed_stderr)>
              CASE WHEN OLD.operation->>'recipe'='workspace_manifest_check_v1' THEN 32 ELSE 16 END)
        THEN RAISE EXCEPTION 'Process observed output append rejected'; END IF;
        RETURN NEW;
      END; $$;").unprepared().await?;
    Ok(())
}
