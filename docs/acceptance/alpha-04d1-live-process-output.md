# ALPHA-04D.1 — Bounded observed output before terminal receipt

Scope: existing fixed workspace_probe_v1 recipe, same-UID local consent, isolated OAuth/mTLS process lane. The earlier fe54444 checkpoint paginates terminal receipts; this adds actual incremental worker-to-Hub output before the terminal receipt. No new recipe, arbitrary executable, stdin, host PID or production transport.

## Capture and backpressure

The verified native child sends its fixed ASCII stdout in contiguous frames of at most 16 bytes, followed by its existing receipt. The parent checks every frame against the independently known bounded recipe output and the exact byte cursor, checks the final receipt, waits for successful child exit, and verifies the cgroup is empty. The recipe output is at most 26 bytes total, additionally limited by the approved output_limit_bytes. Existing runtime, seccomp, Landlock, pinned cwd, memory/CPU/PID and parent-death rules are unchanged.

After confirmed GO the managed owner hands the original session to an asynchronous publisher. The native output path uses a nonblocking, capacity-two queue, sufficient for every permitted frame of this recipe. No network request or queue wait stalls native output capture. Each publisher request has a two-second timeout. If publication fails, stop publishing; do not retry execution. The owner persists the verified terminal receipt or unknown marker before joining the publisher and attempts final delivery only after the publisher has returned the session. A lost output ACK can leave a durable local receipt and a claimed Hub job. Existing explicit reconciliation sends the matching receipt, not a new job or new worker. The scheduler slot and Store ownership span capture, cleanup and delivery. A partial locally observed but undelivered fragment is not independently recoverable; only the Hub-committed prefix and eventual verified receipt are durable. This is intentionally a bounded fixed-recipe transport, not a generic unbounded log spool.

## Hub authority and cursor contract

The Output wire command includes the exact job UUID, dispatch UUID, byte cursor and data. A current certificate/session/generation, scoped routing snapshot, workspace execute grant, originating OAuth authority, unexpired lease and committed GO are mandatory. The accepted bytes must be an exact portion of the reviewed recipe at that cursor. Appends must be contiguous, and an exact already-stored segment is idempotent. Reject gaps, overlapping extensions, arbitrary text, wrong dispatch, stale generations, pre-GO and terminal appends. A forward PostgreSQL migration adds the durable observed stdout prefix. The SQL constraint enforces the approved recipe, budget, GO and prefix consistency with a successful terminal receipt; the append-only trigger prevents shrinkage, replacement and terminal changes. It adds no new database role grants or production enablement.

The existing read_process_output tool requires current scoped process.request access and current workspace grant. It returns:
- source=observed: prefix captured before terminal verification; this is never evidence of exit or success.
- source=receipt: verified terminal receipt stream.
- source=null: no available output yet.
- next_cursor: byte offset in the same job and stream. At the live tail the page is empty, next_cursor stays at the same offset and eof=false. Poll later; do not create a new intent.
- eof=true: terminal state and no more bytes in the selected stored stream. An unknown/cancelled/failed process may end with only an observed stdout prefix, which remains distinguishable from a receipt. A successful receipt extends the previously observed prefix without invalidating its cursor.

Page size remains 4–4096 bytes with UTF-8 boundaries and a 32768-byte cursor limit. The current reviewed probe has no live stderr; its bounded failure stderr is available through the existing verified terminal receipt. Generic MCP result retrieval still requires process authority. Output pages, chunks and reconciliation do not consume additional logical request quota. No raw PTY or arbitrary process log exposure is introduced.

## Acceptance

- Actual native worker through the shared daemon and authenticated OAuth/MCP/mTLS: pause the first output ACK after Hub commit, read the live first 16 bytes while the Hub job is still claimed, read an empty non-EOF tail, and observe no stderr. Release ACK, restart and reconcile. Resume from cursor 16 against the final receipt with no duplicate bytes.
- Actual lost output ACK: Hub keeps first prefix, local worker finishes and persists the receipt. Restart daemon and reconcile twice. Same cursor returns the remaining bytes from the terminal receipt, with one claim and one success audit sequence. Terminal prefix shrinkage is rejected by SQL.
- Authenticated protocol negative fixture (without executing a subprocess): pre-GO, wrong dispatch, gaps, non-recipe text, partial-overlap extension, revoked execute grant, fresh/stale generation and terminal append denied; exact duplicate segment succeeds. After unknown settlement, observed prefix remains readable as observed, no successful receipt exists. Actor/organization/scope denial and generic result bypass remain covered by earlier process admission tests.
- Existing native and managed cancellation, crash, lost GO/completion replies, stalled Check, mixed Process/Read and Process/Mutation revocation regression remain applicable.

## Final verification

146 successful test executions across the final grouped configurations: 3 new dedicated output scenarios, 66 ordinary Runner tests, 4 explicit native Process fault/cleanup tests, 7 existing managed recovery/mixed-lane scenarios, 1 base OAuth/mTLS/native integration, 52 Hub/MCP regression tests with independent SDK enabled, and 13 Core tests without the optional OAuth feature. Zero failures in the final runs. Both Rust formatting checks and git diff --check passed. Existing rustls ring deprecation warnings remain. Read/mutation-specific ignored native fault tests were not repeated in this checkpoint (the mixed native integration tests were repeated). Initial edit script assertion failed before applying its intended changes; corrected and validated. No production release acceptance is implied.

## Remaining ALPHA-04D

ALPHA-04D.2 remains open: reviewed post-GO remote stop/termination with explicit request versus verified outcome, scoped typed interaction (never arbitrary PID or shell), actual long-running reviewed lifecycle acceptance, and any additional stream types or larger bounded spooling required for those operations. This short fixed recipe does not emit live stderr. No claim is made of general stdout/stderr streaming for arbitrary processes, live PTY input, automatic retransmission of missing chunks, or human-operated terminal acceptance. The additive process wire command is tested with matched Hub and Runner builds; mixed-version rollout/negotiation remains an independent release gate. Initial Claim-reply loss through full expiry, restricted DB roles, production rollout, external-client/off-host acceptance and resource soak remain ALPHA-10 gates. No worktree, live migration, service restart or laptop changes.

## Reproduce

    export PATH="$HOME/.cargo/bin:$PATH"
    unset RUST_MIN_STACK
    cargo build --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2 --bin roxi-agent
    qa=$(mktemp -d /tmp/roxi-process-stream.XXXXXXXX)
    trap 'rm -rf -- "$qa"' EXIT
    install -m 700 crates/roxi-agent/target/debug/roxi-agent "$qa/roxi-agent"
    export ROXI_NATIVE_QA_BINARY="$qa/roxi-agent" ROXI_QA_PROCESS_ONLY=1
    for mode in output output_loss output_policy completion authorize stall crash cancel mixed_read mixed_mutation; do
      export ROXI_QA_PROCESS_RECOVERY="$mode"
      bash scripts/test.sh --features local-mcp-oauth,qa-mutation-faults --test device_connections managed_issuer_real_https_auto_renewal_and_bound_credentials -- --nocapture || exit
    done
    unset ROXI_QA_PROCESS_RECOVERY
    bash scripts/test.sh --features local-mcp-oauth --test device_connections managed_issuer_real_https_auto_renewal_and_bound_credentials -- --nocapture
    unset ROXI_QA_PROCESS_ONLY
    cargo test --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2
    cargo test --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2 --lib process::process_worker::tests -- --ignored --skip process_crash_helper --test-threads=1
    export ROXI_QA_MCP_SDK_DIR="$HOME/.npm/_npx/4b4c857f6efdfb61/node_modules/@modelcontextprotocol/sdk"
    bash scripts/test.sh --features local-mcp-oauth --test mcp_process_admission --test local_mcp_oauth --test local_mcp_oauth_disabled --test mcp_mutation_admission --test project_workspaces --test mcp_oauth --test mcp_http_feasibility --test mcp_diagnostics --test device_connections --test device_protocol --test identity_organizations --test native_workers -- --test-threads=1
    bash scripts/test.sh --test mcp_process_admission --test project_workspaces -- --test-threads=1
