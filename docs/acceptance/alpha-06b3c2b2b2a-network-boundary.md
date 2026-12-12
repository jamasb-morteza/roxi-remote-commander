# ALPHA-06B.3c.2b.2b.2a — Combined network boundary

Accepted for disposable QA on joolio-dev, 2026-12-12. Parent
ALPHA-06B.3c.2b.2b.2 remains open. This is not authorization for production.

## Reproduce

```sh
ROXI_QA_INTEGRATED=1 ROXI_QA_COMBINED=1 ROXI_QA_INGRESS=1 ROXI_QA_NETWORK=1 bash crates/roxi-agent/tests/fixtures/sandbox/run_developer.sh --restricted-managed executable_git
```

This opt-in retains the previous host-network modes. It requires the
authenticated ingress fixture, the local pinned Caddy image, rootless Podman,
cgroup v2, PostgreSQL 18 and socat. No host routing, firewall or production
database configuration is changed. The QA image adds socat and its shared
libraries; the existing rootless application and transport limits remain.

## Network topology

Every service uses its own `--network=none` namespace, with loopback only.
No bridge, shared host namespace, Internet route or generic forward proxy
is supplied. Application code and its exact loopback database target guard
are unchanged. Fixed-purpose relays preserve TCP byte streams and TLS.

- A fixture-owned Unix socket forwards only to the disposable PostgreSQL
  listener at 127.0.0.1:55440. It is mounted read-only into the six
  application/transport containers. Each has a local TCP adapter to that
  socket. SCRAM and the original restricted database logins remain required.
  Caddy receives no DB socket or database credentials.
- Host loopback listeners at 55445, 55447 and 55448 forward only to the
  ingress, issuer and gateway Unix sockets respectively. The host does not
  bind Web 55449 or MCP 55446. Agent TLS/mTLS terminates in its intended
  service, not in the relay.
- Caddy alone mounts the Web and MCP socket directories read-only and
  connects via fixed local TCP adapters. The previous upstream mTLS and
  independent Web/MCP DNS identities are preserved.
- The socket directories are under a trusted, disposable 0700 host
  staging root. Individual mount roots are traversable by the mapped
  UIDs; the listener directories are writable in their owning container,
  and socket endpoints use mode 0666 to permit the intended peer's
  different mapped UID. These are private fixture capabilities, not
  globally accessible host sockets. The host fixture owner is trusted.
- Host relays are bounded Tokio tasks owned by the integration test;
  64 concurrent connections per listener. In-container socat children
  remain subject to existing PID/CPU/memory limits. No relay interprets
  database queries, OAuth tokens or TLS plaintext.

## Observed acceptance

- All 47 framework/provider migrations passed.
- Six distinct host UIDs, private credential mounts, actual cgroup
  limits and read-only service roots passed again.
- Seven distinct network namespaces were inspected and compared with
  the host. All seven had only lo, no IPv4 routes, and failed the
  controlled TEST-NET TCP connect. The mount checks confirmed DB access
  only for the intended six services and Web/MCP sockets only for Caddy.
- Caddy served the real HTTPS login route. Its wrong-backend-identity
  probe returned 502. Unknown MCP paths returned 404. Host TCP
  connections to 55449 and 55446 failed. Direct TLS probes through
  the fixture operator's Unix sockets, with the correct CA and DNS
  name but no ingress client certificate, failed with the TLS
  certificate-required alert and no HTTP response.
- Real local login, consent, S256 PKCE, MCP executable request through
  Caddy, managed certificate exchange, signed claim/GO, actual Git
  workload in the offline Agent sandbox, terminal receipt and both
  output streams, exact quota and restart/reconciliation passed.
- Concurrent native Worker completed its diagnostic job; Scheduler
  pruned the expired challenge. All seven restricted DB identities
  were evidenced. Drained shutdown and exact five-role ACL/history
  revoke/regrant passed. The full harness returned exit code 0
  (157.31 seconds).

## Remaining boundaries

The database is still a private host process, not an isolated PostgreSQL
container. The six trusted DB service roles share one fixed DB transport
socket; role ACLs, rather than distinct DB socket identities or RLS,
enforce SQL access. No general network access is offered to the
containers. This is QA-local routing, not off-host reachability,
production firewall acceptance or performance/soak qualification.
Gateway and Jobs still share a process and two restricted DB pools.
Hub binary downgrade/upgrade across genuinely different release
contracts, active-job drain and complete route/maintenance ACL
review remain open. No production service, database, systemd unit,
or laptop checkout was modified.
