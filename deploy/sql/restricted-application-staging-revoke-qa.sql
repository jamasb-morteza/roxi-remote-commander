-- Drained, disposable QA role rollback. Never drop tables or history.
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
DO $revoke$
DECLARE r text; t record; a record;
BEGIN
 FOREACH r IN ARRAY ARRAY['roxi_qa_web','roxi_qa_mcp','roxi_qa_worker','roxi_qa_scheduler'] LOOP
   IF NOT EXISTS(SELECT 1 FROM pg_roles WHERE rolname=r AND NOT rolcanlogin AND NOT rolsuper AND NOT rolcreaterole AND NOT rolcreatedb AND NOT rolbypassrls AND NOT rolinherit AND NOT rolreplication)
      OR EXISTS(SELECT 1 FROM pg_stat_activity WHERE usename=r)
      OR EXISTS(SELECT 1 FROM pg_auth_members WHERE member=r::regrole OR roleid=r::regrole)
      OR EXISTS(SELECT 1 FROM pg_class WHERE relowner=r::regrole)
      OR EXISTS(SELECT 1 FROM pg_proc WHERE proowner=r::regrole)
      OR EXISTS(SELECT 1 FROM pg_namespace WHERE nspowner=r::regrole)
   THEN RAISE EXCEPTION 'Role is not drained or has unexpected authority: %',r; END IF;
   FOR t IN SELECT c.oid,c.relname,c.relkind FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname='public' AND c.relkind IN ('r','p','v','m','f','S') LOOP
       IF t.relkind='S' THEN
           EXECUTE format('REVOKE ALL ON SEQUENCE public.%I FROM %I',t.relname,r);
       ELSE
           EXECUTE format('REVOKE ALL ON TABLE public.%I FROM %I',t.relname,r);
           FOR a IN SELECT attname FROM pg_attribute WHERE attrelid=t.oid AND attnum>0 AND NOT attisdropped LOOP
               EXECUTE format('REVOKE ALL (%I) ON TABLE public.%I FROM %I',a.attname,t.relname,r);
           END LOOP;
           IF has_any_column_privilege(r,t.oid,'SELECT,INSERT,UPDATE,REFERENCES') OR has_table_privilege(r,t.oid,'DELETE,TRUNCATE,TRIGGER,MAINTAIN') THEN
               RAISE EXCEPTION 'Residual effective ACL: % %',r,t.relname;
           END IF;
       END IF;
   END LOOP;
   EXECUTE format('REVOKE EXECUTE ON FUNCTION public.roxi_request_quota_lock(uuid,bigint),public.roxi_request_quota_snapshot(uuid,bigint,timestamptz) FROM %I',r);
   FOR t IN SELECT p.oid,p.proname FROM pg_proc p JOIN pg_namespace n ON n.oid=p.pronamespace
       WHERE n.nspname='public' AND p.proname IN ('roxi_qa_prune_sessions','roxi_qa_prune_credentials','roxi_qa_prune_observations','roxi_qa_prune_google_logins','roxi_qa_expire_read_leases') AND p.pronargs=0 LOOP
       EXECUTE format('REVOKE EXECUTE ON FUNCTION public.%I() FROM %I',t.proname,r);
       IF has_function_privilege(r,t.oid,'EXECUTE') THEN RAISE EXCEPTION 'Residual maintenance routine authority: % %',r,t.proname; END IF;
   END LOOP;
   EXECUTE format('REVOKE ALL ON SCHEMA public FROM %I',r);
   EXECUTE format('REVOKE CONNECT ON DATABASE %I FROM %I',current_database(),r);
   IF has_database_privilege(r,current_database(),'CONNECT') OR has_function_privilege(r,'public.roxi_request_quota_lock(uuid,bigint)','EXECUTE') OR has_function_privilege(r,'public.roxi_request_quota_snapshot(uuid,bigint,timestamptz)','EXECUTE') OR EXISTS(SELECT 1 FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname='public' AND CASE WHEN c.relkind='S' THEN has_sequence_privilege(r,c.oid,'USAGE,SELECT,UPDATE') ELSE false END) THEN
       RAISE EXCEPTION 'Residual database, sequence or quota authority: %',r;
   END IF;
 END LOOP;
END
$revoke$;
COMMIT;
