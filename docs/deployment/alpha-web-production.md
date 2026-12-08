# ALPHA-01 — Production Web Deployment (joolio-dev)

The existing development web (127.0.0.1:18740; PostgreSQL port 16432) and isolated managed transport (18741/18742) remain independent. This deployment uses the existing production database on PostgreSQL 5432, with a new restricted application role (`roxi_commander_web`) and a distinct APP_KEY, not the transport private key or development configuration. Production web/queue/scheduler use native Rust and a dedicated non-login OS identity (`roxi_commander_web`), immutable versioned releases and private writable storage. Public self-registration is disabled in production; an operator provisions unverified accounts. Organization owners are not global superusers. Remote command execution and public MCP remain disabled.

## Prepare (administrator, root shell only)

1. Confirm joolio-dev address 192.168.50.73, proxy-manager 192.168.50.47, available port 18743 and actual production DB name. The packaged host-specific configuration assumes `roxi_remote_commander` on 127.0.0.1:5432. Check the current production deployment before using this name; do not create a duplicate database or use the dev/test cluster.
2. Take a protected database backup and record the 16 existing migrations. DBA runs `psql -v ON_ERROR_STOP=1 -v dbname=roxi_remote_commander -f deploy/sql/alpha-web-role.sql` against the production PostgreSQL instance on port 5432. Enter a new strong password interactively. Review role memberships and table/sequence grants, and restrict the role to this database in pg_hba.conf; reload through the established DBA process. Migrations run with the schema owner, never the runtime account.
3. As the normal build user, use `deploy/scripts/build-alpha-web.sh`. It builds the frontend outside development public/build and creates a checksummed release artifact under storage/local/alpha-web-build. Ensure enough disk space; Cargo jobs are limited to two.
4. In an authorized root shell, from the repository:
   ```bash
   deploy/scripts/install-alpha-web.sh prepare
   ```
   Edit /etc/roxi-web/production.env (root:root 0600). Generate an independent 32-byte key (`openssl rand -base64 32`, prefix base64:). URL-encode the new roxi_commander_web password. Configure a real verified Resend sender and API key; do not paste secrets into chats or commit them. The template requires secure encrypted database sessions, exact HTTPS origin and proxy address, database queue/cache, and disabled managed transport/MCP exposure.
5. Stage and activate (root, use the actual reviewed release identifier):
   ```bash
   deploy/scripts/install-alpha-web.sh stage alpha01-REVIEWED-COMMIT storage/local/alpha-web-build
   deploy/scripts/install-alpha-web.sh activate alpha01-REVIEWED-COMMIT
   ```
   The installer checks hashes, migration status, exact production settings and role/DB target, installs a dedicated nftables table restricting TCP 18743 to loopback and the reviewed proxy, starts only the three new units, and checks local health. Previous release is restored on failed health where available. It does not modify the host's existing nftables tables or existing services. Verify the firewall is still present after any host-wide firewall reload; do not expose the backend until a negative probe from a different machine succeeds. If the Caddy container uses a different source IP, stop and review the peer IP and update all three boundaries (nftables, systemd IP policy, app trust) together; never permit the entire LAN.
6. In existing CaddyUI, create a managed HTTPS domain for commander.roxivia.ir pointing to http://192.168.50.73:18743. Use the reviewed Caddy fragment in deploy/caddy/alpha-web.caddy.example as guidance, preserve other domains, and confirm actual proxy source IP. Caddy must replace client-supplied forwarded host/proto; its normal reverse_proxy behavior constructs X-Forwarded-For from the trusted connection. Do not configure issuer/agent listeners as HTTP proxy upstreams (ALPHA-03). Confirm public DNS and trusted certificate, HTTP-to-HTTPS redirect, and no direct backend access from another LAN client.

## Rename a previously prepared (inactive) Alpha runtime account

For a fresh deployment the installer creates `roxi_commander_web` directly. If the earlier prepare step already created `roxi-web`, verify that all three Alpha units are inactive, that no process uses the old account and that the old account and group belong to this deployment only (home /var/lib/roxi-web, nologin shell). In an authorized root shell, and only if the new names do not exist, rename rather than delete the old identity to preserve UID/GID and existing storage ownership:

```bash
usermod -l roxi_commander_web roxi-web
groupmod -n roxi_commander_web roxi-web
sed -i 's|^DATABASE_URL=postgres://roxi_web:|DATABASE_URL=postgres://roxi_commander_web:|' /etc/roxi-web/production.env
deploy/scripts/install-alpha-web.sh prepare
```

The existing paths under /etc/roxi-web, /var/lib/roxi-web and /usr/local/lib/roxi-web stay unchanged. If a legacy PostgreSQL role already exists, have the DBA review its ownership/grants and active sessions separately; do not automatically drop or rename it. Use the new role script for this deployment and update the password in the protected environment.

## Bootstrap and acceptance

In the root shell:
```bash
deploy/scripts/install-alpha-web.sh console migrate:status
deploy/scripts/install-alpha-web.sh console roxi:user:create
deploy/scripts/install-alpha-web.sh console roxi:queue-probe
deploy/scripts/install-alpha-web.sh console queue:failed
deploy/scripts/install-alpha-web.sh console schedule:list
```
Password prompt is hidden; account starts unverified. Sign in through HTTPS, request verification email and open the received signed link as that account. Then create the initial company organization in the dashboard, which grants that account the owner role. For additional pilot users, provision accounts using the same operator CLI, verify their mail, then use the existing organization invitation flow. No password, signed verification URL or session cookie should be included in acceptance evidence.

Acceptance must record actual HTTPS status, assets, valid/invalid CSRF, secure/HttpOnly session cookie, rejection of forged host and untrusted forwarding, public GET/POST /register rejection, verified account login, queue probe completion, real email receipt, scheduler, service restart, negative direct backend probe, and rollback. Do not consider deployment successful until all are verified. Do not advance ALPHA-02 or expose native transport through HTTP reverse proxy solely to satisfy this milestone.

Rollback: remove/disable the CaddyUI route if necessary, then `deploy/scripts/install-alpha-web.sh activate PREVIOUS_RELEASE` (compatible schema required). If first deployment fails, stop/disable the three new alpha units. Preserve DB and backups; no destructive down migrations. Do not touch the existing transport/development services. After rollback validate the public route and prior release health.

For another host, review IP/domain/DB assumptions in the units, env, installer, nftables and Caddy configuration together. This is a host-specific alpha deployment, not a general production installer (ALPHA-11).

## Implementation evidence (2026-12-08)

- Targeted test run: 4 library tests and 6 identity/organization HTTP tests passed against the isolated testing configuration. Covers registration disabled before validation (no account created), allowed development registration, login, signed/account-bound verification with fake mail, organization authorization and exact single-IP proxy parsing.
- TypeScript check and isolated frontend build passed; 28 referenced assets verified. Bash syntax and Git whitespace checks passed.
- Unit file syntax inspection reported the expected missing production executable path before installation; host-wide verification also reports an unrelated unreadable k3s unit. This is not a live systemd acceptance test.
- All development web/worker/scheduler units and managed transport remained active. The HTTPS domain returned HTTP 404 on the /up request; no public route was enabled.
- Administrative elevation is blocked by the Remote Desktop Commander device policy. No production DB credentials or mail credentials were read/modified; no root installation, firewall activation, CaddyUI mutation, real email or rollback test was performed. The ALPHA-01 gate remains open.
