# ALPHA-05C.2b — Authenticated mixed-lane recovery

Status: core development implementation and fault acceptance verified on joolio-dev. Remaining staging ownership and final acceptance gates stay open. No production activation.

## Authentication and same-profile switching

An opt-in acceptance variant uses the existing first-party OAuth provider (local Roxi accounts, explicit account admission, registered public client, browser consent, Authorization Code with S256 PKCE, exact resource). Its real issued access token is used against the actual MCP HTTP router for Write/Edit, idempotent admission, quota and result retrieval. The same submitted intents are claimed, authorized and executed by actual isolated native Rust workers over real mTLS. This variant uses a test-authenticated browser session; the ordinary password login and negative OAuth tests remain independently covered. No external IdP requirement or production OAuth change.

The same-UID control request SwitchPilot and CLI command:

    roxi-agent pilot-switch DIR PROFILE read
    roxi-agent pilot-switch DIR PROFILE mutation

perform an explicit drained transition in the isolated mutation daemon. The source must have a ready, idle session, no task, pending consent or active job, and no deferred read reconciliation. It relinquishes its old session before opening the target; a new authenticated generation fences old messages. The target still applies its existing local-only, disabled-profile and loopback checks. No implicit consent transfer. A failed target connection leaves the source closed and requires explicit reconnect; no two lanes share an authenticated generation. The ordinary daemon and read-only pilot refuse SwitchPilot. Acceptance performs actual write, read-back and write on the same profile, rejects switching with pending consent and rejects the obsolete read approval.

## Authority and recovery

- Before GO the parent polls current Hub authority at a 500 ms interval while the native worker is waiting on IPC; each Check and Authorize has a two-second overall deadline. The final one-use commit authorization still revalidates the live session, lease, grant, environment and cancellation. The polling callback does not run after GO and does not interrupt an arbitrary blocked OS syscall. Post-commit authorization cannot be retroactively revoked.
- A lost commit authorization response is not proof of denial. The worker does not release GO without a positive response. If the current Hub state cannot establish a definite pre-commit outcome, the local journal records unknown. No automatic execution retry.
- Existing mutation journals are reopened and recovered once under the Store lock during isolated mutation daemon startup. Bad journals fence the affected profile. Reconnect does not recover an active journal.
- Reconcile accepts only an authenticated offer and the exact durable identity/digest bound to its dispatch. It replays a terminal receipt or reports a durable unknown for a claimed/unknown Hub intent. It never issues another claim or executes a worker. Unknown markers remain locally inspectable; the Hub's unknown report is idempotent. Current grant/session checks remain mandatory.

## Real fault acceptance

The additional qa-mutation-faults build feature exposes an explicit test-only loopback mTLS listener taking a process-local single-job fault plan; no network command or production CLI can arm faults. It preserves actual database actions, auth and protocol boundaries. Fault fixtures intentionally withhold a response or delay the next Check, rather than mocking the Runner or database.

- Actual Hub cancellation after native CommitReady but before authorization: no commit event, no file, cancelled receipt and ACK after worker exit.
- Actual workspace grant downgrade at CommitReady: no authorization, no write, local unknown; restoring the grant in the isolated fixture permits exact unknown reconciliation.
- Lost completion ACK after durable Hub success: reconnect and replay exact receipt, one succeeded event, independent local change remains untouched.
- Lost authorization ACK after durable Hub authorization: no GO/file, local unknown, exact authenticated report moves the Hub to unknown; no retry.
- Stalled Check after real claim: bounded timeout, no file, no commit event; reconnect reports unknown.
- Actual native mutation parent SIGKILL before GO, after local durable grant and child startup: Store lock denied concurrent ownership, exact child scope drained after owner death, no staged file/side effect, journal recovered as unknown and rejects duplicate acceptance. The pre-existing post-GO lost worker receipt and pre-GO child death/root replacement tests also pass.

The fault variant exercises real local HTTPS/WSS, PostgreSQL, Unix control socket, SQLite durable journals, Landlock, seccomp and delegated user systemd worker scopes. It is not a WAN or physical multi-host soak. Existing provider/API token implementation remains provisional for official Passport replacement.

## Final test results

58 ordinary Runner tests, four explicitly invoked native mutation isolation/fault tests, one opt-in OAuth/fault integration and 49 Hub integration/regression tests passed (112 successful executions across configurations, none failed in the final run). The mutation crash helper was invoked by the parent-crash test; other ignored read/sandbox fixtures were not rerun. Both Rust formatting checks and git diff --check passed. Existing rustls ring provider deprecation warnings remain. No frontend changes; independent external SDK wire acceptance was not enabled.

## Reproduce

    export PATH="$HOME/.cargo/bin:$PATH"
    cargo test --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2
    cargo build --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2 --bin roxi-agent
    qa=$(mktemp -d /tmp/roxi-mutation-final.XXXXXXXX)
    trap 'rm -rf -- "$qa"' EXIT
    install -m 700 crates/roxi-agent/target/debug/roxi-agent "$qa/roxi-agent"
    export ROXI_NATIVE_QA_BINARY="$qa/roxi-agent"
    cargo test --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2 --lib process::mutation_worker::tests -- --ignored --skip mutation_crash_helper --test-threads=1
    cargo test --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2 --test native_mutation_worker -- --ignored --test-threads=1
    export ROXI_QA_MANAGED_MUTATION=1 ROXI_QA_LOCAL_OAUTH_MUTATION=1 RUST_MIN_STACK=16777216
    bash scripts/test.sh --features local-mcp-oauth,qa-mutation-faults --test device_connections managed_issuer_real_https_auto_renewal_and_bound_credentials -- --nocapture
    unset ROXI_QA_LOCAL_OAUTH_MUTATION
    bash scripts/test.sh --features local-mcp-oauth --test device_connections --test device_protocol --test project_workspaces --test mcp_mutation_admission --test local_mcp_oauth --test local_mcp_oauth_disabled --test native_workers --test mcp_http_feasibility --test mcp_oauth --test mcp_diagnostics --test identity_organizations -- --test-threads=1

## Remaining, not silently closed

Historical at this checkpoint: staging ownership, default-stack and late-receipt gaps were subsequently completed in alpha-05c2b-final-recovery.md. Other production acceptance gates remain open.

- Crash-safe staging ownership and bounded orphan cleanup. Current random named staging files have normal RAII cleanup but no durable exact inode ownership evidence after SIGKILL during staging. Do not delete arbitrary .roxi-edit-* entries merely from their prefix. Design the durable reservation/creation proof, pinned parent revalidation and safe cleanup; test actual post-GO owner crash during staging and replacement-name races.
- Default-stack refactor of the large debug acceptance fixture. The opt-in suite uses the previously documented 16 MiB test harness stack; ordinary Runner tests use the default. Do not interpret that workaround as default-stack acceptance.
- A cancellation racing a failed terminal receipt's delivery can still require explicit reconciliation. Lost claim response before durable local acceptance remains bounded by lease expiry. Broader stalled in-flight OS I/O, recovery under revoked authority, production restricted-role grants/migration/upgrade and resource overhead remain subject to ALPHA-06B.3/08/10. Independent external MCP client linking/real off-host acceptance remains open. No live migrations, production service restart, worktree or laptop changes.
