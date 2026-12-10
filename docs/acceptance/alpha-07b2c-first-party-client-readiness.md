# ALPHA-07B.2c.1 — First-party MCP client readiness and OAuth hardening

Status: isolated development implementation and acceptance complete (2026-12-10, joolio-dev). Actual eligible AI chat connection, deployed authorization and public ingress are separate open gates.

## Scope

Retain the first-party local account design, provisional pinned laravel-rust-oauth 0.2.0 and laravel-rust-api-tokens 0.4.0, and AUTH-PASSPORT-01 future replacement. No Keycloak/Google requirement or framework upgrade. All new code remains in the explicit local-mcp-oauth isolated testing builder. Ordinary application providers, migrations and MCP production gates stay unchanged.

## Registered client and account lifecycle

Trusted Identity actions now register and remove reviewed public clients via the package API, and irreversibly revoke an existing local account binding. These are internal testing-only actions, not public registration endpoints, not a production administration CLI or panel. Registration requires a nonempty bounded name and 1–8 distinct canonical exact callback URLs: HTTPS, or explicit-port HTTP on 127.0.0.1 for the local fixture. No wildcard, userinfo, fragment, query, empty/root path or alternate redirect-port matching. No network document discovery or dynamic registration enabled. Removal delegates grant/token revocation to the library; local authorization requires a live client and grant, so old tokens cannot be used after deletion. Binding revocation and membership deletion are irreversible in the pilot. Re-provisioning a different organization or reactivating a binding requires a future reviewed migration/consent process. This does not undo already accepted jobs.

Tests verify invalid callback rejection, registered HTTPS refusal callback (no actual connection to the callback), exact state and issuer on success and refusal, no code returned on refusal, local submit/cancel capability restriction even if a broader scope is requested, removal of an active client/token and permanent binding disablement. No user secret or token is printed in the test driver.

## HTTP and concurrent grant admission

The existing local OAuth route guard now applies bounded browser (60/min) and protocol (120/min) throttle buckets in addition to the package's failed token exchange limit. These are pilot safety settings, not request quota. OAuth responses traversing the guard include no-store, no-cache and no-referrer; consent/connection responses also prohibit framing. Invalid requests rejected before the guard's response stage are not claimed to have those headers. Browser authorization POST with a valid test session, cross-site fetch marker and no CSRF token is denied with 419; same-origin consent continues to work. Independent visual browser acceptance and real cookie/CSRF deployment acceptance remain outstanding.

Package source review found its count of live grants is checked again on exchange but separate codes lock different rows. New isolated migration 2026_12_10_060000_fence_local_mcp_grant_admission installs a BEFORE INSERT trigger that locks the active local binding through commit, requires READ COMMITTED and rechecks the count of live user grants before each insert. Cap five matches the provider setting. Unsupported isolation, missing/revoked binding and a lost last-slot race fail closed. No token count or host usage is charged as product request quota. The upstream library normally denies over-cap exchange before insert; a concurrent loser reaching the trigger can receive a database/HTTP error rather than a polished OAuth error. A reviewed package-level atomic admission/explicit error mapping is desirable before broader deployment.

The independent test-local-mcp-grant-concurrency.sh uses PostgreSQL 18, a private disposable Unix socket cluster, minimal provider table shape and the actual versioned Roxi migration DDL. It proves two sessions competing for the last slot serialize and only one commits, another account progresses independently, rollback frees the slot, revoked binding and unsupported isolation are rejected. This is database-level contention evidence; not a claim of concurrent real HTTP exchange acceptance.

## Independent SDK

The existing official MCP SDK 1.32.2 client now exchanges two approved test authorization codes with S256 verifier over real private TLS, rather than receiving pre-issued access tokens. The existing Laravel HTTP test client performs the local password login and approval; the SDK itself performs discovery, code exchange, initialize, full vs restricted tools, authorized project lookup, pending read, exact replay, polling and cancellation. The SDK refreshes the full token via its official refresh helper, verifies new token access and old-token denial, then revokes both grants and verifies denial. Quota increases once for the admitted read. Credentials for the disposable test stay in private temporary fixture files, not command line arguments or output. The previous external-provider and controlled-provider pre-issued-token SDK fixture paths remain compatible.

This is not a full independent browser authorization flow, a public internet test, a real ChatGPT link, or remote file execution in this particular SDK scenario. Actual Runner read/search execution remains independently evidenced in ALPHA-07A. Reproduce:
    export ROXI_QA_MCP_SDK_DIR=/absolute/path/to/node_modules/@modelcontextprotocol/sdk
    bash scripts/test.sh --features local-mcp-oauth --test local_mcp_oauth --test identity_organizations --test mcp_http_feasibility --test mcp_oauth --test project_workspaces --test device_connections --test device_protocol --test native_workers --test mcp_diagnostics -- --nocapture
    bash deploy/scripts/test-local-mcp-grant-concurrency.sh

## Final verification

Guarded isolated PostgreSQL regression completed with exit code 0: 46 passed, 0 failed (10 Device Connections, 6 Device Protocol, 8 Identity/Organization, 3 Local OAuth, 1 MCP diagnostics, 2 HTTP feasibility, 1 OAuth integration, 5 Native Workers, 10 Project/Workspace). Both independent SDK paths passed; the first-party path used actual code exchange. The separate real PostgreSQL grant-cap contention script passed. Rust formatting, Node/shell syntax and whitespace checks passed. Existing Rustls ring provider deprecation warning remains. No frontend changes or new visual browser test.

## External deployment readiness: open

Before enabling an actual external endpoint:
1. Review the pinned community dependency and replace when official Laravel Rust Passport is ready. Test real browser login, invitation/verification, secure cookie flags, origin, CSRF fallback, session rotation, consent approve/deny, logout and disconnect. Complete audit/event retention, token redaction, invalid-request rate limits and actual concurrent HTTP refresh/exchange acceptance.
2. Select an eligible AI client/workspace. Current OpenAI help documents full custom MCP server connections for Business and Enterprise/Edu on web; actual target account eligibility and administrative approval have not been verified. Use the exact client registration and callback displayed by its management UI. OpenAI auth docs support predefined clients with S256 PKCE, RFC 9207 issuer on successful/error responses and exact resource binding; no DCR/CIMD unless reviewed and required. The stable documented redirect for clients satisfying issuer requirements is https://chatgpt.com/connector_platform_oauth_redirect; do not assume that value applies to every connection. It is not registered or contacted by these tests.
3. Build a separate reviewed staging profile, not APP_ENV=testing on a public host. Provision a dedicated non-critical database, secrets/session store, restricted roles, explicit admin provisioning/revocation/audit, approved client/redirect and one authorized test account. Review schema, backup/rollback and disable flags. Keep the existing deployed services and ordinary role grants unchanged until that gate. Use reviewed HTTPS ingress or supported Secure MCP Tunnel. Do not expose internal database/Runner ports. The existing Hub-to-Runner mTLS is distinct from optional client authentication at MCP ingress.
4. Verify actual external discover/authorize/link/call, correct identity/organization, token expiry and revocation, and operation-specific ALPHA-06B.3/10 runtime/security gates. Do not make a local SDK test a substitute for these checks.

References reviewed 2026-12-10: https://help.openai.com/en/articles/12584461-connecting-custom-mcp-servers-in-chatgpt and https://developers.openai.com/plugins/build/auth .

No public endpoint, production migration, role grants, restart, new worktree or laptop modification. No new external IdP dependency.
