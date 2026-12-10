# ADR-0007: Project-centric remote execution and Alpha priorities

Status: accepted product direction, 2026-12-10. Implementation and acceptance are tracked in ROADMAP.md. This decision supersedes conflicting priority statements, not existing authorization, isolation or safety requirements.

## Product vision
Roxi Remote Commander replaces Remote Desktop Commander for AI chat clients through MCP. Its primary unit is the project, not the device ID. A project may span development, application, database, reverse-proxy and other machines. AI should discover authorized project context and identify the correct target without the user repeatedly supplying machine IDs and paths.

The central Hub (Laravel Rust, PostgreSQL, Inertia) owns project context, machine membership, authentication, authorization, MCP, request routing, quota, audit and history. The native Rust Runner on each machine connects outbound to the Hub, performs authorized local file/process operations, streams output and reports telemetry. Current deployment: Hub on joolio-dev at https://commander.roxivia.ir; morteza-omarchi is the initial test Runner. These are deployment facts, not hardcoded product topology.

## Domain and routing
Keep physical installation, authenticated account/profile, machine, project membership, machine role and workspace binding distinct. Many projects can share one machine and one project can contain several machines. Reuse the existing project/workspace/binding/profile model where suitable; inspect it before introducing tables or parallel abstractions.

Project context should expose only authorized machine memberships, stable aliases/identifiers, display names, role(s), environment, descriptions, approved roots, availability and supported operations. A role is descriptive, not an authorization grant. Resolve the project and target explicitly within the authenticated organization. A unique matching role/alias may resolve a target; ambiguous, missing, unauthorized or offline targets must not silently fall back to another machine. Show the resolved machine/environment/workspace in results and audit. Production targets require explicit policy/approval as appropriate. Never place secrets or raw credentials in project context.

Initial MCP discovery contracts to design: list_projects, get_project_context, list_project_machines. Operational contracts accept an authorized project selector and unambiguous machine/workspace selector, with stable handles for process/output/search follow-ups. Compatibility device IDs may remain as adapters; never infer a global current project. Follow the existing Laravel MCP ADR and delegate through shared domain actions.

## Alpha critical path
Prioritize a real vertical slice: discover a project spanning at least two authorized machines, select the intended target, perform a remote read/search from an eligible external MCP client, then extend to scoped writes and process execution/output/cancellation. Verify each operation end to end before exposure. Use an isolated test deployment and non-critical workspace first; production stays disabled until applicable security, transport and recovery gates pass. Complete installer, audit, independent concurrent clients and pilot acceptance. The practical exit criterion is using Roxi's own MCP for a normal development workflow (inspect, edit, run tests, review output, commit/push when authorized) without the legacy connector or manually repeating device IDs.

Existing request-count quota (ADR-0006) remains independent of hardware, with countable new operations integrated before exposure. Resource visibility and safe bounded scheduling are supporting capabilities; minimum safety, tenant isolation, durable receipts, correct cancellation and capacity safeguards remain mandatory. Advanced capacity forecasting, exhaustive benchmark tuning, extra dashboards and dynamic tool management must not displace the core vertical slice. No bypass of existing security checks to meet a milestone. Any replacement of an existing hard gate requires reviewed operation-specific enforcement evidence; do not silently weaken runtime protections.

## Future direction
After the usable Alpha, extend the Hub into a project-aware MCP platform with managed tools, reusable workflows and token-efficient results. See ADR-0008 and the Post-Alpha TOOL-01 epic. Built-in tool contracts are the current priority; do not build a speculative registry or workflow runtime as a prerequisite to the first operational MCP path.


## ALPHA-03D implementation
See docs/acceptance/alpha-03d-project-context.md. Workspace bindings remain the current project-machine membership relation; project_machine_context supplies metadata per enrolled device/profile within a project. No independent membership without workspace or global host duplication. Machine selectors are alias, role:<role>, id:<device UUID>; role uniqueness is evaluated only within the caller's granted context and includes offline candidates. Project UUID or exact unique visible name requires explicit organization. Stable target snapshots are recorded at intent admission; all current authority checks remain mandatory at execution. Three discovery adapters run only with scoped testing fixture principals until real OAuth mapping. Existing production MCP/dispatch gates stay closed.
