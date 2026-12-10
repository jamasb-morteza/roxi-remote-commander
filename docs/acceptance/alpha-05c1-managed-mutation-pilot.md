# ALPHA-05C.1 — Managed MCP-to-Runner mutation pilot

Status: scoped development implementation and acceptance on joolio-dev. No production deployment or activation.

## Managed flow and security boundary

The explicit testing-only loopback mTLS gateway negotiates roxi.device.mutation.v1 separately from read and heartbeat. The server validates current certificate-bound device/session/profile identity and the admitted immutable project target. Offer and signed claim bind the exact mutation digest, workspace, root and dispatch. Claim provides a 120-second lease; the Runner pins the approved local root and parent and requires operator consent before claiming. The local durable mutation journal authorizes the worker once; immediately before GO, the server rechecks the lease, current session, write grant, project membership, development/testing environment and cancellation and records a one-use commit authorization. Authorization and cancellation serialize under the job lock. Once authorization is recorded, cancellation cannot falsely mark the job cancelled.

The existing isolated native Worker performs the actual revision-guarded Write/Edit. No new shell or arbitrary command capability. The local journal retains terminal receipts before upload; an authenticated same-dispatch replay reconciles metadata without executing the operation again. Unknown outcomes are not requeued. The normal migration adds lane-specific dispatch and immutable commit markers with constraints preserving the read-lane fence; it has only been exercised on an isolated database, not the live schema. Receipt output contains bounded path/size/revision metadata, not content. Existing payload caps remain (16 KiB operation, 1 MiB file).

Local first-party OAuth separately provides explicit files.write consent and admission: immutable opt-in account flag, explicit token scope and current workspace write grant; previous account bindings and tokens do not gain write privileges automatically. The ordinary application and external OAuth read pilot remain unchanged. The provisional community OAuth provider remains replaceable with official Passport when available.

The explicit local CLI run-managed-mutation DIR PROFILE_ID JOB_ID ROOT requires an interactive TTY, a disabled regular profile, loopback HTTPS endpoints and a trusted executable; it displays the offer and requires YES. Reconcile-managed-mutation uses the same profile/job and does not execute. The integration uses the trusted operator approval API, not an interactive terminal recording; non-TTY refusal is independently tested.

## Verified scenarios

- Actual MCP write/edit request using the dedicated test credential, signed mTLS claim, local approval, commit authorization, isolated Rust worker and authenticated receipt against real temporary files and PostgreSQL on joolio-dev.
- Wrong device/root and rejected approval, request replay and request-count quota, exact audit sequence, pre-commit cancellation, changed machine environment and downgraded grant, one-use authorization, refusal of cancellation after commit, exact receipt replay and explicit unknown state.
- Real first-party OAuth authorization code/PKCE write-scope admission, rejection of ordinary/unscoped credentials and missing workspace write grant, replay and revocation. Independent SDK HTTPS read path retained; the OAuth write admission and actual native mutation are separate fixtures, not a single OAuth-issued-token end-to-end execution.
- Process-global MCP tool registry fixtures use separate integration binaries for discovery, mutation admission and disabled local OAuth. This fixes a test registration race without weakening identity checks.

## Final development acceptance

- 49 isolated Hub tests passed, including actual managed mutation and read integration, local OAuth and external OAuth fixtures, independent SDK HTTPS read acceptance, protocol, quota, identity, authorization and workspace isolation. Registration-race regression passed after fixture separation; final combined run used one test thread per binary.
- 58 ordinary Runner tests and three explicitly invoked Linux-dependent mutation tests passed (pre-GO child death/root replacement, post-GO lost worker receipt, actual native mutation journal). Six other ignored entries were not rerun in this invocation (including the read crash helper and rootless sandbox fixture); real native read execution was also exercised by the Hub integration.
- Both Rust fmt checks, git diff --check, TypeScript checking, isolated frontend build and all 32 manifest asset checks passed. Existing rustls ring provider deprecation warnings remain. No visual browser acceptance performed.

## Remaining ALPHA-05C.2 and deployment gates

The pilot admits one managed operation per Store owner and excludes the read daemon through the existing Store lock. Shared scheduler/overlap leases and managed daemon concurrency remain open, as do the same OAuth-issued-token-to-Runner flow, timely automatic cancellation acknowledgment during validation, stalled peer and owner-crash acceptance, actual network-loss reconciliation, orphan staging cleanup, production payload retention/redaction review, restricted-role grants and staged migration/upgrade. Authority is rechecked before GO; revocation after commit authorization cannot undo authorized side effects. Admission-time token revocation semantics need review for outstanding intents. Real off-host/external client and production acceptance remain open. No live migrations, production service restart, worktree or laptop changes.

## Reproduce

Use the guarded isolated PostgreSQL runner and a privately copied trusted native binary:

    export PATH="$HOME/.cargo/bin:$PATH"
    cargo build --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2 --bin roxi-agent
    qa=$(mktemp -d /tmp/roxi-managed-mutation-qa.XXXXXXXX)
    trap 'rm -rf -- "$qa"' EXIT
    install -m 700 crates/roxi-agent/target/debug/roxi-agent "$qa/roxi-agent"
    export ROXI_NATIVE_QA_BINARY="$qa/roxi-agent"
    export ROXI_QA_MANAGED_MUTATION=1
    bash scripts/test.sh --features local-mcp-oauth --test device_connections --test local_mcp_oauth --test local_mcp_oauth_disabled --test mcp_mutation_admission --test project_workspaces -- --test-threads=1
