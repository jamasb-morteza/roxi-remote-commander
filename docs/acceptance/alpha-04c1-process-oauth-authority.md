# ALPHA-04C.1 — First-party process authorization and immutable grant origin

Scope: first-party local OAuth testing pilot, pending admission only. No new transport, SQL execution lane, Runner execution or production activation in this checkpoint.

## Authorization

The optional local OAuth provider exposes the sixth ability process.request, not preselected. Trusted provisioning via local_mcp::admit_process creates an immutable organization/account binding with can_submit and can_request_process, but without files.write. The scope requires separate explicit account admission, consent in the package's authorization-code/PKCE flow, the live token scope, verified membership, current owner/developer project role, explicit execute workspace grant and a development/testing target. Existing local account bindings default to false and cannot be upgraded by UPDATE or repeat admission. External OAuth providers do not advertise or accept the process scope. No public provisioning endpoint.

The projects endpoint adds start_process and list_processes only to callers with the process ability. Full ordinary submitter tokens retain nine tools; full process-admitted tokens with ordinary read/submit/cancel scopes see eleven; write pilot tokens retain thirteen, without process permission. No arbitrary terminal, command text, executable path, host PID or process execution. The consent UI states this limitation explicitly. The existing separate ALPHA-04A dedicated credential endpoint still works as pending-only.

## Durable origin

The core migration adds nullable process_oauth_binding_id (UUID) and process_oauth_grant_id (bigint) to remote_job_intents. The optional local migration adds can_request_process and its immutable policy. Origin identifiers are internal, nonsecret, and are not returned in the intent DTO. The optional OAuth schema is intentionally not a dependency of core migrations; immutable origin identifiers remain after grant removal. They are never themselves bearer tokens or proof of local approval.

The authenticated local OAuth handler resolves the exact live grant and account binding under shared locks, then records both identifiers atomically with the newly admitted job. Existing quota/operation digest/target invariants still apply. A replay must match actor, project, binding, operation and original OAuth grant/account; refresh within the original grant preserves identity, but a second consent grant cannot adopt the request. Legacy pending-only jobs without origin cannot be promoted by retrying through OAuth. The database prevents altering either origin ID after insertion; only process intents can have both populated.

verify_process_origin is a reusable fail-closed gate for the future managed Claim/GO transaction. It requires the exact original grant and account, current access token on that grant, both required token scopes, grant scope, exact resource, public client, expiry, membership and verified user. It must be invoked inside the same transaction as the future state transition, together with the existing target, role, execute grant and device/certificate checks. It is not a standalone execution authorization and does not check job state or local consent. An access-token refresh with retained scope allows rechecking; narrowing the current token or revoking the grant denies it. A later refresh restoring a scope originally consented to follows the package semantics; a different grant never substitutes for the original. Expired access tokens fail closed until refreshed. No claim is made that an already-running operation can be revoked by this admission-only gate.

## Verification

The local OAuth integration fixture uses real authorization-code and PKCE exchange against isolated PostgreSQL and the package router. It verifies separate account admission and scope, write vs execute grant, scope-filtered tool discovery and security metadata, denied requests not counted, exact replay, refresh rotation, a different grant failing to replay, immutable provenance, no legacy job adoption, narrowed access token, grant revocation and account-binding revocation. The first provenance test failed because the expected list count did not include the intentionally admitted legacy fixture; corrected to two requests, without loosening policy.

52 Hub/MCP integration/regression test executions passed, including independent SDK-enabled HTTPS read/OAuth compatibility, identity, device gateway, protocol, quota, mutation admission and process admission. After hardening the nullable SQL CHECK predicate, 13 additional core tests without the optional OAuth feature and one repeated OAuth process test passed (66 total successful executions including repeats). TypeScript check and isolated frontend build passed. Existing rustls ring deprecation warnings remain. No real process mTLS execution, native Worker changes, full managed mutation fault integration, production migration, service restart, laptop modification or new worktree in this checkpoint.

The parent ALPHA-04C remains open. Next ALPHA-04C.2 implements a distinct process protocol and actual fixed-recipe execution on an exclusive native owner, with current origin at claim and GO, independently pinned cwd, local approval, SQL lane fence, cancellation and durable receipts. ALPHA-04C.3 integrates shared scheduling/daemon ownership and mixed-lane fault acceptance. Do not reuse the read/mutation lane by relabeling a process request. Keep production disabled.

## Reproduce

    export PATH="$HOME/.cargo/bin:$PATH"
    unset RUST_MIN_STACK
    export ROXI_QA_MCP_SDK_DIR="$HOME/.npm/_npx/4b4c857f6efdfb61/node_modules/@modelcontextprotocol/sdk"
    bash scripts/test.sh --features local-mcp-oauth --test local_mcp_oauth --test local_mcp_oauth_disabled --test mcp_process_admission --test mcp_mutation_admission --test project_workspaces --test mcp_oauth --test mcp_http_feasibility --test mcp_diagnostics --test device_connections --test device_protocol --test identity_organizations --test native_workers -- --test-threads=1
    npm run types:check
    out=$(mktemp -d /tmp/roxi-process-ui.XXXXXXXX)
    trap 'rm -rf -- "$out"' EXIT
    npm run build -- --outDir "$out" --emptyOutDir
