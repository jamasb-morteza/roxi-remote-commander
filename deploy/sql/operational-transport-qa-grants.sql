-- QA only. Separate non-login execution role; never alter production heartbeat role.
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
DO $guard$
DECLARE t text; rel regclass;
BEGIN
    IF current_setting('server_version_num')::integer<180000 OR NOT EXISTS(
        SELECT 1 FROM pg_roles WHERE rolname='roxi_operational_transport'
        AND NOT rolcanlogin AND NOT rolsuper AND NOT rolcreaterole AND NOT rolcreatedb
        AND NOT rolreplication AND NOT rolbypassrls AND NOT rolinherit
    ) OR EXISTS(SELECT 1 FROM pg_auth_members WHERE member='roxi_operational_transport'::regrole OR roleid='roxi_operational_transport'::regrole)
    THEN RAISE EXCEPTION 'Expected dedicated unprivileged QA role'; END IF;
    IF has_schema_privilege('roxi_operational_transport','public','CREATE')
      OR EXISTS(SELECT 1 FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace
        WHERE n.nspname='public' AND c.relowner='roxi_operational_transport'::regrole)
    THEN RAISE EXCEPTION 'Operational role must not own schema objects'; END IF;
    -- The role starts empty, or with exactly the previously applied grants.
    FOREACH t IN ARRAY ARRAY['users','organization_memberships','agent_profiles','devices',
       'device_sessions','device_credentials','device_certificate_pins','workspace_device_bindings',
       'workspace_grants','project_memberships','project_machine_context','mcp_local_account_bindings',
       'oauth_grants','api_tokens','oauth_clients'] LOOP
        rel:=to_regclass(format('public.%I',t));
        IF rel IS NULL OR EXISTS(
           SELECT 1 FROM pg_attribute a WHERE a.attrelid=rel AND a.attnum>0 AND NOT a.attisdropped
           AND a.attname<>'roxi_operational_lock_guard'
           AND has_column_privilege('roxi_operational_transport',rel,a.attnum,'UPDATE')
        ) THEN RAISE EXCEPTION 'Unexpected authority UPDATE or missing table: %',t; END IF;
        IF NOT EXISTS(SELECT 1 FROM pg_attribute WHERE attrelid=rel AND attname='roxi_operational_lock_guard' AND NOT attisdropped) THEN
            EXECUTE format('ALTER TABLE public.%I ADD COLUMN roxi_operational_lock_guard boolean GENERATED ALWAYS AS (true) VIRTUAL',t);
        END IF;
        IF NOT EXISTS(SELECT 1 FROM pg_attribute a JOIN pg_attrdef d ON d.adrelid=a.attrelid AND d.adnum=a.attnum
          WHERE a.attrelid=rel AND a.attname='roxi_operational_lock_guard' AND a.attgenerated='v'
            AND a.atttypid='boolean'::regtype AND pg_get_expr(d.adbin,d.adrelid)='true')
        THEN RAISE EXCEPTION 'Unsafe lock guard: %',t; END IF;
    END LOOP;
END
$guard$;
GRANT USAGE ON SCHEMA public TO roxi_operational_transport;
-- Only columns read by the managed job lane and current-authority check.
-- Matrix is both the grant specification and the effective privilege fence.
CREATE TEMP TABLE operational_acl_expected (
    relation text PRIMARY KEY, read_cols text[] NOT NULL,
    write_cols text[] NOT NULL, insert_cols text[] NOT NULL
) ON COMMIT DROP;
INSERT INTO operational_acl_expected VALUES
    ('users', string_to_array('id,email_verified_at',','), ARRAY['roxi_operational_lock_guard']::text[], ARRAY[]::text[]),
    ('organization_memberships', string_to_array('organization_id,user_id',','), ARRAY['roxi_operational_lock_guard']::text[], ARRAY[]::text[]),
    ('agent_profiles', string_to_array('id,organization_id,user_id,revoked_at',','), ARRAY['roxi_operational_lock_guard']::text[], ARRAY[]::text[]),
    ('devices', string_to_array('id,organization_id,profile_id,connection_generation,revoked_at,public_key',','), ARRAY['roxi_operational_lock_guard']::text[], ARRAY[]::text[]),
    ('device_sessions', string_to_array('id,device_id,organization_id,credential_id,generation,closed_at,last_seen_at,certificate_fingerprint',','), ARRAY['roxi_operational_lock_guard']::text[], ARRAY[]::text[]),
    ('device_credentials', string_to_array('id,device_id,organization_id,certificate_fingerprint,revoked_at,expires_at',','), ARRAY['roxi_operational_lock_guard']::text[], ARRAY[]::text[]),
    ('device_certificate_pins', string_to_array('device_id,organization_id,fingerprint,revoked_at,not_after',','), ARRAY['roxi_operational_lock_guard']::text[], ARRAY[]::text[]),
    ('workspace_device_bindings', string_to_array('id,organization_id,project_id,workspace_id,device_id,requested_root,state',','), ARRAY['roxi_operational_lock_guard']::text[], ARRAY[]::text[]),
    ('workspace_grants', string_to_array('binding_id,organization_id,project_id,user_id,capability',','), ARRAY['roxi_operational_lock_guard']::text[], ARRAY[]::text[]),
    ('project_memberships', string_to_array('organization_id,project_id,user_id,role',','), ARRAY['roxi_operational_lock_guard']::text[], ARRAY[]::text[]),
    ('project_machine_context', string_to_array('organization_id,project_id,device_id,environment',','), ARRAY['roxi_operational_lock_guard']::text[], ARRAY[]::text[]),
    ('mcp_local_account_bindings', string_to_array('id,actor_id,organization_id,can_submit,can_request_process,revoked_at',','), ARRAY['roxi_operational_lock_guard']::text[], ARRAY[]::text[]),
    ('oauth_grants', string_to_array('id,holder_id,holder_type,oauth_client_id,api_token_id,resource,expires_at,scopes',','), ARRAY['roxi_operational_lock_guard']::text[], ARRAY[]::text[]),
    ('api_tokens', string_to_array('id,holder_id,holder_type,resource,expires_at,abilities',','), ARRAY['roxi_operational_lock_guard']::text[], ARRAY[]::text[]),
    ('oauth_clients', string_to_array('id,kind',','), ARRAY['roxi_operational_lock_guard']::text[], ARRAY[]::text[]),
    ('remote_job_intents', ARRAY['*']::text[], string_to_array('state,dispatch_id,claimed_at,lease_expires_at,receipt,receipt_digest,finished_at,managed_session_id,mutation_managed,mutation_commit_at,mutation_cancelled_failure_digest,process_managed,process_authorized_at,process_cancelled_failure_digest,process_observed_stdout,process_observed_stderr',','), ARRAY[]::text[]),
    ('remote_job_intent_events', ARRAY[]::text[], ARRAY[]::text[], ARRAY['intent_id','event']::text[]);
DO $acl$
DECLARE expected record; rel record; col record; reads text[]; writes text[]; inserts text[];
    role_name constant text:='roxi_operational_transport';
    p text;
BEGIN
    FOR expected IN SELECT * FROM operational_acl_expected LOOP
        IF expected.read_cols=ARRAY['*'] THEN
            EXECUTE format('GRANT SELECT ON public.%I TO %I',expected.relation,role_name);
        ELSIF cardinality(expected.read_cols)>0 THEN
            EXECUTE format('GRANT SELECT (%s) ON public.%I TO %I',
                (SELECT string_agg(quote_ident(v),',') FROM unnest(expected.read_cols) v),expected.relation,role_name);
        END IF;
        IF cardinality(expected.write_cols)>0 THEN
            EXECUTE format('GRANT UPDATE (%s) ON public.%I TO %I',
                (SELECT string_agg(quote_ident(v),',') FROM unnest(expected.write_cols) v),expected.relation,role_name);
        END IF;
        IF cardinality(expected.insert_cols)>0 THEN
            EXECUTE format('GRANT INSERT (%s) ON public.%I TO %I',
                (SELECT string_agg(quote_ident(v),',') FROM unnest(expected.insert_cols) v),expected.relation,role_name);
        END IF;
    END LOOP;
    -- Includes inherited/PUBLIC grants, not just direct ACL entries.
    FOR rel IN SELECT c.oid,c.relname FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace
      WHERE n.nspname='public' AND c.relkind IN ('r','p','v','m','f') LOOP
        SELECT read_cols,write_cols,insert_cols INTO reads,writes,inserts
        FROM operational_acl_expected WHERE relation=rel.relname;
        reads:=coalesce(reads,ARRAY[]::text[]);
        writes:=coalesce(writes,ARRAY[]::text[]);
        inserts:=coalesce(inserts,ARRAY[]::text[]);
        IF has_table_privilege(role_name,rel.oid,'SELECT') IS DISTINCT FROM (reads=ARRAY['*'])
           OR has_table_privilege(role_name,rel.oid,'INSERT,UPDATE,DELETE,TRUNCATE,REFERENCES,TRIGGER,MAINTAIN')
        THEN RAISE EXCEPTION 'Unexpected table privilege on %',rel.relname; END IF;
        FOREACH p IN ARRAY ARRAY['SELECT','INSERT','UPDATE','DELETE','TRUNCATE','REFERENCES','TRIGGER','MAINTAIN'] LOOP
            IF has_table_privilege(role_name,rel.oid,p||' WITH GRANT OPTION')
            THEN RAISE EXCEPTION 'Unexpected grant option on %',rel.relname; END IF;
        END LOOP;
        FOR col IN SELECT attnum,attname FROM pg_attribute WHERE attrelid=rel.oid AND attnum>0 AND NOT attisdropped LOOP
            IF has_column_privilege(role_name,rel.oid,col.attnum,'SELECT') IS DISTINCT FROM
                (reads=ARRAY['*'] OR col.attname=ANY(reads))
               OR has_column_privilege(role_name,rel.oid,col.attnum,'UPDATE') IS DISTINCT FROM (col.attname=ANY(writes))
               OR has_column_privilege(role_name,rel.oid,col.attnum,'INSERT') IS DISTINCT FROM (col.attname=ANY(inserts))
               OR has_column_privilege(role_name,rel.oid,col.attnum,'REFERENCES')
            THEN RAISE EXCEPTION 'Unexpected effective privilege on %.%',rel.relname,col.attname; END IF;
            FOREACH p IN ARRAY ARRAY['SELECT','INSERT','UPDATE','REFERENCES'] LOOP
                IF has_column_privilege(role_name,rel.oid,col.attnum,p||' WITH GRANT OPTION')
                THEN RAISE EXCEPTION 'Unexpected column grant option on %.%',rel.relname,col.attname; END IF;
            END LOOP;
        END LOOP;
    END LOOP;
    IF EXISTS(SELECT 1 FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace
       WHERE n.nspname='public' AND CASE WHEN c.relkind='S' THEN has_sequence_privilege(role_name,c.oid,'USAGE,SELECT,UPDATE') ELSE false END)
       OR has_function_privilege(role_name,'public.roxi_request_quota_lock(uuid,bigint)','EXECUTE')
       OR has_function_privilege(role_name,'public.roxi_request_quota_snapshot(uuid,bigint,timestamptz)','EXECUTE')
    THEN RAISE EXCEPTION 'Unexpected sequence or quota function privilege'; END IF;
END
$acl$;
-- No login, identity writes, token hash reads, job insertion/deletion,
-- control requests, quota changes, or permission to migrate.
COMMIT;
