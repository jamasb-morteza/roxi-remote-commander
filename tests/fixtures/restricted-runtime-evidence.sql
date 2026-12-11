-- Private QA evidence only. PostgreSQL session_user proves which LOGIN role
-- really performed writes (including inside SECURITY DEFINER trigger bodies).
\set ON_ERROR_STOP on
CREATE TABLE qa_runtime_evidence(lane text NOT NULL, login_role text NOT NULL, event text NOT NULL);
CREATE FUNCTION qa_require_runtime_identity() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path=pg_catalog,public AS $$
DECLARE lane text; expected text; event text;
BEGIN
    IF TG_TABLE_NAME='device_certificate_issuances' OR TG_TABLE_NAME='device_credentials' THEN
        lane:='issuer'; expected:='roxi_qa_issuer'; event:=TG_TABLE_NAME;
    ELSIF TG_TABLE_NAME='device_sessions' THEN
        lane:='gateway'; expected:='roxi_qa_gateway'; event:='session_opened';
    ELSIF TG_TABLE_NAME='remote_job_intents' THEN
        -- Only worker-owned transitions; requester cancel/control is separate.
        IF NEW.state='claimed' AND OLD.state='pending_approval' THEN
            lane:='jobs'; expected:='roxi_operational_transport'; event:=NEW.operation->>'kind'||':claim';
        ELSIF NEW.process_authorized_at IS DISTINCT FROM OLD.process_authorized_at THEN
            lane:='jobs'; expected:='roxi_operational_transport'; event:='process:GO';
        ELSIF NEW.mutation_commit_at IS DISTINCT FROM OLD.mutation_commit_at THEN
            lane:='jobs'; expected:='roxi_operational_transport'; event:='mutation:GO';
        ELSIF NEW.process_observed_stdout IS DISTINCT FROM OLD.process_observed_stdout OR NEW.process_observed_stderr IS DISTINCT FROM OLD.process_observed_stderr THEN
            lane:='jobs'; expected:='roxi_operational_transport'; event:='process:output';
        ELSIF NEW.receipt IS DISTINCT FROM OLD.receipt AND NEW.receipt IS NOT NULL THEN
            lane:='jobs'; expected:='roxi_operational_transport'; event:=NEW.operation->>'kind'||':receipt';
        ELSE RETURN NEW; END IF;
    ELSE RAISE EXCEPTION 'Unexpected evidence trigger table'; END IF;
    IF session_user<>expected THEN
        RAISE EXCEPTION 'Incorrect staging runtime identity for %: %',event,session_user;
    END IF;
    INSERT INTO public.qa_runtime_evidence VALUES(lane,session_user,event);
    RETURN NEW;
END $$;
REVOKE ALL ON FUNCTION qa_require_runtime_identity() FROM PUBLIC;
CREATE TRIGGER qa_issuer_certificate BEFORE INSERT ON device_certificate_issuances FOR EACH ROW EXECUTE FUNCTION qa_require_runtime_identity();
CREATE TRIGGER qa_issuer_credential BEFORE INSERT ON device_credentials FOR EACH ROW EXECUTE FUNCTION qa_require_runtime_identity();
CREATE TRIGGER qa_gateway_session BEFORE INSERT ON device_sessions FOR EACH ROW EXECUTE FUNCTION qa_require_runtime_identity();
CREATE TRIGGER qa_job_lifecycle BEFORE UPDATE ON remote_job_intents FOR EACH ROW EXECUTE FUNCTION qa_require_runtime_identity();
