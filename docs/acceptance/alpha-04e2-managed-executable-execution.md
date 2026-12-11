# ALPHA-04E.2 — Managed executable/argv development acceptance

## Contract and authority

The explicit development-only managed Process lane now supports workspace_executable_v1. An OAuth process.request grant, execute workspace grant, locally pinned root, exact image/entry/argv/runtime approval, scoped claim and signed GO are mandatory. The Runner uses its existing scheduler, local operator approval and rootless Podman backend. It does not interpret argv through a host shell. Existing fixed-recipe wire digests, output grammar and admission fences remain unchanged. Production dispatch and normal production Gateway/Daemon operation are not enabled.

Executable requests require an exact local SHA-256 image ID, absolute entry, literal bounded argv (64 entries, 8192 total bytes), cwd ".", integral seconds from 1 to 30 and combined output budget from 1 to 32768 bytes. No image pull, environment overrides, host PID, stdin or PTY. The image and Podman configuration remain locally trusted. The existing pinned-root private snapshot (64 MiB/4096 entries/depth 32) excludes unsafe file types, symlinks, hardlinks and nested mounts; source is read-only and build artifacts remain ephemeral. CPU 25%, RAM 128 MiB, PID 16, two local slots, no network, and private 16 MiB /tmp plus 32 MiB /build remain in force.

## Durability and recovery

- SQLite spool v2 transactionally upgrades prior 64/128-byte spools; executable stdout/stderr have independent byte cursors and one combined 32 KiB retained budget. Raw capture is bounded to 2 MiB. UTF-8 fragments are framed incrementally; invalid bytes/NUL are replaced and flagged as truncated. Chunks are at most 4096 bytes; legacy recipes retain their old limits.
- Capture journals before publication; one paced publisher handles authenticated output and control independently of capture. Receipt is persisted before publisher settlement. Hub checks scope, dispatch, current origin, budget, UTF-8 boundaries, append-only ordering and exact replay; a forward PostgreSQL constraint/trigger also fences executable output and receipts. Both streams must exactly equal the verified executable receipt before terminal success/failure can be accepted. A revoked grant cannot publish missing output; an unconfirmed outcome is not promoted to success.
- Actual exit 0 means success; nonzero exit is preserved (1..255). Failure without a known workload exit is represented by -1 at the wire boundary, not a fabricated OS exit code. Stop uses scoped kill_process and confirmed removal; no arbitrary process signal API.
- A runtime journal stores job identity/proof, unique run ID, phase and inspected container ID. Restart after owner death removes only the verified orphan container (name, immutable ID and proof label), cleans private staging, releases the matching slot and records unknown if no verified receipt existed. Reconcile never launches the workload again. Ambiguous create remains fenced for operator investigation; cleanup cannot be guaranteed during a kernel stall or arbitrary host failure.

## Actual acceptance on joolio-dev

Isolated PostgreSQL at port 16432; disposable offline scratch image built from installed Git, Make, GCC, BusyBox and required libraries. No production service or database modified. Each real managed workload passes first-party OAuth, loopback mTLS, native daemon and operator approval, exact request quota and scoped result.

| Scenario | Verified result |
|---|---|
| executable_live | Actual Make/GCC compilation and execution, live output, verified terminal receipt |
| executable_git | Actual Git log in pinned snapshot |
| executable_fail | Actual Make exit code 2 preserved |
| executable_stop | Scoped remote stop of running workload, verified removal |
| executable_loss | Actual output ACK delay beyond timeout; durable 10000-byte stdout and Persian UTF-8 stderr, exact restart reconciliation, no duplicate execution |
| executable_crash | SIGKILL of QA owner while workload live; exact orphan removed on startup, slot released, unknown prefix retained, no replay |
| executable_truncated | Real output exceeds requested combined budget; bounded retained output and truncation |
| executable_policy | Actual authenticated negative wire tests: pre-GO, gap, invalid UTF-8 cursor, over-budget, conflicting/forged receipt and terminal append denied; exact replay accepted |

Reproduction:

    export PATH="$HOME/.cargo/bin:$PATH"
    bash crates/roxi-agent/tests/fixtures/sandbox/run_developer.sh --managed executable_live executable_git executable_fail executable_stop executable_loss executable_crash executable_truncated executable_policy

## Remaining release gates

This is scoped development acceptance, not a production release. General host shell, stdin/PTY, arbitrary host PID, persistent writeback, large repositories/symlink-based dependencies, hostile same-UID isolation and arbitrary image pulls remain outside this contract. Snapshot is not a globally atomic repository revision. Restricted-role grant review, staged deployment, external MCP/browser linking, mixed-version transport, measured concurrent-load/monitoring soak, off-host and power-loss acceptance remain separate mandatory ALPHA-06B.3/07/08/10 gates. Ambiguous container creation requires operator review.

## Final regression verification

133 successful test executions: 73 ordinary Runner tests, eight dedicated managed executable scenarios, 37 Hub/OAuth/protocol/workspace regression tests with local-mcp-oauth, and 15 process/workspace regression tests without that feature (overlapping suites counted as executions, not distinct tests). Rust format checks for both crates, TypeScript typecheck and git diff --check passed. The initial no-feature compile exposed an unguarded reference to the optional local OAuth module; it was corrected with a compile-time fail-closed gate, and the no-feature suite passed on rerun. Existing rustls deprecation warnings remain. Other ignored native tests, independent SDK-enabled acceptance and production release gates were not rerun here.
