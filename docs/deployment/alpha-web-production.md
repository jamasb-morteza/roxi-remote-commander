# ALPHA-01 — Production Web Deployment (joolio-dev)

The existing development web (127.0.0.1:18740; PostgreSQL port 16432) and isolated managed transport (18741/18742) remain independent. This deployment uses the existing production database on PostgreSQL 5432, with a new restricted application role (`roxi_commander_web`) and a distinct APP_KEY, not the transport private key or development configuration. Production web/queue/scheduler use native Rust and a dedicated non-login OS identity (`roxi_commander_web`), immutable versioned releases and private writable storage. Public self-registration is disabled in production; an operator provisions Google-invited accounts in the default local mode. Resend remains optional for password/email mode. Organization owners are not global superusers. Remote command execution and public MCP remain disabled.

## Prepare (administrator, root shell only)

1. Confirm joolio-dev address 192.168.50.73, proxy-manager 192.168.50.47, available port 18743 and actual production DB name. The packaged host-specific configuration assumes `roxi_remote_commander` on 127.0.0.1:5432. Check the current production deployment before using this name; do not create a duplicate database or use the dev/test cluster.
2. Take a protected database backup and record the 16 existing migrations. DBA runs `psql -v ON_ERROR_STOP=1 -v dbname=roxi_remote_commander -f deploy/sql/alpha-web-role.sql` against the production PostgreSQL instance on port 5432. Enter a new strong password interactively. Review role memberships and table/sequence grants, and restrict the role to this database in pg_hba.conf; reload through the established DBA process. Migrations run with the schema owner, never the runtime account.
3. As the normal build user, use `deploy/scripts/build-alpha-web.sh`. It builds the frontend outside development public/build and creates a checksummed release artifact under storage/local/alpha-web-build. Ensure enough disk space; Cargo jobs are limited to two.
4. In an authorized root shell, from the repository:
   ```bash
   deploy/scripts/install-alpha-web.sh prepare
   ```
   Edit /etc/roxi-web/production.env (root:root 0600). Generate an independent 32-byte key (`openssl rand -base64 32`, prefix base64:). URL-encode the new roxi_commander_web password. Configure Google Identity Services as described below (default local mode), or configure real Resend if deliberately enabling password/email mode. Do not paste secrets into chats or commit them. The template requires secure encrypted database sessions, exact HTTPS origin and proxy address, database queue/cache, and disabled managed transport/MCP exposure.
5. Stage and activate (root, use the actual reviewed release identifier):
   ```bash
   deploy/scripts/install-alpha-web.sh stage alpha01-REVIEWED-COMMIT storage/local/alpha-web-build
   deploy/scripts/install-alpha-web.sh activate alpha01-REVIEWED-COMMIT
   ```
   The installer checks that SHA256SUMS covers every artifact file, rejects non-regular entries, and repeats checksum validation on the staged copy. Use an artifact from a trusted build; these checks do not authenticate the publisher. It also checks migration status, exact production settings and role/DB target, installs a dedicated nftables table restricting TCP 18743 to loopback and the reviewed proxy, starts only the three new units, and checks local health. On failed health the prior release is restored only if its checksums, current configuration readiness and exact registered/applied migration status all pass again. An incompatible or unhealthy rollback is refused and Alpha units are stopped for operator review; the database is never automatically restored. It does not modify the host's existing nftables tables or existing services. Verify the firewall is still present after any host-wide firewall reload; do not expose the backend until a negative probe from a different machine succeeds. If the Caddy container uses a different source IP, stop and review the peer IP and update both boundaries (nftables and app trust) together; never permit the entire LAN.
6. In existing CaddyUI, create a managed HTTPS domain for commander.roxivia.ir pointing to http://192.168.50.73:18743. Use the reviewed Caddy fragment in deploy/caddy/alpha-web.caddy.example as guidance, preserve other domains, and confirm actual proxy source IP. Caddy must replace client-supplied forwarded host/proto; its normal reverse_proxy behavior constructs X-Forwarded-For from the trusted connection. Do not configure issuer/agent listeners as HTTP proxy upstreams (ALPHA-03). Confirm public DNS and trusted certificate, HTTP-to-HTTPS redirect, and no direct backend access from another LAN client.

## Local password login (Alpha default)

Local auth works without mail or Google connectivity. Set:
```dotenv
MAIL_MAILER=log
ROXI_GOOGLE_ONLY=false
ROXI_WEB_LOCAL_AUTH=true
ROXI_WEB_INVITE_ONLY=false
```
Keep the existing Google client ID if desired; Google sign-in is optional and its outage does not affect local login. Set invite-only to true to close the public signup form while retaining local password login. Registration creates an unverified account with a hashed password and a session. Workspace creation and sensitive membership/device actions require verification. A trusted operator must independently verify identity/email ownership (e.g. in person); never approve an address solely because it appears on the signup form.

```bash
deploy/scripts/install-alpha-web.sh console roxi:user:approve-local
```
The operator selects the account by email, explicitly confirms independent verification, and sets a fresh password interactively, invalidating the original password and sessions. This also converts an unverified account previously provisioned for Google to local access without deleting it. Share the new password securely with the verified account holder. No new database migration is required beyond the existing Google login migration. No SMTP, Resend, or fake verification links are required. Existing verified accounts can still use their password.

## Google Identity Services (optional Google-only mode)

Create a dedicated Google Auth Platform OAuth client of type Web application. Add the exact authorized JavaScript origin `https://commander.roxivia.ir`, configure the consent screen and add the pilot accounts to Test users when required. The GIS official button and One Tap use the same signed browser ID token callback, not the OAuth redirect/code flow; no redirect URI or Google client secret is used by this implementation. One Tap depends on browser policy and the Google session; the normal button remains available.

Replace the old mail configuration lines with:
```dotenv
MAIL_MAILER=log
ROXI_GOOGLE_ONLY=true
ROXI_WEB_LOCAL_AUTH=false
ROXI_WEB_INVITE_ONLY=true
GOOGLE_CLIENT_ID=YOUR_ACTUAL_CLIENT_ID.apps.googleusercontent.com
```
Remove unused MAIL_FROM_ADDRESS / RESEND_API_KEY placeholders. Password login, public registration and email verification sending are disabled in this mode. Only explicitly provisioned Google invitations are accepted. Gmail or authoritative Google Workspace email is required at first sign-in, and the exact Google subject is pinned; email/subject changes are refused. No Google access/refresh token is stored. The normal password/Resend mode remains available only when explicitly configured.

The browser credential is verified against Google's fixed HTTPS JWKS endpoint with ring RS256, issuer, audience, optional authorized party, verified authoritative email, expiration, issued-at and a short-lived session nonce. The database atomically consumes the nonce, pins the subject and marks the account verified; no login auto-creates an account. The scheduler removes expired replay receipts. Do not use an untrusted third-party email claim to link accounts.

The web unit needs outbound HTTPS/DNS to reach the dynamic Google signing keys. The previous systemd IPAddressDeny=any policy is replaced with required dedicated nftables ingress filtering for the backend port. Verify direct backend access remains denied from non-proxy hosts. Existing managed transport and development units are unchanged.

Before activating the new release, the DBA must apply the new forward-only migration with the existing production schema owner using the staged binary from its own working directory (not the development .env), and grant the web role access to the new replay table:
```bash
psql -p 5432 -v ON_ERROR_STOP=1 -v dbname=roxi_remote_commander -f deploy/sql/alpha-web-google-grants.sql
```
Do not give migration privileges to the application role. Take a protected backup first. A new release is required; the installer refuses a Google-only activation if the release lacks the Google readiness command.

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
In Google-only mode, the operator enters name and exact Google email (no password prompt). Account starts unverified; sign in through HTTPS using the official Google button or One Tap, and successful server verification marks the invited account verified. Then create the initial company organization in the dashboard, which grants that account the owner role. For additional pilot users, provision accounts using the same CLI and use the existing organization invitation flow. In optional password/Resend mode the password prompt is hidden and a signed verification email must be received and opened. No password, signed verification URL or session cookie should be included in acceptance evidence.

Acceptance must record actual HTTPS status, assets, valid/invalid CSRF, secure/HttpOnly session cookie, rejection of forged host and untrusted forwarding, public GET/POST /register rejection, verified account login, queue probe completion, real Google button/One Tap authentication and uninvited denial (or real email receipt for Resend mode), scheduler, service restart, negative direct backend probe, and rollback. Do not consider deployment successful until all are verified. Do not advance ALPHA-02 or expose native transport through HTTP reverse proxy solely to satisfy this milestone.

Rollback: remove/disable the CaddyUI route if necessary, then `deploy/scripts/install-alpha-web.sh activate PREVIOUS_RELEASE` (compatible schema required). The installer fails closed on pending, unregistered, duplicate, empty or unexpected migration-status rows. It inspects status cells, not the word pending inside migration names. If a prior release cannot handle the forward schema, use a compatible repair release or a separately approved DBA recovery plan, never erase migration history to satisfy the gate. If first deployment fails, stop/disable the three new alpha units. Preserve DB and backups; no destructive down migrations. Do not touch the existing transport/development services. After rollback validate the public route and prior release health.

For another host, review IP/domain/DB assumptions in the units, env, installer, nftables and Caddy configuration together. This is a host-specific alpha deployment, not a general production installer (ALPHA-11).

## Implementation evidence (2026-12-08)

- Targeted test run: 4 library tests and 6 identity/organization HTTP tests passed against the isolated testing configuration. Covers registration disabled before validation (no account created), allowed development registration, login, signed/account-bound verification with fake mail, organization authorization and exact single-IP proxy parsing.
- TypeScript check and isolated frontend build passed; 28 referenced assets verified. Bash syntax and Git whitespace checks passed.
- Unit file syntax inspection reported the expected missing production executable path before installation; host-wide verification also reports an unrelated unreadable k3s unit. This is not a live systemd acceptance test.
- All development web/worker/scheduler units and managed transport remained active. The HTTPS domain returned HTTP 404 on the /up request; no public route was enabled.
- Administrative elevation is blocked by the Remote Desktop Commander device policy. No production DB credentials or mail credentials were read/modified; no root installation, firewall activation, CaddyUI mutation, real email or rollback test was performed. The ALPHA-01 gate remains open.

### Local account administration

Use the production installer console wrapper with either command:

```bash
./deploy/scripts/install-alpha-web.sh console roxi:user:verify
./deploy/scripts/install-alpha-web.sh console roxi:user:admin
```

The operator verifies the account holder independently of email delivery.
The verify command is idempotent; for a previously unverified account it
rotates the password and invalidates existing sessions. The admin command
finds or creates a user by email and asks for an organization UUID or creates
a new organization. The new membership is admin in an existing organization
or owner of a newly created organization. Existing owners are preserved.
Already verified accounts keep their passwords. The account and membership
updates are transactional. No global administrator bypass, new migration,
SMTP, or Google connection is required.


### ALPHA-02A — historical browser-link pairing preview

Superseded for new Agent connections by ALPHA-02B below.

The public web service retains `ROXI_MANAGED_TRANSPORT_ENABLED=0`. The
separate `ROXI_WEB_ENROLLMENT_ENABLED` switch defaults to false; only enable
it for controlled enrollment acceptance after reviewing HTTPS, exact trusted
host/proxy and rate limits. It enables pairing begin/status/claim and the
authenticated browser approval page, not public bearer authentication,
certificate signing or remote command execution. No new schema migration.

On the agent host, with a verified local account and an organization:

```bash
roxi-agent connect "$HOME/.roxi-agent" https://commander.roxivia.ir "My device"
```

The command prints a local profile ID, authorization link and public key
fingerprint. Sign in on a trusted browser, then open the link, select the
organization, compare the terminal fingerprint, and explicitly approve.
The code is in the URL fragment, not a server query string; the claim secret
never enters the browser. The signed status poll runs every six seconds for
at most nine minutes, with independent ten-minute server expiry. The device
profile is claimed once and remains disabled. The private key remains in
the existing mode-0600 store. Ctrl+C cancels waiting locally; unused offers
expire. Unapproved expired offers older than one day are pruned, while
approved/consumed evidence is retained.

If an unclaimed profile needs a fresh offer, use `roxi-agent connect-resume DIR PROFILE_ID`.
This is a new offer, not crash-safe replay of a prior claim. Do not retry an
ambiguous claim without checking the server record. The existing exclusive
store lock means a running daemon must not share the same writable store
with the enrollment CLI. Automatic CSR issuance and trust bootstrap are implemented in ALPHA-02B below; durable recovery, user-service integration and external mTLS remain ALPHA-02C and ALPHA-03 acceptance work. Keep the production switch off until that
controlled test is scheduled.

### ALPHA-02B — automatic managed certificate bootstrap

This replaces the initial pairing-only CLI flow with certificate-bound enrollment.
The native Issuer and Gateway continue to use their existing dedicated runtime
and private CA. The public panel **never receives any CA or TLS private key**.
Migration `2026_12_08_040000_add_enrollment_certificate_commitment` adds two
nullable commitment fields on the existing enrollment table, preserving
legacy pairing compatibility. Apply via the existing privileged migration
procedure after a verified database backup, before activating the new web
release. Existing table-level privileges suffice; no transport DB role expansion
is needed.

Keep the enrollment switch false until the externally reachable Layer-4
issuer/gateway route and names have been tested (ALPHA-03). The operator will
configure these values in `/etc/roxi-web/production.env`:

```dotenv
ROXI_WEB_ENROLLMENT_ENABLED=false
ROXI_MANAGED_TRANSPORT_ENABLED=0
# Public certificate DER, hex encoded (not PEM, not a private key)
# ROXI_BOOTSTRAP_ROOT_HEX=<actual public root DER hex>
ROXI_BOOTSTRAP_ISSUER_ORIGIN=https://issuer.commander.roxivia.ir
ROXI_BOOTSTRAP_GATEWAY_ORIGIN=https://agent.commander.roxivia.ir
```

Only the approved public `root.der` may be encoded (e.g.
`od -An -v -tx1 /path/to/approved/root.der | tr -d ' \n'`).
Compare its SHA-256 to the offline CA ceremony record. The authenticated
WebPKI HTTPS origin is the trust source for discovery; the accompanying digest
is an integrity check, not independent pinning. The Agent rejects an invalid
or expired Root, unsuitable CA constraints, bad self-signature, non-HTTPS
or overlapping origins and changes to the already stored Root. The release
installer runs `roxi:enrollment-bootstrap-ready` when enabling enrollment.

Once live ingress and configuration are ready, the command is:

```bash
roxi-agent connect "$HOME/.roxi-agent" https://commander.roxivia.ir "My device"
```

Compare both the device key fingerprint and CSR SHA-256 in the browser.
Approval is tied to the committed CSR digest and request UUID. A successful
signed claim creates the device/profile and the exact short-lived initial
certificate approval in one transaction. The Agent stores the signed CSR
request before sending it to the private issuer. The existing native signer
checks approval, signature, membership, revocation, CSR and policy; certificate
import validates the chain, key match, fingerprint and validity before activation.
The web origin uses system roots without client authentication; private issuer
and gateway connections use the private Root and the installed device leaf.
The profile stays disabled until explicit enablement.

If the certificate request is already persisted, retry issuance using:
`roxi-agent connect-certificate DIR PROFILE_ID`. Exact receipt replay uses
the existing managed certificate recovery lane. ALPHA-02C below supersedes the historical limitation: crash-safe managed claim replay, durable local enrollment and user-service integration are now implemented within the documented recovery window.
External issuer/gateway connectivity remains ALPHA-03. No remote terminal,
filesystem write, or public bearer-auth endpoints are enabled here.


### ALPHA-02C — resumable enrollment and user service

Apply migration `2026_12_08_050000_add_enrollment_claim_receipts` together with
ALPHA-02B migration 18 before activating this release. No production migration
or feature activation has been performed as part of the implementation.
The production enrollment switch remains off until external ingress acceptance.

Install only the native Linux Agent as the intended non-root user, from the
reviewed repository (Rust toolchain required), or supply a reviewed binary and
its independently trusted SHA-256 digest:

```bash
./deploy/scripts/install-agent-user.sh --build --start --linger
# Alternative, using a reviewed prebuilt binary:
./deploy/scripts/install-agent-user.sh /path/to/roxi-agent EXPECTED_SHA256 --start --linger
```

Without `--start`, the installer only installs the binary and unit. With
`--start` it enables and starts the systemd user service; `--linger` explicitly
requests startup before login and continued operation after logout, subject to
local logind authorization. An active daemon is not replaced or stopped by the
installer. It never installs the web server or generates CA material.
State lives at `${XDG_STATE_HOME:-$HOME/.local/state}/roxi-agent`.

After ALPHA-03 live ingress configuration and operator enrollment opt-in:

```bash
STATE="${XDG_STATE_HOME:-$HOME/.local/state}/roxi-agent"
~/.local/bin/roxi-agent connect "$STATE" https://commander.roxivia.ir "My device"
~/.local/bin/roxi-agent connect-resume "$STATE" PROFILE_ID
~/.local/bin/roxi-agent connect-cancel "$STATE" PROFILE_ID
~/.local/bin/roxi-agent connect-profile "$STATE" PROFILE_ID
~/.local/bin/roxi-agent profile-status "$STATE"
systemctl --user status roxi-agent.service
```

Use the same printed local profile ID when resuming. Ctrl+C pauses local
waiting; it is not a remote cancellation. The CLI uses the exclusive store
offline or the authenticated same-UID control socket when the daemon owns it.
The daemon runs at most four concurrent bounded enrollment network steps,
rather than holding its control loop across HTTPS requests. Existing
connections are not stopped. Profiles remain disabled until explicit
`connect-profile` (or offline `enable`). The installer is not an automatic
unattended enrollment authorization mechanism.

The local mode-0600 journal is atomically persisted before displaying an
approval link and before submitting the signed claim. It retains the original
CSR generation, validated bootstrap metadata, offer and claim receipt. A
lost managed claim response may be recovered within 24 hours of consumption
by replaying the exact signed request; the server checks the original device,
key, organization, installation, verified account and current membership.
No duplicate device or additional certificate authorization is created.
Legacy pairing remains single-use. The ten-minute unclaimed offer window
and initial 15-minute certificate approval window are unchanged.

If the issuer denies the initial certificate request and its approval
actually expired, the CLI supplies a separate browser reapproval link.
Only the original verified approving account can authorize the exact
never-issued CSR again within the 24-hour receipt window; an existing pin,
issuance, revoked device, altered CSR or active approval is rejected.
This is explicit human authorization, not automatic extension. After
reapproval, resume the same profile. Exact already-issued certificate
receipt replay remains handled by the native issuer.

Cancellation is separately signed and idempotent before claim. It cannot
cancel an already claimed device; use normal device/profile revocation for
that case. A claim with an ambiguous outcome must be resumed first. If
recovery has expired, use an operator-reviewed revocation/re-enrollment;
do not blindly create a duplicate profile. If a begin response was lost
before an approval link was persisted/displayed, the unused offer expires
and a new CSR/offer can be attempted without creating a remote device.
An abrupt process termination during local file staging can leave unused
private staging files; no automatic deletion of unrelated profiles or keys.

Validation: signed receipt replay, expiry, cancellation, reapproval, real
TLS/mTLS gateway and issuer integration, local journal reopening after
a deliberately lost HTTPS claim response, daemon control responsiveness
during a stalled TLS enrollment, local store/identity regressions, and
a temporary-home installer smoke test using mocked systemctl/loginctl.
Live public ingress, real systemd user-manager/linger startup on the target
agent host, actual reboot, and concurrent enrollment alongside an externally
connected device remain acceptance work. Production remote execution and
public MCP remain disabled.


## ALPHA-08C — Request-count quota rollout (staged, not activated)

The quota migration adds `request_quota_policies`, an intent ledger index and two invoker-rights PostgreSQL functions. It does not impose a new finite default limit or read machine metrics. The prior source also contains the managed-read lease migration; review the full forward migration list before any production upgrade. Do not enable managed remote execution, new transport role privileges, or public MCP as part of this rollout.

Use the existing staged release/verified-backup flow. After the reviewed forward migrations and before activating the new web release, a DBA must execute `deploy/sql/request-quota-web-grants.sql` as schema owner using the exact production database/port, for example:

```bash
sudo -u postgres psql -h /var/run/postgresql -p 5432 -v dbname=roxi_remote_commander -f deploy/sql/request-quota-web-grants.sql
```

The script grants the existing web role policy-table and function access only. The transport role receives no quota privileges. Verify web-role access, the intended PostgreSQL READ COMMITTED isolation, health, authenticated own-usage page and limited disposable/authorized pilot account admission before declaring production acceptance. The previous binary can run against the additive schema, but will not enforce this policy; rollback must keep operational admission disabled or otherwise prevent bypass. Do not delete the ledger or drop migrations to roll back.

After activating the reviewed release, a trusted deployment operator can configure an existing verified account:

```bash
sudo ./deploy/scripts/install-alpha-web.sh console roxi:quota:set
```

Enter organization UUID, numeric user ID, request count (0..1,000,000,000 or `unlimited`) and UTC window (`day`, `week`, `month`), then confirm. The limit covers all projects for that account in the chosen organization. Verify the signed-in Job Requests page shows Used, Remaining and Reset. An exact accepted retry remains valid even when exhausted. The operation has no CPU/RAM/Disk/I/O parameters.


## ALPHA-03D — Project Context rollout (not activated)

The forward migration 2026_12_10_020000_add_project_machine_context.rs adds per-project machine metadata and nullable immutable project_target on existing intents. Older retained intents stay valid without snapshots. Review all preceding pending migrations and role grants (including quota), take the protected database backup, stage the new release and apply the reviewed migrations before activation. A DBA must then apply deploy/sql/project-context-web-grants.sql to the existing dedicated production database. No new transport privileges or production MCP/dispatch flags. Verify role access, authenticated owner metadata edit, actor-granted context, routed pending intent/audit, rollback with no quota bypass, and health on a disposable authorized workspace. Production deployment and restricted grants have not been executed by ALPHA-03D.
