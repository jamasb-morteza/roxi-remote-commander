# ALPHA-06B.3c.2b.2b.2b.7 — IPC transaction and lost acknowledgement acceptance

Disposable PostgreSQL 18 / native services QA on joolio-dev. Parent P0
remains open; no production activation.

## Reproduce

```sh
cargo test --locked -j2 --features qa-restricted-runtime --lib domains::jobs::services::authority::tests
cargo check --locked -j2 --features mcp-for-laravel-rust --lib
RUST_MIN_STACK=8388608 ROXI_QA_INTEGRATED=1 ROXI_QA_COMBINED=1 ROXI_QA_INGRESS=1 ROXI_QA_NETWORK=1 ROXI_QA_JOB_IPC=1 bash crates/roxi-agent/tests/fixtures/sandbox/run_developer.sh --restricted-managed mixed_ipc_ack
```

## Boundary design

The fixture uses the existing real native Agent probe, real Web
OAuth/PKCE, MCP admission, mTLS Gateway and independent Job Authority.
Only the explicitly selected disposable Authority container receives
ROXI_QA_IPC_FAULTS=1; the hook is compiled only with qa-restricted-runtime.
A local one-use marker binds the fault to a particular job and phase.
No IPC or external tool input can arm it. At the exact matching boundary
the service publishes a marker and blocks for at most 12 seconds before
failing; the host harness sends actual SIGKILL, checks exit 137, removes
only the disposable container and retires its socket. A bounded external
marker wait and process exit wait prevent silent hangs. Gateway remains
up and does not have writable access to the shared authority directory.

- go_uncommitted: after UPDATE and audit INSERT, inside the original
  database transaction, before framework commit.
- go_committed: after the original domain transaction has returned its
  committed Authorized outcome, before the IPC server writes its reply.
- completion_committed: after the original committed nonduplicate
  successful Completion outcome, before the IPC server writes its reply.

The test acquires a fresh database row lock after the kill to prove
transaction release, checks exact state/audit/receipt and output,
then restarts Authority and reconciles the original local journal twice.
It compares the same dispatch, checks exact server audit and local
accepted/running count, and compares the durable terminal receipt
where applicable. Request-ID replay is also exercised; the combined
quota assertion requires exactly three new logical requests.

The fixture honors the existing Issuer challenge window; it never
changes timestamps or rate limits. No operational authorization,
transport retry, execution behavior or production database grant is
changed by this test.

## Execution history

v1 failed during service startup when the shell script was rewritten
while the harness was running; no job was created. The subsequent
fixture uses an external host SIGKILL rather than relying on a signal
raised by PID 1 inside its own namespace. v2 reached real OAuth but
the first request was rejected because the prior Session had closed.
v3 opens a fresh managed Session before MCP admission, matching the
previous accepted prepared-worker fixture. No admission rule was
relaxed.

Six IPC protocol tests passed again (4.04 seconds). Non-QA library
compile passed with the existing TLS provider deprecation warning.

## Third integrated run — accepted

All three actual fault boundaries passed with exit 137, socket retirement
and restart, same dispatch and two explicit reconciliations each.

| Fault | Committed history immediately after kill | Final history |
|---|---|---|
| go_uncommitted | created,claimed | created,claimed,unknown |
| go_committed | created,claimed,process_authorized | created,claimed,process_authorized,unknown |
| completion_committed | created,claimed,process_authorized,succeeded | unchanged |

For the first two cases no output or receipt was recorded. In the
third, the durable successful local receipt was pending delivery after
the lost IPC reply, then reconciled without a duplicate terminal event.
Hub stdout/stderr/exit code matched the original local receipt.
All three logical requests replayed their original request ID and
increased quota by exactly three. The fixture waited for the real Issuer
window to recover from 10 to 9 recent challenges (zero pending).

The integrated test passed (1 passed, 0 failed, 145.29 seconds).
All 47 migrations, 7104 initial ACL checks, 7264 final ACL checks,
eight isolated namespaces, seven service identities, real read/mutation,
certificate management, Worker/Scheduler probes and exact five-role
rollback/regrant across eight job rows passed.

Logs: /tmp/roxi-ipc-ack-v1.log, /tmp/roxi-ipc-ack-v2.log,
 /tmp/roxi-ipc-ack-v3.log, /tmp/roxi-ipc-ack-unit.log,
 /tmp/roxi-ipc-ack-nonqa.log.

## Remaining scope

This fixture tests the Authorize transaction and committed Authorize /
successful Completion reply loss for the fixed native process probe.
It does not establish a crash before Claim, all transaction phases or
all operation lanes, committed output ACK loss on the isolated IPC path,
actual archived Gateway/Authority mixed-binary release with active jobs,
measured cross-organization fairness, remaining browser-management ACLs
or production role/routine deployment compatibility.
