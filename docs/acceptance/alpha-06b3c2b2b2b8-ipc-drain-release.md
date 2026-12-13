# ALPHA-06B.3c.2b.2b.2b.8 — Active-job drain and compatible IPC binary rollback

Disposable, combined, isolated PostgreSQL 18 / native runtime QA on
joolio-dev. No production service activation or database changes.

## Reproduce

```sh
bash deploy/scripts/test-restricted-ipc-release-rollback.sh
```

The wrapper archives the exact committed d0ec786 source and builds it
offline with locked dependencies and independent Cargo build and target
directories. It verifies there are no migration differences, supplies
the archived artifact to the current combined harness, and deletes
only its private temporary build tree on exit. No branch or worktree.
The unstripped archived binary SHA256 observed in this run was
d421b64e78aee601b27203456efd964e0bd63374710c70966731793aeb76604d.
The stripped copies in the disposable image were independently hashed:
current 290a4f730b1a5d8401d14c786c2677291c4e79a4dc264115a301d6b709d73079,
archived e96f899d03a52dde61279915203f99451735aa75dacb465f8bb3c59792d9703a.
Each start verified /proc/1/exe against the selected artifact.
Rebuilds can yield different hashes.

## Database-enforced drain

The guarded QA-only SQL creates a private owner-only schema and a
single admission row. A SECURITY DEFINER trigger acquires a shared
row lock on insertion or transition to claimed. Concurrent admissions
can coexist; an operator close waits for outstanding admissions and
prevents subsequent inserts and claims regardless of service binary.
Current claimed jobs can still publish output, receive control and
settle. No direct schema/table/function access is granted to any of
the seven service roles. The disposable host release switch independently
requires a closed fence and zero claimed rows before stopping either
service. It uses only the fixed QA owner connection, never mounting
owner credentials into containers. This is a trusted single-operator
QA procedure, not a production multi-operator deployment coordinator.

## First integrated run

An actual hold worker had committed GO and observed output. Closing
admission refused a real new MCP request, and the release switch
returned 75 without stopping the running service. The operator's
existing-job continue was allowed and the worker succeeded. A pending
intent could not claim while the fence was closed. The current Gateway
with archived Authority reconciled the existing receipt and rejected
the pending claim again; after reopening, the pending job completed.
After closing and draining, archived Gateway with archived Authority
reconciled the receipt, then archived Gateway with current Authority
reconciled it and, after reopening, completed a new job. After the
final drain, current Gateway was restored and reconciliation passed.
Snapshots of all job rows, events and quota policy rows were unchanged
across each switch and reconciliation.

The first run failed at the final audit assertion: it expected the
noninteractive history for the hold job, omitting the legitimate
process_continue_requested event. The fixture now expects the exact
interactive history separately; no audit event or operational behavior
was modified. Logs: /tmp/roxi-ipc-drain-v1.log and
/tmp/roxi-ipc-drain-v2.log. Archive build log:
 /tmp/roxi-ipc-archived-build.log.

## Second integrated run — accepted compatible QA scope

The corrected full integration run exited 0 (192.24 seconds; the
integration test itself 162.07 seconds, 1 passed and 0 failed).
All four actual binary switches, the active-job refusal, existing-job
control, pending-claim rejection before and after the archived
Authority replacement, both mixed-release execution directions,
and all receipt reconciliation checks passed. Exact local journals
contained accepted/running/succeeded once per job. The interactive
job had exactly one process_continue_requested audit; the other
two jobs had created/claimed/process_authorized/succeeded only.
All three Hub receipts matched local stdout, stderr and exit code;
three logical admissions consumed exactly three quota units.
No pending local receipts remained and the snapshot of job/event/quota
policy content was identical across every switch. Admission reopened.
The real Issuer challenge window recovered naturally from 10 to 9
recent challenges with zero pending, without changing its limit.

All 47 migrations, 7104 initial and 7264 final ACL checks, eight
isolated network namespaces, seven service identities, actual
read/mutation, certificate management, Worker/Scheduler probes and
five-role revoke/regrant with eight preserved job rows passed.
The six separate IPC protocol tests passed again (4.10 seconds),
including incompatible version and uncorrelated reply rejection.
Protocol test log: /tmp/roxi-ipc-drain-unit.log.

## Remaining scope

Both real IPC artifacts use the same v1 contract and migration set.
An actual incompatible historical IPC binary pair is not established by
this run; existing protocol negative tests and historical Hub schema
fence are separate evidence. This does not claim production admission
drain, production binary replacement, arbitrary mixed releases,
multiple concurrent deployment operators or zero downtime. The drain
fixture covers native process jobs and tests the cross-version
admission/claim barrier; other operation-specific crash and output
ACK faults, management ACL, production role compatibility and measured
cross-organization fairness remain open.
