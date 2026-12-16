use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    db::query!(tx, "ALTER TABLE remote_job_intents
        DROP CONSTRAINT process_observed_stdout_prefix,
        ADD CONSTRAINT process_observed_stdout_prefix CHECK (
          process_observed_stdout='' OR
          (process_managed AND process_authorized_at IS NOT NULL AND operation->>'kind'='start_process'
            AND ((operation->>'recipe' IN ('workspace_probe_v1','workspace_probe_hold_v1','workspace_probe_dual_v1')
              AND starts_with(E'workspace_probe_v1: ready\\n',process_observed_stdout))
              OR (operation->>'recipe'='workspace_manifest_check_v1' AND roxi_manifest_report_prefix(process_observed_stdout))
              OR operation->>'recipe' IN ('workspace_executable_v1','owner_shell_v1','verify_v1','git_ops_v1','patch_verify_v1'))
            AND octet_length(process_observed_stdout)<=CAST(operation->>'output_limit_bytes' AS integer)
            AND (state<>'succeeded' OR starts_with(receipt->>'stdout',process_observed_stdout))) IS TRUE),
        DROP CONSTRAINT process_observed_stderr_prefix,
        ADD CONSTRAINT process_observed_stderr_prefix CHECK (
          process_observed_stderr='' OR
          (process_managed AND process_authorized_at IS NOT NULL AND operation->>'kind'='start_process'
            AND ((operation->>'recipe'='workspace_probe_dual_v1'
              AND process_observed_stdout=E'workspace_probe_v1: ready\\n'
              AND starts_with(E'workspace_probe_v1: diagnostic\\n',process_observed_stderr))
              OR operation->>'recipe' IN ('workspace_executable_v1','owner_shell_v1','verify_v1','git_ops_v1','patch_verify_v1'))
            AND octet_length(process_observed_stdout)+octet_length(process_observed_stderr)<=CAST(operation->>'output_limit_bytes' AS integer)
            AND (state<>'succeeded' OR starts_with(receipt->>'stderr',process_observed_stderr))) IS TRUE),
        ADD CONSTRAINT git_ops_process_receipt CHECK (
          operation->>'recipe' IS DISTINCT FROM 'git_ops_v1' OR
          (operation->>'kind'='start_process' AND process_oauth_binding_id IS NOT NULL AND process_oauth_grant_id IS NOT NULL
           AND CAST(operation->>'runtime_ms' AS integer) BETWEEN 100 AND 60000
           AND CAST(operation->>'output_limit_bytes' AS integer) BETWEEN 1 AND 32768
           AND jsonb_typeof(operation->'git_ops')='object'
           AND operation->'executable' IS NULL
           AND operation->'shell_command' IS NULL
           AND operation->'verify' IS NULL
           AND operation->'patch_verify' IS NULL
           AND octet_length(process_observed_stdout)+octet_length(process_observed_stderr)<=CAST(operation->>'output_limit_bytes' AS integer)
           AND (state NOT IN ('succeeded','failed') OR
             (process_authorized_at IS NOT NULL AND receipt->>'state'=state
              AND jsonb_typeof(receipt->'stdout')='string' AND jsonb_typeof(receipt->'stderr')='string'
              AND jsonb_typeof(receipt->'truncated')='boolean' AND jsonb_typeof(receipt->'exit_code')='number'
              AND receipt->>'stdout'=process_observed_stdout AND receipt->>'stderr'=process_observed_stderr
              AND ((state='succeeded' AND receipt->>'exit_code'='0') OR
                (state='failed' AND (receipt->>'exit_code'='-1' OR CAST(receipt->>'exit_code' AS integer) BETWEEN 1 AND 255)))))) IS TRUE),
        ADD CONSTRAINT patch_verify_process_receipt CHECK (
          operation->>'recipe' IS DISTINCT FROM 'patch_verify_v1' OR
          (operation->>'kind'='start_process' AND process_oauth_binding_id IS NOT NULL AND process_oauth_grant_id IS NOT NULL
           AND CAST(operation->>'runtime_ms' AS integer) BETWEEN 100 AND 60000
           AND CAST(operation->>'output_limit_bytes' AS integer) BETWEEN 1 AND 32768
           AND jsonb_typeof(operation->'patch_verify')='object'
           AND operation->'executable' IS NULL
           AND operation->'shell_command' IS NULL
           AND operation->'verify' IS NULL
           AND operation->'git_ops' IS NULL
           AND octet_length(process_observed_stdout)+octet_length(process_observed_stderr)<=CAST(operation->>'output_limit_bytes' AS integer)
           AND (state NOT IN ('succeeded','failed') OR
             (process_authorized_at IS NOT NULL AND receipt->>'state'=state
              AND jsonb_typeof(receipt->'stdout')='string' AND jsonb_typeof(receipt->'stderr')='string'
              AND jsonb_typeof(receipt->'truncated')='boolean' AND jsonb_typeof(receipt->'exit_code')='number'
              AND receipt->>'stdout'=process_observed_stdout AND receipt->>'stderr'=process_observed_stderr
              AND ((state='succeeded' AND receipt->>'exit_code'='0') OR
                (state='failed' AND (receipt->>'exit_code'='-1' OR CAST(receipt->>'exit_code' AS integer) BETWEEN 1 AND 255)))))) IS TRUE),
        DROP CONSTRAINT process_control_scope,
        ADD CONSTRAINT process_control_scope CHECK (
          process_control_request IS NULL OR (process_managed AND process_authorized_at IS NOT NULL
            AND operation->>'kind'='start_process'
            AND ((operation->>'recipe'='workspace_probe_hold_v1' AND process_control_request IN ('continue','stop'))
              OR (operation->>'recipe' IN ('workspace_manifest_check_v1','workspace_executable_v1','owner_shell_v1','verify_v1','git_ops_v1','patch_verify_v1') AND process_control_request='stop'))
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
              CASE WHEN OLD.operation->>'recipe' IN ('workspace_executable_v1','owner_shell_v1','verify_v1','git_ops_v1','patch_verify_v1') THEN 4096 WHEN OLD.operation->>'recipe'='workspace_manifest_check_v1' THEN 32 ELSE 16 END)
        THEN RAISE EXCEPTION 'Process observed output append rejected'; END IF;
        RETURN NEW;
      END; $$;").unprepared().await?;
    Ok(())
}
