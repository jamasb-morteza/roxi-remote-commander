# ALPHA-06B.3c.2b.2b.2b.11 — Read and mutation transaction crash acceptance

Disposable independent Authority QA on joolio-dev. No production service,
schema or role changes.

## Reproduce

```sh
RUST_MIN_STACK=8388608 ROXI_QA_INTEGRATED=1 ROXI_QA_COMBINED=1 \
ROXI_QA_INGRESS=1 ROXI_QA_NETWORK=1 ROXI_QA_JOB_IPC=1 \
bash crates/roxi-agent/tests/fixtures/sandbox/run_developer.sh --restricted-managed mixed_ipc_files
```

Ten distinct routed intents, real managed mTLS sessions, native isolated
ReadFile and WriteFile owners, exact repeated logical request IDs.
Admission uses the existing create_project_intent domain action in the
QA owner fixture (not a new HTTP tool test). The actual claims, commit
authorization, completion and recovery traverse Gateway and authenticated
Authority IPC. The one-shot job-bound QA hooks pause after actual SQL
and audit writes before commit, or after committed transaction return
before reply. The disposable container is SIGKILLed (137), its socket
retired and service restarted. No wire request can arm these hooks;
they are compiled out without qa-restricted-runtime.

## Observed matrix (third run)

All ten transaction boundary assertions passed, including locking reads
after the crashes to prove transaction release. No claim is automatically
retried. All four initial claim crashes left no local execution audit
or receipt; neither WriteFile claim crash created a file. The two
committed claims retained their original dispatch and rejected a second
claim. Both later expired naturally via the live restricted Scheduler.

| Fault | State immediately after kill | Final state |
| --- | --- | --- |
| read_claim_uncommitted | pending_approval | pending_approval |
| read_claim_committed | claimed | unknown |
| mutation_claim_uncommitted | pending_approval | pending_approval |
| mutation_claim_committed | claimed | unknown |
| read_completion_uncommitted | claimed | succeeded |
| read_completion_committed | succeeded | succeeded |
| mutation_authorize_uncommitted | claimed, no commit grant | unknown |
| mutation_authorize_committed | claimed, commit grant durable | unknown |
| mutation_completion_uncommitted | claimed, no server receipt | succeeded |
| mutation_completion_committed | succeeded | succeeded |

Both ReadFile completion cases delivered the original durable read even
after the source file changed. Two reconnect/reconciliation attempts
per case, plus explicit duplicate completion ACKs, preserved local
journal, original dispatch, original result, single success history.
Both mutation authorization cases stopped without creating the file,
including when the commit authorization transaction was durable but
its ACK lost. They reconciled twice to unknown without side effects.
Both mutation completion cases had created the intended file exactly
once and persisted their local receipt before server completion.
An independent subsequent edit was preserved byte-for-byte, with the
same inode, through two reconciliations each. No staging journal row
or .roxi-edit-* file remained. Hub receipts matched local receipts.

A separate read-only query against the disposable private PostgreSQL
socket independently confirmed final histories for all ten jobs:
two pending (created only), two lost claims (created,claimed,unknown),
two successful reads (created,claimed,succeeded), two uncertain
mutations (one with mutation_commit_authorized, one without), and
two successful writes (created,claimed,mutation_commit_authorized,succeeded).

## Test history

Initial compilation found Store is intentionally non-Clone. First
integration stopped at target_runner_offline before admission; second
encountered the exclusive Store owner lock before a new read owner was
created. Corrected fixture order and Store ownership without weakening
either guard. Third run passed all ten boundary scenarios and twelve
reconciliation attempts, but the final lease wait predicate accepted
only expired claimed rows; the live restricted Scheduler had already
moved both lost claims to unknown. Independent SQL confirmed both were
expired, unknown, and retained exact history. The predicate now accepts
expired claimed or already unknown rows, followed by real restricted
Scheduler CLI and exact final-state assertions. Fourth attempt was
refused by the stage-port lock while third run cleanup was pending.
No production controls, deadlines, clock or certificate limits changed.

Logs: /tmp/roxi-ipc-files-v1.log through /tmp/roxi-ipc-files-v5.log,
 /tmp/roxi-ipc-files-compile.log, /tmp/roxi-ipc-files-nonqa.log,
 /tmp/roxi-ipc-files-unit.log. Non-QA compile and all six authority
protocol tests passed (4.04s). Existing TLS provider deprecation only.

## Final integrated run — accepted representative file transaction scope

Fifth attempt completed successfully with exit code 0, total harness
248.37s; integration test 222.52s, 1 passed and 0 failed. All ten
actual Authority SIGKILL/restart cases passed again. Twelve
reconciliation attempts across six cases and four explicit duplicate
read completion ACKs passed. Restricted Scheduler lease expiry and
exact final state/history of both lost claims and both rolled-back
claims passed, with no clock or lease changes. Ten distinct logical
requests consumed exactly ten quota units. All 47 migrations, 7104
initial and 7264 final ACL checks, seven independent service identities,
eight network namespaces, five-role revoke/regrant with exact history
of fifteen job rows, certificate management and native Worker/Scheduler
probes passed. The original source/read receipt and later independent
file edit/inode remained unchanged as required; no mutation staging
leak remained. Logs: /tmp/roxi-ipc-files-v5.log.

## Scope

ReadFile and new WriteFile are the real native representative operations.
This is not a full matrix of EditFile, Move, directory or search,
cancellation/failure receipt transaction boundaries, or native Agent
crash inside filesystem syscalls. Historical incompatible IPC releases,
cross-organization fairness, remaining browser ACL and production role
compatibility are separate gates.
