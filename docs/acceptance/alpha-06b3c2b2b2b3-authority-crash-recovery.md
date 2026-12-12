# ALPHA-06B.3c.2b.2b.2b.3 — Job Authority crash recovery and IPC admission

Accepted in disposable QA on joolio-dev. Parent P0 remains open.

## Reproduce

```sh
cargo test --locked -j2 --features qa-restricted-runtime --lib domains::jobs::services::authority::tests
ROXI_QA_INTEGRATED=1 ROXI_QA_COMBINED=1 ROXI_QA_INGRESS=1 ROXI_QA_NETWORK=1 ROXI_QA_JOB_IPC=1 bash crates/roxi-agent/tests/fixtures/sandbox/run_developer.sh --restricted-managed executable_ipc_crash
```

The crash mode is allowed only with the isolated Job IPC staging fixture.
It kills only the exact disposable per-run Job Authority container and
checks the 137 exit status before retiring its stale Unix socket. It
does not signal the deployed service, Gateway, or the database. Restart
uses the same fixture image and role-specific credential mounts.

## Observed results

- All four IPC protocol unit tests passed (4.09s). The two new tests
  exercised 16 simultaneous authenticated blocked handlers, checked
  that the 17th did not enter before a slot freed, released one slot
  and observed the next caller complete while siblings remained
  blocked. Peak active count was exactly 16. A separate deliberately
  stalled handler reached the four-second server deadline, its future
  was dropped, it was invoked only once, and a subsequent call passed.
  These are IPC handler tests, not measured per-account fairness or
  database transaction rollback under a stalled handler.
- Real eight-namespace topology, 47 migrations, OAuth via Caddy,
  Agent mTLS and local approval passed. A disposable offline Make
  workload emitted HOLD_READY then remained running. The test waited
  for committed stdout through independent MCP before killing
  Job Authority; no time-only assumption about Claim or GO.
- With Gateway still running, loss of control caused local sandbox
  cancellation. Local verified cancellation receipt retained the
  output and remained unreconciled; no occupied/fenced slot remained.
  Hub job was still claimed, with no terminal receipt.
- After Authority restart, Agent restarted and reconciled twice.
  Hub terminal state cancelled, retained observed output exactly
  HOLD_READY plus newline, EOF true, no invented Hub success receipt.
  The local journal had no unreconciled receipts. Exact audit:
  created,claimed,process_authorized,cancelled. Quota increased once.
  No new claim, GO or workload launch in reconciliation.
- Worker and Scheduler completed probes, all seven DB login identities
  were evidenced, exact five-role revoke/regrant preserved job/event/
  quota history, and 7244 effective application ACL checks passed
  after regrant. Full harness exit 0 (201.10 seconds).
- First crash attempt proved local cancellation, but the test itself
  held the exclusive Agent Store lock while starting its second
  daemon. Explicitly releasing Store after Journal close fixed the
  fixture; no Agent lock policy changed.
- A Caddy container from the failed run was discovered after cleanup,
  manually removed along with its exact disposable image. Cleanup
  now retries per-run removal, does not suppress permanent errors,
  and propagates cleanup failure to the harness exit status.
  Missing-resource cleanup was tested separately; permanent-failure
  injection into Podman is not yet a tested path.

## Limits

This is real recovery after committed GO/output, not the complete
crash matrix (before claim, during an uncommitted transaction, lost GO,
completion ACK loss, active service drain or mixed binary upgrade).
It does not prove fresh Read or Mutation end-to-end IPC, revoked
authority between Claim and GO, fair scheduling by account, or
database-enforced retention predicates. Keep those P0 gates open.
Existing TLS provider deprecation warnings remain. No production
service, database, systemd unit or laptop checkout was modified.
