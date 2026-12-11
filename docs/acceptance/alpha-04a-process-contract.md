# ALPHA-04A — Scoped terminal/process contract and admission

Scope: isolated development, pending-only. No new native process execution or production route is enabled. The existing local sandbox pilot remains unchanged.

## Contract

The dedicated testing-only MCP endpoint /api/mcp/process-admission is explicitly registered only by its isolated fixture. It uses the native Laravel Rust MCP provider and short-lived organization-bound credentials. Only the trusted issue_process action can provision the new process.request ability; ordinary submit, read-only and filesystem mutation credentials do not inherit it. No public issuance, new OAuth grant or static master token. Existing OAuth scope lists and normal application registration remain unchanged.

start_process takes organization_id, project, machine, optional workspace, request_id, recipe, cwd, runtime_ms and output_limit_bytes. The initial typed recipe identifier is workspace_probe_v1. There is deliberately no executable implementation behind this identifier yet. The future local policy must resolve an exact reviewed recipe version and require an independent explicit consent bound to the operation digest, actor, project, workspace, profile and local pinned root. The recipe is not a shell string, argv passthrough, arbitrary binary, environment, stdin, host PID or arbitrary scripting interface. Unknown fields and recipe names are rejected.

The request declares a workspace-relative cwd (or "."), 100–8000 ms runtime and 1–32768 bytes of combined output. These are validated requested budgets, not proof of enforcement. The subsequent worker must independently enforce them, verify resource and isolation controls before starting any executable, and fail closed otherwise.

## Admission and lifecycle

Reuse existing project-first target resolution, stable identity snapshot, actor-owned UUID job, current execute grant (not read or write), owner/developer role, verified user, active organization membership, nonrevoked device/profile and development/testing machine environment. Recheck machine context under a transaction lock before admission. Ambiguous and offline routing follow existing resolver policy. The pending intent is not local approval; active execution remains denied.

Use remote_job_intents as the same durable quota ledger. Exact operation and target replay returns the same request, including cancelled status; changed payload with the same request ID conflicts. Invalid/denied requests and reads of status/list/results do not charge quota. Pending cancellation is idempotent and recorded once; no receipt or fake process exists. The new forward-only migration blocks every process dispatch/state transition other than pending_approval to cancelled. It also protects accepted process operation/digest and scoped identity against update, including reclassification to another operation. The existing read and mutation loaders do not recognize this operation as executable. The read offer DTO now positively recognizes only its read lane variants.

list_processes returns at most 100 actor-owned, currently execute-granted request summaries in an explicit project, with execution_enabled=false. Shared get_job_status/get_job_result/cancel_job reuse normal actor-scoped lifecycle checks; process status additionally requires current execute grant and an owner/developer role. These generic job endpoints retain their existing jobs.read/jobs.cancel abilities; the dedicated process.request ability is required to submit and list process requests through the new endpoint. No host-wide process inspection, PID-based control or actual running-process status.

## Acceptance

Actual isolated PostgreSQL and MCP HTTP router tests cover explicit credential scope, cross-organization and sibling actor denial, read/write grant rejection, development/testing-only target, unknown fields/recipe and invalid path/budget denial, unscoped submission rejection, exact replay and quota accounting, pending cancellation/audit, current grant downgrade, process lookup isolation, invalid read/mutation lane transitions, immutable operation and terminal identity, credential revocation and offline target refusal. Normal application and existing diagnostics registration do not expose process tools. The first test run failed at the final offline fixture because the test omitted the required session close_reason; corrected the fixture, not the database constraint.

## Final verification

50 Hub integration/regression tests passed, zero failed, across twelve test binaries, including the new process admission fixture, PostgreSQL migration and dispatch constraints, existing workspace/quota, mutation admission, identity, device transport and protocol, diagnostics, OAuth and disabled normal-app registration. ROXI_QA_MCP_SDK_DIR enabled the existing independent SDK OAuth compatibility fixtures. These are not end-to-end remote process execution tests. The native worker code was not modified; optional real native mutation fault, rootless sandbox and full Runner regression suites were not rerun in this phase. Default stack, cargo fmt --all -- --check and git diff --check passed. Existing rustls ring provider deprecation warnings remain.

## Remaining

ALPHA-04B: native local fixed-recipe execution owner, local consent, pinned cwd, reviewed executable identity/arguments, verified confinement and resource limits, bounded capture/deadline/cancellation and durable lifecycle; actual safe subprocess and crash tests. ALPHA-04C: dedicated managed process lane and first-party scope/consent, authenticated project routing to real Runner, shared scheduler, durable reconciliation and external/production security gates. ALPHA-04D: scoped process output, permitted interaction and termination semantics, streaming/cursors and independent lifecycle acceptance. Exact implementation sequence can be refined during security review.

No production migration, service restart, live remote process, laptop change or new worktree. No claim of arbitrary shell compatibility. The migration deliberately prevents even a test process claim until the next reviewed execution implementation replaces that fence.
