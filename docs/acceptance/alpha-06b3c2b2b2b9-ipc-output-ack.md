# ALPHA-06B.3c.2b.2b.2b.9 — Durable output ACK and recovery acceptance

Accepted isolated native dual-stream process QA on joolio-dev. No
production activation, schema migration or service-role expansion.

## Reproduce

```sh
RUST_MIN_STACK=8388608 ROXI_QA_INTEGRATED=1 ROXI_QA_COMBINED=1 \
ROXI_QA_INGRESS=1 ROXI_QA_NETWORK=1 ROXI_QA_JOB_IPC=1 \
bash crates/roxi-agent/tests/fixtures/sandbox/run_developer.sh --restricted-managed mixed_ipc_output
```

The existing one-shot job-bound QA marker arms only the isolated
Authority. The pre-commit hooks run after actual PostgreSQL append
and before commit; post-commit hooks run after the transaction
returns, before the authenticated IPC reply. Separate phase names
distinguish stdout, stderr and RecoverOutput. A host-side SIGKILL
of that exact disposable container returns 137; its stale socket
is removed and the Authority is restarted. Fault selection is not
a wire feature, and the hooks are absent without qa-restricted-runtime.

## Evidence

Four distinct actual native workspace_probe_dual_v1 workers ran with
real OAuth/PKCE, managed session, original dispatch, local approval
and GO. Each logical request was replayed with the same request ID
and returned the same intent. Expected full stdout is 26 bytes
(workspace_probe_v1: ready plus newline), stderr 31 bytes
(workspace_probe_v1: diagnostic plus newline).

| Fault | Committed stdout bytes | Committed stderr bytes |
| --- | ---: | ---: |
| stdout_uncommitted | 0 | 0 |
| stdout_committed | 16 | 0 |
| stderr_uncommitted | 26 | 0 |
| stderr_committed | 26 | 16 |
| recover_stderr_committed (second fault on stdout_committed job) | 26 | 16 |

The exact text prefixes were asserted, not just lengths. An independent
locking PostgreSQL read after each initial crash confirmed the
transaction was released, with claimed state, committed GO and no
server receipt. A read-only SQLite connection verified both complete
spool streams after each initial crash. The verified native receipt
was durable, succeeded, exit code 0, not truncated and still pending
delivery. The original dispatch and exact job audit were preserved.

For stdout_committed, the first real reconciliation itself was
interrupted after its first missing stderr frame committed. It
returned an error, retained the pending receipt and did not add
local or server history. The restarted Authority accepted a second
reconciliation of the original persisted spool. All four cases
then passed two complete reconciliations each, without duplicated
output, second local execution or altered receipt. All server
histories were exactly created,claimed,process_authorized,succeeded.
The complete local audit remained unchanged, with no pending
receipts. Both Hub receipt streams and exit code matched the
original local receipt. Real MCP read_process_output reconstructed
both streams in independent seven-byte pages, validating cursor
progress, receipt source and terminal EOF/null next_cursor.
Four logical jobs consumed exactly four quota units.

Five actual SIGKILL events, five restarts, eight successful
reconciliations and one interrupted recovery. Existing Issuer
challenge limits were respected; capacity recovered naturally.

Full isolated integration: 1 passed, 0 failed, 155.10s;
complete shell harness exit 0, 184.73s. All 47 migrations, 7104
initial and 7264 final ACL checks, seven independent services and
eight namespaces passed. Read/mutation sibling, certificate
management, native Worker/Scheduler, and five-role revoke/regrant
preserved exact history of nine job rows. Six protocol tests
passed (4.03s). Non-QA library check passed (1.00s), with existing
TLS provider deprecation warning.

Logs: /tmp/roxi-ipc-output-v1.log,
/tmp/roxi-ipc-output-unit.log, /tmp/roxi-ipc-output-nonqa.log.

## Remaining scope

This closes the dual-stream fixed native probe output boundary
matrix only. Real executable multi-chunk UTF-8 output, overlapping
replay frames and cancellation during output remain separate
isolated IPC acceptance cases. Other read/mutation transaction
boundaries, historical incompatible binary fence, production
role compatibility, remaining browser ACL and measured
cross-organization fairness remain open. No production gates
were relaxed.
