-- Only the isolated staged cluster. No production service role is changed.
\set ON_ERROR_STOP on
SELECT current_database()='roxi_remote_commander_operational_qa'
 AND current_setting('listen_addresses')='127.0.0.1'
 AND current_setting('port')='55440' AND inet_server_addr() IS NULL AS correct_db \gset
\if :correct_db
\else
\quit 2
\endif
BEGIN;
SET LOCAL lock_timeout='3s';
SET LOCAL statement_timeout='20s';
REVOKE CREATE ON SCHEMA public FROM PUBLIC;
-- Explicit role creation is done by the isolated harness; no membership links.
GRANT USAGE ON SCHEMA public TO roxi_qa_issuer,roxi_qa_gateway;
GRANT SELECT (id,email_verified_at) ON users TO roxi_qa_issuer,roxi_qa_gateway;
GRANT SELECT (organization_id,user_id) ON organization_memberships TO roxi_qa_issuer,roxi_qa_gateway;
GRANT SELECT (id,organization_id,user_id,revoked_at) ON agent_profiles TO roxi_qa_issuer,roxi_qa_gateway;
GRANT SELECT (id,organization_id,profile_id,connection_generation,revoked_at,public_key) ON devices TO roxi_qa_issuer;
GRANT SELECT (id,organization_id,profile_id,connection_generation,revoked_at) ON devices TO roxi_qa_gateway;
GRANT UPDATE (connection_generation) ON devices TO roxi_qa_issuer,roxi_qa_gateway;
-- Already created by operational grant script. No identity-column updates.
GRANT UPDATE (roxi_operational_lock_guard) ON users,organization_memberships,agent_profiles TO roxi_qa_issuer,roxi_qa_gateway;
GRANT SELECT (id,device_id,organization_id,token_digest,expires_at,revoked_at,certificate_fingerprint) ON device_credentials TO roxi_qa_issuer,roxi_qa_gateway;
GRANT SELECT (fingerprint,organization_id,device_id,not_after,revoked_at) ON device_certificate_pins TO roxi_qa_issuer,roxi_qa_gateway;
GRANT SELECT (id,organization_id,device_id,credential_id,generation,certificate_fingerprint,closed_at,last_seen_at,last_sequence) ON device_sessions TO roxi_qa_gateway;
GRANT INSERT (organization_id,device_id,credential_id,generation,certificate_fingerprint) ON device_sessions TO roxi_qa_gateway;
GRANT UPDATE (closed_at,close_reason,last_seen_at,last_sequence) ON device_sessions TO roxi_qa_gateway;
GRANT SELECT (id,device_id,closed_at,credential_id,certificate_fingerprint,organization_id) ON device_sessions TO roxi_qa_issuer;
GRANT UPDATE (closed_at,close_reason) ON device_sessions TO roxi_qa_issuer;
GRANT INSERT (organization_id,device_id,token_digest,expires_at,certificate_fingerprint) ON device_credentials TO roxi_qa_issuer;
GRANT UPDATE (revoked_at) ON device_credentials TO roxi_qa_issuer;
GRANT INSERT (fingerprint,organization_id,device_id,not_after) ON device_certificate_pins TO roxi_qa_issuer;
GRANT UPDATE (revoked_at) ON device_certificate_pins TO roxi_qa_issuer;
GRANT SELECT (id,device_id,nonce,expires_at,consumed_at,created_at,certificate_fingerprint,attempts) ON device_auth_challenges TO roxi_qa_issuer;
GRANT INSERT (device_id,nonce,expires_at,certificate_fingerprint) ON device_auth_challenges TO roxi_qa_issuer;
GRANT UPDATE (consumed_at,attempts) ON device_auth_challenges TO roxi_qa_issuer;
GRANT SELECT (request_id,organization_id,device_id,approved_by,csr_digest,previous_fingerprint,consumed_at,expires_at) ON device_certificate_approvals TO roxi_qa_issuer;
GRANT UPDATE (consumed_at) ON device_certificate_approvals TO roxi_qa_issuer;
GRANT SELECT (request_id,organization_id,device_id,csr_digest,previous_fingerprint,fingerprint,certificate_hex,certificate_chain,not_after,issued_at) ON device_certificate_issuances TO roxi_qa_issuer;
GRANT INSERT (request_id,organization_id,device_id,csr_digest,previous_fingerprint,fingerprint,public_key_digest,certificate_hex,certificate_chain,not_after,issuance_reason) ON device_certificate_issuances TO roxi_qa_issuer;
COMMIT;
