-- Included only inside the guarded application ACL transaction.
\set ON_ERROR_STOP on
-- Fixed, argument-free authority; no caller-selected table, cutoff or event.
DO $guard$
BEGIN
 IF current_database()<>'roxi_remote_commander_operational_qa'
    OR current_setting('port') NOT IN ('55444','55440')
    OR current_setting('listen_addresses')<>'127.0.0.1' OR inet_server_addr() IS NOT NULL
    OR NOT EXISTS(SELECT 1 FROM pg_roles WHERE rolname='roxi_test'
       AND NOT rolsuper AND NOT rolcreaterole AND NOT rolcreatedb AND NOT rolbypassrls AND NOT rolreplication AND NOT rolinherit)
    OR EXISTS(SELECT 1 FROM pg_auth_members WHERE member='roxi_test'::regrole)
 THEN RAISE EXCEPTION 'Invalid restricted maintenance installation'; END IF;
END
$guard$;
CREATE OR REPLACE FUNCTION public.roxi_qa_prune_sessions() RETURNS bigint
LANGUAGE plpgsql SECURITY DEFINER SET search_path=pg_catalog,pg_temp SET timezone='UTC' AS $body$
DECLARE n bigint; cutoff timestamptz:=clock_timestamp();
BEGIN
 IF session_user<>'roxi_qa_scheduler' THEN RAISE insufficient_privilege; END IF;
 UPDATE public.device_sessions SET closed_at=cutoff,close_reason='timeout'
 WHERE closed_at IS NULL AND last_seen_at<cutoff-interval '60 seconds';
 GET DIAGNOSTICS n=ROW_COUNT; RETURN n;
END
$body$;
CREATE OR REPLACE FUNCTION public.roxi_qa_prune_credentials() RETURNS bigint
LANGUAGE plpgsql SECURITY DEFINER SET search_path=pg_catalog,pg_temp SET timezone='UTC' AS $body$
DECLARE n bigint; total bigint; cutoff timestamptz:=clock_timestamp();
BEGIN
 IF session_user<>'roxi_qa_scheduler' THEN RAISE insufficient_privilege; END IF;
 DELETE FROM public.device_auth_challenges WHERE expires_at<cutoff-interval '1 day';
 GET DIAGNOSTICS total=ROW_COUNT;
 -- Do not cascade-delete an open session. Session maintenance closes it first.
 DELETE FROM public.device_credentials c
 WHERE (c.revoked_at<cutoff-interval '7 days' OR c.expires_at<cutoff-interval '7 days')
 AND NOT EXISTS(SELECT 1 FROM public.device_sessions s WHERE s.credential_id=c.id AND s.closed_at IS NULL);
 GET DIAGNOSTICS n=ROW_COUNT; total:=total+n;
 DELETE FROM public.device_enrollments WHERE approved_at IS NULL AND consumed_at IS NULL
 AND expires_at<cutoff-interval '1 day';
 GET DIAGNOSTICS n=ROW_COUNT; RETURN total+n;
END
$body$;
CREATE OR REPLACE FUNCTION public.roxi_qa_prune_observations() RETURNS bigint
LANGUAGE plpgsql SECURITY DEFINER SET search_path=pg_catalog,pg_temp SET timezone='UTC' AS $body$
DECLARE n bigint; cutoff timestamptz:=clock_timestamp();
BEGIN
 IF session_user<>'roxi_qa_scheduler' THEN RAISE insufficient_privilege; END IF;
 DELETE FROM public.device_resource_samples WHERE received_at<cutoff-interval '7 days';
 GET DIAGNOSTICS n=ROW_COUNT; RETURN n;
END
$body$;
CREATE OR REPLACE FUNCTION public.roxi_qa_prune_google_logins() RETURNS bigint
LANGUAGE plpgsql SECURITY DEFINER SET search_path=pg_catalog,pg_temp SET timezone='UTC' AS $body$
DECLARE n bigint; cutoff timestamptz:=clock_timestamp();
BEGIN
 IF session_user<>'roxi_qa_scheduler' THEN RAISE insufficient_privilege; END IF;
 DELETE FROM public.google_login_replays WHERE expires_at<=cutoff;
 GET DIAGNOSTICS n=ROW_COUNT; RETURN n;
END
$body$;
CREATE OR REPLACE FUNCTION public.roxi_qa_expire_read_leases() RETURNS bigint
LANGUAGE plpgsql SECURITY DEFINER SET search_path=pg_catalog,pg_temp SET timezone='UTC' AS $body$
DECLARE n bigint; cutoff timestamptz:=clock_timestamp();
BEGIN
 IF session_user<>'roxi_qa_scheduler' THEN RAISE insufficient_privilege; END IF;
 WITH expired AS (
   UPDATE public.remote_job_intents SET state='unknown',finished_at=cutoff
   WHERE state='claimed' AND lease_expires_at<=cutoff RETURNING id
 )
 INSERT INTO public.remote_job_intent_events(intent_id,event) SELECT id,'unknown' FROM expired;
 GET DIAGNOSTICS n=ROW_COUNT; RETURN n;
END
$body$;
DO $grants$
DECLARE f text;
BEGIN
 FOREACH f IN ARRAY ARRAY['roxi_qa_prune_sessions','roxi_qa_prune_credentials','roxi_qa_prune_observations','roxi_qa_prune_google_logins','roxi_qa_expire_read_leases'] LOOP
    EXECUTE format('ALTER FUNCTION public.%I() OWNER TO roxi_test',f);
    EXECUTE format('REVOKE ALL ON FUNCTION public.%I() FROM PUBLIC,roxi_qa_web,roxi_qa_mcp,roxi_qa_worker,roxi_qa_scheduler',f);
    EXECUTE format('GRANT EXECUTE ON FUNCTION public.%I() TO roxi_qa_scheduler',f);
 END LOOP;
END
$grants$;
