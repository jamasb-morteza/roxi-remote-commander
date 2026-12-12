-- Independent reviewed effective privilege inventory. QA only; no grants.
\set ON_ERROR_STOP on
SELECT current_database()='roxi_remote_commander_operational_qa'
 AND current_setting('listen_addresses')='127.0.0.1'
 AND current_setting('port') IN ('55444','55440') AND inet_server_addr() IS NULL AS correct_db \gset
\if :correct_db
\else
\quit 2
\endif
BEGIN;
SET LOCAL statement_timeout='30s';
CREATE TEMP TABLE expected_application_acl(role_name text,relation text,privilege text,columns text[]) ON COMMIT DROP;
-- A star denotes an explicit relation-level grant. Lists denote columns only.
INSERT INTO expected_application_acl
SELECT 'roxi_qa_web',t,p,ARRAY['*'] FROM (VALUES
 ('users','SELECT,INSERT,UPDATE'),
 ('sessions,cache,cache_locks','SELECT,INSERT,UPDATE,DELETE'),
 ('organizations,organization_memberships,organization_invitations,agent_installations,agent_profiles,devices,device_enrollments,projects,project_memberships,workspaces,workspace_device_bindings,workspace_grants,project_machine_context','SELECT,INSERT,UPDATE'),
 ('organization_memberships,organization_invitations,project_memberships,workspace_grants','DELETE'),
 ('google_login_replays,oauth_grants,oauth_authorization_codes,oauth_refresh_tokens,api_tokens','SELECT,INSERT,UPDATE,DELETE'),
 ('device_resource_samples,device_certificate_issuances,device_certificate_pins,device_credentials,device_auth_challenges,device_sessions,oauth_clients,mcp_local_account_bindings','SELECT'),
 ('device_certificate_approvals,device_certificate_revocations','SELECT'),
 ('jobs','SELECT,INSERT')
) v(tables,privs) CROSS JOIN LATERAL unnest(string_to_array(tables,',')) t CROSS JOIN LATERAL unnest(string_to_array(privs,',')) p;
INSERT INTO expected_application_acl VALUES
 ('roxi_qa_web','device_certificate_approvals','INSERT',ARRAY['request_id','organization_id','device_id','approved_by','csr_digest','previous_fingerprint','expires_at']),
 ('roxi_qa_web','device_certificate_approvals','UPDATE',ARRAY['expires_at','approved_by','consumed_at']),
 ('roxi_qa_web','device_certificate_revocations','INSERT',ARRAY['organization_id','device_id','fingerprint','revoked_by']),
 ('roxi_qa_web','device_certificate_pins','UPDATE',ARRAY['revoked_at']),
 ('roxi_qa_web','device_credentials','UPDATE',ARRAY['revoked_at']),
 ('roxi_qa_web','device_auth_challenges','UPDATE',ARRAY['consumed_at']),
 ('roxi_qa_web','device_sessions','UPDATE',ARRAY['closed_at','close_reason']),
 ('roxi_qa_web','mcp_local_account_bindings','UPDATE',ARRAY['roxi_application_lock_guard']),
 ('roxi_qa_mcp','users','SELECT',ARRAY['id','email_verified_at']),
 ('roxi_qa_mcp','agent_profiles','SELECT',ARRAY['id','organization_id','user_id','revoked_at']),
 ('roxi_qa_mcp','devices','SELECT',ARRAY['id','organization_id','profile_id','display_name','connection_generation','revoked_at']),
 ('roxi_qa_mcp','device_sessions','SELECT',ARRAY['id','organization_id','device_id','credential_id','generation','closed_at','last_seen_at','certificate_fingerprint']),
 ('roxi_qa_mcp','device_credentials','SELECT',ARRAY['id','device_id','organization_id','expires_at','revoked_at']),
 ('roxi_qa_mcp','device_certificate_pins','SELECT',ARRAY['fingerprint','organization_id','device_id','revoked_at','not_after']),
 ('roxi_qa_mcp','oauth_clients','SELECT',ARRAY['id','kind']),
 ('roxi_qa_worker','jobs','SELECT',ARRAY['*']),
 ('roxi_qa_worker','jobs','UPDATE',ARRAY['*']),
 ('roxi_qa_worker','jobs','DELETE',ARRAY['*']),
 ('roxi_qa_worker','failed_jobs','SELECT',ARRAY['*']),
 ('roxi_qa_worker','failed_jobs','INSERT',ARRAY['*']);
INSERT INTO expected_application_acl SELECT 'roxi_qa_mcp',t,'SELECT',ARRAY['*']
FROM unnest(ARRAY['organizations','organization_memberships','projects','project_memberships','workspaces','workspace_device_bindings','workspace_grants','project_machine_context','api_tokens','oauth_grants','mcp_local_account_bindings']) t;
INSERT INTO expected_application_acl SELECT 'roxi_qa_mcp',t,'UPDATE',ARRAY['roxi_application_lock_guard']
FROM unnest(ARRAY['mcp_local_account_bindings','users','organization_memberships','project_memberships','workspace_device_bindings','workspace_grants','devices','agent_profiles','project_machine_context','api_tokens','oauth_grants','oauth_clients']) t;
INSERT INTO expected_application_acl SELECT r,t,'SELECT',ARRAY['*']
FROM unnest(ARRAY['roxi_qa_web','roxi_qa_mcp']) r CROSS JOIN unnest(ARRAY['remote_job_intents','remote_job_intent_events','request_quota_policies']) t;
INSERT INTO expected_application_acl SELECT r,v.t,v.p,v.cols
FROM unnest(ARRAY['roxi_qa_web','roxi_qa_mcp']) r CROSS JOIN (VALUES
 ('remote_job_intents','INSERT',string_to_array('organization_id,project_id,binding_id,device_id,actor_id,request_id,operation_digest,operation,created_at,project_target,process_oauth_binding_id,process_oauth_grant_id',',')),
 ('remote_job_intents','UPDATE',string_to_array('state,finished_at,cancel_requested_at,process_control_request,process_continue_requested',',')),
 ('remote_job_intent_events','INSERT',ARRAY['intent_id','event']),
 ('request_quota_policies','INSERT',ARRAY['organization_id','actor_id']),
 ('request_quota_policies','UPDATE',ARRAY['roxi_application_lock_guard'])
) v(t,p,cols);
DO $audit$
DECLARE r text; rel record; a record; p text; expected boolean; checks bigint:=0;
BEGIN
 IF EXISTS(SELECT 1 FROM expected_application_acl e WHERE to_regclass(format('public.%I',e.relation)) IS NULL
   OR EXISTS(SELECT 1 FROM unnest(e.columns) AS u(col_name) WHERE u.col_name<>'*' AND NOT EXISTS(SELECT 1 FROM pg_attribute attr WHERE attr.attrelid=to_regclass(format('public.%I',e.relation)) AND attr.attname=u.col_name AND NOT attr.attisdropped)))
 THEN RAISE EXCEPTION 'Missing reviewed relation/column'; END IF;
 FOREACH r IN ARRAY ARRAY['roxi_qa_web','roxi_qa_mcp','roxi_qa_worker','roxi_qa_scheduler'] LOOP
   IF NOT EXISTS(SELECT 1 FROM pg_roles WHERE rolname=r AND rolcanlogin AND NOT rolsuper AND NOT rolcreaterole AND NOT rolcreatedb AND NOT rolbypassrls AND NOT rolinherit AND NOT rolreplication)
      OR EXISTS(SELECT 1 FROM pg_auth_members WHERE member=r::regrole OR roleid=r::regrole)
      OR has_schema_privilege(r,'public','CREATE') OR has_database_privilege(r,current_database(),'CREATE,TEMP')
      OR NOT has_database_privilege(r,current_database(),'CONNECT')
   THEN RAISE EXCEPTION 'Unexpected role authority: %',r; END IF;
   FOR rel IN SELECT c.oid,c.relname FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname='public' AND c.relkind IN ('r','p','v','m','f') LOOP
      FOREACH p IN ARRAY ARRAY['SELECT','INSERT','UPDATE','DELETE','TRUNCATE','REFERENCES','TRIGGER','MAINTAIN'] LOOP
        SELECT EXISTS(SELECT 1 FROM expected_application_acl e WHERE e.role_name=r AND e.relation=rel.relname AND e.privilege=p AND e.columns=ARRAY['*']) INTO expected;
        IF has_table_privilege(r,rel.oid,p) IS DISTINCT FROM expected OR has_table_privilege(r,rel.oid,p||' WITH GRANT OPTION')
        THEN RAISE EXCEPTION 'Unexpected relation privilege: % % %',r,rel.relname,p; END IF;
        checks:=checks+1;
      END LOOP;
      FOR a IN SELECT attnum,attname FROM pg_attribute WHERE attrelid=rel.oid AND attnum>0 AND NOT attisdropped LOOP
        FOREACH p IN ARRAY ARRAY['SELECT','INSERT','UPDATE','REFERENCES'] LOOP
          SELECT EXISTS(SELECT 1 FROM expected_application_acl e WHERE e.role_name=r AND e.relation=rel.relname AND e.privilege=p AND ('*'=ANY(e.columns) OR a.attname=ANY(e.columns))) INTO expected;
          IF has_column_privilege(r,rel.oid,a.attnum,p) IS DISTINCT FROM expected OR has_column_privilege(r,rel.oid,a.attnum,p||' WITH GRANT OPTION')
          THEN RAISE EXCEPTION 'Unexpected column privilege: % %.% %',r,rel.relname,a.attname,p; END IF;
          checks:=checks+1;
        END LOOP;
      END LOOP;
   END LOOP;
   FOR rel IN SELECT c.oid,c.relname FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname='public' AND c.relkind='S' LOOP
     SELECT EXISTS(
       SELECT 1 FROM pg_depend d JOIN pg_class owner_table ON owner_table.oid=d.refobjid
       WHERE d.classid='pg_class'::regclass AND d.objid=rel.oid AND d.refclassid='pg_class'::regclass AND d.deptype IN ('a','i')
       AND ((r='roxi_qa_web' AND owner_table.relname IN ('users','api_tokens','oauth_grants','oauth_authorization_codes','oauth_refresh_tokens','device_certificate_revocations','jobs','remote_job_intent_events'))
          OR (r='roxi_qa_worker' AND owner_table.relname='failed_jobs')
          OR (r='roxi_qa_mcp' AND owner_table.relname='remote_job_intent_events'))
     ) INTO expected;
     IF has_sequence_privilege(r,rel.oid,'USAGE') IS DISTINCT FROM expected
        OR has_sequence_privilege(r,rel.oid,'SELECT,UPDATE,USAGE WITH GRANT OPTION')
     THEN RAISE EXCEPTION 'Unexpected sequence privilege: % %',r,rel.relname; END IF;
     checks:=checks+1;
   END LOOP;
   FOR rel IN SELECT p.oid,p.proname,p.proowner,p.prosecdef,p.proconfig FROM pg_proc p JOIN pg_namespace n ON n.oid=p.pronamespace
       WHERE n.nspname='public' AND p.proname IN ('roxi_qa_prune_sessions','roxi_qa_prune_credentials','roxi_qa_prune_observations','roxi_qa_prune_google_logins','roxi_qa_expire_read_leases') AND p.pronargs=0 LOOP
       IF rel.proowner<>'roxi_test'::regrole OR NOT rel.prosecdef
          OR NOT coalesce('search_path=pg_catalog, pg_temp'=ANY(rel.proconfig),false)
          OR NOT coalesce('TimeZone=UTC'=ANY(rel.proconfig),false)
          OR has_function_privilege(r,rel.oid,'EXECUTE') IS DISTINCT FROM (r='roxi_qa_scheduler')
          OR has_function_privilege(r,rel.oid,'EXECUTE WITH GRANT OPTION')
          OR EXISTS(SELECT 1 FROM pg_proc p CROSS JOIN LATERAL aclexplode(coalesce(p.proacl,acldefault('f',p.proowner))) acl_entry WHERE p.oid=rel.oid AND acl_entry.grantee=0 AND acl_entry.privilege_type='EXECUTE')
       THEN RAISE EXCEPTION 'Unexpected maintenance authority: % % %',r,rel.proname,rel.proconfig; END IF;
       checks:=checks+1;
   END LOOP;
   IF has_function_privilege(r,'public.roxi_request_quota_lock(uuid,bigint)','EXECUTE') IS DISTINCT FROM (r IN ('roxi_qa_web','roxi_qa_mcp'))
      OR has_function_privilege(r,'public.roxi_request_quota_snapshot(uuid,bigint,timestamptz)','EXECUTE') IS DISTINCT FROM (r IN ('roxi_qa_web','roxi_qa_mcp'))
   THEN RAISE EXCEPTION 'Unexpected quota function authority: %',r; END IF;
 END LOOP;
 IF (SELECT count(*) FROM pg_proc p JOIN pg_namespace n ON n.oid=p.pronamespace WHERE n.nspname='public' AND p.proname IN ('roxi_qa_prune_sessions','roxi_qa_prune_credentials','roxi_qa_prune_observations','roxi_qa_prune_google_logins','roxi_qa_expire_read_leases') AND p.pronargs=0)<>5 THEN RAISE EXCEPTION 'Missing maintenance routine'; END IF;
 RAISE NOTICE 'PASS: % effective application relation/column/sequence/routine privilege checks',checks;
END
$audit$;
COMMIT;
