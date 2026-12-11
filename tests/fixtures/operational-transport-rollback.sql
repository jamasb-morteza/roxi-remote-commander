-- Privilege rollback retains all accepted data and baseline heartbeat rights.
DO $test$
BEGIN
    IF EXISTS(SELECT 1 FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace
       WHERE n.nspname='public' AND c.relkind IN ('r','p') AND (
         has_any_column_privilege('roxi_operational_transport',c.oid,'SELECT,INSERT,UPDATE,REFERENCES')
         OR has_table_privilege('roxi_operational_transport',c.oid,'DELETE,TRUNCATE,TRIGGER')))
    THEN RAISE EXCEPTION 'Residual operational privileges'; END IF;
    IF NOT has_table_privilege('roxi_transport','public.device_sessions','SELECT')
      OR NOT has_table_privilege('roxi_transport','public.device_sessions','UPDATE')
      OR NOT has_column_privilege('roxi_transport','public.users','roxi_transport_lock_guard','UPDATE')
      OR has_any_column_privilege('roxi_transport','public.remote_job_intents','SELECT,INSERT,UPDATE')
    THEN RAISE EXCEPTION 'Heartbeat role privilege drift'; END IF;
    IF EXISTS ((SELECT body FROM qa_after_jobs EXCEPT SELECT to_jsonb(j) FROM remote_job_intents j)
      UNION ALL (SELECT to_jsonb(j) FROM remote_job_intents j EXCEPT SELECT body FROM qa_after_jobs))
      OR EXISTS ((SELECT body FROM qa_after_events EXCEPT SELECT to_jsonb(e) FROM remote_job_intent_events e)
      UNION ALL (SELECT to_jsonb(e) FROM remote_job_intent_events e EXCEPT SELECT body FROM qa_after_events))
    THEN RAISE EXCEPTION 'Rollback altered job or audit history'; END IF;
END
$test$;
SET ROLE roxi_transport;
SELECT id FROM users WHERE id=1 FOR SHARE;
SELECT id FROM device_sessions WHERE id='10000000-0000-4000-8000-000000000009' FOR UPDATE;
RESET ROLE;
SELECT 'PASS: rollback removes all job-lane privileges, retains heartbeat locks and exact history';
