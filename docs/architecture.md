# Roxi Remote Commander

Self-hosted, project-centric remote execution platform for AI chat clients via MCP. The central Hub manages projects, machine context, routing, access and audit; native Rust Runners perform authorized operations on target machines. See ADR-0007 for the accepted product direction and ADR-0008 for deferred managed-tool/token-efficiency work.

## Foundation
- Laravel Rust + Inertia React + TypeScript + shadcn starter (`rust-react`).
- PostgreSQL for control-plane state; SQLite for local agent state if needed.
- Rust/Tokio device agent; outbound authenticated TLS connection.
- MCP gateway with scoped authorization and client compatibility testing.
- Keep domain actions, models, DTOs and HTTP handlers in dedicated directories.
- No new worktrees without explicit user request.

## Security boundaries
Explicit device enrollment and revocation; least privilege; deny by default; local enforcement; auditable approvals bound to exact operation; redact sensitive output; no unattended privileged execution by default. Persistent job IDs and reconciliation on disconnect; never blindly retry mutating operations.

## Mandatory domain architecture

Use a modular monolith; every new business capability belongs in src/domains/<domain>/. Use dedicated folders even for a single item: actions/, dto/, models/, http/handlers/, services/, policies/ as needed. Do not create speculative empty modules. Handlers only extract, validate, authorize, convert DTOs, call actions and map responses. Actions own use cases, domain invariants and transactions and are reusable from HTTP, MCP, CLI and queue adapters. Typed DTOs do not depend on transport or persistence. Models own persistence and domain state. Keep routes/bootstrap at application level, infrastructure separate. Avoid cyclic dependencies. Preserve starter behavior until migrated with tests. Use snake_case module/file names and version-matched framework docs. No new worktree without explicit request.

MCP follows Laravel MCP conventions: src/routes/mcp.rs registers servers; src/mcp/servers/, tools/, resources/, prompts/, middleware/ are transport adapters. Each tool delegates to the corresponding domain action via typed DTO and verified actor context. No business logic, unrestricted shell, or direct database queries in tools. Local and remote authorization, explicit scopes, approvals and audit are mandatory. Never expose a public MCP endpoint before authenticated client and device scope tests pass.

## Native Rust workers (mandatory)
All backend queue, scheduler, relay and device execution workers must be implemented in Rust. Reuse Laravel Rust native queue/workflow facilities and Tokio, not PHP/Node/Python worker runtimes. Separate the control-plane queue consumer from the device agent; place queue jobs in each owning domain's jobs/ directory as thin adapters to DTOs and actions. Ship native compiled binaries/subcommands and run them as separate unprivileged services. See ADR-0002.

## Device protocol design (RC-02B.1)
See ADR-0003, `docs/protocol/device-v1.md`, `docs/security/threat-model.md` and `docs/database/control-plane-model.md`. The heartbeat/session fence spike in `src/domains/devices/` is deliberately transport-free and assumes a previously authenticated session; it is not a credential verifier or a remotely exposed endpoint. Durable generation and revocation enforcement, reconnect, approvals and journal are design gates for later implementation. External MCP authentication feasibility is tracked separately in `docs/security/mcp-client-feasibility.md` and remains open until verified with a real authorized client.

## Shared-host multi-project execution and observability (P0)
ADR-0007 defines the primary product acceptance gate: usable project-first remote file and process operations via MCP. ADR-0004 and ADR-0005 define supporting execution safety and observability. Complete project/workspace and profile model before issuing real device credentials. Native Rust multi-profile worker pools, fair bounded scheduling, OS-enforced isolation, resource governance and scoped live/historical telemetry are mandatory, not optional late features. Preserve host headroom and verify minimum monitoring overhead; advanced capacity forecasting and optimization are Post-Alpha, not blockers to building the core vertical slice. No global active project, global execution lock or cross-profile credential reuse. All resource metrics, logs, output and cancellation are project/actor scoped. No fabricated zero metrics or unverified resource enforcement.

## Native Agent crate implementation
The Linux-only standalone crate lives at `crates/roxi-agent` with an independent lockfile/build directory and no Laravel runtime dependency. See `docs/agent/rc-06-native-agent-core.md` for measured evidence and scope. Core local profiles, heartbeat supervisor, scoped SQLite journal, bounded fair diagnostic scheduler and local resource sampler are implemented and tested. Keep execution disabled until actual isolation, credentials, per-job accounting and real gateway reconciliation are validated. Agent and server currently have distinct heartbeat DTOs; consolidate shared protocol definitions before extending to job transport.

## RC-06–11 local integration batch
See `docs/agent/rc-06-11-integration-progress.md`. Actual read-only rootless sandbox fixture, bounded native diagnostic subprocesses, local daemon/HTTPS credential adapter, scoped job receipts, confined local read/search, device observation storage and development monitoring UI have verified evidence. The development Agent monitor is an intentionally empty-profile service. General terminal/filesystem mutation tools, production transport, external OAuth/MCP, actual execution isolation and per-project quotas remain gated. Do not equate local diagnostics with operational remote execution.

## Signed read-only pilot and local execution
See `docs/agent/rc-07-09-read-pilot.md` for evidence. The actual Agent library now joins the actual test Gateway, independent account controls run over a local UID-checked Unix socket, and local Podman execution has bounded read-only pilot semantics. Native device-signed read intents use durable PostgreSQL consent/leases, SQLite receipts and private result pages. General remote command/write, public transport, mTLS/OAuth, OS I/O/quota and real workload governance remain release gates. Native scheduler fences expired read leases.

## Request quota and resource observability (2026-12-10)
ADR-0006 supersedes conflicting historical hardware-quota requirements. Request quota is a count of logical authorized operations in a configured window. CPU, RAM, disk and I/O are observability/capacity inputs only, not request billing or allowance. Existing operation-specific isolation and independent operator safety controls remain applicable. Historical filesystem-quota and I/O-throttling release requirements are not product-quota gates.
