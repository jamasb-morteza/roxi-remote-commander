# ALPHA-06B.3c.1 — Restricted application identities and independent staging processes

Status: accepted for disposable local staging only, 2026-12-12. Parent
ALPHA-06B.3c remains open. Production deployment is not authorized by this test.

## Reproduce

On an unprivileged PostgreSQL 18 development host with the current built
frontend assets, OpenSSL, Python requests, and the pinned Rust dependencies:

```sh
bash deploy/scripts/test-restricted-application-staging.sh
```

The script initializes a fresh private cluster (loopback TCP 55444, private
Unix socket), applies all 47 framework/application/provider migrations as
the dedicated fixture owner, creates four non-owner login roles, applies
the explicit QA ACL, seeds disposable accounts/projects, and launches two
actual TLS HTTP processes on loopback 55445/55446. No production service,
database, installed unit, or certificate is used. The runtime entry point
requires the explicit QA feature, stage marker, role and exact database
target; it admits only role-specific commands. The native scheduler's
leading --no-interaction argument is explicitly recognized.

## Verified evidence

- Real HTTPS local login, browser cookies, consent, S256 PKCE exchange,
  refresh, revocation, rejection of old/revoked access tokens.
- Actual MCP resource server with a separate non-owner DB login:
  account-scoped discovery, denial of a second organization's project,
  pending read submission, exact request replay, result polling and cancel.
- Wrong service routes rejected. TLS is verified by the client using the
  disposable certificate. Web and MCP clients use separate cookie jars.
- Both private listeners restarted with different PIDs; the Web database
  session survived and the revoked MCP token remained invalid.
- Web enqueued native diagnostic job; native Worker consumed and deleted it,
  zero jobs and failed_jobs remained. Scheduler ran all five maintenance
  commands (expired lease, stale session and expired challenge each changed
  one row; observation and Google replay commands had no matching rows).
  Native schedule:run also succeeded for due tasks.
- 24 actual PostgreSQL denials verified SQLSTATE 42501, including password,
  device token digest, OAuth and membership authority mutation, quota limit,
  execution GO/receipt columns, worker remote jobs, audit deletion, DDL and
  migration deletion. An SQL typo or unavailable connection cannot pass.
- QA-only evidence triggers enforced session_user and recorded committed
  Web OAuth grant lifecycle and enqueue, MCP intent insert/cancel, Worker
  queue update/delete, and Scheduler timeout/challenge expiry/job expiry.
  The successful run had 11 distinct lane/event groups across all four roles.
- Drained both HTTP listeners, disabled all four logins, removed explicit
  column/table/sequence/schema/database/quota-function privileges, checked
  residual effective privileges and failed authentication for all four.
  Exact job, event and quota row digests were unchanged by rollback.

## Boundaries and remaining acceptance

This is role separation, not a fully isolated deployment. Processes run
under the same unprivileged Unix UID in a private temporary directory,
with individual DB passwords and application keys. Same-UID processes
are not a security boundary. The disposable launcher currently uses
environment assignments to env, which can briefly expose the fixture
credentials in process arguments. Production requires independent service
UIDs, protected per-service credentials with no secret-bearing argv, resource
limits, ingress routing, and independent issuer/gateway/operational transport
processes in the same staged topology.

The ACL is a trusted service-role matrix, not tenant RLS or a proof that
arbitrary SQL under a compromised service identity is safe. Requester roles
can update allowed state/control columns; database constraints and domain
actions remain necessary. The Web role's administrative/enrollment grants
need full route/column review before promotion. The native Worker proof is
for the diagnostic queue, not every registered domain job. Maintenance
deletions with matching credentials, enrollment, observation and Google
receipt rows require expanded acceptance. The QA private TLS path split
does not replace a real reverse proxy. Repeated grants after rollback and
mixed-version Hub/Agent and service release rollback remain open.
The previous restricted transport suite was a separate run, not a proof of
all services interacting under separate process/OS identities.

No production role, service, DB or public listener was changed. The normal
production transport and MCP gates remain closed.
