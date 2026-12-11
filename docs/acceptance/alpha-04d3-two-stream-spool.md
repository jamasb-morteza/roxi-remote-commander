# ALPHA-04D.3 — Bounded two-stream output and spool recovery

## Scope and compatibility

The isolated first-party OAuth managed process pilot adds a reviewed workspace_probe_dual_v1 recipe. The recipe is included in the existing signed operation digest and local consent. The two fixed ASCII streams are "workspace_probe_v1: ready\n" (26 bytes) and "workspace_probe_v1: diagnostic\n" (31 bytes). This is a fixed protocol subprocess, not arbitrary host stdout/stderr pipe capture or a general PTY. The worker's original confinement, runtime, root, resource and ownership policies are unchanged. Existing ordinary and hold probe behavior is preserved. The legacy non-OAuth admission endpoint still rejects additional recipes.

Each native fragment is at most 16 bytes, with a stream selector and independent byte cursor. The parent checks the exact recipe fragment, sequence, budget and final receipt, verifies child exit and empty cgroup. The approved output_limit_bytes is a combined budget; stdout has priority, stderr receives the remaining allowance. The reviewed dual recipe produces at most four fragments and 57 bytes, regardless of the requested limit. Successful process receipts can contain stderr for this exact recipe; read/mutation receipt validation remains strict. The scoped read_process_output endpoint has a stable independent cursor and per-stream truncation for the dual recipe, including a non-EOF live tail. The final successful receipt must extend both observed prefixes. Failed/cancelled/unknown output remains an observed prefix; an independent terminal diagnostic (if present) can be read from the result receipt. Observed output is never proof of exit or success.

## Durable capture and backpressure

Managed dual output is saved by the trusted parent in process_output_spool in the profile-specific process-journal.sqlite (private owner, exclusive Store/journal lock, FULL synchronous transactions). Each row is bound to the exact job/project/workspace/actor and dispatch/operation proof. Appends require the running state, matching digest, exact stream cursor, ASCII, nonempty fragment <=16 bytes and combined approved budget, with a hard 64-byte per-job spool ceiling. The existing journal maximum of 10,000 jobs, max_page_count=8192 and disk/memory reserve checks also apply. No workspace files or separate unbounded log directory. Prefix rows remain with their job journal, including after reconciliation; no automatic deletion of crash evidence is introduced.

A capacity-one wakeup channel notifies an independent publisher. A full wakeup queue coalesces notifications rather than dropping stored output. The publisher reads the bounded durable prefixes and advances independent acknowledged cursors, without retaining a SQLite transaction across network I/O. Capture has no network wait; it does perform synchronous durability commits and may stall on unresponsive storage. The existing worker deadline, cleanup and slot fence remain applicable, and stuck OS I/O is still a release gate. The terminal receipt/unknown marker is persisted before joining the publisher. A lost ACK leaves the exact local spool and receipt, not permission to rerun.

The forward SQL migration adds process_observed_stderr, combined budget and exact fixed-recipe prefix constraints, success receipt consistency and a monotonic append trigger for both streams. Live append requires original current session, generation, dispatch, committed GO, current scoped execute authority and originating OAuth grant, unexpired lease. Exact duplicate segment is idempotent; gap, overlapping extension, wrong stream/order, forged content, stale session and terminal append are refused. Existing gateway frame limits are unchanged.

The explicit reconciliation owner (idle disabled profile, same-UID control, exclusive Store) reads only a matching durable receipt or unknown marker and spool. RecoverOutput is separate from the live append command, available only for this dual recipe on a fresh current certificate-bound session for the original claimed dispatch with committed GO, unexpired lease and current original grant. It cannot authorize execution. It replays exact contiguous prefixes (or identical already stored segments) and then settles the existing durable outcome, with no new claim, local consent or subprocess launch. After an authenticated output rejection, publication stops; the terminal receipt/unknown gate independently decides settlement. This preserves existing ability to report a verified terminal receipt after origin revocation without publishing new observed chunks on revoked authority. Transport loss is not an authenticated rejection. Once terminal or expired, additional observed prefixes cannot be uploaded; the local spool is retained. The Hub trusts the scoped authenticated Runner's fixed observed output assertion; the spool is not remote cryptographic attestation of capture.

## Evidence

- dual_live: actual native worker, pause first stderr ACK while Hub is claimed, independently page full stdout and first stderr fragment, then exact continuation from both stream cursors.
- dual_truncated: combined 31-byte budget, 26 stdout + 5 stderr, per-stream truncation and exact terminal continuation.
- dual_backpressure: pause first network ACK, verify the real owner has already stored all 57 bytes and the terminal receipt in a read-only QA snapshot while the wakeup queue is bounded; release, drain and verify both prefixes.
- dual_loss: lose the first output reply, restart the daemon, replay stored missing chunks over new authenticated session and reconcile twice with one logical request/claim.
- dual_crash: kill only the disposable real daemon while it awaits stderr ACK and its verified local receipt is already committed; restart, recover both streams and exact receipt without re-execution.
- dual_revoke: revoke originating grant after actual output ACK loss. Recovered observed append is rejected; existing scoped completion gate settles the verified successful receipt while keeping only the previously committed observed prefix.
- Runner native crash test: real isolated child, trusted test owner persists first stderr fragment and is killed before final receipt processing. Store recovery, empty scope, durable scoped two-stream prefix, unknown without a fabricated receipt, and no replay.
- Ordinary spool test: exact scope and digest, running-only append, cursor/combined budget rejection, reopen and immutable unknown recovery.
- dual_unknown: authenticated mTLS policy and recovery fixture using a deliberately seeded pre-receipt journal snapshot (the native crash test separately proves capture durability). Pre-GO, invalid stream order, arbitrary bytes, wrong cursor and fresh live append rejected; recover missing prefixes before unknown, replay twice, no receipt, one quota unit.

All QA uses isolated PostgreSQL and disposable local state. The read-only SQLite crash/backpressure checks use the already locked SQLx 0.9.1 dependency explicitly as a dev dependency only. Initial fixture compilation lacked a direct SQLite dependency; corrected without changing runtime authority or package versions.

## Final verification

157 successful test executions across the final two grouped configurations, zero failures: 67 ordinary Runner tests, 5 explicitly enabled native Process fault/cleanup tests, 7 new managed dual-stream/recovery scenarios, 11 prior managed lifecycle/output/recovery/mixed-lane scenarios, 1 base OAuth/mTLS/native integration, 53 Hub/MCP regression executions with independent SDK enabled, and 13 Core tests without the optional OAuth feature. Both Rust formatting checks, native build and git diff --check passed. Existing rustls ring deprecation warnings remain. Prior ignored Read/Mutation-only native fault tests and four additional hold-specific scenarios were not repeated; the live mixed-lane regression passed. No production acceptance is implied.

## Remaining release gates

The reviewed scoped output/lifecycle slice is complete in development, not unrestricted remote terminal execution. The tiny fixed recipe does not establish high-volume arbitrary-output spool capacity, live PTY input, arbitrary executable/argv/host PID support, general kill tool compatibility or resource overhead under production load. General command policies and independently scoped tool acceptance remain in ALPHA-04/07. Mixed-version protocol rollout, off-host and external client acceptance, restricted DB roles, complete initial Claim reply loss through actual lease expiry, stalled OS I/O, full measured workload soak and retention/backup acceptance remain ALPHA-06B.3/08/10/11 gates. No production enablement, live migration, service restart, laptop modification, or worktree.

## Reproduce

    export PATH="$HOME/.cargo/bin:$PATH"
    unset RUST_MIN_STACK
    cargo test --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2
    cargo build --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2 --bin roxi-agent
    qa=$(mktemp -d /tmp/roxi-process-dual.XXXXXXXX)
    trap 'rm -rf -- "$qa"' EXIT
    install -m 700 crates/roxi-agent/target/debug/roxi-agent "$qa/roxi-agent"
    export ROXI_NATIVE_QA_BINARY="$qa/roxi-agent" ROXI_QA_PROCESS_ONLY=1
    cargo test --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2 --lib process::process_worker::tests -- --ignored --skip process_crash_helper --test-threads=1
    for mode in dual_backpressure dual_live dual_truncated dual_loss dual_crash dual_revoke dual_unknown hold_continue hold_stop output output_loss output_policy completion authorize stall crash cancel mixed_read mixed_mutation; do
      export ROXI_QA_PROCESS_RECOVERY="$mode"
      bash scripts/test.sh --features local-mcp-oauth,qa-mutation-faults --test device_connections managed_issuer_real_https_auto_renewal_and_bound_credentials -- --nocapture || exit
    done
    unset ROXI_QA_PROCESS_RECOVERY
    bash scripts/test.sh --features local-mcp-oauth --test device_connections managed_issuer_real_https_auto_renewal_and_bound_credentials -- --nocapture
    unset ROXI_QA_PROCESS_ONLY
    export ROXI_QA_MCP_SDK_DIR="$HOME/.npm/_npx/4b4c857f6efdfb61/node_modules/@modelcontextprotocol/sdk"
    bash scripts/test.sh --features local-mcp-oauth --test mcp_process_admission --test local_mcp_oauth --test local_mcp_oauth_disabled --test mcp_mutation_admission --test project_workspaces --test mcp_oauth --test mcp_http_feasibility --test mcp_diagnostics --test device_connections --test device_protocol --test identity_organizations --test native_workers -- --test-threads=1
    bash scripts/test.sh --test mcp_process_admission --test project_workspaces -- --test-threads=1
