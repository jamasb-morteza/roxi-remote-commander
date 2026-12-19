use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    db::query!(
        tx,
        "ALTER TABLE remote_job_intents
        DROP CONSTRAINT owner_shell_process_receipt,
        ADD CONSTRAINT owner_shell_process_receipt CHECK (
          operation->>'recipe' IS DISTINCT FROM 'owner_shell_v1' OR
          (operation->>'kind'='start_process' AND process_oauth_binding_id IS NOT NULL AND process_oauth_grant_id IS NOT NULL
           AND CAST(operation->>'runtime_ms' AS integer) BETWEEN 100 AND 600000
           AND CAST(operation->>'output_limit_bytes' AS integer) BETWEEN 1 AND 1048576
           AND jsonb_typeof(operation->'shell_command')='string'
           AND octet_length(operation->>'shell_command') BETWEEN 1 AND 16384
           AND operation->'executable' IS NULL
           AND operation->'verify' IS NULL
           AND operation->'git_ops' IS NULL
           AND operation->'patch_verify' IS NULL
           AND operation->'service_inspect' IS NULL
           AND octet_length(process_observed_stdout)+octet_length(process_observed_stderr)<=CAST(operation->>'output_limit_bytes' AS integer)
           AND (state NOT IN ('succeeded','failed') OR
             (process_authorized_at IS NOT NULL AND receipt->>'state'=state
              AND jsonb_typeof(receipt->'stdout')='string' AND jsonb_typeof(receipt->'stderr')='string'
              AND jsonb_typeof(receipt->'truncated')='boolean' AND jsonb_typeof(receipt->'exit_code')='number'
              AND receipt->>'stdout'=process_observed_stdout AND receipt->>'stderr'=process_observed_stderr
              AND ((state='succeeded' AND receipt->>'exit_code'='0') OR
                (state='failed' AND (receipt->>'exit_code'='-1' OR CAST(receipt->>'exit_code' AS integer) BETWEEN 1 AND 255)))))) IS TRUE);
      CREATE OR REPLACE FUNCTION roxi_preserve_process_output() RETURNS trigger LANGUAGE plpgsql
      SET search_path=pg_catalog,public AS $$ BEGIN
        IF (NEW.process_observed_stdout IS DISTINCT FROM OLD.process_observed_stdout OR NEW.process_observed_stderr IS DISTINCT FROM OLD.process_observed_stderr)
          AND (OLD.state<>'claimed' OR NEW.state<>'claimed' OR OLD.process_authorized_at IS NULL
            OR OLD.lease_expires_at<=clock_timestamp()
            OR NOT starts_with(NEW.process_observed_stdout,OLD.process_observed_stdout)
            OR NOT starts_with(NEW.process_observed_stderr,OLD.process_observed_stderr)
            OR octet_length(NEW.process_observed_stdout)-octet_length(OLD.process_observed_stdout)
              +octet_length(NEW.process_observed_stderr)-octet_length(OLD.process_observed_stderr)>
              CASE WHEN OLD.operation->>'recipe'='owner_shell_v1' THEN 32768
                   WHEN OLD.operation->>'recipe' IN ('workspace_executable_v1','verify_v1','git_ops_v1','patch_verify_v1','service_inspect_v1') THEN 4096
                   WHEN OLD.operation->>'recipe'='workspace_manifest_check_v1' THEN 32 ELSE 16 END)
        THEN RAISE EXCEPTION 'Process observed output append rejected'; END IF;
        RETURN NEW;
      END; $$;"
    )
    .unprepared()
    .await?;
    Ok(())
}
