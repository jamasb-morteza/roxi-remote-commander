# ALPHA-03 — Production SNI passthrough on existing CaddyUI

## Observed topology (2026-12-09)

- Existing web: commander.roxivia.ir -> CaddyUI proxy-manager (192.168.50.47), public IPv4 5.202.254.222 -> joolio-dev 192.168.50.73:18743.
- issuer.commander.roxivia.ir and agent.commander.roxivia.ir already resolve to the same public IPv4 and internal proxy-manager address. No DNS change required.
- Native transport active at 127.0.0.1:18741 (issuer), 127.0.0.1:18742 (gateway). Server certificate has both exact DNS SANs, expires 2027-03-08.
- Running Caddy 2.11.9 has caddy.listeners.layer4, layer4.matchers.tls and layer4.handlers.proxy. CaddyUI has persisted shared HTTPS port TLS SNI routes. A candidate based on current Caddy JSON with the two exact SNI matches and proxy-only handlers, wrapper before TLS, passed Caddy validate. On 2026-12-09 both routes were persisted through authenticated CaddyUI handlers and verified through LAN edge TCP/443 (IDs 2 and 3).

## Install LAN relays on joolio-dev (operator/root)

```bash
cd /opt/roxi-remote-commander
sudo ./deploy/scripts/install-alpha-ingress.sh enable
```

The socket-activated systemd-socket-proxyd relays bind 192.168.50.73:18744 and :18745, forward bytes to native loopback :18741 and :18742, and have a dedicated nftables restriction allowing only 192.168.50.47. Existing active UFW receives a matching narrowly scoped allow. No CA private key is read and no TLS is terminated by the relay. No new internet-facing ports. Disable via the same helper with `disable`; restrictive firewall remains.

## Persist two routes in CaddyUI

On the existing production server in CaddyUI, choose Layer4 proxies > New Layer4 proxy, not Proxy Hosts. For each route use TCP, shared HTTPS port 443, TLS SNI hostname, enabled. Leave Terminate TLS OFF and do not send PROXY protocol. No certificate selection at Caddy.

| Name | TLS SNI | Upstream host | Upstream port |
|---|---|---|---|
| Roxi Issuer | issuer.commander.roxivia.ir | 192.168.50.73 | 18744 |
| Roxi Gateway | agent.commander.roxivia.ir | 192.168.50.73 | 18745 |

Save through CaddyUI so subsequent regeneration retains the routes. Do not patch the live Caddy Admin API independently of CaddyUI state. Do not add catch-all or wildcard matches. Other HTTPS hosts continue to use existing TLS/HTTP stack. Test the native issuer and gateway from the proxy and from a genuinely external network; verify existing web health after every route change.

## Stage, migrate and activate Alpha web

The verified artifact containing ALPHA-02A/B/C is storage/local/alpha-web-d33d1c9. The new ingress changes are deployment scripts only; no web binary source changes.

```bash
cd /opt/roxi-remote-commander
sudo ./deploy/scripts/install-alpha-web.sh stage alpha01-d33d1c9 storage/local/alpha-web-d33d1c9
sudo ./deploy/scripts/install-alpha-web.sh migrate alpha01-d33d1c9
```

The migrate mode archives the exact production PostgreSQL database on port 5432 using the local postgres schema owner, verifies the archive TOC, runs Laravel Rust migrate --force in the staged release, and checks migration status as the runtime role. It does not grant schema privileges to the web role or activate the release. The root-only backup directory is /etc/roxi-web/backups. This is a forward migration; backup recovery is an operator-controlled DBA operation. Take normal operational backups as well.

Only after both CaddyUI routes and relays are live, compare the installed public Root DER SHA-256 with the independently retained offline CA ceremony fingerprint:

```bash
sudo sha256sum /var/lib/roxi-transport/issuer/root.der
sudo ./deploy/scripts/configure-alpha-enrollment.sh OFFLINE_ROOT_SHA256
sudo ./deploy/scripts/install-alpha-web.sh activate alpha01-d33d1c9
```

The configure helper verifies the root digest, TLS 1.3 certificate chain and hostname, exact native leaf fingerprint on both loopback and LAN edge routes, issuer unauthenticated denial and mandatory gateway client-certificate denial. It then atomically updates only the four enrollment bootstrap keys in root-owned production.env, retaining a protected backup. It never prints secrets or restarts a service. Supply the fingerprint from the offline ceremony, not an unverified network response. This LAN gate is NOT external acceptance.

Verify /up and /api/agent/v1/bootstrap via HTTPS (only public CA metadata). If activation or enrollment must be rolled back, restore the saved environment as root, activate the prior release using the existing installer, disable the two CaddyUI routes and LAN relay sockets. Additive migrations are left in place pending DBA review. Keep MCP_HTTP=false, MCP_ALLOW_WRITES=false, ROXI_MANAGED_TRANSPORT_ENABLED=0 in the web environment. Native service remains separate.

## Actual acceptance still required

- From outside the LAN, run verify-alpha-transport.py with independently transferred public root.der and server.der and the expected offline Root digest, --edge 5.202.254.222 (or verified public DNS). No private material needed. Verify exact TLS leaf, issuer rejection and gateway certificate rejection.
- Install reviewed roxi-agent, enroll through the public browser, verify certificate issuance, explicitly connect the profile, check online/offline and revocation; exercise independent multi-account connections, renewal, restart and soak.
- Do not enable remote execution or public MCP.

Current implementation validation: systemd-analyze verify returned 0 (unrelated unreadable k3s unit warning), shell syntax checks passed, TLS 1.3 preflight fixture passed, Caddy live-derived candidate validate passed, release build and SHA256 manifest verified. LAN relay listeners and persistent CaddyUI routes are now active. The staged web artifact exists; production still serves e55b5c7 and bootstrap returns HTTP 404. Migration and enrollment activation require operator/root execution and the independently recorded offline CA fingerprint. External live agent acceptance has not been performed.

## 2026-12-09 edge deployment evidence

Authenticated CaddyUI create succeeded for both node-local shared HTTPS TCP proxies, exact TLS SNI matches, no TLS termination. Initial attempt rolled back due to a false-positive comparison of reordered automatic_https.skip_certificates. Confirmed the same 46 distinct domains; normalize only that list, never route order. Regression checks reject changed membership and reordered routes. Final comparison with original pre-change backup confirms no other configuration change. Both native TLS leaf pins and unauthenticated issuer / missing-client-certificate gateway rejection verified through 192.168.50.47:443. Five HTTPS probe results unchanged: commander /up 200, joolio.app / 404, api.joolix.io / 403, gitlab.joolix.io / 302, roxivia.ir / 404. These are baseline comparisons, not exhaustive application or WebSocket tests. Protected backup retained on proxy-manager at /root/roxi-caddy-before-1796826375819516540.json. Local token copy deleted; existing Infra Manager token not revoked because it may be shared. No container restart or DNS modification.
