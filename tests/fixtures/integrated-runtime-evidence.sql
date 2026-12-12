-- Only disposable shared stage. Earlier enrollment fixtures intentionally
-- use the schema-owner; admission evidence is scoped to executable jobs.
CREATE TABLE qa_integrated_evidence(lane text NOT NULL,login_role text NOT NULL,event text NOT NULL);
CREATE FUNCTION qa_integrated_identity() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path=pg_catalog,public AS $$
DECLARE expected text; lane text; event text;
BEGIN
    IF TG_TABLE_NAME='oauth_grants' THEN
        expected:='roxi_qa_web'; lane:='web'; event:='oauth_grant';
    ELSIF TG_TABLE_NAME='remote_job_intents' THEN
        IF NEW.operation->>'kind' IS DISTINCT FROM 'start_process' THEN RETURN NEW; END IF;
        expected:='roxi_qa_mcp'; lane:='mcp'; event:='process_request';
    ELSIF TG_TABLE_NAME='jobs' THEN
        IF TG_OP='INSERT' THEN expected:='roxi_qa_web'; lane:='web'; ELSE expected:='roxi_qa_worker'; lane:='worker'; END IF;
        event:=TG_OP||':queue';
    ELSIF TG_TABLE_NAME='device_auth_challenges' THEN
        expected:='roxi_qa_scheduler'; lane:='scheduler'; event:='expire_challenge';
    ELSE RAISE EXCEPTION 'Unexpected integrated evidence table'; END IF;
    IF session_user<>expected THEN RAISE EXCEPTION 'Incorrect integrated runtime identity: % for %',session_user,event; END IF;
    INSERT INTO public.qa_integrated_evidence VALUES(lane,session_user,event);
    IF TG_OP='DELETE' THEN RETURN OLD; END IF;
    RETURN NEW;
END $$;
REVOKE ALL ON FUNCTION qa_integrated_identity() FROM PUBLIC;
CREATE TRIGGER qa_integrated_oauth BEFORE INSERT ON oauth_grants FOR EACH ROW EXECUTE FUNCTION qa_integrated_identity();
CREATE TRIGGER qa_integrated_request BEFORE INSERT ON remote_job_intents FOR EACH ROW EXECUTE FUNCTION qa_integrated_identity();
CREATE TRIGGER qa_integrated_queue BEFORE INSERT OR UPDATE OR DELETE ON jobs FOR EACH ROW EXECUTE FUNCTION qa_integrated_identity();
CREATE TRIGGER qa_integrated_scheduler BEFORE DELETE ON device_auth_challenges FOR EACH ROW EXECUTE FUNCTION qa_integrated_identity();
