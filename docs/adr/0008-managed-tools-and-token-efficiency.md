# ADR-0008: Managed tools and token-efficient MCP (future)

Status: accepted product direction, 2026-12-10; deferred until after usable Alpha. Design proposals below are not implemented contracts or release commitments.

## Goal
Enable authorized users to define, manage, version and publish additional MCP tools without rebuilding the core for every project-specific operation. Make repeated AI workflows efficient by doing deterministic work close to the data, reducing unnecessary round trips and oversized output. Preserve the Hub/Runner and project context boundaries in ADR-0007.

## Proposed tool families
Built-in filesystem/process tools; organization/global and project-scoped custom tools; locally approved script adapters; HTTP/API and narrowly authorized database adapters; composite tools and workflows; external MCP aggregation/proxy. Tool scope and target machine/workspace are explicit. Prefer typed JSON schemas, stable identifiers and versioned immutable published definitions. Draft, review, approve, publish, revoke and roll back tool versions. Caller permissions intersect with tool, project, machine and runner policies; tool definitions cannot grant new authority.

## Discovery and efficiency
Provide scoped search/description/invocation or selective tool listing, depending on actual client support. Explore search_tools, describe_tool and invoke_tool as possible discovery contracts, not assumed universal MCP behavior. Avoid loading every tool schema into the model context. Keep typed compact results, pagination, field selection, bounded output, diff-only results, deterministic aggregation, stable result references and authorized full-output retrieval. Report truncation, failures and provenance explicitly; never hide important errors. Protect secrets in results and stored history.

A Laravel project health tool could combine git status, migration status, queue failures, service health, disk and memory into one structured response. Eight separate calls versus one composite call is an illustrative 87.5% call-count reduction, not a measured token saving. Measure actual tokens where available, or clearly labeled size proxies, tool schema overhead, model round trips, latency and fidelity. Do not equate requests or bytes with tokens. The existing product quota is request-count based (ADR-0006); workflow accounting policy must explicitly address nested calls and prevent quota bypass before composite tools ship.

## Safety and implementation boundaries
Custom executable definitions require trusted owner review, pinned version/content, validated typed arguments (no unsafe shell interpolation), least privilege, local execution policy and scoped audit. HTTP adapters need approved destinations and credential isolation; database adapters need reviewed query/role constraints; external MCP content is untrusted. Composite steps inherit authorization and cancellation; track per-step outcomes, partial failures, retries and side effects without blindly replaying mutations. Result references require tenant/project/actor access checks and retention. Use Rust for project-owned worker/runtime code. No arbitrary AI-created tool may grant itself permissions. No marketplace/public publication until dedicated trust and security acceptance.

## Deferred milestones (TOOL-01)
- TOOL-01A: registry, typed schemas, scope and lifecycle foundations.
- TOOL-01B: custom project/organization tools and explicit machine targeting.
- TOOL-01C: approved script, HTTP and database adapters.
- TOOL-01D: selective discovery and client compatibility.
- TOOL-01E: composite tools/workflows with durable state and explicit quota policy.
- TOOL-01F: bounded structured output, paging, filtering, references and diffs.
- TOOL-01G: review/approval, permission validation, versioning and revocation acceptance (security applies from A onward).
- TOOL-01H: external MCP aggregation with trust boundaries.
- TOOL-01I: measured token/round-trip/latency analytics.
- TOOL-01J: sharing and marketplace (optional, later).

## Related future feature
Optional programmatic MCP composition (Code Mode) is tracked separately in TOOL-02 / [ADR-0010](0010-optional-mcp-code-mode.md). It reuses scoped discovery, schemas, typed invocation and bounded output from TOOL-01, rather than replacing reviewed reusable composite workflows.
