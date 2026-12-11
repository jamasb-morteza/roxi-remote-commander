# ALPHA-06B.3a — Operational role and migration/rollback rehearsal

Status: accepted in isolated PostgreSQL 18 QA, not production readiness or activation.

## Authority boundary

- New QA-only NOLOGIN role roxi_operational_transport, with no membership, ownership, schema CREATE, superuser, bypass-RLS, replication or role administration privileges. Existing production roxi_transport is untouched.
- The grant matrix is explicit: column-level reads for device/session/profile, project/workspace authorization and the live originating OAuth grant. The OAuth token/client hashes, user password, credential digest, OAuth codes and refresh tokens are excluded.
- Generated constant virtual columns permit row locking without changing authority fields. Each guard's generated expression/type is checked. Only lifecycle fields in remote_job_intents can be updated; the role cannot insert or delete jobs, change their operation or actor, write requester cancellation/control fields, read or rewrite audit history, or change quota policy.
- Job rows are readable across the database by this trusted job-lane role; application session/organization/device checks and immutable operation constraints remain necessary. This is not RLS or protection against a compromised transport service issuing arbitrary permitted SQL.
- Effective ACLs, including PUBLIC privileges and grant options, are checked against the allowlist. Unexpected rights fail the grant transaction rather than silently accepting drift. Reapplication is idempotent.
- Both grant and revoke scripts require the named disposable QA database, Unix-socket-only listener, port 55439 and appropriate role configuration. They are intentionally not production installers.

## Verification on joolio-dev

Run:

    bash deploy/scripts/test-operational-transport-upgrade.sh

The harness creates and tears down its own private PostgreSQL 18 cluster. It uses exact static domain migration SQL from the repository. Framework users/migrations and upstream OAuth tables use minimal matching fixtures; this does not exercise the application migration runner or complete provider migrations.

- Six pre-existing historical jobs and their audit records are preserved during forward migration.
- Injected failure immediately before the grouped migration commit rolls back schema changes and preserves the original rows.
- A real pre-upgrade custom-format archive is restored into a separate database, where the six historical rows and old schema are checked.
- The 38 SQL shapes extracted from managed read/mutation/process and live OAuth origin actions pass EXPLAIN under the restricted role, before and after rollback/regrant. This tests query planning and permission compatibility, not execution of every application action.
- Matching authority rows and actual row locks, read claim/cancel, mutation claim/commit/receipt, executable claim/GO/output/receipt, unknown transition, output budget and receipt constraints are exercised through SQL. These are database fixtures, not a new end-to-end Rust Gateway/Runner execution.
- 32 forbidden SQL operations are rejected with insufficient_privilege. An injected token-hash grant causes the complete grant transaction to roll back.
- Independent connections demonstrate that OAuth revocation waits for the live-origin row lock; after commit the origin check no longer succeeds.
- Revoke/regrant preserves exact job and event history, removes operational privileges and leaves existing heartbeat-role permissions intact. Rollback here means privilege rollback with forward schema retained, not destructive migration downgrade.

Additional isolated regressions passed:

    bash deploy/scripts/test-managed-read-upgrade.sh
    bash deploy/scripts/test-request-quota-concurrency.sh
    bash deploy/scripts/test-local-mcp-grant-concurrency.sh

## Remaining gates

The role is deliberately not a LOGIN role or a complete issuer/Gateway runtime role. The actual Rust Gateway currently shares its database context with the test application; it has not been run as this new role. Before any production grant, stage a separate least-privilege runtime identity, verify complete provider/framework migrations and real authenticated end-to-end managed operations with those identities, exercise mixed-version binaries and rollback, and review database-wide job visibility and allowed direct SQL transitions. Full resource limits, load/fairness, off-host and external MCP acceptance remain separate gates. The production database, active service configuration and deployment were not modified.
