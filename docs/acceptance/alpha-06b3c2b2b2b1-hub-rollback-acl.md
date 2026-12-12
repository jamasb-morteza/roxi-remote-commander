# ALPHA-06B.3c.2b.2b.2b.1 — Hub rollback and reviewed ACL acceptance

Verified on joolio-dev, 2026-12-12. The tested sub-scope is accepted;
the parent remains open for remaining route/row-level authority and
independent operational service implementation. No production activation.

## 1. Real compatible Hub downgrade and upgrade

```sh
bash deploy/scripts/test-restricted-hub-rollback.sh
```

Archive source revision b80c16db3e083373195b1467c9084ff150f80d0e into a
private temporary directory; no branch or worktree. Build the unchanged
QA Web/MCP executable with the locked dependencies and an independent
Cargo build/target directory. The first attempt exposed a shared
Cargo build-cache collision: the SHA256 guard detected the same binary
and refused to run. The independent clean build resolved this; the
archived artifact's observed SHA256 was
5c11827f91de8281751d1efa202d80f6c89c94063f10fbb498d0efe794d4d4a6,
different from the current artifact. A rebuild may have a different hash.

The current native QA Web/MCP binaries created the real authenticated
session, OAuth/PKCE grant, scoped pending intent, replay and cancellation,
then refreshed/revoked access. Both listeners stopped. The unchanged
archived binaries served the same 55444 database and role identities,
retained the original session, rejected the revoked token, and preserved
exact committed job/event/quota content. Current binaries were restored
and the same checks passed again. No schema reversal or owner credential
was supplied to either runtime. Full run exit 0 (219.34 seconds).
The two versions share the executable-process domain/schema contract;
this is a compatible binary rollback, not a pre-executable-contract
runtime downgrade with active jobs or a production systemd switch.

## 2. Real incompatible historical native Hub fence

```sh
bash deploy/scripts/test-hub-schema-fence.sh /usr/local/lib/roxi-web/releases/alpha01-d33d1c9
```

Use a read-only copy of the actual historical staged release, verified
against its complete SHA256SUMS (binary hash
c90b0a78956809e7b8e22e6bd590a604ee58bb1fbe6afdee44e29ba617557e57).
Build the current native Hub with the same production feature selection
(mcp-for-laravel-rust), not the QA example. Both native binaries run in
disposable rootless no-network containers with private test credentials
and only a fixed database Unix socket. The isolated loopback 16432
inside the container reaches only the fresh PostgreSQL 18 cluster on
host loopback 55443; it does not reach the existing development test
database or production. The historical APP_ENV=testing target/role
guard is unchanged. No installed artifact or configuration is modified.

- Historical release applied its original 19 migrations and the strict
  parser accepted the actual migration-status listing.
- Current native Hub reported pending migrations and was refused before
  upgrade. Its forward migrations applied and its status was accepted.
- The historical native binary reported the newer executable-process
  migration as ran, not registered, along with other new migrations.
  The same production compatibility parser rejected it. Current status
  was accepted again; the exact migration row digest was unchanged by
  the failed compatibility check.
- Parser controls rejected pending, out-of-order, unregistered, empty
  and no-migration status, while accepting a registered applied
  migration whose NAME contains pending. The old substring grep
  incorrectly rejected such legitimate migration names.
- Full native release fence run exit 0 (99.70 seconds). The older
  incompatible binary was never activated against the upgraded schema.

The installer now rechecks the previous release's artifact checksums,
auth/enrollment readiness and exact current migration status before
automatic fallback after a failed health check. Incompatible fallback
is refused; if rollback health fails, stop the Alpha units and require
operator review. No automatic down migration or destructive restore.
The pure compatibility helper is exercised by the real binaries;
the privileged production systemd fallback itself was not executed.

## 3. Application ACL and maintenance

```sh
bash deploy/scripts/test-restricted-application-staging.sh
```

The independent catalog inventory checks every effective public
relation/column/sequence grant for Web, MCP, Worker and Scheduler,
including inherited/PUBLIC grants and grant options for those objects.
It also checks absence of elevated roles/role memberships/schema CREATE,
database CREATE/TEMP and the expected two quota routine permissions.
6844 effective checks passed; 36 actual SQLSTATE 42501 denial probes
passed. The integrated fixture repeats the inventory after initial
grant and after drained regrant.

Web's broad UPDATE on device_certificate_pins, device_credentials,
device_auth_challenges and device_sessions is replaced by precise
revoked_at, consumed_at, closed_at/close_reason updates. Real
authenticated owner device/profile revocation still succeeds, including
the database-triggered credential revocation, challenge consumption,
connection generation fence and live session close. Web cannot rewrite
token digests, certificate fingerprints, expiry, nonce, session
generation or heartbeat timestamps.

The actual native scheduler commands now have positive and retained-row
fixtures for each retention path. Expired challenges, expired and
old-revoked credentials, abandoned enrollment, old resource observation
and expired Google replay are deleted. Fresh challenges/credentials/
observations/replays, approved and consumed enrollment evidence remain.
Stale sessions close, expired read lease becomes unknown with audit.
PostgreSQL session_user triggers prove the restricted scheduler identity
on the real deletes, not only successful CLI exit codes.
15 evidence event groups were verified; final retirement of all four
roles denied login and retained exact job/event/quota rows. Exit 0.
The combined seven-namespace Caddy/Agent executable_git regression
also passed after the ACL change (128.67 seconds). All seven login
identities, scoped receipt and streams, Worker/Scheduler, and exact
five-role ACL/history revoke/regrant passed; the post-regrant inventory
checked 7244 effective relation/column/sequence privileges.

## 4. Decision and remaining limitations

See ADR-0011: separate Gateway transport credentials from a native
job-authority service deployment using bounded typed authenticated IPC,
preserving full current-authority revalidation and atomic job/audit
transitions. No new framework, broker, global queue or alternate
authorization path. This is a design decision, not an implemented
independent process. The present Gateway still holds both DB pools.

The catalog checks accept explicit trusted-service ACLs, not arbitrary
SQL access by untrusted users. Scheduler DELETE grants are still
relation-level and its UPDATE grants do not enforce retention predicates
at the database authority boundary; the native CLI implements those
predicates. Web retains trusted administration and verifier reads.
The actual managed certificate approval/revocation and remaining
browser management routes, restricted retention transition authority,
full mixed-service/IPC release rollback and active-job drain remain
separate P0 gates. Quota and history must remain intact. The current
combined OS/network isolation stays QA-only, not production activation.

No production service, database, systemd unit or laptop checkout changed.
