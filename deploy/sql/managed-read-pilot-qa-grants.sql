-- QA only: this script is not part of the production transport role installer.
\set ON_ERROR_STOP on
SELECT current_database()='roxi_remote_commander_read_pilot_qa' AS correct_db \gset
\if :correct_db
\else
\echo 'Wrong database; managed read pilot grants refused.'
\quit 2
\endif
BEGIN;
SET LOCAL lock_timeout='3s';
SET LOCAL statement_timeout='20s';
DO $guard$
DECLARE t text; rel regclass;
BEGIN
    IF current_setting('server_version_num')::integer<180000 OR NOT EXISTS(
        SELECT 1 FROM pg_roles WHERE rolname='roxi_transport' AND NOT rolsuper
          AND NOT rolcreaterole AND NOT rolcreatedb AND NOT rolbypassrls AND NOT rolinherit
    ) THEN RAISE EXCEPTION 'Expected isolated PostgreSQL 18 restricted role'; END IF;
    FOREACH t IN ARRAY ARRAY['workspace_device_bindings','workspace_grants','project_memberships'] LOOP
        rel:=to_regclass(format('public.%I',t));
        IF rel IS NULL OR EXISTS(
            SELECT 1 FROM pg_attribute a WHERE a.attrelid=rel AND a.attnum>0 AND NOT a.attisdropped
            AND a.attname<>'roxi_transport_lock_guard'
            AND has_column_privilege('roxi_transport',rel,a.attnum,'UPDATE')
        ) THEN RAISE EXCEPTION 'Unsafe authority privileges on %',t; END IF;
        IF NOT EXISTS(SELECT 1 FROM pg_attribute WHERE attrelid=rel AND attname='roxi_transport_lock_guard' AND NOT attisdropped) THEN
            EXECUTE format('ALTER TABLE public.%I ADD COLUMN roxi_transport_lock_guard boolean GENERATED ALWAYS AS (true) VIRTUAL',t);
        END IF;
        IF NOT EXISTS(
            SELECT 1 FROM pg_attribute a JOIN pg_attrdef d ON d.adrelid=a.attrelid AND d.adnum=a.attnum
            WHERE a.attrelid=rel AND a.attname='roxi_transport_lock_guard' AND a.attgenerated='v'
                AND a.atttypid='boolean'::regtype AND pg_get_expr(d.adbin,d.adrelid)='true'
        ) THEN RAISE EXCEPTION 'Unsafe row-lock guard on %',t; END IF;
        EXECUTE format('GRANT SELECT,UPDATE (roxi_transport_lock_guard) ON TABLE public.%I TO roxi_transport',t);
    END LOOP;
END
$guard$;
GRANT SELECT ON TABLE public.remote_job_intents TO roxi_transport;
GRANT UPDATE (state,dispatch_id,claimed_at,lease_expires_at,receipt,receipt_digest,finished_at,managed_session_id)
    ON TABLE public.remote_job_intents TO roxi_transport;
GRANT INSERT (intent_id,event) ON TABLE public.remote_job_intent_events TO roxi_transport;
COMMIT;
