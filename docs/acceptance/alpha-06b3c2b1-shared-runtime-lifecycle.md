# ALPHA-06B.3c.2b.1 — Shared restricted runtime lifecycle

Accepted scope: disposable shared PostgreSQL staging, not production
deployment. The parent ALPHA-06B.3c.2b remains open.

## Reproduce

```sh
ROXI_QA_INTEGRATED=1 bash crates/roxi-agent/tests/fixtures/sandbox/run_developer.sh --restricted-managed executable_live
ROXI_QA_INTEGRATED=1 bash crates/roxi-agent/tests/fixtures/sandbox/run_developer.sh --restricted-managed executable_git
ROXI_QA_INTEGRATED=1 bash deploy/scripts/test-restricted-mixed-version.sh
```

The same harness without the opt-in preserves the separate transport
acceptance modes. The opt-in is limited to executable_live, executable_git
and executable_legacy (no cross-process fault injection yet). The stage
creates a disposable PostgreSQL 18 cluster on loopback 55440, uses actual
framework/provider migrations, explicit ACL scripts, private role
credential files, and separate native TLS listener processes for Web,
MCP, Issuer and Gateway. Worker and Scheduler run real CLI subprocesses.
The Gateway holds distinct gateway and operational-job connection pools.
No root signing key is supplied to the online Issuer.

## Observed results

- All 47 migrations passed. Four independent listener PIDs and two native
  CLI roles used seven distinct restricted database login roles.
- Actual HTTPS local login and consent followed by S256 PKCE exchange
  through the Web listener. The MCP request went over the separate TLS
  listener using the resulting fixture OAuth token.
- Real managed certificate issuance and credential exchange, mTLS gateway
  sessions, executable admission/replay, signed claim and GO, explicit
  local approval, output and receipt, exact quota and restart/reconciliation.
- Both Make/GCC build/test and Git log workloads completed in the real
  rootless offline developer sandbox. No workspace write or occupied
  sandbox slot remained.
- Real archived Agent revision 8e03e4a rejected the newer executable
  offer before claim. The current Agent completed the same pending job.
  Independent MCP HTTPS get_job_result and both output streams matched
  the verified local receipt. This is Agent upgrade acceptance, not Hub
  binary downgrade or opening a new journal with an old Agent.
- PostgreSQL session_user evidence independently enforced Web OAuth
  grant / queue insert, MCP process request, Issuer issuance and
  credentials, Gateway session creation, operational claim/GO/output/
  receipt, Worker queue update/delete, and Scheduler challenge expiry.
- Five-role drained revoke/regrant preserved exact explicit ACLs
  (relation, column, sequence, routine, schema and database) and exact
  committed job/event/quota content; the roles were retired again.
  Generated lock guards are retained and validated before regrant.
- The previous failure after signed GO was traced to an owner-controlled
  runtime parent mode 0711 on joolio-dev. The Agent now accepts
  search-only access for other users on the owned non-symlink parent.
  Reading/writing by other users is rejected. The actual slot directory
  remains 0700 and slot files remain private, with original crash fencing.
  Both admission regression tests passed. No host permission was changed.

The earlier four-role host application suite (including 24 SQLSTATE
42501 denials, token refresh/revocation and restart) and the separate
restricted transport executable_git regression also passed.

## Remaining boundaries

This is native same-UID process integration, not the combined rootless
OS isolation topology. ALPHA-06B.3c.2a already proves application-only
container isolation, but it is not yet combined with this transport
fixture. Gateway and jobs are not separate OS processes; the two roles
share Gateway's process. Web/MCP backend path splitting is tested over
private HTTPS, not a production ingress. Network isolation, distinct
transport credential mounts, actual service binary downgrade, broader
ACL/route and retention fixtures and off-host acceptance remain open.
The owner fixture sets up accounts, enrollment, approvals, workspace
bindings and operator OAuth admission; that is not proof of restricted
operator provisioning. Worker and Scheduler are scoped CLI probes,
not full concurrent long-running transport load. Existing protected
production gates remain unchanged.

No production service, database or systemd unit was modified.
