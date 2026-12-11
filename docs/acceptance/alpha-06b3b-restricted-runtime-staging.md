# ALPHA-06B.3b — Restricted runtime staging

Accepted for the isolated QA transport topology, not production activation.

## Full schema and separate connections

The explicit qa-restricted-runtime feature and disposable PostgreSQL 18 cluster on loopback port 55440 are required. The stage harness creates four independent password-authenticated roles with randomly generated passwords, runs the actual Laravel migration CLI including the provisional OAuth and API-token packages (47 migrations), applies reviewed column grants, and destroys the isolated database and cluster after each run. The normal testing URL allowlist remains unchanged except for this explicit feature and exact staging target.

The migration/fixture/MCP web application uses the schema owner roxi_test. The native HTTPS issuer uses roxi_qa_issuer; the mTLS listener uses roxi_qa_gateway; authenticated managed Read/Mutation/Process actions use roxi_operational_transport via a scoped named Laravel database connection. The operational connection cannot read device bearer digests or OAuth hashes, modify workspace grants, or insert jobs. Issuer and Gateway can read device bearer digests as required by their existing authentication SQL; neither may access job records or OAuth hashes. The issuer may consume certificate approvals but cannot create them. A credential revocation trigger initially failed because it needed SELECT on device_sessions. The fix grants only credential_id, certificate_fingerprint and organization_id in addition to the pre-existing required session columns.

The QA listener checks its actual role and database before accepting connections. Database-side evidence triggers require the actual session_user to match the issuer, gateway or job role for certificate issuance, credential issuance, session creation, claims, release boundaries, output and receipt writes. No job write may silently fall back to the schema owner. These QA triggers record role and event only; they are not production migrations.

## Actual acceptance

On joolio-dev, five real end-to-end scenarios passed with full provider/framework migrations and PostgreSQL login-role evidence:

- executable_live: actual Make/GCC build and test in rootless Podman, OAuth admission, approved GO, live output, receipt, restart/reconcile.
- executable_loss: real output ACK loss and durable 10000-byte output plus UTF-8 stderr reconciliation.
- mixed_read: independent read workload while revoked process authority prevents GO.
- mixed_mutation: independent native directory mutation while revoked process authority prevents GO.
- executable_legacy: build the real older Agent from git archive of 8e03e4a (no worktree), start it against the current restricted Hub; it rejects the executable recipe before claim. Replace with current Agent, approve and execute the same pending job; exactly one claim and terminal receipt. This does not claim downgrade compatibility with a newer SQLite journal or old Hub binary.

Each scenario verified issuer/gateway/job login identities and successful role-specific writes. The initial issuer trigger privilege failure was diagnosed and corrected, and all final scenarios passed. The mixed-version run also verified exact job/audit content digests before and after the drained job-role NOLOGIN/revoke rollback and confirmed the independent Gateway still reads its own session data. Existing ALPHA-06B.3a isolated SQL upgrade/rollback matrix passed again.

Reproduce:

    export PATH="$HOME/.cargo/bin:$PATH"
    bash crates/roxi-agent/tests/fixtures/sandbox/run_developer.sh --restricted-managed executable_live executable_loss mixed_read mixed_mutation
    bash deploy/scripts/test-restricted-mixed-version.sh

## Remaining gates

The staged listener and separate pools are in the same test application process. This does not yet separate production service credentials into independent OS service processes; the web/MCP fixture still has schema-owner privileges. No production config, role, migration, service restart or release was performed. A full live service deployment/rollback and independent restricted web/worker/scheduler identity review remain open, as do the other mixed-version combinations, resource/fairness soak, external/off-host acceptance and production enablement. Keep the ordinary Gateway and Runner production dispatch disabled. The previous grouped upgrade/backup restore rehearsal (ALPHA-06B.3a) is distinct from this full-schema fresh migration acceptance.

Final regressions: one default-build database guard unit test and 11 OAuth-enabled protocol/admission/disabled-provider tests passed. Rust formatting and git diff --check passed.
