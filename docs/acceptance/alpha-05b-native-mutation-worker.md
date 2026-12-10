# ALPHA-05B — Confined native mutation worker and durable authorization boundary

Status: scoped local-operator implementation and development acceptance on joolio-dev. Managed mutation dispatch, production activation and external AI acceptance remain closed.

## Implementation

NativeMutationBackend starts a fixed trusted Rust executable in a dedicated user systemd scope. It receives a typed WriteFile/EditFile operation, a pinned target parent directory FD and the exclusive Store lock FD over the private framed socket. The approved root is canonical, operator-selected, non-shared-writable, excludes agent state and the executable, and every internal parent is opened with openat2 beneath/no-symlink/no-cross-mount constraints. Local ext-family/XFS/Btrfs filesystem magic is required; actual acceptance is on the server's ext filesystem only. Root/parent identity and mount ID are checked again before granting side effects. The leaf operation cannot select another directory or reserved staging names.

The fixed worker applies a mutation-specific Landlock ABI >=4 policy on the pinned parent, permitting regular-file creation/removal/write and read, not execute, truncate, directory creation or cross-directory referral. Seccomp denies network and process creation, and denies direct write, mmap, duplication/unlock and chmod operations on the inherited owner lock FD. This is a fixed trusted typed worker, not a sandbox for hostile arbitrary native code. Parent verifies live cgroup membership and configured CPU 25%, RAM 128 MiB, swap 0 and PIDs 16, NoNewPrivs and Seccomp. The systemd runtime bound is 10 seconds. Host headroom is a safety admission measure, not request quota.

Two gates: verify confinement before validation; validate revision/operation under the existing directory lock before CommitReady. Parent reserves cancellation-versus-commit atomically, records a one-use SQLite authorization in a separate mutation journal, checks the pinned root/parent again, and releases GO. The authorization is deliberately before named staging creation, not a claim that the filesystem rename and SQLite are an atomic transaction. Revision recheck, staging fsync, atomic rename and parent fsync reuse the existing implementation. Before GO, cancellation or worker death cannot change the destination. After GO, cancellation is too late; a lost/invalid response or uncertain I/O/cleanup is unknown, never automatically retried. A verified result requires child termination and empty scope. A crash may leave a private staging file; automatic orphan cleanup is not implemented.

LocalMutationOwner holds the Store and journal through blocking task completion, including if the caller drops its waiting future. Journal identity/digest binds profile, job, project, workspace, actor, operation and root/parent identity. Separate mutation-journal.sqlite prevents read reconciliation from consuming mutation receipts. Accept-new rejects duplicate IDs, recovery marks unfinished work unknown; the authorization marker is retained. The local owner admits at most two operations, serializes same-profile journal ownership and uses existing cooperative directory flock. It is not the final integrated shared-host scheduler; cross-profile workspace-overlap leases and managed authority revalidation belong to ALPHA-05C. Same-UID hostile filesystem writers remain outside the cooperative CAS threat model. The user must reread and reconcile unknown outcomes, not blindly retry. No production DB migration or transport fence removal.

Operator-only CLI:
    roxi-agent mutate-file-isolated-local DIR PROFILE JOB PROJECT WORKSPACE ACTOR ROOT < operation.json
Use a trusted executable in a private non-shared-writable path and a disposable operator-owned workspace. Payload maximum 16 KiB, existing file cap 1 MiB. No new remote CLI/daemon route or OAuth capability.

## Acceptance

- 57 ordinary native tests passed. Seven explicitly invoked Linux-dependent tests passed: two mutation fault tests, one actual isolated mutation integration, three existing read fault tests and one actual isolated read supervisor integration. Existing sandbox runtime fixture was not rerun. The read crash helper is only called by its parent test.
- Actual unprivileged user systemd/cgroup v2 and Landlock ABI 4 on joolio-dev: create and edit Unicode content, stale revision, duplicate ID, separate durable receipts, pre-cancel, traversal/reserved names and symlink/hardlink refusal.
- Real child SIGKILL before GO and root replacement during authorization both left the original file unchanged. Actual write followed by intentionally discarded worker response returned unknown, retained the durable grant, and recovery refused re-execution. Atomic cancellation/commit reservation unit test passed. Existing read owner SIGKILL/Store fencing and concurrent read scopes passed; mutation-specific owner SIGKILL and post-rename power-loss tests were not performed.
- 31 guarded isolated PostgreSQL Hub regressions passed: 10 device connections (including real managed read integration), 12 project/workspace, 3 local OAuth, 5 native workers, 1 MCP diagnostics. Independent SDK option was not enabled in this run.
- Both Rust fmt checks and git diff --check passed. Existing rustls deprecation warnings remain. Early QA failures were corrected by allowing the required geteuid syscall only in the mutation policy and using private fixture file permissions; no relaxation of the shared-writable directory/file guard.
- No production change, service restart, worktree or laptop modification. Scope is native local acceptance only.

Reproduce:
    export PATH="$HOME/.cargo/bin:$PATH"
    cargo build --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2 --bin roxi-agent
    qa=$(mktemp -d /tmp/roxi-native-mutation-qa.XXXXXXXX)
    trap 'rm -rf -- "$qa"' EXIT
    install -m 700 crates/roxi-agent/target/debug/roxi-agent "$qa/roxi-agent"
    export ROXI_NATIVE_QA_BINARY="$qa/roxi-agent"
    cargo test --locked --manifest-path crates/roxi-agent/Cargo.toml --lib process::mutation_worker::tests -j 2 -- --ignored --test-threads=1
    cargo test --locked --manifest-path crates/roxi-agent/Cargo.toml --test native_mutation_worker -- --ignored
    cargo test --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2
    bash scripts/test.sh --features local-mcp-oauth --test project_workspaces --test local_mcp_oauth --test device_connections --test native_workers --test mcp_diagnostics

## Next gate

ALPHA-05C must integrate the existing fair admission/overlap leases, a distinct managed mutation lane, local consent, current scoped authority before GO, authenticated receipts and unknown reconciliation, first-party OAuth scope and end-to-end MCP write/edit. Preserve the existing mutation pending-only database fence until reviewed managed activation. Perform additional real crash/revocation/overlap/orphan and security acceptance before any production exposure.
