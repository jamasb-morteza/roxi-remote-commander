# ALPHA-03D — Project Context & Multi-machine Routing

Status: implementation and scoped development acceptance complete (2026-12-10, joolio-dev). External authenticated MCP execution and production migration/deployment remain separate gates.

## Model and implementation

Reuse existing organizations, project memberships, agent installations/profiles/devices, workspaces, workspace_device_bindings and workspace_grants. Active pending workspace bindings are the current project-machine membership relation; no duplicate host registry or execution grant. A device denotes an authenticated Runner endpoint for its enrolled profile, not a global physical-host identity. A machine may participate in several projects and a project may span several machines. Optional project-machine metadata adds alias, role, environment and description. Alias is unique per project; roles need not be unique. Metadata is managed by a verified project owner with organization owner/admin authority for an existing non-revoked bound device. Unconfigured legacy bindings remain discoverable by stable ID when granted, with null labels. Independent membership without any workspace binding is not added in this slice. Roles/environments are descriptive, not authorization or production safety approval.

Shared Projects/Jobs domain actions serve web and MCP discovery. Project list shows verified actor memberships, optionally filtered by organization UUID. Context requires a project ID or exact unique visible project name in an explicit organization. Only explicitly granted current pending bindings are exposed to execution context, including for owners. Roots and capabilities are requested, not proof of local Runner approval. Current authenticated session status reuses session_liveness (60s freshness, credential, generation, profile and certificate validity). Online is an observation, not dispatch authority. Context limits reject oversized result sets rather than silently truncating potentially ambiguous targets (200 projects/bindings).

Routing: exact project alias (db-primary), explicit role selector (role:database), or id: plus device UUID for legacy/compatibility targets. Roles resolve only within the actor-visible granted set; multiple matching candidates are rejected even if only one is online. Workspace is explicit UUID or exact name; omission is allowed only if exactly one granted workspace exists for the matched machine. Missing/unauthorized, ambiguous and offline targets fail closed. No fallback across projects or organizations. Aliases are editable metadata; the web UI uses stable IDs behind labels.

Routed read/search intent resolves one target, pins organization/project/device/binding, delegates to existing authorization and atomic request-count quota, and records the target snapshot in the same PostgreSQL transaction as the intent and creation audit. JSONB check enforces matching row identity; a trigger prevents snapshot mutation, including adding a snapshot to a legacy intent. Snapshot appears in routed results, own request history and authorized receipt page. Replay resolving to the same binding and operation returns the original snapshot, even after alias changes, without another quota charge. Different targets and legacy-vs-routed mismatch conflict. Offline/revoked/ambiguous targets may reject a routed replay before lookup, never silently retarget. Later execution must revalidate current grants/consent/session and actual local workspace policy.

Project panel has metadata editor for bound machines and grant-scoped context/online display. Job Requests UI selects the machine and granted workspace and submits a routed pending intent. Existing binding-ID intent POST retained for compatibility. Both paths create pending intents only. No new transport command or execution exposure.

## MCP

Three native Laravel MCP adapters: list_projects, get_project_context, list_project_machines. All require projects.read. Tool arguments do not supply actor_id. This development slice supports scoped test principals only in APP_ENV=testing; unmapped callers and non-testing use are denied. Real identity integration remains required. The application still disables HTTP MCP and writes. No operational MCP tool registered. The separate projects endpoint and contract must be connected to verified real identity mapping during ALPHA-07.

## Evidence

Guarded isolated PostgreSQL test runner: 28 passed, 0 failed.
- 10 Project/Workspace tests including two new integration tests: two distinct installation/profile/device fixtures in one project, shared machine in another project with independent alias, project/name and role/workspace ambiguity, no fallback on offline/hidden/revoked targets, membership/verified actor/tenant isolation, authorized metadata HTTP update, unauthorized denial, routed HTTP pending intent, immutable snapshot including replay after rename, correct quota and replay, three MCP discovery tools through actual package testing client, no forged actor argument or operational tool access.
- 10 Device Connections tests: actual TLS/mTLS, reconnect, managed issuer, read job/consent/journal and independent managed-read integration.
- 5 Native Workers, 1 MCP diagnostics and 2 HTTP feasibility tests; application production MCP endpoint remains disabled even with an enabling test environment.
- TypeScript check, isolated frontend build and 29 manifest-referenced assets verified; Rust format and Git whitespace checks passed.

## Remaining

Two-machine routing acceptance uses isolated PostgreSQL fixture sessions; it does not claim two physical production Runners or an actual external ChatGPT MCP connection. Browser visual acceptance, production migration and restricted role grant rollout are outstanding. Actual execution through a real external MCP client, authenticated identity mapping, per-tool authorization and end-to-end remote result/cancel remain ALPHA-06B.3/07/05/10. Production dispatch, general file mutations and terminal tools remain gated. No production service, database, hardware configuration or laptop changes performed. TOOL-01 remains deferred.
