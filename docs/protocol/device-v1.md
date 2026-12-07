# Device communication v1 — design contract

## Connection and enrollment

1. Agent creates a local key pair; user starts a short-lived, rate-limited pairing session via browser. A displayed verification code and explicit account/device confirmation bind the key fingerprint, organization and requested policy. Approval is not permission to execute jobs.
2. Server atomically consumes the single-use enrollment grant and issues a device-bound credential. Expired, consumed, mismatched and revoked enrollments fail closed. Store only digests of enrollment secrets. Credential renewal is authenticated and bound to the existing device/key; revocation blocks new sessions and closes existing sessions.
3. Agent initiates a TLS-verified connection. Server resolves the device and organization from verified credentials, never from untrusted frame fields. Issue a new random session UUID and increasing per-device generation in one database transaction; old sessions are fenced. A session is not an authorization grant for any tool.
4. Exchange hello/welcome with supported protocol version, approved capability intersection, policy revision, server heartbeat settings and session generation. Unknown major versions fail closed. No task delivery before authentication, current policy and reconciliation complete.
5. Reconnect using bounded exponential backoff with jitter (1–60 s initial proposal). Use 20 s heartbeat and 60 s offline threshold initially, measured using server monotonic time for live sockets. Persist last seen UTC separately. No reconnect loop for revoked credentials. On reconnect exchange only bounded journal summaries, not raw historical commands.

## Envelope and limits

Each application message carries version=1, session_id UUID, positive generation and monotonic sequence (starting at 1 per direction); a typed body and unique message_id. Receiver verifies authenticated session binding, direction, current generation, exact next sequence, size and message kind. Reject duplicates, gaps, stale sessions and invalid fields without applying effects. TLS protects the connection; sequence checking does not replace cryptographic authentication. Use an authenticated control plane, not client-supplied actor identity. No credentials in application frames. Cap application frames at 256 KiB initially; bounded queues, output quotas and maximum concurrent jobs. Binary transfer is a separate protocol (not arbitrary oversized JSON). Reject compressed/unbounded messages until size controls are verified.

Proposed message kinds: hello, welcome, heartbeat, heartbeat_ack, policy_changed, reconcile_request, reconcile_report, dispatch, accepted, job_event, cancel_request, output_chunk, output_ack, terminal_receipt, protocol_error. Define direction-specific schemas in implementation; current executable Rust contract covers only heartbeat and session/sequence validation, never dispatch or shell execution. Auth handshake uses its own pre-session messages; no sessionless jobs.

## Job lifecycle and durable delivery

A job is created only by authorized domain Action. Validate organization, actor, device, capability, policy revision and approval binding before queueing and again before dispatch/local execution. Bind job UUID, operation digest, idempotency key, actor/device, policy revision, deadline and approval receipt; retries cannot change the approved arguments. Use deterministic canonical serialization for digest at implementation (RFC 8785 where appropriate). Do not log raw arguments.

Commit queued job and outbox record together. Queue worker uses short database leases with monotonically increasing fencing tokens; stale workers cannot commit. Agent transactionally records acceptance in a local execution journal before any side effect. A duplicate dispatch with identical job ID and digest returns existing receipt/status; a conflicting digest is rejected. Delivery retry is not execution retry. If execution could have started but durable evidence is missing, mark Unknown; no automatic retry of arbitrary side effects. Cancellation is a request until terminal evidence exists; disconnect never implies cancellation. Terminal receipts are immutable, bound to job and device, and may be delivered again idempotently. Reconcile from durable journal after reconnect before new work. No exactly-once claim for arbitrary shell actions across a crash.

Output events are numbered per job with bounded chunks, acknowledgment of highest contiguous durable sequence, retransmission of unacknowledged chunks and explicit truncation/gap metadata. Retain output under a separate access-controlled retention policy; do not expose secrets in audit. Cursor is an opaque server-issued reference bound to caller, job and page position. Flow-control exhaustion pauses or truncates output according to policy, never silently reports success. Initial timeout, heartbeat, limits are design defaults, not measured performance.

## Implementation gates

Transport: malformed/oversize frame, direction, stale session, replay, gap, revocation, expired credential, wrong issuer/device, reconnect/reconciliation, output ordering, backpressure and crash tests. No production device connections before pairing, authorization and local policy tests. Current phase is contract/design only; WebSocket server/client, certificate issuance and persistence are not yet implemented.

## RC-02B.1 evidence (2026-12-07)
Pure Rust heartbeat DTO, action and session fence service implemented. Six focused tests passed for heartbeat timeout/replay, stale generation, wrong session/version/direction, sequence gaps, revoked session, malformed/oversize frame and clock regression. Generation is supplied by the test caller; future production adapter must derive it atomically from authoritative session state. The prototype does not authenticate credentials, track arbitrary message IDs across sequences, issue certificates, dispatch jobs or open sockets. Persistent journal, full message catalog and network integration remain later implementation gates. Total focused Rust regression suite: 15 passed, 0 failed.

## RC-05.1 implementation evidence
See `docs/security/rc-05-device-connections.md`. Isolated TLS 1.3 heartbeat-only relay and persistent per-device sessions now exist, with live socket revocation and reconnection fencing tested against PostgreSQL. No production listener, mTLS deployment or automatic client reconnect loop yet. Independent backoff policy is implemented and tested; full supervisor and reconciliation follow RC-06A. No execution enabled.
