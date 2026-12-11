# ALPHA-04C.2 — Dedicated managed fixed-recipe process pilot

Scope: explicitly configured local first-party OAuth test application, loopback HTTPS/mTLS gateway, exclusive native Linux Runner. Only the reviewed workspace_probe_v1 recipe is executable. No arbitrary shell, executable, arguments, stdin, host PID, unattended execution, production listener or shared daemon integration.

## Authority and protocol

The gateway exposes roxi.device.process.v1 only through serve_mtls_process_pilot, which requires the isolated first-party OAuth configuration and a loopback listener. TLS 1.3, client certificate pin, credential, current device/profile/generation, heartbeat, bounded frames, request sequence and request IDs reuse the existing gateway fences. The normal listener and read/mutation pilots never negotiate the process lane. The native session requires a locally disabled profile, exact managed issuer/gateway loopback origins with explicit ports and a loopback TCP peer.

The MCP start_process tool only creates a pending request. It cannot invoke the Worker. Only an immutable originating local OAuth grant and account binding can be claimed, never a legacy ALPHA-04A intent. The signed roxi-process-intent-v1 proof binds exact job, organization, project, workspace, binding, device, actor, operation digest and root digest. Claim and Authorize verify the originating live grant/current token, current execute workspace grant, verified membership, owner/developer project role, development/testing environment and original routing snapshot. The current certificate/session is checked independently. Claim is bound to the exact session, one dispatch UUID and 120-second lease. Authorize is one use, requires the same session and at least ten seconds remaining. A fresh generation may reconcile an existing result but cannot authorize a previous generation's claim. Approval never elevates an unreviewed recipe.

The forward SQL migration replaces the old pending-only constraint with an independent process_managed lane, process_authorized_at boundary and cancellation-race digest. A process row with dispatch requires OAuth origin, complete lease, managed session and process lane; read and mutation loaders cannot claim or complete it. Success requires GO authorization. Process dispatch/session/lease, operation, provenance, GO authorization, cancellation and terminal result are immutable under the normal application database rules. The scheduler's existing expiry job can still mark expired claims unknown. Restricted production database-role review remains separate; these are not guarantees against an administrator with unrestricted database access.

## Operator-owned execution

    roxi-agent run-managed-process DIR PROFILE JOB ROOT
    roxi-agent reconcile-managed-process DIR PROFILE JOB

Use a disposable development Store, a trusted installed native build, disabled local profile, explicit local root, and the isolated gateway only. The execution CLI requires stdin/stdout TTY before opening the Store. It fetches the exact offer and pins local root and cwd before displaying the approval body. The body includes organization/device/binding/profile/job/project/workspace/actor, operation and operation digest, root/cwd identities, mount identities and executable metadata; the local operator must type YES. The trusted local owner is not itself an authorization grant. Claim is signed only after the callback approves. The claim rechecks that the local profile is still disabled before signing; a profile enabled while approval was outstanding cannot claim the pending request. The owner revalidates the pinned paths and executable and checks the live lease. The native Worker must prove the cgroup, Landlock, seccomp and identity controls of ALPHA-04B before the parent asks the Hub to authorize GO. Ctrl-C requests local cancellation.

The exclusive Store lock and single slot span local execution and result delivery, including the blocking task if its waiting future is dropped. The fixed subprocess returns only the predetermined bounded probe message. Runtime 100–8000ms and output 1–32768 bytes are actually enforced by the existing isolated Worker. The Hub independently checks the exact expected ASCII prefix and truncation flag, or the two bounded failure messages. It cannot accept arbitrary output as a process receipt. The Hub receipt uses protocol code 1 for refused/failed operations where the local receipt does not carry a native exit code. This is not a generic process exit-code contract.

## Cancellation and reconciliation

Pending cancellation is unchanged. Remote cancellation of a claimed process serializes against the one-use GO authorization; cancellation before GO prevents release. Once GO has been authorized, remote cancellation is refused for this short fixed-recipe pilot, rather than promising a stop that has not been observed. Local cancellation remains possible and reports cancelled only after cleanup. When cancellation races a proven failed pre-GO result, cancellation wins; the exact failure digest is retained solely for idempotent reconciliation. Incremental remote cancellation/interaction is future work.

The separate process-journal.sqlite records the accepted identity, digest binding the offer and dispatch, running state and exact durable local receipt before delivery. No new claim is permitted for an existing accepted/terminal/unknown local job. A lost authorization reply is uncertain; a rejected authorization can become cancelled only on confirmed Hub cancellation, otherwise fail closed. Local Worker failures with uncertain outcome become unknown. Reconciliation fetches the original scoped offer and only sends a matching durable receipt or unknown marker, never launches the backend or reruns a job. Terminal results and unknown states cannot be rewritten as success. The current device and execute/project authority are still required for delivery; a revoked originating OAuth grant cannot authorize execution, but does not by itself prevent reporting an already stopped result. Lease expiry prevents new successful receipt delivery except exact duplicate acknowledgement of an already terminal result. Claim reply loss before local journal admission can leave an outstanding Hub lease that expires unknown; no automatic retry.

The list_processes tool returns bounded actor-scoped request summaries, not a host PID list. execution_enabled=false means no direct MCP execution. Expired claims project as unknown; the ordinary Web receipt path also requires current execute grant for process results. Existing request quota remains based on distinct admitted logical requests, not CPU/RAM/time.

## Evidence and outstanding gates

Real isolated OAuth authorization-code/PKCE exchange through the native MCP router, native issuer and TLS 1.3 mTLS gateway, actual unprivileged native Worker with verified confinement and durable receipt. The fixture executes the full and truncated workspace probe, rejects the other profile, wrong root and rejected local consent, rejects read-lane and direct old SQL claim, checks exact replay/quota and audit, reconnects to reconcile the receipt without execution, rejects invented output and second claim, exercises local cancellation, cancellation before GO, GO single use, revoked workspace grant/origin, stale session generation, cancellation-vs-failure digest replay and unknown terminal fence. Some negative lifecycle checks drive the authenticated protocol directly, not a live running subprocess. Actual native stop/deadline/owner-crash tests are separate ALPHA-04B regression.

ALPHA-04C.3 remains open: shared scheduler/daemon ownership, multi-profile and mixed-lane fairness/overlap, prompt active pre-GO cancellation, stalled-peer and real managed network loss/reconnect, process owner restart and lease expiry faults, restricted-role grants. ALPHA-04D owns incremental output, permitted interaction and termination semantics. Independent off-host/production acceptance, human interactive terminal approval and arbitrary command support are not claimed. No live migration, service restart, laptop modification, or new worktree. The older read/mutation descriptor ownership follow-up is unchanged.

## Final verification

133 successful executions, zero failures in the final run: 63 ordinary Runner tests, one dedicated real managed OAuth/native integration test, four explicitly enabled native Process isolation/fault tests, 52 Hub/MCP regression tests (including independent SDK-enabled OAuth compatibility), and 13 core regression tests without the optional OAuth feature. Rust build, both formatting checks and git diff --check passed. The initial isolated migration boot failed on a punctuation error in the ALTER TABLE statement; corrected before the successful real managed tests and final regression. The CLI non-TTY refusal was tested, while local approval in the managed fixture used a trusted test callback, not a human-operated terminal. The native read/mutation-specific ignored fault tests, independent rootless sandbox acceptance, external process client and actual managed transport-loss tests were not rerun in this checkpoint. Existing rustls ring deprecation warnings remain.

## Reproduce

    export PATH="$HOME/.cargo/bin:$PATH"
    unset RUST_MIN_STACK
    cargo test --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2
    cargo build --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2 --bin roxi-agent
    qa=$(mktemp -d /tmp/roxi-process-managed-qa.XXXXXXXX)
    trap 'rm -rf -- "$qa"' EXIT
    install -m 700 crates/roxi-agent/target/debug/roxi-agent "$qa/roxi-agent"
    export ROXI_NATIVE_QA_BINARY="$qa/roxi-agent" ROXI_QA_PROCESS_ONLY=1
    bash scripts/test.sh --features local-mcp-oauth --test device_connections managed_issuer_real_https_auto_renewal_and_bound_credentials -- --nocapture
    unset ROXI_QA_PROCESS_ONLY
    cargo test --locked --manifest-path crates/roxi-agent/Cargo.toml -j 2 --lib process::process_worker::tests -- --ignored --skip process_crash_helper --test-threads=1
    export ROXI_QA_MCP_SDK_DIR="$HOME/.npm/_npx/4b4c857f6efdfb61/node_modules/@modelcontextprotocol/sdk"
    bash scripts/test.sh --features local-mcp-oauth --test mcp_process_admission --test local_mcp_oauth --test local_mcp_oauth_disabled --test mcp_mutation_admission --test project_workspaces --test mcp_oauth --test mcp_http_feasibility --test mcp_diagnostics --test device_connections --test device_protocol --test identity_organizations --test native_workers -- --test-threads=1
    bash scripts/test.sh --test mcp_process_admission --test project_workspaces -- --test-threads=1
