# ALPHA-06B.2a — Managed read transport pilot

## Scope and safety boundary

The existing managed mTLS gateway implementation now supports an explicitly negotiated `roxi.device.read.v1` subprotocol on a **testing-only loopback listener**. The ordinary production `serve_mtls` entrypoint still exposes only the heartbeat protocol. No production service, credentials, role grants, agent configuration, or database were changed. The new forward migration must be applied and verified before deploying a binary that uses the modified job actions.

A trusted local caller selects a job ID and separately approves the exact offer and canonical workspace root. No server-pushed or unsolicited execution is accepted. Only bounded read/search operations supported by the existing read supervisor are available. The pilot is a native Rust library driver, not a public endpoint or a daemon feature enabled by configuration.

## Protocol and persistence

- Existing TLS 1.3, certificate-bound access credential and authenticated WebSocket session are mandatory. The read lane negotiates a separate subprotocol and uses its own contiguous request sequence and correlated reply ID, with the existing frame-size/rate/timeout bounds. A successful heartbeat is required first. Identity comes from the authenticated socket, not an arbitrary actor/device parameter.
- PostgreSQL transactions lock the device and verify current session generation, certificate and credential, expiry, profile and membership. Read offer/claim/check/result actions also enforce organization/project/device/workspace/actor grants. Claim verifies the exact signed offer and issues a one-use 120-second lease; managed claim persists the issuing session ID. A check in a replacement session cannot authorize execution of the old lease.
- The native driver shares one durable ReadSupervisor among managed sessions, admits at most one pending job per profile, and checks the lease before scheduling and periodically while active. It uses the existing pinned workspace admission, queue caps and exclusive journals. Network checks for multiple profiles are concurrent; no job is automatically rerun after disconnect.
- A cancellation request is stored independently of terminal state. The requesting actor can cancel a claimed managed read; successful completion is fenced once a request exists. A cancellation ACK for the exact dispatch follows durable local cancellation and slot release. Duplicate terminal ACK is idempotent. Uncertain work stays claimed until lease expiry makes it unknown, never pending again.
- Receipt reconciliation compares exact job identity and the supervised lease digest before sending a durable result on a newly authenticated connection. Terminal receipts are not executed again. Nonacknowledged results remain local; server rejects expired/unauthorized or conflicting completion. A failed delivery does not imply a cancelled job.

## Acceptance

The expanded `managed_issuer_real_https_auto_renewal_and_bound_credentials` integration test uses actual loopback TLS 1.3/mTLS, real managed certificates, native clients, isolated PostgreSQL test rows, and temporary file workspaces. Two distinct users/profiles/projects submit read intents; one shared scheduler admits two workers and both scoped results reach PostgreSQL. It denies cross-profile offers, incorrect local root, cross-scope local cancellation, cross-actor cancellation, and cross-project receipt access. A second pair proves a cancellation request leaves state claimed until a local terminal ACK, while the sibling completes. Existing managed issuance, heartbeat compatibility, renewal, expiry and certificate revocation checks remain in the same test. The integration test passed. Final regression: 48 native Agent tests and 22 server tests (device_connections, device_protocol, project_workspaces), all passed with locked dependencies and two build jobs.

## Remaining P0 gates

- The standard Agent daemon does not yet own this pilot driver or provide owner-authenticated consent commands. Production listener is intentionally not enabled; the transport runtime role has no new job grants. Real external acceptance has not been run.
- The test supplies a synthetic admission sample. The pilot still requires a trusted caller to supply real admission inputs and continuously drive its ticks. In-process reads are not resource-isolated processes; stuck kernel I/O cannot be forcibly cancelled. ALPHA-08 must establish OS-backed limits and safe termination.
- Checks and sends run concurrently within a tick, but a slow peer can delay a whole tick. The current polling interval is not a hard revocation latency guarantee. Independent transport scheduling, bounded retry/reconciliation and a fresh authority check close to actual dispatch need further validation. A completion/cancellation race can leave a durable success receipt undeliverable until the server lease expires; it must not be misrepresented as cancellation.
- The managed receipt replay path is implemented; a dedicated lost-ACK/reconnect integration test is still needed (previous HTTPS receipt replay is not evidence of managed WSS replay). More negative protocol/replay, grant revocation and replacement-session tests are required before exposure. No automatic claim retry for ambiguous claim responses.
- Review new migration constraints, role/column grants, actor authorization and production upgrade/rollback in a separate isolated runtime acceptance. No arbitrary shell commands, file writes, or remote process execution are enabled.

ALPHA-06B.2 remains open pending these gates. See ALPHA-06B.2b in ROADMAP.md.
