DO $test$
BEGIN
    IF (SELECT count(*) FROM remote_job_intents)<>6 OR EXISTS(
        SELECT 1 FROM remote_job_intents j WHERE NOT EXISTS(
            SELECT 1 FROM qa_legacy_job_snapshot s WHERE s.body=to_jsonb(j)-'managed_session_id'-'cancel_requested_at'
        )
    ) THEN RAISE EXCEPTION 'Legacy rows changed'; END IF;
    IF EXISTS(SELECT 1 FROM remote_job_intents WHERE managed_session_id IS NOT NULL OR cancel_requested_at IS NOT NULL)
        THEN RAISE EXCEPTION 'Legacy claims acquired managed authority'; END IF;
END
$test$;
BEGIN;
SET LOCAL ROLE roxi_transport;
-- Lock the real domain tables with the same classes used by the managed actions.
SELECT d.id FROM devices d WHERE d.id='10000000-0000-4000-8000-000000000004' FOR UPDATE;
SELECT s.id FROM device_sessions s JOIN devices d ON d.id=s.device_id
JOIN device_credentials c ON c.id=s.credential_id
JOIN agent_profiles p ON p.id=d.profile_id
JOIN organization_memberships m ON m.organization_id=p.organization_id AND m.user_id=p.user_id
JOIN users u ON u.id=p.user_id
JOIN device_certificate_pins pin ON pin.fingerprint=s.certificate_fingerprint
FOR SHARE OF s,c,p,m,u,pin;
SELECT j.id FROM remote_job_intents j JOIN workspace_device_bindings b ON b.id=j.binding_id
JOIN workspace_grants g ON g.binding_id=b.id AND g.user_id=j.actor_id
JOIN project_memberships m ON m.project_id=j.project_id AND m.user_id=j.actor_id
JOIN organization_memberships om ON om.organization_id=j.organization_id AND om.user_id=j.actor_id
JOIN users u ON u.id=j.actor_id
WHERE j.state='pending_approval' FOR UPDATE OF j FOR SHARE OF b,g,m,om,u;
DO $test$
DECLARE job uuid;
BEGIN
    SELECT id INTO STRICT job FROM remote_job_intents WHERE state='pending_approval';
    UPDATE remote_job_intents SET state='claimed',dispatch_id=gen_random_uuid(),claimed_at=now(),
        lease_expires_at=now()+interval '120 seconds',managed_session_id='10000000-0000-4000-8000-000000000009' WHERE id=job;
    INSERT INTO remote_job_intent_events(intent_id,event) VALUES(job,'claimed');
    UPDATE remote_job_intents SET state='cancelled',finished_at=now() WHERE id=job;
    INSERT INTO remote_job_intent_events(intent_id,event) VALUES(job,'cancelled');
    IF NOT EXISTS(SELECT 1 FROM remote_job_intents WHERE id=job AND state='cancelled' AND dispatch_id IS NOT NULL)
        THEN RAISE EXCEPTION 'Managed cancel did not retain dispatch'; END IF;
    BEGIN UPDATE workspace_grants SET capability='execute'; RAISE EXCEPTION 'Authority write succeeded';
        EXCEPTION WHEN insufficient_privilege THEN NULL; END;
    BEGIN UPDATE project_memberships SET role='viewer'; RAISE EXCEPTION 'Membership write succeeded';
        EXCEPTION WHEN insufficient_privilege THEN NULL; END;
    BEGIN UPDATE workspace_device_bindings SET requested_root='/'; RAISE EXCEPTION 'Root write succeeded';
        EXCEPTION WHEN insufficient_privilege THEN NULL; END;
    BEGIN UPDATE remote_job_intents SET actor_id=2; RAISE EXCEPTION 'Actor write succeeded';
        EXCEPTION WHEN insufficient_privilege THEN NULL; END;
    BEGIN UPDATE remote_job_intents SET operation='{}'; RAISE EXCEPTION 'Operation write succeeded';
        EXCEPTION WHEN insufficient_privilege THEN NULL; END;
    BEGIN UPDATE remote_job_intents SET cancel_requested_at=now(); RAISE EXCEPTION 'Cancel request write succeeded';
        EXCEPTION WHEN insufficient_privilege THEN NULL; END;
    BEGIN DELETE FROM remote_job_intents; RAISE EXCEPTION 'Job delete succeeded';
        EXCEPTION WHEN insufficient_privilege THEN NULL; END;
    BEGIN DELETE FROM remote_job_intent_events; RAISE EXCEPTION 'Audit delete succeeded';
        EXCEPTION WHEN insufficient_privilege THEN NULL; END;
END
$test$;
ROLLBACK;
SELECT 'PASS: preserved six legacy states, scoped runtime locks/writes, denied authority and audit mutation' AS acceptance;
