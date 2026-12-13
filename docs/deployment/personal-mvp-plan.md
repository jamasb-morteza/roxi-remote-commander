# Roxi Remote Commander — Personal MVP Execution Plan

Date: 2026-12-13
Target host: `joolio-dev` (`/opt/roxi-remote-commander`, domain `commander.roxivia.ir`)
Client hosts: `morteza-omarchi`, `joolio-dev`, and additional personal Linux machines

## Scope

This plan defines the ordered path to a working, single-owner personal MVP replacing Remote Desktop Commander across owned Linux machines while keeping all default production gates fail-closed unless explicitly opted in. Multi-tenant company pilot gates (`ALPHA-08D`, `ALPHA-12`, cross-org IPC fairness, Passport migration `AUTH-PASSPORT-01`, `TOOL-01/02`) remain deferred to the Alpha/Post-Alpha roadmap.

## Ordered Steps

### Step 1 — Stabilize repository and fix heartbeat reconnect bug (Done)
- [x] Verify baseline unit tests (`cargo test --lib --locked`).
- [x] Fix WebSocket stream I/O error classification in `crates/roxi-agent/src/connections/client.rs` so abrupt socket drops (such as VPN/TUN teardown on `omapp0`) return `Error::Transport` and trigger automatic backoff/reconnect instead of locking the profile in `State::AuthenticationRejected`.
- [x] Add regression test in `crates/roxi-agent/tests/tls_client.rs` proving abrupt drop reconnects while unexpected protocol frames still reject with `Error::Authentication`.
- [x] Commit the previously verified IPC/transaction acceptance work (`alpha-06b3c2b2b2b6`–`b2b2b11`) on `main` (excluding unrelated root-owned image assets under `resources/images/`).
- [x] Record this execution plan in `docs/deployment/personal-mvp-plan.md`.

### Step 2 — Explicit Opt-In Production Switch for Hub, MCP, and Gateway (Done)
- [x] Introduce an explicit fail-closed opt-in switch (`ROXI_PRODUCTION_OPERATIONS_ENABLED=true`) instead of hardcoding `app.env == "testing"` in:
  - `src/app.rs`, `src/main.rs`, `src/config/alpha_web.rs`, `src/mcp/local_oauth.rs`, `src/mcp/oauth_http.rs`, `src/mcp/provider.rs`, `src/mcp/tools/{oauth,read_pilot,process_pilot}.rs` (unified `"projects"` MCP endpoint at `/api/mcp/projects` with local OAuth 2.1 + PKCE S256).
  - `src/domains/jobs/actions/` (`create_intent.rs`, `managed_mutation.rs`, `read_lease.rs`, `list_process_intents.rs`, `read_process_output.rs`) and `src/domains/projects/actions/` (`manage_grant.rs`, `project_context.rs`).
  - `src/console/managed_transport.rs` and `src/domains/connections/services/gateway.rs` (`serve_mtls_operational` enables read/mutation/process lanes only when explicitly enabled).
- [x] Add operator console commands (`src/console/mcp_owner.rs`) for production personal setup:
  - `roxi:mcp:ready`, `roxi:mcp:admit-owner` (`admit_full`), `roxi:mcp:client:register`, `roxi:mcp:client:remove`.
- [x] Update `deploy/scripts/build-alpha-web.sh` (build with `--features local-mcp-oauth`) and `deploy/scripts/install-alpha-web.sh` (allow explicit opt-in Personal MCP environment settings while preserving strict fail-closed validation when disabled).
- [x] Verify all regression suites pass (`lib` 10, `local_mcp_oauth` 4, `local_mcp_oauth_disabled` 1, `mcp_diagnostics` 1, `mcp_mutation_admission` 1, `mcp_process_admission` 4, and new `production_operations_gate` 1) confirming default production remains fail-closed.

### Step 3 — Owner Execution Policy on `roxi-agent` (Done)
- [x] Add unified `roxi.device.ops.v1` operational subprotocol with `ListPending` discovery and `owner_shell_v1` process recipe contract (`database/migrations/2026_12_13_010000_add_owner_shell_process_recipe.rs`, `src/domains/jobs/{dto/managed_ops,actions/list_pending_device}.rs`, `src/domains/connections/services/gateway.rs`, `tests/ops_gateway_and_owner_shell.rs`).
- [x] Add explicit personal operational daemon mode (`roxi-agent daemon-personal DIR` in `crates/roxi-agent/src/daemon/personal.rs` and `crates/roxi-agent/src/connections/managed_ops.rs`) supporting read, mutation, and process lanes over a single mTLS 1.3 session.
- [x] Add local fail-closed owner pre-authorization policy (`crates/roxi-agent/src/profiles/owner_policy.rs`, `<profile_dir>/owner-policy.json` mode `0600`) with CLI management (`owner-policy-show`, `owner-policy-set-flags`, `owner-policy-set-root`, `owner-policy-remove-root`) bound to canonical pinned workspace roots while preserving path confinement, revision guards, and durable SQLite journals.
- [x] Implement bounded Owner Shell execution (`crates/roxi-agent/src/process/owner_shell.rs`) running `/usr/bin/bash -lc` inside confined `cwd` in an isolated process group (`setpgid(0, 0)`) with hard runtime cap (`<= 60s`), output cap (`<= 32 KiB`), NUL sanitization, live stdout/stderr streaming, and remote `stop` support.
- [x] Verify with `roxi-agent` unit tests (`owner_policy`, `owner_shell`), `cargo check --bins`, `tests/ops_gateway_and_owner_shell.rs`, and full end-to-end `tests/personal_daemon_e2e.rs` (`write_file` → `read_file` → `edit_file` → `start_process(owner_shell_v1)` → `read_process_output`).

### Step 4 — Production Backup, Migrations, and Service Rollout on `joolio-dev`
- [ ] Take a verified full backup of the production PostgreSQL database `roxi_remote_commander`.
- [ ] Apply all pending core migrations (19 -> 47) plus `database/local_mcp_oauth_migrations` and reconcile PostgreSQL role grants for `roxi_commander_web` and `roxi-transport`.
- [ ] Build, stage, and activate the new release for `roxi-alpha-web`, `roxi-alpha-worker`, `roxi-alpha-scheduler`, and `roxi-managed-transport` (replacing `alpha01-d33d1c9`).
- [ ] Provision the owner MCP binding and register the target AI client OAuth redirect URI(s).
- [ ] Verify `GET /up` (HTTP 200), `/.well-known/oauth-protected-resource`, `/.well-known/oauth-authorization-server` on `commander.roxivia.ir`, and healthy systemd service status.

### Step 5 — Upgrade and Configure `roxi-agent` on Personal Hosts
- [ ] Build and package the updated `roxi-agent` Linux release binary (including the `client.rs` reconnect fix and operational daemon mode).
- [ ] Install/upgrade on `morteza-omarchi` and `joolio-dev` (preserving existing enrollment state and mTLS keys).
- [ ] Register pinned personal project workspace roots and verify `roxi-agent profile-status` reports `online` and survives VPN/TUN toggles automatically.

### Step 6 — Real Off-LAN End-to-End Acceptance
- [ ] Connect an AI MCP client over external network (off-LAN) to `/api/mcp/projects` on `commander.roxivia.ir`, complete browser OAuth login/consent, and verify token refresh/revocation.
- [ ] Execute `list_projects` -> `read_file` -> `edit_file` -> `start_process` + `read_process_output` against both `morteza-omarchi` and `joolio-dev`.
- [ ] Verify automatic 7-day mTLS client certificate renewal (within the 48-hour renewal window) and audit history visibility in the web panel.
