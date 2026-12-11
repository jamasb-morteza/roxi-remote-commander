# ALPHA-04E.1 — First scoped developer utility and process management tools

## Implementation

This is a first operational developer utility, not general shell or arbitrary argv execution. The existing native process owner supports workspace_manifest_check_v1. The reviewed operation is bound to the existing signed intent, exact actor/organization/project/workspace/machine, current execute grant, originating OAuth grant, pinned cwd and explicit local approval. The testing-only first-party OAuth MCP endpoint exposes it; legacy pending-only admission still accepts only the original probe.

The actual isolated Rust child checks the four fixed filenames composer.json, composer.lock, package.json, package-lock.json relative to its pinned cwd. It uses the existing confined read implementation (openat2 NO_XDEV/NO_SYMLINKS/NO_MAGICLINKS/BENEATH, regular single-link files, stable metadata and maximum 1 MiB per file), parses strict JSON, and requires a top-level object. No manifest contents, keys, dependencies, secrets, absolute host paths or parser messages are returned. Each file is reported as valid, missing, invalid (non-object or invalid JSON), or refused (unsafe, unreadable, oversized, changed or non-UTF8 file). A missing pathname is not a successful validation. A valid status means only JSON syntax and object root, not Composer/NPM schema, lock consistency, dependency resolution, installation or test success. Process success means the audit completed and is independent of the four findings. No install/build/script/hook is invoked.

The child switches only this recipe to the previously reviewed read-only Landlock/seccomp policy. The probe recipes retain their no-filesystem-access policy. The parent still verifies child identity, pinned cwd, cgroup CPU/RAM/PID limits, no network/clone and host-file access denial, GO, verified exit and scope cleanup. No new executable, arbitrary file name, shell text, environment, argument, stdin, host PID or additional filesystem mutation syscall is accepted. Runtime 100–8000ms. Combined input read cap 4MiB; four 32-byte fixed-format ASCII records (128 bytes total). The manifest output budget must be >=128; results cannot be silently cut in half. The parent and Hub independently validate the finite record grammar and exact order/cursor; the final receipt must equal the observed stream. The Hub trusts the authenticated scoped Runner's assertions of the actual file statuses, not independent remote content attestation.

The existing private SQLite process spool is migrated transactionally from user_version 0 to 1, preserving all old rows and expanding the per-job hard limit from 64 to 128 bytes. The cap remains independent of the request quota and existing max_page_count and job count. The publisher uses the existing capacity-one wakeup, persisted fragments before publish, exact idempotent append and explicit reconnect recovery. Manifest chunks are 32 bytes; old probes retain 16-byte transport limits. A forward PostgreSQL constraint and trigger extension accepts only the four ordered fixed-width manifest records and exact complete receipt, keeps the combined budget, restricts append to the existing authorized current dispatch and session, and prohibits terminal replacement. Observed prefixes remain separate from confirmed exit. No storage wait is promised bounded if the kernel stalls; stalled OS I/O is still a release gate.

## MCP process controls

The OAuth-only native MCP tools now include kill_process and interact_with_process (the latter aliases the existing interact_process contract without deleting the old tool). kill_process accepts organization_id, project_id and the job UUID; no signal or host PID. It delegates to the existing domain action and requires the original current process.request grant, verified actor, current project/workspace execute authority, eligible machine, live lease and committed GO. A hold or manifest check can receive stop; only the hold recipe accepts continue. Identical stop replay is idempotent; continue after stop is denied. Pending jobs still use cancel_job. No second request-quota charge for control or observation. The verified native owner, not the MCP handler, determines the actual terminal outcome. A stop racing an already completed job can be recorded while the Hub is claimed, but verified success wins. The isolated pilot list retains its legacy execution_enabled=false field, explicitly reports production_execution_enabled=false, isolated_managed_pilot and requires_local_approval. Consent text describes the scope expansion.

## Acceptance

- manifest_live: actual OAuth PKCE, MCP, mTLS, native owner and disposable files: valid composer.json, invalid composer.lock, missing package.json, refused package-lock.json symlink. Observe first record while claimed, empty non-EOF tail, reject continue, exact final continuation from cursor 32. Verify contents/symlink unchanged.
- manifest_loss: actual first-output ACK loss, complete local 128-byte spool and receipt, restart, recover missing records, reconcile twice, exact one claim and one logical request.
- manifest_stop_race: real manifest worker finished and local receipt durably stored while first output ACK is paused. Remote kill request is accepted as claimed, but the verified successful terminal result wins, with a single stop-request audit.
- kill_hold: actual approved native hold probe, kill through new tool, same actor different OAuth grant denied, exact duplicate accepted, continue-after-stop denied, verified cleanup/cancelled and restart reconciliation. Pre-GO stop rejected; terminal stop rejected by existing action.
- manifest_policy: real authenticated protocol negative fixture, not a subprocess: rejects pre-GO output, wrong stream/order, arbitrary content, replacement, forged complete receipt, invalid SQL append, fresh live append and terminal stop; duplicate exact fragment is accepted; authorized stop/poll then unknown retains observed prefix without fabricated success. Gateway rate ceiling preserved.
- Runner spool upgrade fixture: constructs the previous 64-byte table with an existing prefix, reopens through transactional migration, verifies preserved prefix and unknown recovery, stores all 128 bytes of a new report, refuses extra bytes, reopens and checks both records.
- Contract parity tests compare serialized operation and report grammar between Hub and Runner and reject insufficient report budget. Scope discovery tests fence all process tools including new aliases.

All acceptance uses isolated PostgreSQL and private disposable local state. No production service, database, external OAuth connection or laptop checkout changed. No worktree.

## Final verification

155 successful test executions across the final configurations: 68 ordinary Runner tests, 5 explicitly enabled native Process fault/cleanup tests, 5 new managed acceptance scenarios, 9 prior managed output/lifecycle/mixed-lane regression scenarios, 1 base OAuth/mTLS/native integration, 53 Hub/MCP regression tests with independent SDK enabled, and 14 Core tests without optional OAuth. Zero failures in the final runs. Native build, TypeScript check, isolated frontend build, both Rust formatting checks and git diff --check passed. Earlier duplicate targeted runs are not counted. Existing rustls ring deprecation warnings remain. Other ignored Read/Mutation-only native tests and remaining prior specialized lifecycle/fault scenarios were not repeated; the mixed-lane integration tests passed. No production acceptance is implied.

## Remaining ALPHA-04 gate

The current checkpoint provides real JSON manifest validation and the scoped tool names, but does not yet satisfy general remote terminal replacement. A useful next execution contract must support a locally approved executable/argv within the reviewed sandbox, actual Git/build/test workloads, larger bounded output/spool, meaningful exit status, stop/cancellation and confinement of spawned children. Do not equate this fixed built-in recipe with running composer, npm, cargo, git or arbitrary shell. General stdin/PTY, general executable selection, arbitrary host PID operations, high-volume output and production activation remain open. The rootless sandbox pilot already exists but its path-pinning, executable/image allowlist, managed admission and cleanup/recovery must be verified before remote admission. Prior real initial Claim-reply-loss/lease-expiry acceptance was completed separately in a1cae09 and is not re-opened here. Restricted roles, actual off-host/external client, mixed-version and resource soak gates remain separate.

## Reproduction

    export PATH="$HOME/.cargo/bin:$PATH"
    unset RUST_MIN_STACK
    cargo test --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2
    cargo build --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2 --bin roxi-agent
    qa=$(mktemp -d /tmp/roxi-operational-qa.XXXXXXXX)
    trap 'rm -rf -- "$qa"' EXIT
    install -m 700 crates/roxi-agent/target/debug/roxi-agent "$qa/roxi-agent"
    export ROXI_NATIVE_QA_BINARY="$qa/roxi-agent" ROXI_QA_PROCESS_ONLY=1
    cargo test --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2 --lib process::process_worker::tests -- --ignored --skip process_crash_helper --test-threads=1
    for mode in manifest_policy manifest_stop_race manifest_live manifest_loss kill_hold dual_backpressure dual_loss dual_unknown hold_continue hold_stop hold_poll_loss output_policy mixed_read mixed_mutation; do
      export ROXI_QA_PROCESS_RECOVERY="$mode"
      bash scripts/test.sh --features local-mcp-oauth,qa-mutation-faults --test device_connections managed_issuer_real_https_auto_renewal_and_bound_credentials -- --nocapture || exit
    done
    unset ROXI_QA_PROCESS_RECOVERY
    bash scripts/test.sh --features local-mcp-oauth --test device_connections managed_issuer_real_https_auto_renewal_and_bound_credentials -- --nocapture
    unset ROXI_QA_PROCESS_ONLY
    export ROXI_QA_MCP_SDK_DIR="$HOME/.npm/_npx/4b4c857f6efdfb61/node_modules/@modelcontextprotocol/sdk"
    bash scripts/test.sh --features local-mcp-oauth --test mcp_process_admission --test local_mcp_oauth --test local_mcp_oauth_disabled --test mcp_mutation_admission --test project_workspaces --test mcp_oauth --test mcp_http_feasibility --test mcp_diagnostics --test device_connections --test device_protocol --test identity_organizations --test native_workers -- --test-threads=1
    bash scripts/test.sh --test mcp_process_admission --test project_workspaces -- --test-threads=1
