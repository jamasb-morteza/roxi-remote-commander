SELECT
 (SELECT count(*) FROM device_auth_challenges WHERE nonce=repeat('a',64))=0
 AND (SELECT count(*) FROM device_auth_challenges WHERE nonce=repeat('b',64))=1
 AND (SELECT count(*) FROM device_credentials WHERE token_digest IN (repeat('1',64),repeat('2',64)))=0
 AND (SELECT count(*) FROM device_credentials WHERE token_digest=repeat('3',64))=1
 AND (SELECT count(*) FROM device_credentials WHERE revoked_at IS NULL)=1
 AND (SELECT count(*) FROM device_enrollments WHERE display_name='qa-prune-abandoned')=0
 AND (SELECT count(*) FROM device_enrollments WHERE display_name IN ('qa-keep-fresh','qa-keep-consumed','qa-keep-approved'))=3
 AND (SELECT count(*) FROM device_resource_samples WHERE sample_id='00000000-0000-4000-8000-000000000001')=0
 AND (SELECT count(*) FROM device_resource_samples WHERE sample_id='00000000-0000-4000-8000-000000000002')=1
 AND (SELECT count(*) FROM google_login_replays WHERE nonce='qa-prune-google')=0
 AND (SELECT count(*) FROM google_login_replays WHERE nonce='qa-keep-google')=1
 AND (SELECT count(*) FROM qa_application_evidence WHERE login_role='roxi_qa_scheduler' AND event='DELETE:device_credentials')=2
 AND (SELECT count(*) FROM qa_application_evidence WHERE login_role='roxi_qa_scheduler' AND event='DELETE:device_enrollments')=1
 AND (SELECT count(*) FROM qa_application_evidence WHERE login_role='roxi_qa_scheduler' AND event='DELETE:device_resource_samples')=1
 AND (SELECT count(*) FROM qa_application_evidence WHERE login_role='roxi_qa_scheduler' AND event='DELETE:google_login_replays')=1;
