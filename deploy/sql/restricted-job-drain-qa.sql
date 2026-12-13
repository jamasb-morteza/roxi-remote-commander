-- Disposable stage only. An operator fence that survives executable replacement.
\set ON_ERROR_STOP on
SELECT current_database()='roxi_remote_commander_operational_qa'
 AND current_setting('listen_addresses')='127.0.0.1'
 AND current_setting('port')='55440' AND inet_server_addr() IS NULL AS correct_db \gset
\if :correct_db
\else
\quit 2
\endif
BEGIN;
CREATE SCHEMA roxi_qa_drain AUTHORIZATION roxi_test;
REVOKE ALL ON SCHEMA roxi_qa_drain FROM PUBLIC;
CREATE TABLE roxi_qa_drain.admission (
    singleton boolean PRIMARY KEY CHECK (singleton),
    accepting boolean NOT NULL
);
ALTER TABLE roxi_qa_drain.admission OWNER TO roxi_test;
INSERT INTO roxi_qa_drain.admission VALUES (true,true);
CREATE FUNCTION roxi_qa_drain.fence() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path=pg_catalog,pg_temp AS $$
DECLARE open boolean;
BEGIN
    IF TG_OP='UPDATE' THEN
        IF NEW.state <> 'claimed' OR OLD.state = 'claimed' THEN
            RETURN NEW;
        END IF;
    END IF;
    -- Concurrent admissions share a row lock. Only the operator's state
    -- change takes an exclusive lock; no per-job exclusive global lock.
    SELECT accepting INTO open FROM roxi_qa_drain.admission WHERE singleton FOR SHARE;
    IF open IS DISTINCT FROM true THEN
        RAISE EXCEPTION 'QA job admission draining' USING ERRCODE='55000';
    END IF;
    RETURN NEW;
END $$;
ALTER FUNCTION roxi_qa_drain.fence() OWNER TO roxi_test;
REVOKE ALL ON FUNCTION roxi_qa_drain.fence() FROM PUBLIC;
CREATE TRIGGER roxi_qa_admission_fence BEFORE INSERT OR UPDATE OF state
 ON public.remote_job_intents FOR EACH ROW EXECUTE FUNCTION roxi_qa_drain.fence();
DO $guard$
DECLARE r text;
BEGIN
 FOREACH r IN ARRAY ARRAY['roxi_qa_web','roxi_qa_mcp','roxi_qa_worker','roxi_qa_scheduler','roxi_qa_gateway','roxi_qa_issuer','roxi_operational_transport'] LOOP
  IF has_schema_privilege(r,'roxi_qa_drain','USAGE,CREATE')
     OR has_table_privilege(r,'roxi_qa_drain.admission','SELECT,INSERT,UPDATE,DELETE,TRUNCATE,TRIGGER,MAINTAIN')
     OR has_function_privilege(r,'roxi_qa_drain.fence()','EXECUTE')
  THEN RAISE EXCEPTION 'Drain fence is not operator-only: %',r; END IF;
 END LOOP;
END $guard$;
COMMIT;
