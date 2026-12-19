//! Explicit isolated authenticated MCP pilot. The normal application does
//! not register these operational tools or enable network MCP.
use crate::domains::{
    identity::actions::mcp_pilot::{self, Principal},
    jobs::{
        actions::{cancel_intent, create_project_intent, get_project_job},
        dto::intent::Operation,
    },
    projects::{actions::project_context, dto::context::TargetSelector},
};
use laravel::{db, prelude::*};
use serde::Deserialize;
use serde_json::json;

pub fn allowed() -> bool {
    let config = laravel::config();
    let mcp = config.section::<::mcp::McpConfig>();
    !super::oauth::selected()
        && config.app.env.as_str() == "testing"
        && mcp.http == Some(true)
        && mcp.token.as_deref().is_none_or(str::is_empty)
        && mcp.tokens.as_deref().is_none_or(str::is_empty)
}

pub async fn authenticate(token: String) -> Option<::mcp::Caller> {
    if !allowed() {
        return None;
    }
    let p = mcp_pilot::authenticate(&token).await.ok()??;
    let mut caller = ::mcp::Caller::new(format!("roxi-pilot:{}", p.id)).allow(["projects.read", "jobs.read"]);
    if p.can_submit {
        caller = caller.allow(["jobs.submit", "jobs.cancel"]);
    }
    if p.can_submit && mcp_pilot::may_mutate(&p.id).await.ok()? {
        caller = caller.allow(["files.write"]);
    }
    if p.can_submit && mcp_pilot::may_request_process(&p.id).await.ok()? {
        caller = caller.allow(["process.request"]);
    }
    Some(caller)
}

async fn principals(ability: &str) -> laravel::Result<Vec<Principal>> {
    if super::oauth::selected() {
        // Privileged pilot scopes are available only to first-party OAuth.
        if matches!(ability, "files.write" | "process.request") {
            #[cfg(feature = "local-mcp-oauth")]
            if crate::mcp::local_oauth::enabled() {
                return super::oauth::principals(ability).await;
            }
            return Err(laravel::abort(403));
        }
        return super::oauth::principals(ability).await;
    }
    laravel::abort_unless(allowed(), 404)?;
    let caller = ::mcp::caller().or_abort(401)?;
    laravel::abort_unless(caller.can(ability), 403)?;
    let id = caller.name().strip_prefix("roxi-pilot:").or_abort(401)?;
    let p = mcp_pilot::current(id).await?;
    laravel::abort_unless(!matches!(ability, "jobs.submit" | "jobs.cancel") || p.can_submit, 403)?;
    if ability == "files.write" {
        laravel::abort_unless(p.can_submit && mcp_pilot::may_mutate(&p.id).await?, 403)?;
    }
    if ability == "process.request" {
        laravel::abort_unless(p.can_submit && mcp_pilot::may_request_process(&p.id).await?, 403)?;
    }
    Ok(vec![p])
}

#[derive(Clone, Debug)]
pub(super) struct AuthScope {
    pub(super) actor: u64,
    pub(super) actor_id: i64,
    pub(super) organizations: Vec<String>,
}

impl AuthScope {
    pub(super) fn resolve_explicit_org(&self, org: Option<&str>) -> laravel::Result<Option<String>> {
        match org.map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw) => {
                let parsed = uuid::Uuid::parse_str(raw).map_err(|_| laravel::abort(404))?.to_string();
                laravel::abort_unless(self.organizations.iter().any(|o| o == &parsed), 404)?;
                Ok(Some(parsed))
            }
            None => Ok(None),
        }
    }

    pub(super) async fn resolve_org_for_project(
        &self,
        org: Option<&str>,
        project_selector: &str,
    ) -> laravel::Result<String> {
        if let Some(explicit) = self.resolve_explicit_org(org)? {
            return Ok(explicit);
        }
        project_context::resolve_organization(self.actor, &self.organizations, project_selector).await
    }
}

async fn auth_scope(ability: &str) -> laravel::Result<AuthScope> {
    let list = principals(ability).await?;
    let first = list.first().or_abort(401)?;
    let actor_id = first.actor_id;
    let actor = u64::try_from(actor_id).map_err(|_| laravel::abort(401))?;
    let mut organizations = Vec::with_capacity(list.len());
    for p in list {
        laravel::abort_unless(p.actor_id == actor_id, 401)?;
        if !organizations.iter().any(|o| o == &p.organization_id) {
            organizations.push(p.organization_id);
        }
    }
    laravel::abort_if(organizations.is_empty(), 401)?;
    Ok(AuthScope {
        actor,
        actor_id,
        organizations,
    })
}

async fn has_ability_for_org(ability: &str, actor_id: i64, org_id: &str) -> bool {
    ::mcp::caller().is_some_and(|c| c.can(ability))
        && principals(ability)
            .await
            .is_ok_and(|ps| ps.iter().any(|p| p.actor_id == actor_id && p.organization_id == org_id))
}
fn random_uuid_v4() -> laravel::Result<String> {
    use ring::rand::{SecureRandom, SystemRandom};
    let mut bytes = [0u8; 16];
    SystemRandom::new().fill(&mut bytes).map_err(|_| laravel::abort(500))?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Ok(uuid::Uuid::from_bytes(bytes).to_string())
}
pub(super) fn resolve_request_id(raw: Option<String>) -> laravel::Result<String> {
    let Some(value) = raw else {
        return random_uuid_v4();
    };
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return random_uuid_v4();
    }
    if trimmed.len() > 128 || trimmed.chars().any(char::is_control) {
        return Err(laravel::abort_with(422, "invalid_request_id"));
    }
    if let Ok(parsed) = uuid::Uuid::parse_str(trimmed) {
        if parsed.is_nil() {
            return Err(laravel::abort_with(422, "invalid_request_id"));
        }
        return Ok(parsed.to_string());
    }
    // Deterministically map arbitrary client request keys (e.g. "req-roxi-brief-001")
    // to a valid RFC 4122 UUID so retries remain strictly idempotent.
    let digest =
        crate::domains::devices::services::enrollment_crypto::digest_hex(&format!("roxi-mcp-request-id:v1:{trimmed}"));
    let mut bytes = [0u8; 16];
    for (i, slot) in bytes.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&digest[i * 2..i * 2 + 2], 16).map_err(|_| laravel::abort(500))?;
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x50;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Ok(uuid::Uuid::from_bytes(bytes).to_string())
}
fn safe_error(e: laravel::Error) -> String {
    let message = e.to_string();
    match e.status().as_u16() {
        401 | 403 => "MCP authorization denied".into(),
        404 => {
            for (reason, text) in [
                (
                    "project_not_found",
                    "Project not found or not authorized (project_not_found); call list_projects to see available projects.",
                ),
                (
                    "machine_not_found",
                    "Machine not found in project (machine_not_found); call get_project_context and pass a valid alias, display_name, or device_id (or omit machine when only one exists).",
                ),
                (
                    "workspace_not_found",
                    "Workspace not found on machine (workspace_not_found); call get_project_context to see granted workspace IDs/names.",
                ),
                (
                    "write_permission_required",
                    "Write permission is not granted on this workspace or machine environment is not development/testing (write_permission_required).",
                ),
                (
                    "execute_permission_required",
                    "Execute permission is not granted on this workspace or machine environment is not development/testing (execute_permission_required).",
                ),
            ] {
                if message.contains(reason) {
                    return text.into();
                }
            }
            "Project, job or target not found".into()
        }
        409 => {
            for (reason, text) in [
                (
                    "target_runner_offline",
                    "Target machine runner is offline (target_runner_offline).",
                ),
                (
                    "ambiguous_project_use_id",
                    "Multiple projects match that name (ambiguous_project_use_id); pass project UUID.",
                ),
                (
                    "ambiguous_machine_use_alias",
                    "Multiple machines match (ambiguous_machine_use_alias); pass explicit machine alias or device_id.",
                ),
                (
                    "ambiguous_workspace_use_id",
                    "Multiple workspaces exist on this machine (ambiguous_workspace_use_id); pass explicit workspace UUID or name.",
                ),
                (
                    "request_id_conflict",
                    "request_id was already used for a different operation or workspace (request_id_conflict); omit request_id or use a fresh value.",
                ),
            ] {
                if message.contains(reason) {
                    return text.into();
                }
            }
            "Request conflict, ambiguous or unavailable target; use explicit stable IDs".into()
        }
        422 => {
            for (reason, text) in [
                (
                    "invalid_machine_selector",
                    "Invalid machine selector (invalid_machine_selector); pass alias, display_name, device UUID, id:<UUID>, or role:<role>.",
                ),
                (
                    "invalid_workspace_selector",
                    "Invalid workspace selector (invalid_workspace_selector); pass granted workspace UUID or name.",
                ),
                (
                    "invalid_project_selector",
                    "Invalid project selector (invalid_project_selector); pass project UUID or exact name.",
                ),
                (
                    "invalid_request_id",
                    "Invalid request_id (invalid_request_id); omit it or pass a non-empty string up to 128 characters.",
                ),
                (
                    "invalid_path",
                    "Invalid relative path (invalid_path); use a workspace-relative path without '..' or leading '/'.",
                ),
                (
                    "invalid_search_query",
                    "Invalid search parameters (invalid_search_query); check query, search_type ('content'|'files'), file_pattern, and max_results (1-200).",
                ),
                (
                    "invalid_revision",
                    "Invalid expected_revision (invalid_revision); pass the 64-character lowercase SHA-256 revision from read_file or get_file_info.",
                ),
                (
                    "invalid_edit_parameters",
                    "Invalid edit parameters (invalid_edit_parameters); ensure old_text is non-empty, differs from new_text, and payload <= 64 KiB.",
                ),
                (
                    "invalid_read_parameters",
                    "Invalid read/list parameters (invalid_read_parameters); check depth, offset, length, or symbol bounds.",
                ),
                (
                    "invalid_process_parameters",
                    "Invalid process parameters (invalid_process_parameters); check recipe, cwd, runtime_ms, and output_limit_bytes.",
                ),
                (
                    "invalid_wait_ms",
                    "Invalid wait_ms (invalid_wait_ms); pass an integer between 0 and 10000 milliseconds.",
                ),
                (
                    "operation_payload_too_large",
                    "Operation payload exceeds 64 KiB limit (operation_payload_too_large).",
                ),
                (
                    "project_discovery_limit_choose_organization",
                    "Project discovery limit exceeded (project_discovery_limit_choose_organization); pass organization_id.",
                ),
                (
                    "project_context_limit_exceeded",
                    "Project context binding limit exceeded (project_context_limit_exceeded).",
                ),
            ] {
                if message.contains(reason) {
                    return text.into();
                }
            }
            "Invalid input parameters".into()
        }
        429 => {
            for reason in [
                "request_quota_exhausted",
                "pending_request_capacity_exceeded",
                "binding_history_capacity_exceeded",
            ] {
                if message.contains(reason) {
                    return reason.into();
                }
            }
            "Request limit exceeded".into()
        }
        _ => "Project operation unavailable".into(),
    }
}
const MAX_SYNC_WAIT_MS: u64 = 10_000;
const DEFAULT_PROD_SYNC_WAIT_MS: u64 = 4_000;
const SYNC_POLL_INTERVAL_MS: u64 = 120;

pub(super) fn wait_ms_schema() -> serde_json::Value {
    json!({
        "type": "integer",
        "minimum": 0,
        "maximum": MAX_SYNC_WAIT_MS,
        "description": "Optional bounded wait in milliseconds for inline completion before returning a pending job_id (default: 4000 in production operations, 0 in testing; max 10000; pass 0 to return immediately)"
    })
}

fn effective_wait_ms(requested: Option<u64>) -> laravel::Result<u64> {
    match requested {
        Some(ms) if ms <= MAX_SYNC_WAIT_MS => Ok(ms),
        Some(_) => Err(laravel::abort_with(422, "invalid_wait_ms")),
        None => Ok(if crate::config::alpha_web::production_operations_enabled() {
            DEFAULT_PROD_SYNC_WAIT_MS
        } else {
            0
        }),
    }
}

#[derive(Debug, serde::Serialize)]
struct SubmittedResponse {
    intent: crate::domains::jobs::dto::intent::Intent,
    target: crate::domains::projects::dto::context::ResolvedTarget,
    completed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    status: Option<get_project_job::Status>,
    #[serde(skip_serializing_if = "Option::is_none")]
    receipt: Option<crate::domains::jobs::dto::read_lease::ReadReceipt>,
}

pub(super) async fn scoped<T, F>(ability: &str, f: F) -> Result<::mcp::Reply, String>
where
    T: serde::Serialize,
    F: AsyncFnOnce(AuthScope) -> laravel::Result<T>,
{
    let result = db::transaction(async |_tx| {
        let scope = auth_scope(ability).await?;
        f(scope).await
    })
    .await;
    match result {
        Ok(value) => serde_json::to_value(value)
            .map(::mcp::Reply::structured)
            .map_err(|_| "Response unavailable".into()),
        Err(error) if error.status().as_u16() == 401 && super::oauth::selected() => {
            crate::mcp::oauth_http::invalid_token_reply(ability).ok_or_else(|| safe_error(error))
        }
        Err(error) => Err(safe_error(error)),
    }
}

pub(super) async fn scoped_submit<F>(ability: &str, wait_ms: Option<u64>, f: F) -> Result<::mcp::Reply, String>
where
    F: AsyncFnOnce(AuthScope) -> laravel::Result<create_project_intent::RoutedIntent>,
{
    let wait_ms = effective_wait_ms(wait_ms).map_err(safe_error)?;
    let submitted = db::transaction(async |_tx| {
        let scope = auth_scope(ability).await?;
        let actor_id = scope.actor_id;
        let routed = f(scope).await?;
        let org_id = routed.target.organization_id.clone();
        let can_read_jobs = has_ability_for_org("jobs.read", actor_id, &org_id).await;
        let can_read_process =
            ability == "process.request" || has_ability_for_org("process.request", actor_id, &org_id).await;
        Ok((actor_id, org_id, can_read_jobs, can_read_process, routed))
    })
    .await;

    let (actor_id, org_id, can_read_jobs, can_read_process, routed) = match submitted {
        Ok(value) => value,
        Err(error) if error.status().as_u16() == 401 && super::oauth::selected() => {
            return crate::mcp::oauth_http::invalid_token_reply(ability).ok_or_else(|| safe_error(error));
        }
        Err(error) => return Err(safe_error(error)),
    };

    let mut response = SubmittedResponse {
        intent: routed.intent,
        target: routed.target,
        completed: false,
        status: None,
        receipt: None,
    };

    if wait_ms > 0
        && can_read_jobs
        && let Ok(actor) = u64::try_from(actor_id)
    {
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(wait_ms);
        let mut check_immediately = matches!(
            response.intent.state.as_str(),
            "succeeded" | "failed" | "cancelled" | "unknown"
        );
        loop {
            if !check_immediately {
                let now = tokio::time::Instant::now();
                if now >= deadline {
                    break;
                }
                let sleep_for = std::time::Duration::from_millis(SYNC_POLL_INTERVAL_MS).min(deadline - now);
                tokio::time::sleep(sleep_for).await;
            }
            check_immediately = false;

            let polled = db::transaction(async |_tx| {
                if !has_ability_for_org("jobs.read", actor_id, &org_id).await {
                    return Err(laravel::abort(403));
                }
                let live_can_read_process =
                    can_read_process && has_ability_for_org("process.request", actor_id, &org_id).await;
                get_project_job::mcp_result(
                    actor,
                    &org_id,
                    &response.target.project_id,
                    &response.intent.id,
                    live_can_read_process,
                )
                .await
            })
            .await;

            match polled {
                Ok(page) => {
                    if matches!(
                        page.status.state.as_str(),
                        "succeeded" | "failed" | "cancelled" | "unknown"
                    ) {
                        response.intent.state = page.status.state.clone();
                        response.completed = true;
                        response.status = Some(page.status);
                        response.receipt = page.receipt;
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    }

    serde_json::to_value(response)
        .map(::mcp::Reply::structured)
        .map_err(|_| "Response unavailable".into())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ContextInput {
    organization_id: Option<String>,
    project: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListInput {
    organization_id: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadInput {
    organization_id: Option<String>,
    project: Option<String>,
    #[serde(alias = "device_id", alias = "deviceId")]
    machine: Option<String>,
    workspace: Option<String>,
    request_id: Option<String>,
    #[serde(alias = "timeout_ms")]
    wait_ms: Option<u64>,
    #[serde(alias = "file_path", alias = "filePath")]
    path: String,
    offset: Option<i64>,
    length: Option<u32>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListDirectoryInput {
    organization_id: Option<String>,
    project: Option<String>,
    #[serde(alias = "device_id", alias = "deviceId")]
    machine: Option<String>,
    workspace: Option<String>,
    request_id: Option<String>,
    #[serde(alias = "timeout_ms")]
    wait_ms: Option<u64>,
    #[serde(alias = "file_path", alias = "filePath")]
    path: String,
    depth: Option<u8>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadMultipleInput {
    organization_id: Option<String>,
    project: Option<String>,
    #[serde(alias = "device_id", alias = "deviceId")]
    machine: Option<String>,
    workspace: Option<String>,
    request_id: Option<String>,
    #[serde(alias = "timeout_ms")]
    wait_ms: Option<u64>,
    paths: Vec<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileInfoInput {
    organization_id: Option<String>,
    project: Option<String>,
    #[serde(alias = "device_id", alias = "deviceId")]
    machine: Option<String>,
    workspace: Option<String>,
    request_id: Option<String>,
    #[serde(alias = "timeout_ms")]
    wait_ms: Option<u64>,
    #[serde(alias = "file_path", alias = "filePath")]
    path: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RepoBriefInput {
    organization_id: Option<String>,
    project: Option<String>,
    #[serde(alias = "device_id", alias = "deviceId")]
    machine: Option<String>,
    workspace: Option<String>,
    request_id: Option<String>,
    #[serde(alias = "timeout_ms")]
    wait_ms: Option<u64>,
    #[serde(alias = "file_path", alias = "filePath")]
    path: Option<String>,
    max_depth: Option<u8>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CodeOutlineInput {
    organization_id: Option<String>,
    project: Option<String>,
    #[serde(alias = "device_id", alias = "deviceId")]
    machine: Option<String>,
    workspace: Option<String>,
    request_id: Option<String>,
    #[serde(alias = "timeout_ms")]
    wait_ms: Option<u64>,
    #[serde(alias = "file_path", alias = "filePath")]
    path: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadSymbolInput {
    organization_id: Option<String>,
    project: Option<String>,
    #[serde(alias = "device_id", alias = "deviceId")]
    machine: Option<String>,
    workspace: Option<String>,
    request_id: Option<String>,
    #[serde(alias = "timeout_ms")]
    wait_ms: Option<u64>,
    #[serde(alias = "file_path", alias = "filePath")]
    path: String,
    symbol: String,
    include_doc: Option<bool>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SearchInput {
    organization_id: Option<String>,
    project: Option<String>,
    #[serde(alias = "device_id", alias = "deviceId")]
    machine: Option<String>,
    workspace: Option<String>,
    request_id: Option<String>,
    #[serde(alias = "timeout_ms")]
    wait_ms: Option<u64>,
    paths: Vec<String>,
    #[serde(alias = "pattern")]
    query: String,
    #[serde(alias = "searchType")]
    search_type: Option<String>,
    #[serde(alias = "ignoreCase")]
    ignore_case: Option<bool>,
    #[serde(alias = "filePattern")]
    file_pattern: Option<String>,
    #[serde(alias = "maxResults")]
    max_results: Option<u32>,
    offset: Option<u32>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct JobInput {
    organization_id: Option<String>,
    project_id: String,
    job_id: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct QueryOutputInput {
    organization_id: Option<String>,
    project_id: String,
    job_id: String,
    stream: Option<String>,
    mode: Option<String>,
    pattern: Option<String>,
    #[serde(alias = "ignoreCase")]
    ignore_case: Option<bool>,
    context_lines: Option<usize>,
    max_matches: Option<usize>,
    offset: Option<usize>,
    start_line: Option<i64>,
    line_count: Option<usize>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CompareMachinesInput {
    organization_id: Option<String>,
    project: Option<String>,
    machines: Option<Vec<String>>,
    workspace: Option<String>,
    request_id: Option<String>,
    #[serde(alias = "timeout_ms")]
    wait_ms: Option<u64>,
    kind: Option<String>,
    #[serde(alias = "file_path", alias = "filePath")]
    path: Option<String>,
    job_ids: Option<Vec<String>>,
}
fn base(name: &str, description: &str) -> ::mcp::Tool {
    ::mcp::Tool::new(name, description).idempotent().closed_world()
}
fn context_base(name: &str, description: &str) -> ::mcp::Tool {
    base(name, description)
        .optional_text(
            "organization_id",
            "Optional organization UUID; defaults to the authenticated organization",
        )
        .optional_text(
            "project",
            "Project UUID or exact unique name; optional when organization has one project",
        )
        .requires("projects.read")
        .meta(crate::mcp::oauth_http::tool_metadata("projects.read"))
}
fn submit_base(name: &str, description: &str) -> ::mcp::Tool {
    base(name, description)
        .optional_text(
            "organization_id",
            "Optional organization UUID; defaults to the authenticated organization",
        )
        .optional_text(
            "project",
            "Project UUID or exact unique name; optional when organization has one project",
        )
        .optional_text(
            "machine",
            "Machine alias, display name, device UUID, id:<UUID>, or role:<role>; optional when project has one machine",
        )
        .optional_text(
            "workspace",
            "Granted workspace UUID or exact name; optional only if unique",
        )
        .optional_text(
            "request_id",
            "Optional idempotency key (UUID or short string; auto-generated if omitted; reuse on retry)",
        )
        .argument("wait_ms", wait_ms_schema(), false)
        .requires("jobs.submit")
        .meta(crate::mcp::oauth_http::tool_metadata("jobs.submit"))
        .only_adds()
}
fn job_base(name: &str, description: &str) -> ::mcp::Tool {
    base(name, description)
        .optional_text(
            "organization_id",
            "Optional organization UUID; defaults to the authenticated organization",
        )
        .text("project_id", "Resolved project UUID")
        .text("job_id", "Job UUID from submission")
}
pub fn register() {
    ::mcp::authenticate_with(authenticate);
    register_tools(false, false);
}
pub fn register_oauth() {
    let local_enabled = local_process_interaction_enabled();
    register_oauth_with_local(local_enabled);
}
pub(crate) fn register_oauth_with_local(local_enabled: bool) {
    ::mcp::authenticate_with(super::oauth::authenticate);
    register_tools(local_enabled, local_enabled);
    if local_enabled {
        super::mutation_pilot::register_tools();
        super::process_pilot::register_tools_with_local(true);
    }
}
fn register_tools(mutation: bool, local_interaction: bool) {
    ::mcp::register(
        base(
            "list_projects",
            "List authorized projects across all organizations enabled for this credential.",
        )
        .optional_text("organization_id", "Optional organization UUID filter")
        .requires("projects.read")
        .meta(crate::mcp::oauth_http::tool_metadata("projects.read"))
        .handle_with(|i: ListInput| async move {
            scoped("projects.read", async |scope| {
                let projects = match scope.resolve_explicit_org(i.organization_id.as_deref())? {
                    Some(org_id) => project_context::list(scope.actor, Some(&org_id)).await?,
                    None => project_context::list_in_organizations(scope.actor, &scope.organizations).await?,
                };
                Ok(json!({"projects": projects}))
            })
            .await
        }),
    );
    for (name, description) in [
        ("get_project_context", "Get authorized project machine context."),
        (
            "list_project_machines",
            "List machines and workspaces available to the caller.",
        ),
    ] {
        ::mcp::register(
            context_base(name, description).handle_with(|i: ContextInput| async move {
                scoped("projects.read", async |scope| {
                    let project = i.project.unwrap_or_default();
                    let org_id = scope
                        .resolve_org_for_project(i.organization_id.as_deref(), &project)
                        .await?;
                    project_context::get(scope.actor, &org_id, &project).await
                })
                .await
            }),
        );
    }
    ::mcp::register(
        submit_base(
            "list_directory",
            "Submit a bounded directory listing; root is '.'. Optional depth (1-4) enables recursive listing. Waits briefly for inline completion when runner is online; otherwise poll get_job_result.",
        )
        .optional_text(
            "path",
            "Required relative directory path or '.' for workspace root (aliases: file_path, filePath)",
        )
        .argument(
            "depth",
            json!({"type":"integer","minimum":1,"maximum":4,"description":"Optional recursion depth (1 = direct children only, up to 4)"}),
            false,
        )
        .handle_with(|i: ListDirectoryInput| async move {
            scoped_submit("jobs.submit", i.wait_ms, async |scope| {
                let project = i.project.unwrap_or_default();
                let org_id = scope
                    .resolve_org_for_project(i.organization_id.as_deref(), &project)
                    .await?;
                create_project_intent::execute(
                    scope.actor,
                    &org_id,
                    &project,
                    TargetSelector {
                        machine: i.machine.unwrap_or_default(),
                        workspace: i.workspace,
                    },
                    resolve_request_id(i.request_id)?,
                    Operation::ListDirectory {
                        path: i.path,
                        depth: i.depth,
                    },
                )
                .await
            })
            .await
        }),
    );
    ::mcp::register(
        submit_base(
            "read_file",
            "Submit bounded file read with optional line range or negative tail offset. Waits briefly for inline completion when runner is online; otherwise poll get_job_result.",
        )
        .optional_text("path", "Required relative file path (aliases: file_path, filePath)")
        .argument(
            "offset",
            json!({"type":"integer","minimum":-100000,"maximum":1000000,"description":"Optional 0-based start line, or negative value to read last N lines (tail)"}),
            false,
        )
        .argument(
            "length",
            json!({"type":"integer","minimum":1,"maximum":10000,"description":"Optional max lines to read from non-negative offset"}),
            false,
        )
        .handle_with(|i: ReadInput| async move {
            scoped_submit("jobs.submit", i.wait_ms, async |scope| {
                let project = i.project.unwrap_or_default();
                let org_id = scope
                    .resolve_org_for_project(i.organization_id.as_deref(), &project)
                    .await?;
                create_project_intent::execute(
                    scope.actor,
                    &org_id,
                    &project,
                    TargetSelector {
                        machine: i.machine.unwrap_or_default(),
                        workspace: i.workspace,
                    },
                    resolve_request_id(i.request_id)?,
                    Operation::ReadFile {
                        path: i.path,
                        offset: i.offset,
                        length: i.length,
                    },
                )
                .await
            })
            .await
        }),
    );
    ::mcp::register(
        submit_base(
            "read_multiple_files",
            "Submit a bounded batch read of up to 16 relative files in one job; individual file errors do not abort the batch. Waits briefly for inline completion when runner is online; otherwise poll get_job_result.",
        )
        .argument(
            "paths",
            json!({"type":"array","items":{"type":"string"},"minItems":1,"maxItems":16,"description":"Relative file paths to read"}),
            true,
        )
        .handle_with(|i: ReadMultipleInput| async move {
            scoped_submit("jobs.submit", i.wait_ms, async |scope| {
                let project = i.project.unwrap_or_default();
                let org_id = scope
                    .resolve_org_for_project(i.organization_id.as_deref(), &project)
                    .await?;
                create_project_intent::execute(
                    scope.actor,
                    &org_id,
                    &project,
                    TargetSelector {
                        machine: i.machine.unwrap_or_default(),
                        workspace: i.workspace,
                    },
                    resolve_request_id(i.request_id)?,
                    Operation::ReadMultipleFiles { paths: i.paths },
                )
                .await
            })
            .await
        }),
    );
    ::mcp::register(
        submit_base(
            "get_file_info",
            "Submit a bounded metadata lookup for a relative file or directory (size, permissions, timestamps, UTF-8 line count, and SHA-256 revision). Waits briefly for inline completion when runner is online; otherwise poll get_job_result.",
        )
        .optional_text(
            "path",
            "Required relative file or directory path, or '.' for workspace root (aliases: file_path, filePath)",
        )
        .handle_with(|i: FileInfoInput| async move {
            scoped_submit("jobs.submit", i.wait_ms, async |scope| {
                let project = i.project.unwrap_or_default();
                let org_id = scope
                    .resolve_org_for_project(i.organization_id.as_deref(), &project)
                    .await?;
                create_project_intent::execute(
                    scope.actor,
                    &org_id,
                    &project,
                    TargetSelector {
                        machine: i.machine.unwrap_or_default(),
                        workspace: i.workspace,
                    },
                    resolve_request_id(i.request_id)?,
                    Operation::GetFileInfo { path: i.path },
                )
                .await
            })
            .await
        }),
    );
    ::mcp::register(
        submit_base(
            "get_repo_brief",
            "Submit a single-call workspace overview returning detected stack/manifests, compact directory tree, README excerpt, and git branch/HEAD commit without invoking a shell. Waits briefly for inline completion when runner is online; otherwise poll get_job_result.",
        )
        .optional_text("path", "Relative subdirectory or '.' for workspace root (default: '.')")
        .argument(
            "max_depth",
            json!({"type":"integer","minimum":1,"maximum":3,"description":"Directory tree depth (1-3, default: 2)"}),
            false,
        )
        .handle_with(|i: RepoBriefInput| async move {
            scoped_submit("jobs.submit", i.wait_ms, async |scope| {
                let project = i.project.unwrap_or_default();
                let org_id = scope
                    .resolve_org_for_project(i.organization_id.as_deref(), &project)
                    .await?;
                create_project_intent::execute(
                    scope.actor,
                    &org_id,
                    &project,
                    TargetSelector {
                        machine: i.machine.unwrap_or_default(),
                        workspace: i.workspace,
                    },
                    resolve_request_id(i.request_id)?,
                    Operation::GetRepoBrief {
                        path: i.path.unwrap_or_else(|| ".".into()),
                        max_depth: i.max_depth,
                    },
                )
                .await
            })
            .await
        }),
    );
    ::mcp::register(
        submit_base(
            "get_code_outline",
            "Submit a structural symbol outline for a source file (Rust, TypeScript/JS, Python, Go, PHP) returning symbol names, kinds, signatures, and 1-based line ranges without reading the full file body. Waits briefly for inline completion when runner is online; otherwise poll get_job_result.",
        )
        .optional_text(
            "path",
            "Required relative source file path (aliases: file_path, filePath)",
        )
        .handle_with(|i: CodeOutlineInput| async move {
            scoped_submit("jobs.submit", i.wait_ms, async |scope| {
                let project = i.project.unwrap_or_default();
                let org_id = scope
                    .resolve_org_for_project(i.organization_id.as_deref(), &project)
                    .await?;
                create_project_intent::execute(
                    scope.actor,
                    &org_id,
                    &project,
                    TargetSelector {
                        machine: i.machine.unwrap_or_default(),
                        workspace: i.workspace,
                    },
                    resolve_request_id(i.request_id)?,
                    Operation::GetCodeOutline { path: i.path },
                )
                .await
            })
            .await
        }),
    );
    ::mcp::register(
        submit_base(
            "read_symbol",
            "Submit a targeted read of a single named symbol (function, struct, class, method, trait, interface, type) from a source file along with its line range and file SHA-256 revision. Saves up to 90% tokens compared to read_file. Waits briefly for inline completion when runner is online; otherwise poll get_job_result.",
        )
        .optional_text(
            "path",
            "Required relative source file path (aliases: file_path, filePath)",
        )
        .text("symbol", "Exact symbol name (or Parent::method / Parent.method)")
        .argument(
            "include_doc",
            json!({"type":"boolean","description":"Include leading doc comments/attributes (default: true)"}),
            false,
        )
        .handle_with(|i: ReadSymbolInput| async move {
            scoped_submit("jobs.submit", i.wait_ms, async |scope| {
                let project = i.project.unwrap_or_default();
                let org_id = scope
                    .resolve_org_for_project(i.organization_id.as_deref(), &project)
                    .await?;
                create_project_intent::execute(
                    scope.actor,
                    &org_id,
                    &project,
                    TargetSelector {
                        machine: i.machine.unwrap_or_default(),
                        workspace: i.workspace,
                    },
                    resolve_request_id(i.request_id)?,
                    Operation::ReadSymbol {
                        path: i.path,
                        symbol: i.symbol,
                        include_doc: i.include_doc,
                    },
                )
                .await
            })
            .await
        }),
    );
    ::mcp::register(
        submit_base(
            "start_search",
            "Submit bounded recursive file or content search in relative paths (files or directories, including '.'). Use search_type='files' to find/list files by name/glob (e.g. '*' or '*.rs'), or search_type='content' (default) to search text inside files. Case-insensitive by default (ignore_case=true). Waits briefly for inline completion when runner is online; otherwise poll get_job_result.",
        )
        .argument(
            "paths",
            json!({"type":"array","items":{"type":"string"},"minItems":1,"maxItems":32,"description":"Relative file or directory paths ('.' for workspace root)"}),
            true,
        )
        .optional_text(
            "query",
            "Required search query (content substring or filename substring/glob; alias: pattern)",
        )
        .argument(
            "search_type",
            json!({"type":"string","enum":["content","files"],"description":"'content' (default) searches file text; 'files' finds files/directories by name"}),
            false,
        )
        .argument(
            "ignore_case",
            json!({"type":"boolean","description":"Case-insensitive matching (default: true)"}),
            false,
        )
        .optional_text(
            "file_pattern",
            "Optional glob filter separated by '|' (e.g. '*.rs' or '*.ts|*.tsx')",
        )
        .argument(
            "max_results",
            json!({"type":"integer","minimum":1,"maximum":200,"description":"Maximum hits returned (default: 200)"}),
            false,
        )
        .argument(
            "offset",
            json!({"type":"integer","minimum":0,"maximum":10000,"description":"Number of matching hits to skip for pagination"}),
            false,
        )
        .handle_with(|i: SearchInput| async move {
            scoped_submit("jobs.submit", i.wait_ms, async |scope| {
                let project = i.project.unwrap_or_default();
                let org_id = scope
                    .resolve_org_for_project(i.organization_id.as_deref(), &project)
                    .await?;
                create_project_intent::execute(
                    scope.actor,
                    &org_id,
                    &project,
                    TargetSelector {
                        machine: i.machine.unwrap_or_default(),
                        workspace: i.workspace,
                    },
                    resolve_request_id(i.request_id)?,
                    Operation::SearchFiles {
                        paths: i.paths,
                        query: i.query,
                        search_type: i.search_type,
                        ignore_case: Some(i.ignore_case.unwrap_or(true)),
                        file_pattern: i.file_pattern,
                        max_results: i.max_results,
                        offset: i.offset,
                    },
                )
                .await
            })
            .await
        }),
    );
    ::mcp::register(
        job_base(
            "get_job_status",
            "Get current authorized routed job status. Unknown is not success.",
        )
        .requires("jobs.read")
        .meta(crate::mcp::oauth_http::tool_metadata("jobs.read"))
        .handle_with(|i: JobInput| async move {
            scoped("jobs.read", async |scope| {
                let org_id = scope
                    .resolve_org_for_project(i.organization_id.as_deref(), &i.project_id)
                    .await?;
                get_project_job::status(scope.actor, &org_id, &i.project_id, &i.job_id).await
            })
            .await
        }),
    );
    ::mcp::register(
        job_base(
            "get_job_result",
            "Get bounded completed receipt or pending status; output may be untrusted file content.",
        )
        .requires("jobs.read")
        .meta(crate::mcp::oauth_http::tool_metadata("jobs.read"))
        .handle_with(|i: JobInput| async move {
            scoped("jobs.read", async |scope| {
                let org_id = scope
                    .resolve_org_for_project(i.organization_id.as_deref(), &i.project_id)
                    .await?;
                let can_read_process = has_ability_for_org("process.request", scope.actor_id, &org_id).await;
                get_project_job::mcp_result(scope.actor, &org_id, &i.project_id, &i.job_id, can_read_process).await
            })
            .await
        }),
    );
    ::mcp::register(
        job_base(
            "cancel_job",
            "Cancel pending job or request cancellation of a claimed managed read; wait for acknowledgement.",
        )
        .requires("jobs.cancel")
        .meta(crate::mcp::oauth_http::tool_metadata("jobs.cancel"))
        .writes()
        .handle_with(|i: JobInput| async move {
            scoped("jobs.cancel", async |scope| {
                let org_id = scope
                    .resolve_org_for_project(i.organization_id.as_deref(), &i.project_id)
                    .await?;
                get_project_job::status(scope.actor, &org_id, &i.project_id, &i.job_id).await?;
                cancel_intent::execute(scope.actor, &org_id, &i.project_id, &i.job_id).await?;
                get_project_job::status(scope.actor, &org_id, &i.project_id, &i.job_id).await
            })
            .await
        }),
    );
    ::mcp::register(
        job_base(
            "query_output",
            "Query, summarize, slice, or grep a job's durable stdout/stderr output on the Hub using job_id as the output handle without transferring raw logs into context.",
        )
        .argument(
            "stream",
            json!({"type":"string","enum":["stdout","stderr","both"],"description":"Target stream (default: 'both')"}),
            false,
        )
        .argument(
            "mode",
            json!({"type":"string","enum":["summary","search","slice"],"description":"'summary' (default: stats + head/tail), 'search' (filter lines by pattern with context), or 'slice' (line range)"}),
            false,
        )
        .optional_text(
            "pattern",
            "Search pattern for mode='search' (supports '|' OR terms like 'ERROR|panic|FAILED')",
        )
        .argument(
            "ignore_case",
            json!({"type":"boolean","description":"Case-insensitive search (default: true)"}),
            false,
        )
        .argument(
            "context_lines",
            json!({"type":"integer","minimum":0,"maximum":10,"description":"Lines of context around each match (default: 2)"}),
            false,
        )
        .argument(
            "max_matches",
            json!({"type":"integer","minimum":1,"maximum":100,"description":"Max matches returned (default: 30)"}),
            false,
        )
        .argument(
            "offset",
            json!({"type":"integer","minimum":0,"maximum":10000,"description":"Matches to skip for pagination"}),
            false,
        )
        .argument(
            "start_line",
            json!({"type":"integer","minimum":-100000,"maximum":100000,"description":"0-based start line or negative tail offset for mode='slice'"}),
            false,
        )
        .argument(
            "line_count",
            json!({"type":"integer","minimum":1,"maximum":200,"description":"Line count for mode='slice' or head/tail size for mode='summary'"}),
            false,
        )
        .requires("jobs.read")
        .meta(crate::mcp::oauth_http::tool_metadata("jobs.read"))
        .handle_with(|i: QueryOutputInput| async move {
            scoped("jobs.read", async |scope| {
                let org_id = scope
                    .resolve_org_for_project(i.organization_id.as_deref(), &i.project_id)
                    .await?;
                let can_read_process = has_ability_for_org("process.request", scope.actor_id, &org_id).await;
                crate::domains::jobs::actions::query_output::execute(
                    scope.actor,
                    &org_id,
                    &i.project_id,
                    &i.job_id,
                    can_read_process,
                    crate::domains::jobs::actions::query_output::QueryParams {
                        stream: i.stream.unwrap_or_else(|| "both".into()),
                        mode: i.mode.unwrap_or_else(|| "summary".into()),
                        pattern: i.pattern,
                        ignore_case: i.ignore_case.unwrap_or(true),
                        context_lines: i.context_lines.unwrap_or(2),
                        max_matches: i.max_matches.unwrap_or(30),
                        offset: i.offset.unwrap_or(0),
                        start_line: i.start_line,
                        line_count: i.line_count,
                    },
                )
                .await
            })
            .await
        }),
    );
    ::mcp::register(
        base(
            "compare_machines",
            "Compare repository state (git branch/commit/stack) or a specific file's revision/size across multiple machines. Omit job_ids to fan out in one call (waits briefly for inline comparison when runners are online), or pass job_ids to collect & diff.",
        )
        .optional_text(
            "organization_id",
            "Optional organization UUID; defaults to the authenticated organization",
        )
        .optional_text(
            "project",
            "Project UUID or exact unique name; optional when organization has one project",
        )
        .argument(
            "machines",
            json!({"type":"array","items":{"type":"string"},"minItems":1,"maxItems":5,"description":"Optional machine aliases/IDs to compare (defaults to all online machines in project)"}),
            false,
        )
        .optional_text("workspace", "Optional workspace UUID or exact name")
        .optional_text(
            "request_id",
            "Optional idempotency key for fan-out phase (UUID or short string; auto-generated if omitted)",
        )
        .argument("wait_ms", wait_ms_schema(), false)
        .argument(
            "kind",
            json!({"type":"string","enum":["repo_brief","file_info"],"description":"Comparison kind (default: 'repo_brief')"}),
            false,
        )
        .optional_text("path", "Relative path (default: '.')")
        .argument(
            "job_ids",
            json!({"type":"array","items":{"type":"string"},"minItems":1,"maxItems":5,"description":"Previously submitted job_ids to collect and diff across machines"}),
            false,
        )
        .requires("jobs.submit")
        .meta(crate::mcp::oauth_http::tool_metadata("jobs.submit"))
        .handle_with(|i: CompareMachinesInput| async move {
            let wait_ms = effective_wait_ms(i.wait_ms).map_err(safe_error)?;
            let phase = db::transaction(async |_tx| {
                let scope = auth_scope("jobs.submit").await?;
                let actor = scope.actor;
                let actor_id = scope.actor_id;
                let project_selector = i.project.unwrap_or_default();
                let org_id = scope
                    .resolve_org_for_project(i.organization_id.as_deref(), &project_selector)
                    .await?;
                let project_id = if uuid::Uuid::parse_str(&project_selector).is_ok() {
                    project_selector.clone()
                } else {
                    project_context::get(actor, &org_id, &project_selector)
                        .await?
                        .project
                        .id
                };
                if let Some(job_ids) = i.job_ids {
                    let res = crate::domains::jobs::actions::compare_machines::collect(
                        actor,
                        &org_id,
                        &project_id,
                        &job_ids,
                    )
                    .await?;
                    let value = serde_json::to_value(res).map_err(|_| laravel::abort(500))?;
                    Ok((actor_id, org_id, project_id, false, None, value))
                } else {
                    let can_read_jobs = has_ability_for_org("jobs.read", actor_id, &org_id).await;
                    let req_id = resolve_request_id(i.request_id)?;
                    let kind = i.kind.unwrap_or_else(|| "repo_brief".into());
                    let res = crate::domains::jobs::actions::compare_machines::fanout(
                        actor,
                        &org_id,
                        &project_id,
                        i.machines,
                        i.workspace,
                        &req_id,
                        &kind,
                        i.path,
                    )
                    .await?;
                    let ids = if !res.job_ids.is_empty() {
                        Some(res.job_ids.clone())
                    } else {
                        None
                    };
                    let value = serde_json::to_value(res).map_err(|_| laravel::abort(500))?;
                    Ok((actor_id, org_id, project_id, can_read_jobs, ids, value))
                }
            })
            .await;

            let (actor_id, org_id, project_id, can_read_jobs, job_ids, mut value) = match phase {
                Ok(v) => v,
                Err(error) if error.status().as_u16() == 401 && super::oauth::selected() => {
                    return crate::mcp::oauth_http::invalid_token_reply("jobs.submit")
                        .ok_or_else(|| safe_error(error));
                }
                Err(error) => return Err(safe_error(error)),
            };

            if wait_ms > 0
                && can_read_jobs
                && let Some(ids) = job_ids
                && let Ok(actor) = u64::try_from(actor_id)
            {
                let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(wait_ms);
                loop {
                    let now = tokio::time::Instant::now();
                    if now >= deadline {
                        break;
                    }
                    let sleep_for = std::time::Duration::from_millis(SYNC_POLL_INTERVAL_MS).min(deadline - now);
                    tokio::time::sleep(sleep_for).await;

                    let polled = db::transaction(async |_tx| {
                        if !has_ability_for_org("jobs.read", actor_id, &org_id).await {
                            return Err(laravel::abort(403));
                        }
                        crate::domains::jobs::actions::compare_machines::collect(actor, &org_id, &project_id, &ids)
                            .await
                    })
                    .await;
                    match polled {
                        Ok(agg) if agg.all_completed => {
                            if let Ok(v) = serde_json::to_value(agg) {
                                value = v;
                            }
                            break;
                        }
                        Ok(_) => continue,
                        Err(_) => break,
                    }
                }
            }

            Ok(::mcp::Reply::structured(value))
        }),
    );
    let mut tools = vec![
        "list_projects",
        "get_project_context",
        "list_project_machines",
        "read_file",
        "read_multiple_files",
        "get_file_info",
        "get_repo_brief",
        "get_code_outline",
        "read_symbol",
        "list_directory",
        "start_search",
        "compare_machines",
        "get_job_status",
        "get_job_result",
        "query_output",
        "cancel_job",
    ];
    if mutation {
        tools.extend([
            "write_file",
            "edit_file",
            "apply_batch_edits",
            "create_directory",
            "move",
            "start_process",
            "list_processes",
            "read_process_output",
        ]);
        if local_interaction {
            tools.extend([
                "run_command",
                "interact_process",
                "interact_with_process",
                "kill_process",
                "run_verify",
                "git_smart_diff",
                "git_checkpoint",
                "patch_and_verify",
                "inspect_service",
            ]);
        }
    }
    ::mcp::endpoint(::mcp::Endpoint::new("projects")
        .only(tools)
        .requires("projects.read")
        .instructions(if mutation{"Isolated project pilot; explicit write/process scopes and local consent required. Process submissions require independent native Runner consent. No production execution or arbitrary terminal."}
            else{"Isolated project read/search pilot. Local consent is mandatory. No filesystem mutation or terminal."}));
}

pub(super) fn local_process_interaction_enabled() -> bool {
    #[cfg(feature = "local-mcp-oauth")]
    {
        return crate::mcp::local_oauth::enabled();
    }
    #[cfg(not(feature = "local-mcp-oauth"))]
    false
}
