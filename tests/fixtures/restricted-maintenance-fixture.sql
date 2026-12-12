-- Owner-only setup for the existing disposable staging cluster.
-- Every retention predicate has both positive and negative witnesses.
INSERT INTO device_auth_challenges(device_id,nonce,expires_at)
SELECT id,repeat('b',64),clock_timestamp()+interval '10 minutes' FROM devices;
INSERT INTO device_credentials(organization_id,device_id,token_digest,expires_at,revoked_at)
SELECT organization_id,id,repeat(v.digest,64),clock_timestamp()+v.expiry,clock_timestamp()+v.revoked
FROM devices CROSS JOIN (VALUES
 ('1',interval '-8 days',interval '-1 day'),
 ('2',interval '1 day',interval '-8 days'),
 ('3',interval '-6 days',interval '-6 days')
) v(digest,expiry,revoked);
INSERT INTO device_enrollments(display_name,public_key,public_key_fingerprint,code_digest,claim_digest,expires_at,consumed_at)
VALUES
 ('qa-prune-abandoned',repeat('a',64),repeat('a',64),repeat('4',64),repeat('5',64),clock_timestamp()-interval '2 days',NULL),
 ('qa-keep-fresh',repeat('b',64),repeat('b',64),repeat('6',64),repeat('7',64),clock_timestamp()+interval '1 day',NULL),
 ('qa-keep-consumed',repeat('c',64),repeat('c',64),repeat('8',64),repeat('9',64),clock_timestamp()-interval '2 days',clock_timestamp()-interval '2 days');
INSERT INTO device_enrollments(display_name,public_key,public_key_fingerprint,code_digest,claim_digest,organization_id,approved_by,approved_at,expires_at)
SELECT 'qa-keep-approved',repeat('d',64),repeat('d',64),repeat('a',64),repeat('b',64),organization_id,user_id,clock_timestamp()-interval '3 days',clock_timestamp()-interval '2 days'
FROM organization_memberships WHERE role='owner' ORDER BY organization_id LIMIT 1;
INSERT INTO device_resource_samples(organization_id,device_id,sample_id,observed_at_ms,payload,received_at)
SELECT organization_id,id,v.sample_id,1,'{}',clock_timestamp()+v.age
FROM devices CROSS JOIN (VALUES
 ('00000000-0000-4000-8000-000000000001'::uuid,interval '-8 days'),
 ('00000000-0000-4000-8000-000000000002'::uuid,interval '-6 days')
) v(sample_id,age);
INSERT INTO google_login_replays(nonce,expires_at) VALUES
 ('qa-prune-google',clock_timestamp()-interval '1 minute'),
 ('qa-keep-google',clock_timestamp()+interval '10 minutes');
