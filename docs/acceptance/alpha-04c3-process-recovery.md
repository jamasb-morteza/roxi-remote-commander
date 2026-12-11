# ALPHA-04C.3 — Mixed-lane and daemon recovery acceptance

Scope: existing explicit same-UID local Linux development daemon, fixed workspace_probe_v1 recipe, isolated PostgreSQL, first-party OAuth, loopback HTTPS and certificate-bound mTLS. No production transport, new recipe, arbitrary executable, shell, input stream, host PID or unsolicited execution.

## Startup and reconciliation

The process-enabled daemon recovers existing profile-specific process journals while holding the exclusive Store lock, before admitting any work. Accepted/running rows become unknown, never successful. A corrupt or inaccessible journal fences the affected profile; an absent journal is not created by startup recovery. Consent is not restored. The normal daemon does not enable this pilot or perform process-journal recovery.

    roxi-agent process-pilot-reconcile DIR PROFILE JOB
    roxi-agent process-pilot-status DIR PROFILE

Reconcile reserves the idle disabled profile exclusively for a bounded network task. It cannot coexist with an active read, mutation, process, ordinary connection, enrollment or certificate operation for that profile. It uses the existing local managed credential and checks the exact durable scoped journal proof against the authenticated offer and dispatch. Only an existing receipt or unknown marker can be reconciled. It cannot claim, approve, launch or retry execution. The caller observes reconciling, reconciled, or reconcile_rejected; failure leaves the original durable record available for later explicit inspection. Close refuses to detach an active reconciliation; graceful shutdown joins the bounded reconciliation task. A repeated request for the same durable outcome is idempotent. Local admission also recognizes a fenced native process backend, so new shared execution cannot proceed under a false isolation assertion.

## Actual fault acceptance

A compile-feature-gated combined loopback fault listener reuses the process-local single-job QA fault plan, with no wire control, production registration or relaxation of the authentication/rate/resource limits. Each scenario runs in a fresh test application/Store; the actual OAuth code exchange, MCP request admission, local consent, scheduler, mTLS and native confinement are exercised.

- Completion reply loss: Hub commits the success, the local journal retains its unreconciled successful receipt, and the connection drops before acknowledgement. Stop and restart the daemon. Reconcile twice; the exact result remains unchanged, with only one claimed/authorized/succeeded audit sequence.
- Authorization reply loss: Hub authorizes but the parent never receives GO authority. Native worker does not receive GO. Local journal marks unknown; after restart, explicit reconciliation marks the original Hub dispatch unknown. No fake success or retry.
- Stalled Check: the QA server delays Check beyond the client's bounded deadline, before native release. Unknown is recorded and reconciled; there is no authorized event.
- Actual daemon crash: spawn a disposable trusted QA daemon subprocess. Pause authorization of the real verified native worker before GO, then kill and reap only that test daemon. Its inherited Store lock prevents a competing owner until the worker has exited. Verify the journal still has a running row. Start and stop the replacement daemon before calling reconcile, verifying startup alone converted running to unknown. Reopen, reconcile twice and verify no receipt or replay. Depending on the ordering of the dead connection and Hub authorization, its audit may include the committed authorization; neither ordering produces success.
- Active remote cancellation: pause the actual verified worker before GO; cancel the claimed request via the Hub and release the gate. The worker does not execute the probe; the durable cancelled result survives restart and repeated reconciliation.
- Mixed Process/Read: run separate authenticated profiles/projects on the same daemon and scheduler, approve the sibling native read while the process is held before GO, revoke only the process's originating OAuth grant, and confirm the sibling read succeeds with the correct structured file receipt and the process becomes unknown without an authorization event.
- Mixed Process/Mutation: approve an independently scoped sibling create_directory while the process is paused; both actual native workers reach their respective GO boundaries. Revoke the process grant and release both gates; the sibling creates exactly its authorized directory and the process remains unknown without GO. Existing file contents remain intact. Sibling read/mutation jobs are submitted by trusted test domain actions under the sibling actor's current grant; the process request uses actual first-party OAuth/MCP admission.

Every recovery checks exact scoped identity, audit and one request quota unit for the original process intent. Independent actors and workspaces, overlapping-workspace exclusion and shared capacity remain enforced by the scheduler. The mixed live tests cover distinct roots in pairs (Process/Read and Process/Mutation), not three simultaneously executing workers; the configured host capacity is two. Earlier scoped admission tests cover overlap and shared lane limits. The existing base Process fixture also tests queued withdrawal, fresh consent, real same-UID daemon approval, scoped routing, receipt and replay.

## Remaining production gates

The scoped development acceptance is separate from release acceptance. Actual loss of the initial Claim reply followed by the full 120-second Hub lease expiry is not newly exercised here; the existing fail-closed behavior leaves an unacknowledged claim to expire unknown, with no locally authorized replay. Keep this explicit in ALPHA-10, along with restricted-role grants, stalled OS I/O, mixed workload soak, resource overhead, and off-host/external-client acceptance. Also review older read/mutation launcher descriptor ownership; this checkpoint does not change those launchers. Remote cancellation after GO and incremental process output/interaction remain ALPHA-04D. Independent rootless sandbox acceptance and human-operated terminal approval are not claimed. No production migration, activation, service restart, laptop modification, or new worktree.

## Final verification

155 successful test executions across configurations: 66 ordinary Runner tests, 16 explicitly enabled native Process/Read/Mutation worker and fault tests, seven dedicated managed daemon fault/mixed-lane scenarios, one base real managed OAuth/native integration, 52 Hub/MCP integration/regression tests with independent SDK enabled, and 13 Core tests without the optional OAuth feature. Zero failures in the respective final successful runs; no RUST_MIN_STACK override. Both Rust formatting checks and git diff --check passed. Existing rustls ring deprecation warnings remain. The tests do not establish full production release acceptance.

## Reproduce

    export PATH="$HOME/.cargo/bin:$PATH"
    unset RUST_MIN_STACK
    cargo build --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2 --bin roxi-agent
    qa=$(mktemp -d /tmp/roxi-process-recovery.XXXXXXXX)
    trap 'rm -rf -- "$qa"' EXIT
    install -m 700 crates/roxi-agent/target/debug/roxi-agent "$qa/roxi-agent"
    export ROXI_NATIVE_QA_BINARY="$qa/roxi-agent" ROXI_QA_PROCESS_ONLY=1
    for mode in completion authorize stall crash cancel mixed_read mixed_mutation; do
      export ROXI_QA_PROCESS_RECOVERY="$mode"
      bash scripts/test.sh --features local-mcp-oauth,qa-mutation-faults --test device_connections managed_issuer_real_https_auto_renewal_and_bound_credentials -- --nocapture || exit
    done
    unset ROXI_QA_PROCESS_RECOVERY
    bash scripts/test.sh --features local-mcp-oauth --test device_connections managed_issuer_real_https_auto_renewal_and_bound_credentials -- --nocapture
    unset ROXI_QA_PROCESS_ONLY
    cargo test --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2
    cargo test --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2 --lib process::process_worker::tests -- --ignored --skip process_crash_helper --test-threads=1
    cargo test --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2 --lib process::read_worker::tests -- --ignored --skip native_crash_helper --test-threads=1
    cargo test --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2 --lib process::mutation_worker::tests -- --ignored --skip mutation_crash_helper --test-threads=1
    cargo test --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2 --test native_read_worker --test native_mutation_worker -- --ignored --test-threads=1
    export ROXI_QA_MCP_SDK_DIR="$HOME/.npm/_npx/4b4c857f6efdfb61/node_modules/@modelcontextprotocol/sdk"
    bash scripts/test.sh --features local-mcp-oauth --test mcp_process_admission --test local_mcp_oauth --test local_mcp_oauth_disabled --test mcp_mutation_admission --test project_workspaces --test mcp_oauth --test mcp_http_feasibility --test mcp_diagnostics --test device_connections --test device_protocol --test identity_organizations --test native_workers -- --test-threads=1
    bash scripts/test.sh --test mcp_process_admission --test project_workspaces -- --test-threads=1

The read fixture initially expected plain content instead of the structured read receipt; the cancellation fixture initially expected unknown instead of cancelled after reconciliation. Both expectations were corrected and the respective scenarios passed on rerun; no authority or isolation policy was relaxed.
