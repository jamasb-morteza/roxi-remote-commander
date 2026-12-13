# ALPHA-06B.3c.2b.2b.2b.10 — Executable multi-chunk output and overlapping replay

Accepted disposable isolated QA on joolio-dev. No production service,
schema or role changes.

## Reproduce

```sh
RUST_MIN_STACK=8388608 ROXI_QA_INTEGRATED=1 ROXI_QA_COMBINED=1 \
ROXI_QA_INGRESS=1 ROXI_QA_NETWORK=1 ROXI_QA_JOB_IPC=1 \
bash crates/roxi-agent/tests/fixtures/sandbox/run_developer.sh --restricted-managed mixed_ipc_executable
```

Actual offline Podman developer image and /usr/bin/make with a private
fixture workspace, signed executable spec, real OAuth/PKCE, managed
session and local owner approval. The workload generates 1033 initial
stdout bytes, then more stdout and stderr with Persian and emoji
codepoints straddling byte 4096 of each stream. Expected exact stdout
10105 bytes and stderr 8301 bytes (18406 total per job).

## Exact failure and recovery evidence

1. A real second stdout frame reaches PostgreSQL after the initial
   1033-byte prefix. The Authority pauses after the SQL append and
   before transaction commit. Host kills that exact disposable
   container with SIGKILL (137). A fresh locking read verifies
   rollback and the exact original prefix; stderr remains empty.
   The complete on-disk spool survives and the independently verified
   local executable receipt succeeds with exit code 0 after cleanup.
2. Actual RecoverOutput starts at byte zero, frames the now complete
   spool at the safe 4095-byte UTF-8 boundary, matches 1033 existing
   bytes and appends exactly 3062 missing bytes. The Authority is
   killed again after commit but before the recovery ACK. The original
   receipt stays pending, with identical local audit. After restart,
   two successful reconciliations preserve the original dispatch,
   exact complete streams, one success audit, and the original receipt.
3. A second real sandbox workload captures the same streams and
   continues running. Authority pauses after committing its first
   stderr frame (4095 bytes). The real MCP kill_process action
   commits process_stop_requested while the output reply is withheld.
   Then SIGKILL removes Authority. Local control loss cancels the
   still-running sandbox; verified cancellation retains both complete
   streams and has no successful exit code. Restart and two successful
   reconciliations preserve the original dispatch, observed output and
   exact audit. Server state is cancelled without a successful server
   receipt. All sandbox slots are empty/unfenced after both jobs.

MCP independently reconstructed each stream in UTF-8-safe pages,
verified exact bytes, source (receipt for success, observed for
cancellation), EOF and cursor progression. A cursor at 4096 inside
a multi-byte codepoint was rejected for both streams in both jobs.
Local receipt/journal contents did not change across reconciliations,
and no pending receipt remained. Two logical admissions consumed
exactly two quota units, despite replay of the same request IDs.

## Test history and final results

First integration run failed on a fixture-only deadline requiring a
terminal SQLite receipt within 1300ms of the output hook. The second
run observed full exact spool (10105/8301 bytes) but zero receipt rows
at the boundary, proving that cleanup/receipt settlement may outlive
capture. The fixture now checks full capture at the boundary, then
validates the real terminal receipt and cleanup after the crash;
no operational deadline or security limit changed.

Second complete isolated integration: 1 passed, 0 failed, 116.43s.
Full shell harness exit 0, 146.33s. Three real Authority SIGKILL
events, three restarts, four successful reconciliations plus one
interrupted recovery. All 47 migrations, 7104 initial and 7264 final
ACL checks, seven independent services and eight namespaces passed.
Five-role revoke/regrant preserved exact seven job rows. Read/mutation
sibling, certificate management and Worker/Scheduler probes passed.
Six IPC protocol tests passed (4.03s). Agent spool migration/UTF-8
and combined budget test passed (3.72s). Non-QA library check passed
(2.62s), with existing TLS provider deprecation warning.

Logs: /tmp/roxi-ipc-executable-v1.log,
/tmp/roxi-ipc-executable-v2.log, /tmp/roxi-ipc-executable-unit.log,
/tmp/roxi-ipc-executable-spool.log, /tmp/roxi-ipc-executable-nonqa.log.

## Remaining scope

This accepts actual executable success/overlap/UTF-8 and explicit
stop while an output ACK is withheld followed by Authority loss.
It is not exhaustive for all chunk sizes, malformed data or all
read/mutation transaction phases, cross-organization fairness,
historical incompatible IPC binaries, production role compatibility
or remaining browser ACL. No production gates were relaxed.
