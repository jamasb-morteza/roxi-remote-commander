-- Installed only in disposable staging after owner fixtures are seeded.
CREATE TABLE qa_application_evidence(lane text NOT NULL, login_role text NOT NULL, event text NOT NULL);
CREATE FUNCTION qa_require_application_identity() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path=pg_catalog,public AS $$
DECLARE expected text; lane text; event text;
BEGIN
    IF TG_TABLE_NAME='oauth_grants' THEN
        lane:='web'; expected:='roxi_qa_web'; event:=TG_OP||':oauth_grants';
    ELSIF TG_TABLE_NAME='jobs' THEN
        IF TG_OP='INSERT' THEN lane:='web'; expected:='roxi_qa_web';
        ELSE lane:='worker'; expected:='roxi_qa_worker'; END IF;
        event:=TG_OP||':jobs';
    ELSIF TG_TABLE_NAME='remote_job_intents' THEN
        IF TG_OP='INSERT' OR NEW.state='cancelled' THEN
            lane:='mcp'; expected:='roxi_qa_mcp'; event:=TG_OP||':request';
        ELSIF NEW.state='unknown' AND OLD.state='claimed' THEN
            lane:='scheduler'; expected:='roxi_qa_scheduler'; event:='expire_lease';
        ELSE RETURN NEW; END IF;
    ELSIF TG_TABLE_NAME='device_sessions' THEN
        IF NEW.close_reason IS DISTINCT FROM 'timeout' THEN RETURN NEW; END IF;
        lane:='scheduler'; expected:='roxi_qa_scheduler'; event:=TG_OP||':'||TG_TABLE_NAME;
    ELSE
        lane:='scheduler'; expected:='roxi_qa_scheduler'; event:=TG_OP||':'||TG_TABLE_NAME;
    END IF;
    IF session_user<>expected THEN RAISE EXCEPTION 'Incorrect stage role: % for %',session_user,event; END IF;
    INSERT INTO public.qa_application_evidence VALUES(lane,session_user,event);
    IF TG_OP='DELETE' THEN RETURN OLD; END IF;
    RETURN NEW;
END $$;
REVOKE ALL ON FUNCTION qa_require_application_identity() FROM PUBLIC;
CREATE TRIGGER qa_oauth_role BEFORE INSERT OR UPDATE OR DELETE ON oauth_grants FOR EACH ROW EXECUTE FUNCTION qa_require_application_identity();
CREATE TRIGGER qa_queue_role BEFORE INSERT OR UPDATE OR DELETE ON jobs FOR EACH ROW EXECUTE FUNCTION qa_require_application_identity();
CREATE TRIGGER qa_request_role BEFORE INSERT OR UPDATE ON remote_job_intents FOR EACH ROW EXECUTE FUNCTION qa_require_application_identity();
CREATE TRIGGER qa_prune_sessions_role BEFORE UPDATE ON device_sessions FOR EACH ROW EXECUTE FUNCTION qa_require_application_identity();
CREATE TRIGGER qa_prune_challenge_role BEFORE DELETE ON device_auth_challenges FOR EACH ROW EXECUTE FUNCTION qa_require_application_identity();
CREATE TRIGGER qa_prune_observation_role BEFORE DELETE ON device_resource_samples FOR EACH ROW EXECUTE FUNCTION qa_require_application_identity();
CREATE TRIGGER qa_prune_credential_role BEFORE DELETE ON device_credentials FOR EACH ROW EXECUTE FUNCTION qa_require_application_identity();
CREATE TRIGGER qa_prune_enrollment_role BEFORE DELETE ON device_enrollments FOR EACH ROW EXECUTE FUNCTION qa_require_application_identity();
CREATE TRIGGER qa_prune_google_role BEFORE DELETE ON google_login_replays FOR EACH ROW EXECUTE FUNCTION qa_require_application_identity();
