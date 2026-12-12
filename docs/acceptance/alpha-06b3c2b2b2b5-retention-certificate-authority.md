# ALPHA-06B.3c.2b.2b.2b.5 — Restricted retention and certificate management

Disposable QA on joolio-dev. No production activation.

## Reproduce

```sh
bash deploy/scripts/test-restricted-application-staging.sh
ROXI_QA_INTEGRATED=1 ROXI_QA_COMBINED=1 ROXI_QA_INGRESS=1 ROXI_QA_NETWORK=1 ROXI_QA_JOB_IPC=1 bash crates/roxi-agent/tests/fixtures/sandbox/run_developer.sh --restricted-managed mixed_ipc
```

The two fixed-port harnesses must run sequentially. A per-user flock
prevents overlapping stages before resources are allocated. This is
not an application job-admission lock. The overlapping run was rejected
by the private-backend-port check; the new lock's collision test passed.

## Database-enforced authority

The restricted Scheduler has no table/column/sequence grant on the
application data. Five argument-free, fixed SQL routines provide only
session timeout, credential/challenge/abandoned enrollment retention,
observation retention, Google replay retention and expired lease
transition plus atomic unknown audit. The routines use a single server
clock cutoff per call, UTC, schema-qualified relations, fixed
pg_catalog/pg_temp search_path, exact scheduler session_user and
SECURITY DEFINER owned by the unprivileged trusted QA schema owner
roxi_test. No PUBLIC EXECUTE or grant option. No caller-supplied SQL,
cutoff, target, status or event. No separate audit insert authority.
Expired credentials with open sessions are retained until those
sessions close, preventing the existing FK cascade from deleting
open-session evidence.

The native Rust actions use the routines only in the explicitly
restricted QA Scheduler mode. A function error fails closed, not a
fallback to direct SQL. Existing ordinary deployments remain unchanged.
The role matrix revoke removes routine EXECUTE and regrant restores the
exact original grants. The catalog checks ownership, security definer,
fixed settings, role grants and absence of PUBLIC/grant option.

## Application acceptance

- Full native application harness passed, 47 migrations, 65 SQLSTATE
  42501 probes (36 previous plus 29 new), actual login/consent/PKCE,
  refresh/revocation, queue probe and 15 existing evidence groups.
- Direct DELETE against populated retention tables, direct session/job
  update, audit insert and reads were denied. Web/MCP/Worker could not
  execute any of the five routines. Web could not rewrite CSR digest,
  approval scope/creation timestamp or insert revocation timestamp.
- Actual Scheduler commands deleted eligible rows and kept fresh
  challenges, credentials, observations, Google replay, approved and
  consumed enrollments, live session and unexpired claimed lease.
  Repeat calls returned zero and produced only one unknown audit.
- An expired/revoked credential with an intentionally seeded open
  session was retained. After the session became stale and was closed
  by the routine, credential deletion and closed-session cascade
  occurred as expected. Actual owner device/profile revocation passed.
- Drained application role retirement denied all four logins and
  preserved exact job/event/quota content. Non-QA library compile
  passed.

## Combined topology acceptance

- Web's certificate approval grant now permits only the exact INSERT
  columns and expires_at/approved_by/consumed_at updates. Revocation
  insert cannot supply a timestamp or reason override.
- Real HTTPS signed CSR approval through Caddy returned 403 for the
  other account, 302 for its owner and 409 for duplicate approval.
  A subsequent renewal approval succeeded. Live pin revocation
  returned 404 for the other account, 302 for its owner, and 404 for
  repeated revocation. Current pin, pending approval, outstanding
  challenge, credentials and active session were invalidated, with
  the exact operator revocation audit and rejection of the old session.
- The previous IPC Read/Mutation and Claim-to-GO revocation regression
  passed again with all eight namespaces and seven restricted login
  identities. Worker/Scheduler probes passed. Five-role revoke/regrant
  restored exact ACLs including routine EXECUTE and retained exact
  job/event/quota content for five job rows. 7264 effective
  relation/column/sequence/routine checks passed.
- Final sequential application and combined harness exit 0
  (160.65 seconds total). Disposable containers, secrets and listeners
  were removed. The certificate fixture reuses each user's own
  authenticated private session after the initial repeated-login
  fixture hit the real rate limiter. No throttle or authorization
  policy was bypassed. The old-credential open-session fixture
  initially hit the one-active-credential constraint; using an
  already revoked old credential preserved the real constraint.

## Scope and compatibility

These are QA-specific grants and routines, not deployed production
migrations or production role installation. The Scheduler binary and
its restricted routine grant contract must be deployed together; an
older Scheduler using direct SQL would be denied by this ACL. The
existing compatible Web/MCP rollback is distinct from this Scheduler
contract, and production mixed-release activation/rollback is not
approved. The schema owner remains trusted; this does not implement
tenant RLS for all application roles. Further management-route
authorization and remaining active-job fault/fairness/mixed-release
gates remain open.
