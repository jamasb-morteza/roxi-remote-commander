# ALPHA-06B.3c.2b.2b.2b.6 — Prepared native worker and IPC fault boundaries

Parent P0 remains open. This report separates protocol tests from isolated
runtime acceptance.

## Reproduce

```sh
cargo test --locked -j2 --features qa-restricted-runtime --lib domains::jobs::services::authority::tests
RUST_MIN_STACK=8388608 ROXI_QA_INTEGRATED=1 ROXI_QA_COMBINED=1 ROXI_QA_INGRESS=1 ROXI_QA_NETWORK=1 ROXI_QA_JOB_IPC=1 bash crates/roxi-agent/tests/fixtures/sandbox/run_developer.sh --restricted-managed mixed_ipc_prepared
```

## Verified protocol coverage

All six IPC unit tests passed (4.03 seconds). New coverage uses actual
mutually authenticated TLS over a disposable Unix socket: incompatible
reply version, mismatched request ID, incorrect operation lane, truncated
reply, and truncated request. Bad replies are never accepted or retried;
a valid subsequent request succeeds. A truncated request never enters
the handler. Existing bounded capacity, deadline and peer rejection
tests remain green.

## Prepared-worker fixture

The optional Agent `qa-pre-go` feature is enabled only by the restricted
QA integration test. The gate is local, one-use and bounded; no external
Agent control request can activate it. The fixed native probe reports its
verified isolation evidence and PID, then waits immediately before the
authorization callback and GO byte. The fixture independently revokes the
workspace grant and the originating browser OAuth token, checks the
claimed/unauthorized database state, releases the gate, checks worker
reaping and empty cgroup, verifies the exact local journal and no receipt,
and reconciles the original claim twice. Request quota must increase once
per logical request. A third scenario kills only the disposable Job
Authority after Claim and verified worker readiness, before Authorize;
restart and two reconciliations must retain the same claim without GO.
The earlier real Read/Mutation and certificate
management checks are also retained.

First integration attempt reached isolated Read/Mutation but failed
before the new worker scenarios because the fixture attempted to admit
an already-admitted MCP account (HTTP 409). The revised fixture reuses
the existing authorized binding and registers fresh public clients/tokens
without changing the admission policy.

The second attempt reached fresh OAuth consent, then overflowed the
large integration test thread stack. The prepared-worker fixture now runs
on its own application task, with boxed execution/revocation futures and
a test-only larger stack. The existing revoke helper constructs its
form body before awaiting the HTTP request so the future is Send.

## Integrated result (fourth run, historical partial acceptance)

The fourth integrated run completed 47 migrations, 7104 initial ACL
checks, seven isolated services and eight network namespaces. Both the
workspace grant and the real browser OAuth revocation cases passed:
actual prepared native worker denied GO, reaped, empty scope, exact
local unknown journal with no receipt and two successful reconciliations
for each case. The earlier real Read/Mutation operations succeeded.

The disposable Authority SIGKILL returned 137; the socket was retired,
the third prepared worker was reaped with an empty scope and the local
unknown journal/no receipt checks passed. Before restart the intent was
still claimed and unauthorized. Authority restarted successfully. The
run then failed at opening a fresh managed session for reconciliation
(tests/device_connections.rs:6879, Error::Capacity). Final SQL diagnostics
showed all four process intents unknown, no authorization or receipt,
and exactly created/claimed/unknown history for each. This is not a
verified twice-reconciled recovery: the source of the Capacity error
must be determined and the fixture rerun. The final quota assertion and
full post-test ACL rollback/regrant acceptance were not reached. Overall
integration test failed after 103.53 seconds. No security/rate limit was
relaxed. Logs on dev host: /tmp/roxi-prepared-integrated-v4.log.

The first integration failure was HTTP 409 duplicate admission, the
second was a test stack overflow, and the third was a non-Send test
future at compile time. These were resolved for the fourth run. Existing
Rust TLS provider deprecation warnings remain.

## Fifth integrated run — prepared-worker acceptance passed (2026-12-12)

The previous Capacity error was reproduced as the real Issuer per-device
challenge rate limit: 10 challenges in one minute, zero pending.
The QA fixture now waits up to 65 seconds for the actual database window
to admit a new challenge. No timestamps, security limits, production code,
or automatic job/authorization retry were introduced. The observed window
recovered to 9 recent challenges, zero pending.

- All three actual prepared-worker cases passed: workspace grant revocation,
  browser OAuth revocation, and Authority SIGKILL/restart before GO.
- Each worker was reaped with an empty scope and an exact local unknown
  journal, no receipt, and two successful reconciliations of the original
  claim. The exact server history was created, claimed, unknown, with no
  GO, output or receipt; the three requests increased quota by exactly three.
- Real HTTPS ingress, independent TLS identities, eight isolated network
  namespaces and seven independent services with OS resource ceilings
  were verified. Native Read/Mutation, certificate approval/revocation,
  Worker and Scheduler checks passed.
- All 47 migrations, 7104 initial and 7264 post-regrant effective ACL
  checks passed. Five-role retirement/regrant preserved exact ACL and
  job/event/quota content across eight job rows.
- Integrated harness exit 0, total 166.77 seconds. Six IPC protocol tests
  rerun: 6 passed, 0 failed (4.05 seconds).

Logs: /tmp/roxi-prepared-integrated-v5.log and
/tmp/roxi-prepared-ipc-tests-v5.log. The first launch of v5 failed before
compilation because noninteractive PATH omitted ~/.cargo/bin; rerun with
the existing Rust toolchain succeeded.

## Remaining limits

The reply-version test is simulated incompatible protocol, not an actual
archived Gateway/Authority binary rollout. Real authority crash before
Claim and during a transaction, lost committed GO/Completion ACK,
active-job mixed-release drain, measured cross-organization fairness and
remaining production ACL/deployment acceptance are independent gates.
No production service or laptop checkout is modified.
