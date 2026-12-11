-- Only invoked in the private operational QA cluster.
DO $test$
BEGIN
    IF (SELECT count(*) FROM remote_job_intents)<>6 OR EXISTS (
        SELECT 1 FROM qa_prior_jobs s WHERE NOT EXISTS (
            SELECT 1 FROM remote_job_intents j WHERE to_jsonb(j) @> s.body
        )
    ) OR EXISTS (SELECT 1 FROM qa_prior_events s WHERE NOT EXISTS (
        SELECT 1 FROM remote_job_intent_events e WHERE to_jsonb(e)=s.body
    )) OR (SELECT count(*) FROM remote_job_intent_events)<>(SELECT count(*) FROM qa_prior_events)
    THEN RAISE EXCEPTION 'Legacy history changed'; END IF;
    IF EXISTS (SELECT 1 FROM remote_job_intents WHERE process_managed OR mutation_managed
        OR process_authorized_at IS NOT NULL OR mutation_commit_at IS NOT NULL)
    THEN RAISE EXCEPTION 'Legacy jobs acquired authority'; END IF;
END
$test$;
INSERT INTO project_machine_context(organization_id,project_id,device_id,alias,machine_role,environment)
VALUES('10000000-0000-4000-8000-000000000001','10000000-0000-4000-8000-000000000005','10000000-0000-4000-8000-000000000004','app','app','development');
INSERT INTO mcp_local_account_bindings(id,actor_id,organization_id,can_submit,can_request_process)
VALUES('20000000-0000-4000-8000-000000000001',1,'10000000-0000-4000-8000-000000000001',true,true);
INSERT INTO oauth_clients VALUES(1,'public','fixture-client-hash');
INSERT INTO api_tokens VALUES(1,'user',1,'https://qa.invalid/api/mcp/projects',clock_timestamp()+interval '1 hour','["projects.read","process.request"]','fixture-token-hash');
INSERT INTO oauth_grants VALUES(1,1,'user',1,'https://qa.invalid/api/mcp/projects','["process.request"]',1,clock_timestamp()+interval '1 hour');
INSERT INTO remote_job_intents(id,organization_id,project_id,binding_id,device_id,actor_id,request_id,operation_digest,operation,project_target,process_oauth_binding_id,process_oauth_grant_id)
SELECT id::uuid,'10000000-0000-4000-8000-000000000001','10000000-0000-4000-8000-000000000005','10000000-0000-4000-8000-000000000007','10000000-0000-4000-8000-000000000004',1,gen_random_uuid(),repeat('a',64),op::jsonb,
'{"organization_id":"10000000-0000-4000-8000-000000000001","project_id":"10000000-0000-4000-8000-000000000005","device_id":"10000000-0000-4000-8000-000000000004","environment":"development","workspace":{"binding_id":"10000000-0000-4000-8000-000000000007","workspace_id":"10000000-0000-4000-8000-000000000006","requested_root":"/qa-only","requested_capability":"execute"}}',
CASE WHEN proc THEN '20000000-0000-4000-8000-000000000001'::uuid END,CASE WHEN proc THEN 1 END
FROM (VALUES
('30000000-0000-4000-8000-000000000001','{"kind":"write_file","path":"fixture.txt"}',false),
('30000000-0000-4000-8000-000000000002','{"kind":"start_process","recipe":"workspace_executable_v1","cwd":".","runtime_ms":1000,"output_limit_bytes":16,"executable":{"image":"sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","entry":"/bin/test","argv":[]}}',true),
('30000000-0000-4000-8000-000000000003','{"kind":"start_process","recipe":"workspace_probe_v1","cwd":".","runtime_ms":1000,"output_limit_bytes":128}',true)
) AS fixture(id,op,proc);
INSERT INTO remote_job_intent_events(intent_id,event) SELECT id,'created' FROM remote_job_intents WHERE id::text LIKE '30000000-%';
BEGIN;
SET LOCAL ROLE roxi_operational_transport;
-- Real matching authority rows, not just EXPLAIN against an empty database.
SELECT d.id FROM devices d WHERE d.id='10000000-0000-4000-8000-000000000004' FOR UPDATE;
SELECT t.id FROM remote_job_intents j
JOIN mcp_local_account_bindings b ON b.id=j.process_oauth_binding_id AND b.actor_id=j.actor_id AND b.organization_id=j.organization_id
JOIN oauth_grants g ON g.id=j.process_oauth_grant_id AND g.holder_id=j.actor_id
JOIN api_tokens t ON t.id=g.api_token_id AND t.holder_id=j.actor_id
JOIN oauth_clients c ON c.id=g.oauth_client_id
JOIN users u ON u.id=j.actor_id
JOIN organization_memberships m ON m.organization_id=j.organization_id AND m.user_id=j.actor_id
WHERE j.id='30000000-0000-4000-8000-000000000002' AND b.can_submit AND b.can_request_process
 AND b.revoked_at IS NULL AND u.email_verified_at IS NOT NULL AND c.kind='public'
 AND g.expires_at>clock_timestamp() AND t.expires_at>clock_timestamp()
 AND g.scopes @> '["process.request"]' AND t.abilities @> '["projects.read","process.request"]'
FOR SHARE OF g,t,c,b,m,u;
DO $test$
DECLARE r uuid; m uuid:='30000000-0000-4000-8000-000000000001'; p uuid:='30000000-0000-4000-8000-000000000002'; u uuid:='30000000-0000-4000-8000-000000000003';
    stmt text;
BEGIN
    -- READ: claim and cancel. Legacy terminal histories remain untouched.
    SELECT id INTO STRICT r FROM remote_job_intents WHERE state='pending_approval' AND operation->>'kind'='read_file';
    UPDATE remote_job_intents SET state='claimed',dispatch_id=gen_random_uuid(),claimed_at=now(),lease_expires_at=now()+interval '120 seconds',managed_session_id='10000000-0000-4000-8000-000000000009' WHERE id=r;
    INSERT INTO remote_job_intent_events(intent_id,event) VALUES(r,'claimed');
    UPDATE remote_job_intents SET state='cancelled',finished_at=clock_timestamp() WHERE id=r;
    INSERT INTO remote_job_intent_events(intent_id,event) VALUES(r,'cancelled');
    -- MUTATION: ordinary read claim cannot bypass lane constraint.
    BEGIN
      UPDATE remote_job_intents SET state='claimed',dispatch_id=gen_random_uuid(),claimed_at=now(),lease_expires_at=now()+interval '120 seconds',managed_session_id='10000000-0000-4000-8000-000000000009' WHERE id=m;
      RAISE EXCEPTION 'Read lane bypassed mutation';
    EXCEPTION WHEN check_violation THEN NULL; END;
    UPDATE remote_job_intents SET state='claimed',mutation_managed=true,dispatch_id=gen_random_uuid(),claimed_at=now(),lease_expires_at=now()+interval '120 seconds',managed_session_id='10000000-0000-4000-8000-000000000009' WHERE id=m;
    INSERT INTO remote_job_intent_events(intent_id,event) VALUES(m,'claimed');
    UPDATE remote_job_intents SET mutation_commit_at=clock_timestamp() WHERE id=m;
    INSERT INTO remote_job_intent_events(intent_id,event) VALUES(m,'mutation_commit_authorized');
    UPDATE remote_job_intents SET state='succeeded',receipt='{"state":"succeeded","exit_code":0,"stdout":"","stderr":"","truncated":false}',receipt_digest=repeat('b',64),finished_at=clock_timestamp() WHERE id=m;
    INSERT INTO remote_job_intent_events(intent_id,event) VALUES(m,'succeeded');
    -- PROCESS: claim, GO, two-stream append, terminal receipt.
    UPDATE remote_job_intents SET state='claimed',process_managed=true,dispatch_id=gen_random_uuid(),claimed_at=now(),lease_expires_at=now()+interval '120 seconds',managed_session_id='10000000-0000-4000-8000-000000000009' WHERE id IN (p,u);
    INSERT INTO remote_job_intent_events(intent_id,event) VALUES(p,'claimed'),(u,'claimed');
    BEGIN
        UPDATE remote_job_intents SET process_observed_stdout='early' WHERE id=p;
        RAISE EXCEPTION 'Output before GO accepted';
    EXCEPTION WHEN check_violation OR raise_exception THEN
        IF SQLERRM='Output before GO accepted' THEN RAISE; END IF;
    END;
    UPDATE remote_job_intents SET process_authorized_at=clock_timestamp() WHERE id=p;
    INSERT INTO remote_job_intent_events(intent_id,event) VALUES(p,'process_authorized');
    UPDATE remote_job_intents SET process_observed_stdout='abcd',process_observed_stderr='سلام' WHERE id=p;
    BEGIN
        UPDATE remote_job_intents SET process_observed_stdout=process_observed_stdout||'12345' WHERE id=p;
        RAISE EXCEPTION 'Output limit bypassed';
    EXCEPTION WHEN check_violation THEN NULL; END;
    BEGIN
        UPDATE remote_job_intents SET state='succeeded',receipt='{"state":"succeeded","exit_code":0,"stdout":"wrong","stderr":"سلام","truncated":false}',receipt_digest=repeat('c',64),finished_at=clock_timestamp() WHERE id=p;
        RAISE EXCEPTION 'Mismatched receipt accepted';
    EXCEPTION WHEN check_violation THEN NULL; END;
    UPDATE remote_job_intents SET state='failed',receipt='{"state":"failed","exit_code":2,"stdout":"abcd","stderr":"سلام","truncated":false}',receipt_digest=repeat('c',64),finished_at=clock_timestamp() WHERE id=p;
    INSERT INTO remote_job_intent_events(intent_id,event) VALUES(p,'failed');
    UPDATE remote_job_intents SET state='unknown',finished_at=clock_timestamp() WHERE id=u;
    INSERT INTO remote_job_intent_events(intent_id,event) VALUES(u,'unknown');
    -- Test privilege errors independently of CHECK constraints (even zero-row
    -- operations must be rejected); privilege checks are not data validation.
    FOREACH stmt IN ARRAY ARRAY[
      'SELECT password FROM users','SELECT secret_hash FROM api_tokens','SELECT secret_hash FROM oauth_clients',
      'SELECT token_digest FROM device_credentials','SELECT * FROM oauth_authorization_codes','SELECT * FROM oauth_refresh_tokens',
      'SELECT * FROM mcp_pilot_credentials','SELECT * FROM migrations','SELECT * FROM request_quota_policies',
      'UPDATE users SET email_verified_at=NULL WHERE false','UPDATE devices SET connection_generation=0 WHERE false',
      'UPDATE workspace_grants SET capability=''execute'' WHERE false','UPDATE workspace_device_bindings SET requested_root=''/'' WHERE false',
      'UPDATE project_memberships SET role=''owner'' WHERE false','UPDATE organization_memberships SET role=''owner'' WHERE false',
      'UPDATE project_machine_context SET environment=''development'' WHERE false',
      'UPDATE mcp_local_account_bindings SET can_request_process=true WHERE false',
      'UPDATE oauth_grants SET scopes=''[]'' WHERE false','UPDATE api_tokens SET expires_at=now() WHERE false',
      'UPDATE oauth_clients SET kind=''public'' WHERE false',
      'UPDATE remote_job_intents SET actor_id=2 WHERE false','UPDATE remote_job_intents SET operation=''{}'' WHERE false',
      'UPDATE remote_job_intents SET process_oauth_grant_id=2 WHERE false',
      'UPDATE remote_job_intents SET process_control_request=''stop'' WHERE false',
      'UPDATE remote_job_intents SET cancel_requested_at=now() WHERE false',
      'INSERT INTO remote_job_intents DEFAULT VALUES','DELETE FROM remote_job_intents WHERE false',
      'SELECT * FROM remote_job_intent_events','UPDATE remote_job_intent_events SET event=''failed'' WHERE false',
      'DELETE FROM remote_job_intent_events WHERE false','CREATE TABLE public.qa_forbidden(id int)',
      'ALTER TABLE remote_job_intents DISABLE TRIGGER ALL'
    ] LOOP
        BEGIN EXECUTE stmt; RAISE EXCEPTION 'Forbidden statement succeeded: %',stmt;
        EXCEPTION WHEN insufficient_privilege THEN NULL; END;
    END LOOP;
END
$test$;
COMMIT;
-- Check committed transitions as owner, without widening the execution role.
DO $test$
BEGIN
    IF (SELECT count(*) FROM remote_job_intents WHERE id::text LIKE '30000000-%' AND state IN ('succeeded','failed','unknown'))<>3
      OR (SELECT count(*) FROM remote_job_intent_events WHERE intent_id::text LIKE '30000000-%')<>11
    THEN RAISE EXCEPTION 'Operational state or audit lost'; END IF;
END
$test$;
CREATE TABLE qa_after_jobs AS SELECT to_jsonb(j) AS body FROM remote_job_intents j;
CREATE TABLE qa_after_events AS SELECT to_jsonb(e) AS body FROM remote_job_intent_events e;
SELECT 'PASS: six historical states; read/mutation/process transitions; OAuth locks; 32 privilege denials; output/receipt constraints';
