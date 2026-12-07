# PostgreSQL model — proposed, no migrations executed

Use UUID primary keys and UTC timestamptz; explicit organization scoping in every tenant-owned table. PostgreSQL is authoritative for server-side job/approval state; SQLite journal is local to the agent. Use existing Laravel users table after inspecting actual key type. The following is a logical model, not an applied schema.

| Table | Core fields / constraints |
|---|---|
| organizations | id, name, created_at |
| organization_memberships | organization_id, user_id, role; unique organization/user |
| devices | id, organization_id, display_name, public_key_fingerprint, policy_revision, connection_generation, revoked_at; unique organization/id |
| device_enrollments | id, organization_id, initiator_user_id, secret_digest, key_fingerprint, expiry, consumed_at, approved_by; one-use transactional consume |
| device_credentials | id, organization_id, device_id, fingerprint, valid_from, expires_at, revoked_at; no private key stored centrally |
| device_sessions | id, organization_id, device_id, generation, connected_at, last_seen_at, closed_at; unique device/generation, at most one active session |
| device_policies | organization_id, device_id, revision, capabilities, rules, created_by; unique device/revision |
| client_grants | id, organization_id, user_id, issuer, subject, client_id, scopes, revoked_at; never store raw bearer token |
| approvals | id, organization_id, device_id, actor_id, operation_digest, policy_revision, expires_at, decision, decided_by, consumed_at |
| remote_jobs | id, organization_id, device_id, actor_id, approval_id, tool_name, operation_digest, encrypted_payload_ref, idempotency_key, state, deadline, revision, lease_generation, lease_expires_at; unique actor/device/idempotency_key within tenant |
| job_outbox | id, organization_id, job_id, event_type, available_at, published_at, attempts; transactional with job creation |
| job_events | organization_id, job_id, event_sequence, event_type, state, created_at; unique job/sequence |
| job_output_chunks | organization_id, job_id, sequence, stream, payload_ref, byte_count, created_at; unique job/sequence; retention separate from audit |
| job_receipts | organization_id, job_id, device_id, operation_digest, terminal_state, receipt_digest, received_at; unique job, immutable terminal receipt |
| audit_events | id, organization_id, actor_id, device_id, job_id, action, result_code, correlation_id, created_at; metadata only |

Tenant isolation: composite foreign keys (organization_id, device_id/job_id) reference matching tenant keys; no naked cross-tenant FK. Enforce scoped query builders and add RLS only after transaction-bound identity and pooled-connection reset tests. Non-user actors must use explicit service identity; no default superuser bypass. Job dispatch indexes: (organization_id, device_id, state, deadline), partial pending outbox index, lease expiry index. Output index by job/sequence. Audit index by tenant/created_at. Device offline state is derived from session state, not a second conflicting source of truth.

Local SQLite journal: jobs (job_id unique, operation_digest, local state, execution identity, policy revision, acceptance/start/terminal evidence), output chunks (job_id, sequence unique), acknowledged cursor. Durable transaction before side effect; preserve Unknown on ambiguous crash. No raw bearer tokens in journal. Use file ownership permissions, bounded retention and explicit cleanup only after terminal receipt acknowledgment.

RC-03 creates isolated dev/test PostgreSQL databases; RC-04 onward implements migrations and model tests. Do not run these designs against any existing customer database.

## RC-04D implemented scope extension
Project and workspace membership is now represented by projects, project_memberships, workspaces, workspace_device_bindings, workspace_grants. Composite tenant/project foreign keys and membership cascades are applied in development. Existing organization-scoped devices are enrollment identities for now, not a physical host/profile model. Binding/grant records are requests only, never active execution authorization. Future job/approval/output/credential migrations must use the explicit project/binding scope and profile model (ADR-0004). See docs/security/rc-04d-project-workspaces.md for evidence and limits.

## RC-04E implemented account profile extension
`agent_installations` is an organization-scoped grouping of the reported random installation UUID, not attested physical host identity. `agent_profiles` binds account and installation, with one active row per organization/install/user. `devices.profile_id` uniquely links independent enrolled key identity to a profile through a composite tenant FK. Legacy rows remain separate. Profile revocation fences the matching device only; removal of organization membership revokes that account's profiles and invalidates approved pending enrollments. Future credentials/sessions must derive the account/profile/device scope from verified identity and reject revoked or removed memberships, never from a reported host identifier. See docs/security/rc-04e-account-profiles.md.
