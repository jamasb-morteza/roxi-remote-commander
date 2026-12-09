-- Only disposable QA fixture. Actual domain DDL comes from the Rust migrations.
INSERT INTO users(id,email_verified_at) VALUES(1,clock_timestamp());
INSERT INTO organizations(id,name) VALUES('10000000-0000-4000-8000-000000000001','Fixture');
INSERT INTO organization_memberships(organization_id,user_id,role) VALUES('10000000-0000-4000-8000-000000000001',1,'owner');
INSERT INTO agent_installations(id,organization_id,reported_installation_id) VALUES('10000000-0000-4000-8000-000000000002','10000000-0000-4000-8000-000000000001',gen_random_uuid());
INSERT INTO agent_profiles(id,organization_id,installation_id,user_id,display_name) VALUES('10000000-0000-4000-8000-000000000003','10000000-0000-4000-8000-000000000001','10000000-0000-4000-8000-000000000002',1,'Fixture');
INSERT INTO devices(id,organization_id,profile_id,display_name,public_key,public_key_fingerprint,connection_generation) VALUES('10000000-0000-4000-8000-000000000004','10000000-0000-4000-8000-000000000001','10000000-0000-4000-8000-000000000003','Fixture',repeat('a',64),repeat('b',64),1);
INSERT INTO projects(id,organization_id,name) VALUES('10000000-0000-4000-8000-000000000005','10000000-0000-4000-8000-000000000001','Fixture');
INSERT INTO project_memberships(organization_id,project_id,user_id,role) VALUES('10000000-0000-4000-8000-000000000001','10000000-0000-4000-8000-000000000005',1,'owner');
INSERT INTO workspaces(id,organization_id,project_id,name) VALUES('10000000-0000-4000-8000-000000000006','10000000-0000-4000-8000-000000000001','10000000-0000-4000-8000-000000000005','Fixture');
INSERT INTO workspace_device_bindings(id,organization_id,project_id,workspace_id,device_id,requested_root) VALUES('10000000-0000-4000-8000-000000000007','10000000-0000-4000-8000-000000000001','10000000-0000-4000-8000-000000000005','10000000-0000-4000-8000-000000000006','10000000-0000-4000-8000-000000000004','/qa-only');
INSERT INTO workspace_grants(organization_id,project_id,binding_id,user_id,capability) VALUES('10000000-0000-4000-8000-000000000001','10000000-0000-4000-8000-000000000005','10000000-0000-4000-8000-000000000007',1,'read');
INSERT INTO device_certificate_pins(fingerprint,organization_id,device_id,not_after) VALUES(repeat('c',64),'10000000-0000-4000-8000-000000000001','10000000-0000-4000-8000-000000000004',extract(epoch from now()+interval '1 day')::bigint);
INSERT INTO device_credentials(id,organization_id,device_id,token_digest,expires_at,certificate_fingerprint) VALUES('10000000-0000-4000-8000-000000000008','10000000-0000-4000-8000-000000000001','10000000-0000-4000-8000-000000000004',repeat('d',64),now()+interval '5 minutes',repeat('c',64));
INSERT INTO device_sessions(id,organization_id,device_id,credential_id,generation,certificate_fingerprint) VALUES('10000000-0000-4000-8000-000000000009','10000000-0000-4000-8000-000000000001','10000000-0000-4000-8000-000000000004','10000000-0000-4000-8000-000000000008',1,repeat('c',64));
INSERT INTO remote_job_intents(organization_id,project_id,binding_id,device_id,actor_id,request_id,operation_digest,operation,state,dispatch_id,claimed_at,lease_expires_at,finished_at,receipt,receipt_digest)
SELECT '10000000-0000-4000-8000-000000000001','10000000-0000-4000-8000-000000000005','10000000-0000-4000-8000-000000000007','10000000-0000-4000-8000-000000000004',1,gen_random_uuid(),repeat('e',64),'{"kind":"read_file","path":"fixture.txt"}',state,
    CASE WHEN state IN ('claimed','succeeded','failed','unknown') THEN gen_random_uuid() END,
    CASE WHEN state IN ('claimed','succeeded','failed','unknown') THEN now() END,
    CASE WHEN state IN ('claimed','succeeded','failed','unknown') THEN now()+interval '2 minutes' END,
    CASE WHEN state IN ('cancelled','succeeded','failed','unknown') THEN now() END,
    CASE WHEN state IN ('succeeded','failed') THEN '{"fixture":true}'::jsonb END,
    CASE WHEN state IN ('succeeded','failed') THEN repeat('f',64) END
FROM unnest(ARRAY['pending_approval','cancelled','claimed','succeeded','failed','unknown']) state;
CREATE TABLE qa_legacy_job_snapshot AS SELECT to_jsonb(j) AS body FROM remote_job_intents j;
INSERT INTO remote_job_intent_events(intent_id,event) SELECT id,'created' FROM remote_job_intents;
