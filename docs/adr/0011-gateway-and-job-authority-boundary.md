# ADR-0011: Gateway and job-authority deployment boundary

Status: QA vertical slice implemented and verified; production activation, active-job fault acceptance and release gates remain open. See docs/acceptance/alpha-06b3c2b2b2b2-job-authority-ipc.md.

## Context

The verified integrated topology currently runs one Gateway process with
two scoped PostgreSQL pools. The transport pool opens and fences sessions;
the operational pool runs managed read/mutation/process actions. Database
session_user evidence demonstrates the distinct roles, but an OS process
holding both credentials is a shared compromise and resource boundary.
User namespaces, mTLS and fixed socket capabilities do not separate the
two identities within that process.

In gateway.rs the transport validates frame sequence, authenticated peer,
generation and online status, then calls the domain action under the job
pool with a bounded timeout. In managed_read::lock_session and
managed_process::execute the job transaction independently locks current
device/session/credential/pin/membership state, the intent and grant
authority. The same transaction checks OAuth admission/authority and
records the durable transition and audit event. Splitting those checks
into independently committed RPC calls would create a revocation race.

## Decision

Keep the Laravel Rust modular monolith, shared domain actions and
PostgreSQL authoritative job/audit ledger. Implement the job-authority
runtime as a separate native Rust deployment of the same application,
not an additional framework or a new message broker.

- Gateway owns Agent mTLS, heartbeat, bounded connection and frame
  handling, sequence checks, and transport-specific database credentials.
- Job-authority runtime owns the existing operational DB role and the
  managed read, mutation and process actions. It must not hold an
  issuer signing key, browser/OAuth verifier secrets, or Gateway DB
  credentials. The Gateway must no longer receive the job DB credential.
- Use one narrow typed local IPC contract for managed job commands and
  replies, authenticated using a deployment-owned Unix socket capability
  and verified peer identity. Define the wire version, size limits,
  deadlines, bounded concurrent admission and error categories before
  wiring it into the gateway. No arbitrary SQL, generic command execution,
  filesystem access, caller-selected DB identity or remote socket proxy.
- Recheck the existing full session/certificate and scoped authorization
  inside the job action's transaction on every operation. Passing a
  session identity from the Gateway is not a substitute for DB authority.
  Keep signed claim/GO, lease expiry, output cursor and receipt fencing
  exactly as today. No duplicated writes and no automatic retry after
  ambiguous dispatch/GO/completion. Keep reads and other independent
  connections available when a single peer stalls.
- No new global execution queue; job authority uses bounded independent
  execution and PostgreSQL transactions. Laravel native Worker remains
  the diagnostic/background queue service, not the Agent execution
  authority. Quota continues to count authorized logical requests only.

## Gates

Implement the IPC contract and a separate credential/UID/network
namespace with no shared job credentials, then test actual Agent
lifecycle, revocation between check/GO, stalled peer, service crash
before and after each durable transition, bounded resource limits,
independent sibling sessions, exact committed job/output history and
mixed-version rejection. Demonstrate that unsupported IPC versions
fail closed and do not reopen or duplicate a claimed job.

The opt-in combined IPC QA topology now implements the independent service and uses mutual TLS with exact peer leaf pinning for cross-user-namespace peer identity. Prior QA modes retain the two-pool implementation; do not claim process separation in those modes.
Do not enable production operational transport until the remaining
role/maintenance boundaries and all deployment acceptance gates pass.
