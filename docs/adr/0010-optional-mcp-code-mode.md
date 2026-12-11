# ADR-0010: Optional MCP Code Mode (future)

Status: accepted feature direction, 2026-12-11. Post-Alpha P1, TOOL-02. No runtime, feature flag or executable endpoint is implemented by this ADR.

## Goal and relationship to TOOL-01

Allow an authorized MCP client to discover relevant tools on demand and submit a small program that composes those tools, filters intermediate results and returns a bounded structured answer. This complements the managed tool registry and reusable reviewed composite workflows in ADR-0008; it is not arbitrary terminal execution and is not an Alpha dependency. Server-side Code Mode is useful for clients without a native code execution environment; client-side Code Mode may continue using ordinary MCP tools.

References (patterns, not dependency selections):
- https://blog.cloudflare.com/code-mode-mcp/
- https://developers.cloudflare.com/agents/model-context-protocol/guides/build-codemode-mcp-server/
- https://www.anthropic.com/research/code-execution-with-mcp

## Optional activation and discovery

Proposed settings: installation-wide availability gate; organization administrator opt-in; explicit MCP connection mode (Direct, Hybrid, Code Mode), subject to organization/project/tool policy. Disabled by default. Direct remains the compatibility default; Hybrid retains ordinary tools plus Code Mode; Code Mode offers compact scoped discovery and execution tools (provisional names search_tools, describe_tool, execute_code). Never silently remove ordinary tools from existing connections. Discovery must expose only authorized schemas and stable versions. Verify actual client interoperability, tool-list changes, revocation and fallback; do not assume all clients implement dynamic discovery. Mode changes and approvals are audited. Disabling cancels or fences active runs at safe boundaries; it cannot undo already completed effects.

## Runtime architecture

Use a separate Rust-owned, isolated orchestration runtime on the Hub side, invoking typed capability handles through the existing domain admission and job lifecycle. Evaluate a maintained embedded JavaScript/TypeScript-compatible isolate or another bounded runtime with real resource enforcement; engine selection is a separate reviewed spike, not a commitment to Node.js or a particular vendor. User/model-supplied code is untrusted. No direct host filesystem, network, process, environment, database, credential or shell access; no unrestricted module imports or dynamic native code. Only explicitly provided capability APIs. Ordinary project-aware remote operations remain on authorized native Runners with existing local consent and operation-specific isolation. No second dispatch authority.

Read-only composition first. Mutation/process tools require a later dedicated security gate, current actor/tool/project/workspace grants and the same approval, commit and cancellation boundaries as direct calls. A program cannot approve its own operations, widen scope, substitute identities, or silently change its target. Pending approval is a durable suspended state, not permission to bypass consent. Treat tool results and external MCP content as untrusted data. Apply per-run limits to steps, concurrency, memory, CPU/wall time, output and retained intermediate data. Credentials stay in the trusted broker; logs, stored results and references are actor/project scoped with retention and redaction.

## Durable execution and accounting

Every admitted child operation must traverse the normal quota, idempotency, audit and scheduler checks. Define and approve the wrapper/child accounting policy before activation: count distinct admitted logical requests under ADR-0006, never use code execution as an unlimited quota bypass, never double-charge exact retry/poll/reconcile, and never charge CPU/RAM/time as product quota. Record run ID, source hash, tool/schema versions, scoped child IDs, decisions, partial results and terminal/unknown status. Cancellation propagates to children where safe; no automatic replay of uncertain mutations. Resume/reconcile must revalidate current authorization. Do not promise atomic rollback across tools or machines.

## Acceptance and measurement

Benchmark direct, hybrid and code modes on representative project discovery, search aggregation, cross-machine diagnostics and later reviewed mutation workflows. Measure actual tokens where available, model round trips, end-to-end latency, result fidelity and runtime overhead; do not promise a fixed percentage of savings. Require isolation escape, prompt-injection, secret leakage, quota, cross-tenant, approval, revocation, crash/restart, partial failure and bounded-resource tests. Verify independent MCP client compatibility and safe Direct-mode fallback before opt-in release. Production remains disabled until its own reviewed acceptance.

## Deferred milestones

- TOOL-02A: activation settings, scoped discovery and mode negotiation; compatibility and threat model.
- TOOL-02B: sandbox/runtime feasibility, typed capability bridge, enforced resource budgets and isolation tests.
- TOOL-02C: read-only program composition, bounded structured outputs and result references; durable run/child audit and quota semantics.
- TOOL-02D: approval-aware mutation/process composition, suspension, cancel, replay and unknown-outcome recovery; gated by accepted underlying operations.
- TOOL-02E: client interoperability, security regression, token/latency benchmarks, monitored rollout and disable/rollback acceptance.

Depends on usable Alpha, relevant TOOL-01 registry/discovery/output foundations and operation-specific security acceptance. Does not require the entire TOOL-01 marketplace or external aggregation roadmap to be completed first.
