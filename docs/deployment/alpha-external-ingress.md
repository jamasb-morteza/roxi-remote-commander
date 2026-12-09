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

## ALPHA-03C — guarded production enrollment activation

The original offline CA directory on the workstation contains the public root.der used for the offline ceremony. Its DER SHA-256 is:

    c541153338ba8e3faad07ff20b77c31785e5525c14c94d324836e7b49e06d435

The public certificate self-verifies and has critical CA key usage. The private Root key was not opened, copied or transferred. The offline Root DER was independently compared with the live native server certificate chain using the verifier on loopback, LAN edge and public-IP hairpin. The issuer returned the expected 401 without credentials; the gateway rejected an application request without a client certificate. The workstation used for that check is on the same 192.168.50.0/24 LAN, so this is not the genuinely off-LAN acceptance test.

The release alpha01-d33d1c9 is staged under /usr/local/lib/roxi-web/releases and its manifest is valid. It contains migrations 2026_12_08_040000_add_enrollment_certificate_commitment and 2026_12_08_050000_add_enrollment_claim_receipts. The active release remains alpha01-e55b5c7; the public bootstrap endpoint currently returns 404.

After reviewing the staged release and the Root digest above, run this single root-only orchestration command on joolio-dev:

    cd /opt/roxi-remote-commander
    sudo ./deploy/scripts/activate-alpha03c.sh c541153338ba8e3faad07ff20b77c31785e5525c14c94d324836e7b49e06d435

The script:
1. Verifies the installed Root DER against the offline digest, native server leaf, local listeners and both unauthenticated denial paths before touching the database.
2. Requires the existing Alpha web/worker/scheduler, transport firewall and both relay sockets to be active.
3. Uses the existing installer to create and validate a protected PostgreSQL custom-format backup, apply the two forward-only migrations as the schema owner, and verify migration status.
4. Atomically configures only the four reviewed enrollment bootstrap settings, preserving the current environment in a root-only backup.
5. Activates alpha01-d33d1c9, checks web health and validates the public bootstrap JSON against the offline Root digest and exact issuer/gateway origins.
6. Repeats the TLS identity and negative-authentication checks. If activation or post-activation validation fails, it restores the previous environment and release. Database migrations are intentionally not rolled back.

It leaves MCP_HTTP=false, MCP_ALLOW_WRITES=false and ROXI_MANAGED_TRANSPORT_ENABLED=0. It does not restart Caddy or modify other sites. The Root private key is never used on joolio-dev.

The first client host, morteza-omarchi, is prepared: its clean project clone was fast-forwarded to 9203cac and the Agent was rebuilt with deploy/scripts/install-agent-user.sh --build. The installed binary reports 0.1.0, SHA-256 3b960bd7ed85110ff574708a349eadf024f9a8ffc36a96842a427fec24071791. Its user unit is installed but inactive; the private state directory is empty. No enrollment key, profile or certificate has been created yet.

After successful activation, the remaining acceptance is a real Agent enrollment and browser approval, certificate issuance, explicit profile enablement, authenticated mTLS connection/heartbeat/reconnect and a test from a genuinely off-LAN client (e.g. mobile tethering). Remote execution and public MCP remain disabled.

## 2026-12-09 production activation evidence

Operator ran activate-alpha03c.sh successfully. All 19 registered migrations were already applied, including the two enrollment migrations in batch 3; protected backup was created and archive TOC verified by the installer. A transient backend connection refusal during release switching recovered during the installer's bounded health retry. Active release alpha01-d33d1c9 and all four web/worker/scheduler/native transport services were independently rechecked. HTTPS bootstrap returns the independently pinned Root digest and exact issuer/gateway origins. Native TLS identity and unauthenticated denial were rechecked by the activation script. MCP and legacy web transport switches remained disabled per the operator script output. The first real Agent on morteza-omarchi started enrollment successfully and awaits explicit browser approval; no approved claim, issued certificate or authenticated gateway session is yet verified. No pairing code or credential is retained in this evidence. Genuine off-LAN acceptance remains open.

## First real enrollment — restricted database role issue

The operator approved the first workstation offer. The local durable journal advanced to `claimed` with a server binding and an exact pending certificate request. Repeated issuer calls reported retryable transport errors. The transport runtime SQL uses `FOR UPDATE OF d FOR SHARE OF p,m,u`; its documented role grants SELECT, but no UPDATE on the three shared-lock tables. PostgreSQL 18 requires an UPDATE privilege on at least one column for `FOR SHARE`. This is a reproduced deployment privilege defect, not yet a confirmed production log diagnosis (the remote shell cannot read the protected database journal).

DBA repair: on joolio-dev, execute the reviewed `deploy/sql/managed-transport-row-lock-grants.sql` as the schema administrator against the exact production database on port 5432. The transaction verifies the restricted role, rejects existing authority-column UPDATE grants, installs constant virtual generated guard columns on the three shared-lock tables, grants UPDATE only on those columns, and verifies FOR SHARE. It uses bounded lock/statement timeouts and rolls back on error. This PostgreSQL-18-specific access contract is deployment metadata, not a new domain migration; the existing role provisioning SQL now includes it. No credential, membership or profile authority update privilege is granted. No Caddy or service restart is needed.

Development evidence: an isolated disposable database with the SELECT-only role reproduced permission denial; the exact repair passed twice (idempotency), joined FOR SHARE succeeded, and password, email verification, membership role, profile revocation and generated guard mutation were rejected. Fixture database and role were removed. Production application and enrollment completion remain unverified. Resume the same claimed profile after repair; do not generate a new offer. If the certificate approval expires, use the existing exact-CSR reapproval flow.

## First real Agent acceptance — 2026-12-09

Operator supplied PostgreSQL logs confirming permission denied for agent_profiles under roxi_transport, and successfully committed the narrow row-lock repair transaction. The original CLI had timed out after 540 seconds; connect-resume on the same local profile recovered the existing claim and installed the certificate. Device 078975d0-1bd4-4002-909b-76b40a8ac641, local profile b35c878e-8c09-407f-9b06-6cefc2c616bb, certificate SHA-256 784cc81d3160abc033a8126cf838900024078a6b381fee6c990390937c48bb53, expires 2026-12-16 20:00:11 +0330. Enabled and started the existing user unit. First immediate control request raced socket readiness (local I/O failed); retry after daemon readiness succeeded. Profile online only after a validated heartbeat ACK per connections/client.rs. Both client TCP connection to LAN edge 443 and native gateway loopback connection observed. Controlled Agent restart replaced PID 705102 with 705698 and restored Online using the same profile. User service enabled and Linger=yes. Remote execution disabled. No new enrollment, server restart or Caddy change. Evidence covers LAN only, not public off-LAN acceptance, automatic certificate renewal/revocation, machine reboot, server restart or sustained multi-profile workload.
