# Threat model and release gates

Assets: device credentials, tenant membership, approvals, local files/processes, job state, output, audit metadata. Trust boundaries: AI client to MCP resource server; human browser to identity provider; control plane to database/queue; relay to device over authenticated TLS; local agent to OS sandbox. Treat AI input, remote tool arguments, file contents and command output as untrusted data, never as instructions to expand access.

| Threat | Required control | Test gate |
|---|---|---|
| Cross-tenant or wrong-device access | Server-derived identity, tenant-scoped queries and composite foreign keys, device-scoped policy | Different organization and device denied |
| Stolen or replayed enrollment | Short expiry, one-use atomic consumption, rate limit, explicit user confirmation, key binding | Expired/duplicate/key mismatch rejected |
| Credential theft or revocation | Separate credential audiences, protected key storage, rotation, revocation check and connection termination | Old/revoked credential cannot reconnect |
| Replay or stale socket | Session UUID, generation fence and direction-specific sequence | Duplicate, gap, wrong session and old generation rejected |
| Unapproved or altered operation | Exact argument digest, actor/device/policy/expiry-bound approval; verify again at execution | Changed arguments and expired approval denied |
| Privilege escalation | Unprivileged agent, OS-enforced isolation, explicit allow policy; shell blocklist alone is not containment | Out-of-scope filesystem/process operations denied |
| Crash after side effect | Durable journal, idempotent dispatch, no blind retry, Unknown state | Crash/reconnect cannot duplicate uncertain execution |
| Data exfiltration or excessive output | Scoped reads, bounded responses, sensitive data redaction, audit minimization and retention | Unauthorized reads and oversized input/output denied |
| Denial of service | Rate limits, bounded concurrency/queues, frame limits, backpressure | Load/slow client tests |
| Malicious dependency or update | Pin and review dependencies; signed release artifacts and verification | Reject tampered build/update |

No tool may turn a denial into an approval, impersonate another actor, or silently broaden local policy. Approval UI is outside untrusted command content; emergency revoke remains available. Do not treat successful DTO validation as authentication. Do not expose an unauthenticated remote shell. Threat controls are design requirements until their implementation and integration tests pass.
