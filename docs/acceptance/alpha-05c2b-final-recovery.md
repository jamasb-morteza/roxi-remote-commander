# ALPHA-05C.2b — Orphan-safe staging and final recovery acceptance

Scope: isolated development native and managed mutation pilot on joolio-dev. Production remains disabled. This document supersedes the staging, default-stack and late-receipt gaps in alpha-05c2b-authenticated-mixed-lane-recovery.md.

## Durable staging and recovery

After one-use commit authorization, create an anonymous O_TMPFILE inode in the pinned target parent. Write the bounded content, preserve the accepted metadata and fsync. Obtain its statx device, inode, birth timestamp, mount ID, owner and file kind. The native worker sends the stage identity to its trusted parent. The parent records the job-bound proof and exact root/parent identity in the SQLite mutation journal before allowing linkat to create the random named staging entry. A second handshake revalidates the parent before rename. The existing cooperative directory lock, revision check, atomic rename, RENAME_NOREPLACE for creation, and directory fsync remain in force. No fallback to untracked named staging if the required Linux/filesystem facilities are unavailable.

Following verified worker cleanup, the owner checks the exact recorded name in the pinned parent and clears its durable record only after directory sync. On startup under exclusive Store ownership, recover unfinished jobs as unknown and recover at most 32 recorded staging entries per profile. No directory-wide prefix scan or blind deletion. A missing entry is harmless (it may never have been linked or already renamed). Replaced root/parent/name, unexpected owner, file type, mount, birth time or link count fail closed. Cleanup errors retain the record and fence affected execution. A named staging inode moved elsewhere by an external writer is not searched for or deleted. The guarantee is cooperative same-UID filesystem ownership, not protection against a hostile same-UID process racing between stat and unlink. On reboot/mount identity change or unsupported filesystem, manual inspection may be required. The legacy direct local mutation API uses anonymous staging but has no durable job journal; crash-safe named-stage recovery applies to the isolated and managed owners only. Existing orphan names without provenance are not automatically removed.

LocalMutationOwner now admits one operation or inspection at a time (both local permits are acquired); this prevents journal recovery racing a live local worker. The managed shared Scheduler still supports two independent worker slots, scoped concurrency and overlap leases. Product quota remains request-count only.

Native acceptance includes actual owner SIGKILL after GO and stage linking, before final rename; recovery removes only the recorded staging inode, preserves the destination and an unrelated similarly prefixed file, is repeatable and rejects job replay. Replacement-name and replacement-root variants preserve the replacement and fence cleanup. Earlier pre-GO parent death, lost post-commit receipt and real native isolation tests also pass. Tests are process-crash scenarios on the server's actual local filesystem, not a power-loss or arbitrary hostile writer guarantee.

## Cancellation racing terminal failure receipt

A Hub cancellation and Complete serialize under the same locked job row. If a valid failed worker receipt arrives after an accepted pre-commit cancellation (live lease, matching dispatch, current mTLS identity/grant, no commit authorization), finalize cancelled, not failed. Retain the canonical failed receipt digest in a dedicated immutable database column, not in the public execution receipt. A replay of that exact digest for that dispatch is idempotently acknowledged as cancelled. Success and post-commit cancellation remain fenced; ordinary completion-first terminal states cannot be overwritten by cancellation. The local durable receipt remains unchanged, and the runner reports the authoritative cancelled ACK to the Scheduler. Replay does not execute the worker.

Real fault acceptance deliberately uses a stale expected revision (failure before GO), pauses the failed completion message, accepts cancellation, commits the Hub terminal state, drops the ACK, and reconciles twice. It checks the exact audit sequence, no commit authorization, no public execution receipt, and unchanged file. Separate fault variants retain the existing reconnect rate limit rather than increasing it. The additional variant is ROXI_QA_LATE_CANCEL_ONLY=1.

## Default-stack acceptance

The large debug test formerly overflowed its stack inside nested application router calls and the nested mixed-lane fixture. Execute the test HTTP requests through a separate Laravel application-context task; move the mixed-lane fixture to a distinct scheduled application-context task with owned inputs. Both remain in the same isolated test context and preserve real HTTP routing, mTLS and native workers. The tests now run without RUST_MIN_STACK overrides. This is debug acceptance, not a claim about every possible production stack or workload.

## Final verification

58 ordinary native tests, five explicitly invoked Linux-dependent native mutation fault/integration tests, two opt-in OAuth/fault integrations (including the independent late-cancellation variant) and 49 isolated Hub tests passed: 114 successful executions across configurations, zero failures in the final run. All ran with RUST_MIN_STACK unset. Earlier attempts exposed fixture stack overflow and a reconnect-budget conflict; separated app-context tasks and fresh fault fixtures resolved these without increasing stack or rate limits. Both Rust formatting checks and git diff --check passed. No frontend changes. Existing ignored read/sandbox fixtures were not rerun.

## Reproduce

    export PATH="$HOME/.cargo/bin:$PATH"
    unset RUST_MIN_STACK
    cargo test --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2
    cargo build --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2 --bin roxi-agent
    qa=$(mktemp -d /tmp/roxi-final-recovery.XXXXXXXX)
    trap 'rm -rf -- "$qa"' EXIT
    install -m 700 crates/roxi-agent/target/debug/roxi-agent "$qa/roxi-agent"
    export ROXI_NATIVE_QA_BINARY="$qa/roxi-agent"
    cargo test --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2 --lib process::mutation_worker::tests -- --ignored --skip mutation_crash_helper --test-threads=1
    cargo test --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2 --test native_mutation_worker -- --ignored --test-threads=1
    export ROXI_QA_MANAGED_MUTATION=1 ROXI_QA_LOCAL_OAUTH_MUTATION=1 ROXI_QA_LATE_CANCEL_ONLY=1
    bash scripts/test.sh --features local-mcp-oauth,qa-mutation-faults --test device_connections managed_issuer_real_https_auto_renewal_and_bound_credentials -- --nocapture
    unset ROXI_QA_LATE_CANCEL_ONLY
    bash scripts/test.sh --features local-mcp-oauth,qa-mutation-faults --test device_connections managed_issuer_real_https_auto_renewal_and_bound_credentials -- --nocapture
    unset ROXI_QA_LOCAL_OAUTH_MUTATION
    bash scripts/test.sh --features local-mcp-oauth --test device_connections --test device_protocol --test project_workspaces --test mcp_mutation_admission --test local_mcp_oauth --test local_mcp_oauth_disabled --test native_workers --test mcp_http_feasibility --test mcp_oauth --test mcp_diagnostics --test identity_organizations -- --test-threads=1 --nocapture

## Remaining production gates

The production migration and restricted role grants, actual off-host external client acceptance, stalled OS I/O, outstanding OAuth-token revocation policy, resource overhead and rollout/rollback acceptance remain tracked by ALPHA-06B.3/07/08/10. No production service restart, schema migration or feature activation. No laptop or worktree changes. Independent external SDK wire and unrelated ignored read/sandbox fixtures are not part of this final targeted acceptance run. Existing Rustls deprecation warning remains.
