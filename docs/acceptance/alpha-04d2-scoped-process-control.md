# ALPHA-04D.2 — Scoped process lifecycle and typed interaction

## Contract and scope

The existing isolated first-party OAuth pilot now accepts a second reviewed recipe, workspace_probe_hold_v1. It is the same bounded native probe, with a hold after its first stdout fragment. The recipe is part of the signed operation digest and explicit local consent. The legacy pending-only credential endpoint cannot admit it. No arbitrary executable, command string, argv, stdin, host PID, signal selector, shell or production activation is introduced.

MCP interact_process accepts only organization_id, project_id, job_id and interaction=continue|stop. It is registered only for the first-party OAuth pilot and requires process.request; these two actions are part of the explicitly consented hold recipe authority. The OAuth consent text now explains this authority. The original verified actor, organization, project, execute workspace grant, eligible machine, nonrevoked device/profile, exact routing snapshot, original OAuth binding and grant, current live token and unexpired claimed lease with committed GO are checked. A different grant of the same actor cannot interact. Continue additionally requires a durable observed output prefix. Stop can be requested before that prefix, but only after GO. Existing cancel_job retains its pre-GO semantics.

Status includes process_control_request separately from the actual job state. Request acceptance is not evidence that the worker received or acted on it. Repeated identical requests are idempotent and do not consume additional logical quota. Stop supersedes continue and cannot be reversed. The durable continue provenance is immutable, even after stop, and success of the hold recipe requires a recorded continue. A forward PostgreSQL constraint and trigger fence the control fields to the managed hold recipe and prevent terminal changes. Audit records each accepted transition once.

## Native execution and recovery

The native child emits its bounded first output fragment after GO and waits for one fixed internal resume byte. No remote text is passed to the subprocess. The verified parent enforces the original runtime deadline, checks the child is alive, and releases it only after authenticated Continue. The bounded publisher polls the original session for current control every 250ms while the hold is active, with a two-second request timeout and the existing ten-frames-per-second gateway ceiling. Control polling and output publication never block native capture. Stop or loss of control authority/transport sets the local cancellation flag. The parent terminates and verifies cleanup of its own worker scope before it can record Cancelled; uncertain cleanup remains unknown. Runtime expiry without continue is a bounded failed receipt with Deadline exceeded. No additional child syscalls or workspace permissions were granted.

A stop request can race natural completion after continue; the verified actual outcome wins. Stop is not a guarantee of cancellation and no arbitrary process is killed. If the result cannot be delivered, the durable local receipt remains unreconciled and the Hub retains claimed until explicit reconciliation or expiry. Existing restart and exact replay rules apply; control is never replayed into a new execution. Revoked current authority may prevent receipt delivery; that does not make the worker continue. The current short recipe has no live stderr; failure stderr remains available from the terminal receipt and observed stdout remains distinct.

## Real acceptance

The seven isolated lifecycle fixtures use real first-party OAuth, scoped MCP, certificate-bound loopback mTLS and the shared daemon; six exercise the actual native worker, one directly exercises the authenticated protocol for negative cases:

- Continue: first output observed while claimed, another grant of same actor and arbitrary input refused, identical continue replay, verified success, exact terminal output and restart reconciliation.
- Stop after GO: request remains claimed until the native worker is stopped and cleaned up, then verified cancelled; duplicate stop accepted and continue-after-stop denied.
- Deadline: no interaction, actual bounded native timeout, failure stderr and preserved observed stdout.
- OAuth revocation: while the verified worker is holding, revoked origin denies control poll and the worker is stopped; verified cleanup and cancellation.
- Supersede: continue followed by stop while the first output ACK is paused; stop wins before resume, both audit transitions recorded.
- Poll loss: deliberately stall the authenticated control response beyond the timeout; the worker stops, local cancelled receipt persists without Hub acknowledgement, restart/reconcile twice produces cancelled without execution replay.
- Policy: pre-GO and wrong-dispatch poll refused, continue before output refused, success without continue (including after stop) refused, current workspace grant downgrade, stale generation and terminal mutation refused. Unknown retains observed output without a successful receipt.

All live scenarios verify exact journal identity, receipt, audit, request quota and restart reconciliation. The negative fixture initially exceeded the existing gateway ten-frames-per-second budget; paced the test rather than relaxing that limit. The corrected test passed. The QA fault hook is feature-gated and cannot be configured by a wire request.

## Final verification

153 successful test executions across the final grouped configurations: 66 ordinary Runner tests, 4 explicit native Process fault/cleanup tests, 17 dedicated managed lifecycle/output/recovery/mixed-lane scenarios (7 new, 10 regression), 1 base OAuth/mTLS/native integration, 52 Hub/MCP regression tests with independent SDK enabled, and 13 Core tests without the optional OAuth feature. Zero failures in the final run. TypeScript check, isolated frontend build, both Rust formatting checks and git diff --check passed. Existing rustls ring deprecation warnings remain. Read/mutation-specific ignored native fault tests were not repeated, but actual mixed-lane tests passed. No production acceptance is implied.

## Remaining work

General live stderr, arbitrary-sized bounded spool, reviewed additional operation contracts, genuine off-host acceptance and mixed-version transport compatibility remain open. No unrestricted shell or host PID. Do not equate this development fixed-recipe lifecycle with a general remote terminal. The bounded two-stream/spool checkpoint is documented in [alpha-04d3-two-stream-spool.md](alpha-04d3-two-stream-spool.md); general operational commands remain an open parent ALPHA-04 gate. Production activation, restricted-role grants, mixed workload soak, complete initial Claim reply loss through lease expiry, and independent external-client acceptance remain separate gates. No worktree, live migration, service restart or laptop changes.

## Reproduce

    export PATH="$HOME/.cargo/bin:$PATH"
    unset RUST_MIN_STACK
    cargo build --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2 --bin roxi-agent
    qa=$(mktemp -d /tmp/roxi-lifecycle-final.XXXXXXXX)
    trap 'rm -rf -- "$qa"' EXIT
    install -m 700 crates/roxi-agent/target/debug/roxi-agent "$qa/roxi-agent"
    export ROXI_NATIVE_QA_BINARY="$qa/roxi-agent" ROXI_QA_PROCESS_ONLY=1
    cargo test --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2
    cargo test --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2 --lib process::process_worker::tests -- --ignored --skip process_crash_helper --test-threads=1
    for mode in hold_continue hold_stop hold_deadline hold_revoke hold_supersede hold_poll_loss hold_policy output output_loss output_policy completion authorize stall crash cancel mixed_read mixed_mutation; do
      export ROXI_QA_PROCESS_RECOVERY="$mode"
      bash scripts/test.sh --features local-mcp-oauth,qa-mutation-faults --test device_connections managed_issuer_real_https_auto_renewal_and_bound_credentials -- --nocapture || exit
    done
    unset ROXI_QA_PROCESS_RECOVERY
    bash scripts/test.sh --features local-mcp-oauth --test device_connections managed_issuer_real_https_auto_renewal_and_bound_credentials -- --nocapture
    unset ROXI_QA_PROCESS_ONLY
    export ROXI_QA_MCP_SDK_DIR="$HOME/.npm/_npx/4b4c857f6efdfb61/node_modules/@modelcontextprotocol/sdk"
    bash scripts/test.sh --features local-mcp-oauth --test mcp_process_admission --test local_mcp_oauth --test local_mcp_oauth_disabled --test mcp_mutation_admission --test project_workspaces --test mcp_oauth --test mcp_http_feasibility --test mcp_diagnostics --test device_connections --test device_protocol --test identity_organizations --test native_workers -- --test-threads=1
    bash scripts/test.sh --test mcp_process_admission --test project_workspaces -- --test-threads=1
    npm run types:check
    out=$(mktemp -d /tmp/roxi-lifecycle-ui.XXXXXXXX)
    trap 'rm -rf -- "$qa" "$out"' EXIT
    npm run build -- --outDir "$out" --emptyOutDir
