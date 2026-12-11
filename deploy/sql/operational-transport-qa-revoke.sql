-- Rollback of the isolated job-lane privilege experiment, not schema downgrade.
\set ON_ERROR_STOP on
SELECT current_database()='roxi_remote_commander_operational_qa'
 AND inet_server_addr() IS NULL AND (
   (current_setting('listen_addresses')='' AND current_setting('port')='55439')
   OR (current_setting('listen_addresses')='127.0.0.1' AND current_setting('port')='55440')
 ) AS correct_db \gset
\if :correct_db
\else
\echo 'Wrong isolated operational QA database; no changes made.'
\quit 2
\endif
BEGIN;
SET LOCAL lock_timeout='3s';
SET LOCAL statement_timeout='20s';
DO $revoke$
DECLARE t text; col record;
    role_name constant text:='roxi_operational_transport';
BEGIN
    IF NOT EXISTS(SELECT 1 FROM pg_roles WHERE rolname=role_name AND NOT rolcanlogin
      AND NOT rolsuper AND NOT rolcreaterole AND NOT rolcreatedb AND NOT rolreplication AND NOT rolbypassrls AND NOT rolinherit)
      OR EXISTS(SELECT 1 FROM pg_auth_members WHERE member=role_name::regrole OR roleid=role_name::regrole)
    THEN RAISE EXCEPTION 'Unexpected operational role configuration'; END IF;
    FOREACH t IN ARRAY ARRAY['users','organization_memberships','agent_profiles','devices',
       'device_sessions','device_credentials','device_certificate_pins','workspace_device_bindings',
       'workspace_grants','project_memberships','project_machine_context','mcp_local_account_bindings',
       'oauth_grants','api_tokens','oauth_clients','remote_job_intents','remote_job_intent_events'] LOOP
        EXECUTE format('REVOKE ALL PRIVILEGES ON TABLE public.%I FROM roxi_operational_transport',t);
        FOR col IN SELECT attname FROM pg_attribute WHERE attrelid=to_regclass(format('public.%I',t))
            AND attnum>0 AND NOT attisdropped LOOP
            EXECUTE format('REVOKE ALL PRIVILEGES (%I) ON TABLE public.%I FROM roxi_operational_transport',col.attname,t);
        END LOOP;
        -- Keep additive guard columns in place; do not destroy history or
        -- require a destructive schema downgrade for credential rollback.
    END LOOP;
    IF EXISTS(SELECT 1 FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace
       WHERE n.nspname='public' AND c.relkind IN ('r','p','v','m','f') AND (
         has_any_column_privilege(role_name,c.oid,'SELECT,INSERT,UPDATE,REFERENCES')
         OR has_table_privilege(role_name,c.oid,'DELETE,TRUNCATE,TRIGGER,MAINTAIN')))
    THEN RAISE EXCEPTION 'Unexpected residual operational privileges; review explicitly'; END IF;
END
$revoke$;
REVOKE USAGE ON SCHEMA public FROM roxi_operational_transport;
COMMIT;
