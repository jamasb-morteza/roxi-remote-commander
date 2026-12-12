# ALPHA-06B.3c.2a — Rootless application service isolation

Accepted for disposable development staging on 2026-12-12. The parent
ALPHA-06B.3c.2 is not complete and production activation is not authorized.

## Reproduce

On an unprivileged Linux host with PostgreSQL 18, Podman rootless 4.9+
with subordinate UID/GID mappings, delegated cgroup v2 controllers,
OpenSSL, BusyBox, binutils, tzdata, Python requests, and built frontend:

```sh
ROXI_QA_CONTAINER_MODE=1 bash deploy/scripts/test-restricted-application-staging.sh
```

The same harness without the environment switch still runs the earlier
host-process regression. Both passed on joolio-dev. The image is assembled
offline from the existing executable, its dynamic libraries, BusyBox,
time-zone data and frontend assets. Only the disposable copy has debug
information stripped. No image pull or production container modification.
Per-run names and cleanup are scoped to the fixture image, containers,
secrets and private PostgreSQL cluster.

## Verified

- Four concurrent native Web, MCP, Worker and Scheduler runtimes, each
  running non-root as container UID 100 in a separate automatic user namespace.
  Observed distinct host UIDs: 165636, 166660, 167684, 168708. They are
  dynamically assigned and are not permanent service IDs.
- The harness checked actual process cgroup v2 limits for every live
  service: memory.max 402653184 (384 MiB), memory.swap.max 0,
  CPU quota equal to one period (one logical CPU), pids.max 96.
- Private PID/IPC namespaces, no effective capabilities, NoNewPrivs,
  read-only application root, no mounted project checkout or Podman socket.
  A write to the application root was denied.
- Private 0600 per-role credentials on the host; container receives only
  that role's Podman secret mounted 0400. URL and app key are parsed inside
  the QA executable, not passed on argv or placed in its inherited environment.
  The migration owner credential is not mounted into any service.
  The disposable TLS key/cert are mounted only for Web and MCP.
- Real HTTPS login, consent, S256 PKCE, cross-organization denial, MCP
  submission/replay/result/cancel, token refresh and revocation.
- Web and MCP restart preserved database-backed login and revoked-token
  denial. Explicit SIGTERM handler stops accepting and bounds connection
  drain to five seconds; both listeners exited with code zero, with
  QA SERVICE STOPPED evidence before removal.
- Native long-running queue:work processed the actual diagnostic probe.
  Native schedule:work was running concurrently; explicit maintenance
  commands and schedule:run succeeded inside that same scheduler container.
  The 11 committed lane/event groups retained the expected DB session_user.
- All 24 real SQLSTATE 42501 denial tests and 47 full migrations passed
  again. Four drained logins revoked, exact job/event/quota digests
  preserved and retired logins denied.
- Full host-process regression also passed after credential-file and
  shutdown changes. cargo fmt, cargo check of the feature-gated example,
  bash syntax and git diff checks passed.

## Limits

This is a rootless QA deployment, not production isolation approval.
The rootless Podman operator controls the fixture containers/secrets.
The containers intentionally use host networking because the existing
QA PostgreSQL gate requires exact loopback:55444. They do not have a
network isolation guarantee and must not be used as an untrusted
workload sandbox. Resource ceilings are chosen QA defaults, not measured
production sizing. Web and MCP still use the private test TLS path split;
a real ingress with dedicated backend identities remains open.

The issuer/gateway/operational transport acceptance from ALPHA-06B.3b
has not yet been integrated into these four concurrent containers.
Remaining ALPHA-06B.3c.2 work includes independent transport processes,
shared staging DB and full cross-service request-to-Agent lifecycle,
network/ingress boundaries, repeated grant after rollback and actual
mixed-version service release rollback. Full administrative route and
maintenance retention fixtures remain open. No production service,
DB role, public listener, systemd unit or laptop checkout was changed.
