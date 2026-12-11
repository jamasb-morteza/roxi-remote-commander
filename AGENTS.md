# Laravel for Rust Application

This is a full-stack Laravel for Rust application with an Inertia + React + TypeScript + Tailwind frontend.

## Project Layout

- `src/app.rs` — Application configuration (`Application::configure()`), migrations, auth, routing, and middleware.
- `src/routes/` — Route definitions (`web.rs`, `api.rs`, `channels.rs`).
- `src/http/handlers/` — Request handlers organized by resource.
- `src/http/middleware/` — Application middleware (including `HandleInertiaRequests`).
- `src/models/` — Database models and factories.
- `src/config/` — Application configuration structs.
- `src/console/` — Console commands.
- `src/events/` & `src/listeners/` — Application events and listeners.
- `database/migrations/` — SQL migrations.
- `resources/js/pages/` — Inertia React page components.
- `tests/` — Feature and direct component tests (`#[laravel::test]`).

## Commands

- Run tests: `cargo test` (filter by name, e.g. `cargo test posts`)
- Run app commands: `laravel <command>` (e.g. `laravel route:list`, `laravel list`, `laravel migrate`), or `cargo run -- <command>` if the `laravel` CLI is not installed
- Lint Rust: `cargo clippy --all-targets`
- Format Rust: `cargo fmt`
- Typecheck frontend: `npm run types:check`
- Lint/format frontend: `npm run check` / `npm run check:fix`
- Build frontend assets: `npm run build` (or `npm run build:ssr` for SSR)

## Conventions

- Check the installed framework docs first. Never guess Laravel for Rust APIs from Laravel PHP or other Rust frameworks—use the `writing-laravel-rust-apps` skill to locate and read the exact Markdown docs for the installed `laravel-rust` version.
- Check sibling files before adding new code and match the application's existing patterns. Be disciplined about creating new folders—organize cleanly by domain, keep a model's factory and policy in the same file as the model, and group small sets of events or listeners together rather than splitting every type into its own file.
- Keep handlers lean and resource-oriented, using standard CRUD actions (`index`, `show`, `create`, `store`, `edit`, `update`, `destroy`). When an operation doesn't fit those verbs, create a focused sub-resource handler module rather than adding custom verb functions to an existing resource.
- Write expressive, direct, idiomatic Rust. Favor clear domain names, short cohesive functions, and shallow structure over layers of indirection (no speculative repositories or abstract wrappers). Use comments sparingly—only for a non-obvious *why*, never to narrate what the code does.
- Keep tests straightforward and focused on app behavior. Write HTTP feature tests (`app.get`, `app.post`, etc.) with subsystem fakes (`queue::fake`, `mail::fake`, etc.), and test jobs, listeners, and scheduled logic directly in their own test files. Verify changes with real tests rather than throwaway scripts, and do not test framework behavior itself.

## Skills

Load the relevant skill under `.agents/skills/` when working on these areas:

- `writing-laravel-rust-apps` — Locating version-matched framework docs, application structure, resource handlers, action functions, and Rust style.
- `database-and-models` — Models, typed queries, relationships, forward-only migrations, schema builder, and factories.
- `validation-and-input` — Typed request bodies (`Valid<T>`), query structs (`Query<T>`), authorization hooks, and custom rules.
- `auth-and-authorization` — Session/request authentication, auth pages, `#[policy]` structs, and permission checks.
- `queues-and-workflows` — Queued jobs, durable workflows, events, listeners, and scheduled tasks.
- `testing-laravel-rust-apps` — Writing feature tests, database/factory/seeder setup, faking subsystems, and testing jobs and scheduled code directly.
- `inertia-frontend` — Building Inertia v3 + React + TypeScript pages, forms, shared props, and Vite Plus assets.
- `upgrading-laravel-rust` — Upgrading `laravel-rust` to the latest release and applying applicable changes from the bundled `docs/upgrade.md`.

## Roxi architecture (mandatory)
Follow docs/architecture.md over generic starter placement guidance. New business modules belong to src/domains/<domain>/; use actions/, dto/, models/, http/handlers/, services/ and policies/ where needed even for one file. Thin handlers and MCP tools delegate to domain actions; use typed DTOs and shared policy enforcement. Preserve starter behavior with tests. Follow Laravel MCP conventions and the accepted MCP ADR; no custom JSON-RPC stack unless documented and approved. Do not create worktrees without explicit user request.

## Native workers (mandatory)
All project-owned backend workers, queue consumers, scheduler tasks and device agents are Rust. Use Laravel Rust native queue/workflow APIs and Tokio as appropriate; no PHP, Node.js or Python worker implementation. Domain jobs live in jobs/ and delegate to typed DTOs/actions. Follow docs/adr/0002-rust-workers.md; do not mark workers complete before isolated runtime/recovery/security tests.

## Shared-host resource governance (mandatory)
Follow ADR-0004 and ADR-0005. Support simultaneous independent accounts/projects/users on one host with fair bounded Rust worker pools, OS-backed resource limits, scoped logs and real-time/historical resource monitoring. No global serialization or implicit project selection. Distinguish disk space from I/O. Verify enforcement, tenant isolation and monitor overhead before closing milestones. Do not run uncontrolled resource stress tests on shared development infrastructure.

## Request quota versus capacity (mandatory)
Follow ADR-0006, which supersedes conflicting quota requirements in ADR-0005 and historical acceptance reports. Product quota counts logical authorized requests only; never convert CPU/RAM/disk/I/O usage into quota. Resource metrics support monitoring and capacity planning; optional operator safety limits and operation-specific isolation remain independent. Do not require filesystem project quotas or cgroup I/O throttling to implement request quota. Report quota exhaustion separately from resource capacity, authorization and throttling. Develop on joolio-dev; do not modify the laptop checkout unless explicitly requested.


## Product direction and priority (mandatory)
Follow ADR-0007 and the current implementation priority in ROADMAP.md. Roxi is a project-centric replacement for Remote Desktop Commander, not primarily a resource manager. Hub routes authenticated project-aware MCP calls to authorized native Runners. Projects span machines and a machine may serve multiple projects. Reuse existing models and domain actions, never silently resolve ambiguous targets, and preserve operation-specific safety and production gates. Prioritize a working real MCP read/search vertical slice, then file mutation and terminal/process tools. Minimum capacity safeguards and audit remain mandatory; advanced forecasting and optimization are deferred. ADR-0008/TOOL-01 and ADR-0010/TOOL-02 (optional MCP Code Mode) are future managed-tool and token-efficiency work; do not implement them before usable Alpha or invent framework abstractions for them now.


## Identity direction (ADR-0009)
Alpha uses existing local Roxi user creation/registration and password login forms, with current verification and invitation policies. Google sign-in and optional external IdPs are deferred. MCP authorization is separate from web login: evaluate a maintained first-party OAuth authorization-server integration with local accounts, consent and scoped revocable tokens. Do not make Keycloak or Google an Alpha dependency, bypass existing grants, or enable production tools before acceptance.


### Provisional OAuth dependency
The user requires replacing community OAuth/API-token packages with official Laravel Rust Passport after its release and compatibility/security review (AUTH-PASSPORT-01). Keep package-specific code in Identity/provider adapters; do not couple project/job/Runner tools to token models. Current local-mcp-oauth is an isolated testing-only provider; production remains gated. Preserve existing local form login, explicit scopes and grants, and safe token migration/re-consent.
