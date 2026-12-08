# RC-04C.2e — Managed certificate authority and renewal

## Implementation

The native Rust issuer accepts a dedicated ECDSA P-256 intermediate CA with a critical CA constraint and path length zero, verified against an offline root. The online issuer does not need the Root private key. Private inputs are checked for ownership, permissions, regular-file type, link count and bounded size. CSR signature and public key are verified; requested extensions are replaced by the issuer's fixed clientAuth policy.

Each initial issuance or expired-certificate recovery requires authenticated owner approval bound to the exact signed CSR, device, organization and expected previous certificate fingerprint. Approval expires after 15 minutes. A valid matching client certificate permits automatic renewal in the final 48 hours of its seven-day validity. Issuance records are durable and exact request replay returns the same still-current certificate. The issuance transaction replaces the active certificate pin, revokes old credentials and sessions, consumes approval and records issuance.

The Agent generates its private key locally, persists the signed request before sending, validates the returned certificate and intermediate chain, and atomically activates the new generation. The managed profile supervisor checks renewal before credential refresh. An expired identity cannot mint a new certificate without approval; the owner can explicitly prepare recovery. Remote execution remains disabled.

## Security hardening completed

- Certificate revocation consumes all pending owner approvals and challenges, revokes all device credentials, and records actor, device, organization, fingerprint and time in a durable audit table in the same database transaction.
- The database trigger closes active sessions when a certificate pin is revoked.
- Per-device challenge creation is limited to 10 per minute, with a maximum of four outstanding challenges.
- Each mTLS challenge permits at most five failed proof attempts; the fifth failure consumes it.
- Owner approvals are limited to five per device per minute and four outstanding approvals.
- Issuance is limited to three certificates per device per hour.
- The web routes also apply actor/session throttles.
- The transport database role has no DDL, DELETE, job/queue or remote-execution grants.

## Development migration and evidence — 2026-12-08

Development database was backed up before applying the two pending migrations. Migrations 020001 and 020002 are now applied on joolio-dev. The new approvals, issuance and revocation tables, challenge attempt counter and rate-limit indexes were verified. Development web, worker, scheduler and Agent monitor services remain separate; the production transport is not enabled.

Test results:
- 2 backend unit tests passed.
- 10 device connection/TLS integration tests passed, including real HTTPS issuance, mTLS, independent profiles, auto-renewal, actual wall-clock expiry, owner-approved recovery, challenge rate limiting, five failed proof attempts and atomic revocation/audit.
- 3 device credential tests passed.
- 5 native worker tests passed.
- TypeScript type check passed.
- Vite production build passed.
- 254 compatibility contract checks passed.
- Rust formatting, deployment script syntax and git whitespace checks passed.

## Production deployment artifacts

- deploy/sql/managed-transport-role.sql — restricted PostgreSQL runtime role.
- deploy/scripts/install-managed-transport.sh — dedicated OS account, private directories and explicit prepare/activate flow.
- deploy/systemd/roxi-managed-transport.service.example — sandboxed native service.
- deploy/systemd/managed-transport.env.example — production environment template, disabled by default.
- docs/deployment/managed-certificate-transport-production.md — offline Root CA ceremony, Intermediate signing, server identity, DB grants and ingress requirements.

The production service binds only to loopback ports 18741/18742. External ingress MUST be TLS passthrough at Layer 4; TLS termination at a reverse proxy would discard the actual client certificate and is not supported.

## Remaining production gates

- Provision and retain the Root private key offline; sign the online Intermediate and server-auth leaf.
- Provide the actual production DNS names and TLS-passthrough/SNI ingress.
- Provision the dedicated DB password and protected environment file, and run the installer on the actual production host.
- Verify production daemon persistence, reconnect and multi-profile renewal over a sustained soak; complete external client acceptance.
- Run full release regression and operational monitoring before enabling remote execution.

RC-04C.2e.1 is implemented and tested. Development portion of RC-04C.2e.2 is complete. The parent production task remains open until external PKI, ingress and client acceptance are verified.
