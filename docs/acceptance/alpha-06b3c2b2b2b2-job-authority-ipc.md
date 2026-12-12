# ALPHA-06B.3c.2b.2b.2b.2 — Independent native Job Authority, IPC vertical slice

Accepted in disposable QA on joolio-dev. The parent remains open.
Production operational transport is not enabled.

## Reproduce

```sh
cargo test --locked -j2 --features qa-restricted-runtime --lib domains::jobs::services::authority::tests
ROXI_QA_INTEGRATED=1 ROXI_QA_COMBINED=1 ROXI_QA_INGRESS=1 ROXI_QA_NETWORK=1 ROXI_QA_JOB_IPC=1 bash crates/roxi-agent/tests/fixtures/sandbox/run_developer.sh --restricted-managed executable_git
```

The opt-in requires the combined network-isolated QA fixture and is
compiled only with qa-restricted-runtime. No production config or
public API change. Existing QA modes remain available.

## Implemented boundary

- Typed version-1 request/reply envelopes reuse existing Read, Mutation
  and Process command/outcome DTOs. Scope includes session, organization,
  device, profile, generation and Agent certificate fingerprint.
  UUIDs, generation, fingerprint, protocol version, request ID and lane
  are validated. No generic SQL or generic IPC execution API.
- One request per Unix stream with TLS 1.3, ALPN and mutual certificate
  authentication. Each side additionally pins the exact peer leaf.
  The server DNS identity is checked by rustls. Dedicated disposable
  IPC CA and leaves are separate from Agent and Caddy PKI. Neither
  endpoint receives the peer private key or CA signer.
- Explicit certificate identity instead of comparing numeric
  SO_PEERCRED UIDs across disjoint mapped user namespaces. The socket
  directory is private under the trusted QA host root. Only Gateway
  (read-only mount) and Job Authority (writable mount) receive it.
  The socket permits connection across mapped UIDs; mTLS and leaf pins
  are mandatory before request decoding. Host fixture operator is trusted.
- Length-prefixed JSON bounded to 512 KiB, 16 admitted connections,
  4s server deadline, 5s client/Gateway deadline. Independent futures,
  no global serialization. Client checks reply version, request ID,
  and lane. Unknown versions and invalid frames close the connection.
  Definitive domain client errors become Rejected. Server/internal
  errors, lost replies and deadline failures are transport errors;
  no fallback to direct execution and no automatic retry.
- Gateway retains Agent authentication, heartbeat and sequence fence.
  Job Authority calls the existing domain action unchanged, preserving
  the transaction's current session, certificate, binding, grant,
  intent, signed Claim/GO and receipt checks. No split transaction
  or additional job ledger. No new framework, broker or queue.
- Job Authority has its own restricted roxi_operational_transport
  DB login, secret mount, host UID, cgroup and network namespace.
  Gateway has only roxi_qa_gateway DB credentials in the opt-in.
  Each listener validates the actual staging database/role.
  The original two-pool mode is retained solely for prior QA modes.

## Observed acceptance

- Both native IPC unit tests passed (0.23 seconds): valid roundtrip,
  same-CA wrong client leaf rejected, wrong server leaf pin rejected,
  unknown protocol version, oversized frame, invalid scope and unknown
  field rejected before handler; a stalled handshake did not block a
  sibling request; lost reply invoked the handler exactly once.
- Seven runtime containers passed the distinct host-UID, credential
  mount, read-only root, CPU/memory/PID and capability checks. Caddy
  makes eight distinct network namespaces, all loopback-only.
  Job Authority UID 165636, Gateway UID 167684 in this run.
- All 47 migrations passed. Actual local Login/Consent/PKCE via Caddy,
  MCP executable admission, managed Agent mTLS, signed GO, Git log
  execution with local approval, terminal receipt and both streams via
  independent MCP, quota, restart/reconciliation and sandbox cleanup
  passed. The separate job DB login was independently evidenced for
  claim/GO/output/receipt. Gateway did not mount the jobs credential.
- Concurrent Worker and Scheduler completed real probes. Drained
  shutdown and five-role revoke/regrant preserved exact ACL and
  committed job/event/quota content. Post-regrant application catalog
  inventory passed 7244 checks. Full integrated harness exit 0
  (165.54 seconds).

## Remaining gates

The actual integrated workload exercises Process. Read and Mutation
are wired through typed IPC but require their own end-to-end isolated
acceptance. The tests simulate an uncertain response and a stalled
handshake; they do not prove active-job crash/restart or all in-flight
revocation, deadlines, overload and sibling-account fairness scenarios.
The bounded connection count is a QA cap, not measured production
capacity. A drained shutdown is not active-job draining. Release skew
is rejected by protocol version/ALPN checks, but actual mixed binary
IPC rollout and peer certificate rotation need acceptance. Remaining
certificate management routes and database-enforced retention authority
are separate unfinished gates. Do not mark the parent complete.

No production service, database, systemd unit or laptop checkout changed.
