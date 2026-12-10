# ALPHA-05C.2a — Shared execution scheduler and managed mutation daemon

Status: isolated development implementation and acceptance on joolio-dev. No production deployment or activation.

## Shared execution ownership

The existing ReadSupervisor owns the single scoped Scheduler for both read/search and native mutations. Requests share host capacity (two workers in this pilot), profile/project/actor limits, fair admission and the existing conservative exclusive overlapping-root leases. Native mutation uses write_heavy admission, not a second pool. Both backends preserve their operation-specific confinement. Hardware capacity is not product quota.

A mutation requires explicit operator consent, canonical locally selected root, authenticated profile/organization/device/binding and a matching offer digest. The owner pins the root and parent and compares their root identity with the Scheduler's registered pinned workspace. It revalidates the workspace before start. Local pending consent has a 30-second admission window; Claim occurs only after the Scheduler grants capacity and workspace ownership. Queued cancellation/expiry is local withdrawal, not a Hub cancellation receipt; the original pending intent can still be cancelled through MCP. No write is attempted until Claim and the one-use Hub/local journal commit fences succeed.

The existing isolated native Worker flow is shared with the single-operation CLI. Separate mutation journals recover once per owner/profile, never on an in-flight reconnect. A blocking worker retains the Store lock until it actually finishes. The Scheduler releases the slot after task join, including delivery; uncertain native cleanup or panic fences further admission for both lanes. Success/failure receipts remain durable and authenticated replay never executes the operation. Hub Check validates current session/lease/grant and reports requested cancellation before commit; a cancellation observed after failed native validation is acknowledged only after the worker stops. Post-commit cancellation remains denied.

## Daemon pilot

Use a privately installed trusted native binary and dedicated test state, never the deployed service:

    roxi-agent daemon-mutation-pilot-isolated DIR
    roxi-agent mutation-pilot-open DIR PROFILE
    roxi-agent mutation-pilot-inspect DIR PROFILE JOB
    roxi-agent mutation-pilot-status DIR PROFILE
    roxi-agent mutation-pilot-approve DIR PROFILE CONSENT ROOT
    roxi-agent mutation-pilot-cancel DIR PROFILE PROJECT JOB
    roxi-agent mutation-pilot-reconcile DIR PROFILE JOB
    roxi-agent mutation-pilot-close DIR PROFILE

Open establishes the test profile's certificate-bound session before an MCP client submits a routed intent. Inspect returns one-use consent, expiry 30 seconds; approve requires an interactive TTY/YES in the CLI and the explicitly selected root. The daemon control socket remains same-UID. Independent network tasks do not block the control loop. The approved mutation session moves to the queued/running owner; after terminal ACK, it returns to the daemon for the next operation and idle heartbeat. Failed transport requires explicit reconnect/reconciliation. Same-profile read and mutation sessions are mutually exclusive because Hub generations fence earlier sessions. Different profiles can use both lanes under the same Scheduler. Explicit close drains active work before releasing profile ownership. Normal daemon and read-only pilot refuse the mutation control action.

## Verification

The opt-in managed integration uses real temporary workspaces, PostgreSQL, HTTPS/mTLS, delegated systemd scopes, Landlock and Rust workers on joolio-dev. Two independent profiles and projects: distinct roots admitted two active operations in one scheduling turn; a shared root admitted only one, with the write still pending_approval until the read released the lease. Files/receipts and scope-bound cancellation were checked. Real same-UID daemon socket exercised consent, duplicate approval refusal, explicit online Open, two successive writes on a reused session, receipt replay and shutdown. Prior actual MCP test-credential Write/Edit, quota, cancellation, revocation and native read integration reran. The independent first-party OAuth scope fixture remains separate from the mutation execution fixture.

Final run: 49 isolated Hub tests, 58 ordinary Runner tests and three explicitly invoked native mutation fault/integration tests passed. The strengthened production/read-only daemon rejection test also passed separately (already included in the 58-test suite). Six unrelated ignored entries were not rerun. Independent external SDK wire option was not enabled in this run. Both Rust formatting checks and git diff --check passed; existing rustls deprecation warnings remain.

The large debug integration fixture required RUST_MIN_STACK=16777216 for the test harness; initial default-stack executions overflowed despite boxing some nested futures. A fixture also initially attempted routing while the Runner was offline; it was corrected without weakening online routing. The standard native tests run without the larger stack. Do not interpret this as production stack-size acceptance. No frontend changes.

## Reproduce

    export PATH="$HOME/.cargo/bin:$PATH"
    cargo test --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2
    cargo build --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2 --bin roxi-agent
    qa=$(mktemp -d /tmp/roxi-mixed-qa.XXXXXXXX)
    trap 'rm -rf -- "$qa"' EXIT
    install -m 700 crates/roxi-agent/target/debug/roxi-agent "$qa/roxi-agent"
    export ROXI_NATIVE_QA_BINARY="$qa/roxi-agent"
    cargo test --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2 --lib process::mutation_worker::tests -- --ignored --test-threads=1
    cargo test --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2 --test native_mutation_worker -- --ignored --test-threads=1
    export ROXI_QA_MANAGED_MUTATION=1 RUST_MIN_STACK=16777216
    bash scripts/test.sh --features local-mcp-oauth --test device_connections --test device_protocol --test project_workspaces --test mcp_mutation_admission --test local_mcp_oauth --test local_mcp_oauth_disabled --test native_workers --test mcp_http_feasibility --test mcp_oauth --test mcp_diagnostics --test identity_organizations -- --test-threads=1

## Remaining ALPHA-05C.2b

Complete the same OAuth-issued-token end-to-end write/edit path, mixed daemon operation switching for one profile (a unified session or explicitly fenced transition), default-stack integration fixture refactor, real in-flight Hub cancellation/revocation and stalled-peer/owner-crash/network-loss reconciliation, automatic bounded orphan staging cleanup and resource/role-grant/upgrade acceptance. The Check path observes cancellation before worker startup and after failed validation; it is not continuous in-flight polling. A cancellation racing terminal delivery can still leave reconciliation pending. Existing post-GO uncertainty stays unknown and is never automatically retried. No production role changes, migrations, service restart, worktree or laptop changes. External client linking and real physical multi-host acceptance remain independent gates.
