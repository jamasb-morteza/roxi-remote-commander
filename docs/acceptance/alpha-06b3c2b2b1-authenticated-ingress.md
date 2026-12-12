# ALPHA-06B.3c.2b.2b.1 — Authenticated Caddy ingress

Accepted for disposable QA on joolio-dev, 2026-12-12. The parent
ALPHA-06B.3c.2b.2b remains open. Production deployment is not authorized.

## Reproduce

```sh
ROXI_QA_INTEGRATED=1 ROXI_QA_COMBINED=1 ROXI_QA_INGRESS=1 bash crates/roxi-agent/tests/fixtures/sandbox/run_developer.sh --restricted-managed executable_git
```

The optional ingress uses the existing local Caddy 2.11.9 build, pinned
to image ID 0b71c6f307d7b59fa9239f25f9d1f3af3eef4b53134f29c9d14ac8c3ce4306bd.
The fixture extracts the executable without pulling or changing that image.
A missing local artifact fails the fixture; it is not silently replaced.
All configuration is QA-only. The Caddy admin API is disabled.
Caddy runs as non-root in an additional bounded rootless container, with
read-only root and no database or signer credential mounts.

## Verified lifecycle

- One logical HTTPS origin on loopback 55445. Caddy routes the exact MCP
  resource and protected-resource metadata paths to 55446, and Web/OAuth
  to 55449. Unknown MCP paths return 404. The backend path fences and
  forwarded-header stripping remain in force.
- Distinct generated Web and MCP TLS leaves and keys, with separate
  expected DNS SANs. Caddy validates each upstream name and trusted CA.
  The backends require TLS 1.3 client authentication from a dedicated
  disposable ingress-client CA, distinct from the server CA and Agent CA.
  Only Caddy receives the ingress client key. The temporary CA signing
  keys are discarded after generation.
- Actual Caddy wrong-backend-identity negative probe returns 502.
  Both direct backend requests with correct server trust/name but
  without client authentication fail. No insecure TLS skip is used.
- All six existing services passed the rootless/cgroup/credential
  acceptance again. All 47 migrations passed.
- Real HTTPS Login, consent and PKCE through Caddy, actual MCP executable
  request, local approval, signed GO, Git workload in the native offline
  Agent sandbox, terminal receipt and both output streams through Caddy
  matched the local verified receipt. Exact quota and reconciliation
  assertions passed.
- Native concurrent Worker completed the diagnostic job, Scheduler
  pruned the expired challenge, seven DB login identities were evidenced.
  Drained rollback/regrant retained exact ACL and job/event/quota content.
  The complete ingress run returned exit code zero (137.56 seconds).
- The earlier four-container application-only regression also finished
  successfully, including permission denials, restart and rollback.

## Limitations

This is real reverse proxy and authenticated application backends, not
network namespace isolation. All seven containers still use host networking.
The test-only wrong-identity route must never be published in production.
The public ingress leaf is shared with the disposable managed transport
fixture; the Web/MCP backend leaves are independent. Issuer and Gateway
still use their previous transport listeners and their shared test leaf.
The Gateway holds two restricted database identities in one process.
Backend mTLS blocks unauthenticated direct application requests, but is
not an egress firewall or complete network segmentation. The local host
owner is trusted. The full ACL review, network boundary and actual
previous-Hub-binary rollback remain open, as do active transport drain
and off-host deployment. No production service or database changed.
