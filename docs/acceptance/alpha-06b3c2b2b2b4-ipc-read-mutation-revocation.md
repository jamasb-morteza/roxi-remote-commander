# ALPHA-06B.3c.2b.2b.2b.4 — Isolated IPC Read/Mutation and Claim-to-GO revocation

Accepted in disposable QA on joolio-dev. Parent P0 remains open.

## Reproduce

```sh
ROXI_QA_INTEGRATED=1 ROXI_QA_COMBINED=1 ROXI_QA_INGRESS=1 ROXI_QA_NETWORK=1 ROXI_QA_JOB_IPC=1 bash crates/roxi-agent/tests/fixtures/sandbox/run_developer.sh --restricted-managed mixed_ipc
```

This mode is accepted only with the isolated Job IPC staging fixture.
It uses the actual Caddy, Web, MCP, Issuer, Gateway, native independent
Job Authority, Worker and Scheduler containers. No production config
or authorization policy is modified.

## Observed acceptance

- 47 migrations, 8 independent network namespaces and 7 independent
  runtime host UIDs passed; credential and network isolation retained.
- Real HTTPS login/consent/PKCE and MCP process admission under the
  restricted Web and MCP identities. The actual Agent protocol session
  obtained one signed Claim and successfully checked its current lease.
- The fixture changed the actor's workspace capability from execute to
  read. Authorize returned Authentication (not a transport timeout).
  No process GO or terminal receipt was recorded.
- A different account on its own project/workspace completed a real
  native read worker through the isolated IPC path. Filesystem, network
  and process-creation denials, Landlock ABI 4 and actual cgroup limits
  were evidenced. Its receipt contained only the scoped beta content.
  Cross-project result access was rejected.
- After restoring execute capability, the claimed process lease
  successfully checked again. The fixture then revoked the originating
  OAuth token using the real HTTPS Web revocation endpoint. Authorize
  again returned Authentication. The job remained claimed, with no GO
  and no receipt; no process worker was launched.
- The sibling account, using its own current mutation session and
  write grant, completed an actual locally approved CreateDirectory
  operation within the disposable workspace. The exact metadata receipt
  and directory were verified. Reconciliation on a new authenticated
  mutation session retained the directory without a second claim/GO.
- The revoked process was marked unknown through its original dispatch.
  Exact audit: process created,claimed,unknown; read
  created,claimed,succeeded; mutation
  created,claimed,mutation_commit_authorized,succeeded.
  Quota deltas: one for the process account and two for the sibling.
- PostgreSQL session_user evidence confirms exactly one read claim,
  read receipt, mutation claim, mutation GO, mutation receipt and
  process claim under roxi_operational_transport; zero process GO.
  All seven restricted login identities were observed. Worker and
  Scheduler probes passed. Five-role revoke/regrant preserved exact ACL
  and history of all five job rows; 7244 effective ACL checks passed.
  Test exit 0, 110.71 seconds; full harness exit 0, 144.04 seconds.
- Initial compile failed because reqwest's form feature is absent;
  reused the existing form_urlencoded dependency rather than adding a
  dependency. A subsequent run rejected mutation admission correctly
  with target_runner_offline: the fixture had closed the read pilot
  before connecting the mutation runner. Connect before admission
  fixed the fixture without weakening the online runner policy.

## Limits

This is real protocol-level Claim-to-GO denial, not an already prepared
process worker paused at the pre-GO boundary. The sibling's read and
mutation are sequential while the denied process remains claimed.
Their admission uses scoped domain actions from the fixture, not
independent browser OAuth admission for each sibling request.
The accounts belong to the same organization with distinct projects.
It is not a measured multi-organization fairness/overload test.
Full mixed-binary IPC rollout, remaining crash boundaries, active
drain, management-route ACLs and database-enforced retention remain
open. Production and laptop checkout were not changed.
