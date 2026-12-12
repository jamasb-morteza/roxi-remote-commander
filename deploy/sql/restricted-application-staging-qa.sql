-- Only disposable application-role QA. Not a production role installer.
\set ON_ERROR_STOP on
SELECT current_database()='roxi_remote_commander_operational_qa'
 AND current_setting('listen_addresses')='127.0.0.1'
 AND current_setting('port') IN ('55444','55440') AND inet_server_addr() IS NULL AS correct_db \gset
\if :correct_db
\else
\quit 2
\endif
BEGIN;
SET LOCAL lock_timeout='3s';
SET LOCAL statement_timeout='20s';
REVOKE CREATE ON SCHEMA public FROM PUBLIC;
DO $guard$
DECLARE r text;
BEGIN
    FOREACH r IN ARRAY ARRAY['roxi_qa_web','roxi_qa_mcp','roxi_qa_worker','roxi_qa_scheduler'] LOOP
        IF NOT EXISTS(SELECT 1 FROM pg_roles WHERE rolname=r AND rolcanlogin AND NOT rolsuper AND NOT rolcreaterole AND NOT rolcreatedb AND NOT rolbypassrls AND NOT rolinherit AND NOT rolreplication)
           OR EXISTS(SELECT 1 FROM pg_auth_members WHERE member=r::regrole OR roleid=r::regrole)
           OR has_schema_privilege(r,'public','CREATE')
        THEN RAISE EXCEPTION 'Unexpected application role: %',r; END IF;
        IF EXISTS(SELECT 1 FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname='public' AND (c.relowner=r::regrole OR (c.relkind IN ('r','p','v','m','f') AND (has_any_column_privilege(r,c.oid,'SELECT,INSERT,UPDATE,REFERENCES') OR has_table_privilege(r,c.oid,'DELETE,TRUNCATE,TRIGGER,MAINTAIN')))))
        THEN RAISE EXCEPTION 'Expected fresh role with no application ACL: %',r; END IF;
    END LOOP;
END
$guard$;
GRANT USAGE ON SCHEMA public TO roxi_qa_web,roxi_qa_mcp,roxi_qa_worker,roxi_qa_scheduler;
-- Web: authentication, browser sessions, OAuth consent/token lifecycle,
-- project administration and enrollment. Explicit table list; no schema/owner
-- access and no broad grant on future tables. Pilot admission remains operator-only.
GRANT SELECT,INSERT,UPDATE ON users TO roxi_qa_web;
GRANT SELECT,INSERT,UPDATE,DELETE ON sessions,cache,cache_locks TO roxi_qa_web;
GRANT SELECT,INSERT,UPDATE ON organizations,organization_memberships,organization_invitations,agent_installations,agent_profiles,devices,device_enrollments,projects,project_memberships,workspaces,workspace_device_bindings,workspace_grants,project_machine_context TO roxi_qa_web;
GRANT DELETE ON organization_memberships,organization_invitations,project_memberships,workspace_grants TO roxi_qa_web;
GRANT SELECT,INSERT,UPDATE,DELETE ON google_login_replays TO roxi_qa_web;
GRANT SELECT ON device_resource_samples,device_certificate_issuances TO roxi_qa_web;
GRANT SELECT,INSERT,UPDATE ON device_certificate_approvals TO roxi_qa_web;
GRANT SELECT,INSERT ON device_certificate_revocations TO roxi_qa_web;
-- Web may revoke/close authority through the reviewed management paths,
-- but never rewrite token digests, certificates, expiry or heartbeat data.
GRANT SELECT ON device_certificate_pins,device_credentials,device_auth_challenges,device_sessions TO roxi_qa_web;
GRANT UPDATE (revoked_at) ON device_certificate_pins,device_credentials TO roxi_qa_web;
GRANT UPDATE (consumed_at) ON device_auth_challenges TO roxi_qa_web;
GRANT UPDATE (closed_at,close_reason) ON device_sessions TO roxi_qa_web;
GRANT SELECT ON oauth_clients,mcp_local_account_bindings TO roxi_qa_web;
GRANT SELECT,INSERT,UPDATE,DELETE ON oauth_grants,oauth_authorization_codes,oauth_refresh_tokens,api_tokens TO roxi_qa_web;
-- Web must lock the admission binding, but cannot change it.
ALTER TABLE mcp_local_account_bindings ADD COLUMN IF NOT EXISTS roxi_application_lock_guard boolean GENERATED ALWAYS AS (true) VIRTUAL;
GRANT UPDATE (roxi_application_lock_guard) ON mcp_local_account_bindings TO roxi_qa_web,roxi_qa_mcp;
-- MCP resource server: read project context and token verifier only.
GRANT SELECT (id,email_verified_at) ON users TO roxi_qa_mcp;
GRANT SELECT ON organizations,organization_memberships,projects,project_memberships,workspaces,workspace_device_bindings,workspace_grants,project_machine_context TO roxi_qa_mcp;
GRANT SELECT (id,organization_id,user_id,revoked_at) ON agent_profiles TO roxi_qa_mcp;
GRANT SELECT (id,organization_id,profile_id,display_name,connection_generation,revoked_at) ON devices TO roxi_qa_mcp;
GRANT SELECT (id,organization_id,device_id,credential_id,generation,closed_at,last_seen_at,certificate_fingerprint) ON device_sessions TO roxi_qa_mcp;
GRANT SELECT (id,device_id,organization_id,expires_at,revoked_at) ON device_credentials TO roxi_qa_mcp;
GRANT SELECT (fingerprint,organization_id,device_id,revoked_at,not_after) ON device_certificate_pins TO roxi_qa_mcp;
GRANT SELECT ON api_tokens,oauth_grants,mcp_local_account_bindings TO roxi_qa_mcp;
GRANT SELECT (id,kind) ON oauth_clients TO roxi_qa_mcp;
-- Current authority queries take row locks, not mutable authority grants.
DO $locks$
DECLARE t text;
BEGIN
 FOREACH t IN ARRAY ARRAY['users','organization_memberships','project_memberships','workspace_device_bindings','workspace_grants','devices','agent_profiles','project_machine_context','api_tokens','oauth_grants','oauth_clients','request_quota_policies'] LOOP
   EXECUTE format('ALTER TABLE public.%I ADD COLUMN IF NOT EXISTS roxi_application_lock_guard boolean GENERATED ALWAYS AS (true) VIRTUAL',t);
   EXECUTE format('GRANT UPDATE (roxi_application_lock_guard) ON public.%I TO roxi_qa_mcp',t);
 END LOOP;
    -- Regrant is allowed only with the same immutable generated guards.
    FOREACH t IN ARRAY ARRAY['mcp_local_account_bindings','users','organization_memberships','project_memberships','workspace_device_bindings','workspace_grants','devices','agent_profiles','project_machine_context','api_tokens','oauth_grants','oauth_clients','request_quota_policies'] LOOP
        IF NOT EXISTS(SELECT 1 FROM pg_attribute a JOIN pg_attrdef d ON d.adrelid=a.attrelid AND d.adnum=a.attnum
          WHERE a.attrelid=to_regclass(format('public.%I',t)) AND a.attname='roxi_application_lock_guard'
          AND NOT a.attisdropped AND a.attgenerated='v' AND a.atttypid='boolean'::regtype
          AND pg_get_expr(d.adbin,d.adrelid)='true')
        THEN RAISE EXCEPTION 'Unsafe application lock guard: %',t; END IF;
    END LOOP;
END
$locks$;
-- Both requester roles can create intents and request cancellation/control,
-- not dispatch, GO, output, or receipt. Audit only append and read.
GRANT SELECT ON remote_job_intents,remote_job_intent_events,request_quota_policies TO roxi_qa_web,roxi_qa_mcp;
GRANT INSERT (organization_id,project_id,binding_id,device_id,actor_id,request_id,operation_digest,operation,created_at,project_target,process_oauth_binding_id,process_oauth_grant_id) ON remote_job_intents TO roxi_qa_web,roxi_qa_mcp;
GRANT UPDATE (state,finished_at,cancel_requested_at,process_control_request,process_continue_requested) ON remote_job_intents TO roxi_qa_web,roxi_qa_mcp;
GRANT INSERT (intent_id,event) ON remote_job_intent_events TO roxi_qa_web,roxi_qa_mcp;
GRANT INSERT (organization_id,actor_id),UPDATE (roxi_application_lock_guard) ON request_quota_policies TO roxi_qa_web,roxi_qa_mcp;
GRANT EXECUTE ON FUNCTION roxi_request_quota_lock(uuid,bigint),roxi_request_quota_snapshot(uuid,bigint,timestamptz) TO roxi_qa_web,roxi_qa_mcp;
GRANT SELECT,INSERT ON jobs TO roxi_qa_web;
-- Worker: queue management only. No project, user, OAuth or remote-job tables.
GRANT SELECT,UPDATE,DELETE ON jobs TO roxi_qa_worker;
GRANT SELECT,INSERT ON failed_jobs TO roxi_qa_worker;
-- Scheduler: existing retention and expiry commands only.
GRANT SELECT (closed_at,last_seen_at),UPDATE (closed_at,close_reason) ON device_sessions TO roxi_qa_scheduler;
GRANT SELECT (expires_at),DELETE ON device_auth_challenges TO roxi_qa_scheduler;
GRANT SELECT (expires_at,revoked_at),DELETE ON device_credentials TO roxi_qa_scheduler;
GRANT SELECT (approved_at,consumed_at,expires_at),DELETE ON device_enrollments TO roxi_qa_scheduler;
GRANT SELECT (received_at),DELETE ON device_resource_samples TO roxi_qa_scheduler;
GRANT SELECT (expires_at),DELETE ON google_login_replays TO roxi_qa_scheduler;
GRANT SELECT (id,state,lease_expires_at),UPDATE (state,finished_at) ON remote_job_intents TO roxi_qa_scheduler;
GRANT INSERT (intent_id,event) ON remote_job_intent_events TO roxi_qa_scheduler;
-- Only sequences backing explicitly inserted identity columns.
DO $seq$
DECLARE t text; seq text; r text;
BEGIN
 FOR t,r IN SELECT * FROM (VALUES ('users','roxi_qa_web'),('api_tokens','roxi_qa_web'),('oauth_grants','roxi_qa_web'),('oauth_authorization_codes','roxi_qa_web'),('oauth_refresh_tokens','roxi_qa_web'),('device_certificate_revocations','roxi_qa_web'),('jobs','roxi_qa_web'),('failed_jobs','roxi_qa_worker'),('remote_job_intent_events','roxi_qa_web'),('remote_job_intent_events','roxi_qa_mcp'),('remote_job_intent_events','roxi_qa_scheduler')) AS x(t,r) LOOP
   SELECT pg_get_serial_sequence(format('public.%I',t),a.attname) INTO seq FROM pg_attribute a WHERE a.attrelid=to_regclass(format('public.%I',t)) AND a.attnum>0 AND NOT a.attisdropped AND pg_get_serial_sequence(format('public.%I',t),a.attname) IS NOT NULL LIMIT 1;
   IF seq IS NOT NULL THEN EXECUTE format('GRANT USAGE ON SEQUENCE %s TO %I',seq,r); END IF;
 END LOOP;
END
$seq$;
COMMIT;
