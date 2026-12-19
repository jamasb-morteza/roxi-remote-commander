//! Testing-only process admission; MCP never executes a process directly.
use super::read_pilot::{self, resolve_request_id, scoped, scoped_submit, wait_ms_schema};
use crate::domains::{
    jobs::{
        actions::{
            create_project_intent, list_process_intents,
            read_process_output::{self, Stream},
        },
        dto::{intent::Operation, process::ProcessRecipe},
    },
    projects::dto::context::TargetSelector,
};
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StartInput {
    organization_id: Option<String>,
    project: Option<String>,
    #[serde(alias = "device_id", alias = "deviceId")]
    machine: Option<String>,
    workspace: Option<String>,
    request_id: Option<String>,
    #[serde(alias = "timeout_ms")]
    wait_ms: Option<u64>,
    recipe: ProcessRecipe,
    cwd: String,
    runtime_ms: u32,
    output_limit_bytes: u32,
    executable: Option<crate::domains::jobs::dto::process::ExecutableSpec>,
    shell_command: Option<String>,
    verify: Option<crate::domains::jobs::dto::process::VerifySpec>,
    git_ops: Option<crate::domains::jobs::dto::process::GitOpsSpec>,
    patch_verify: Option<crate::domains::jobs::dto::process::PatchVerifySpec>,
    service_inspect: Option<crate::domains::jobs::dto::process::ServiceInspectSpec>,
}
#[cfg(feature = "local-mcp-oauth")]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RunCommandInput {
    organization_id: Option<String>,
    project: Option<String>,
    #[serde(alias = "device_id", alias = "deviceId")]
    machine: Option<String>,
    workspace: Option<String>,
    request_id: Option<String>,
    #[serde(alias = "cmd", alias = "shell_command", alias = "shellCommand")]
    command: String,
    #[serde(alias = "working_dir", alias = "workdir")]
    cwd: Option<String>,
    #[serde(alias = "runtime_ms", alias = "runtimeMs", alias = "timeoutMs")]
    timeout_ms: Option<u32>,
    #[serde(alias = "max_output_bytes", alias = "outputLimitBytes")]
    output_limit_bytes: Option<u32>,
    wait_ms: Option<u64>,
}
#[cfg(feature = "local-mcp-oauth")]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ServiceInspectInput {
    organization_id: Option<String>,
    project: Option<String>,
    #[serde(alias = "device_id", alias = "deviceId")]
    machine: Option<String>,
    workspace: Option<String>,
    request_id: Option<String>,
    #[serde(alias = "timeout_ms")]
    wait_ms: Option<u64>,
    service: String,
    scope: Option<String>,
    log_lines: Option<u32>,
    runtime_ms: Option<u32>,
}
#[cfg(feature = "local-mcp-oauth")]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VerifyInput {
    organization_id: Option<String>,
    project: Option<String>,
    #[serde(alias = "device_id", alias = "deviceId")]
    machine: Option<String>,
    workspace: Option<String>,
    request_id: Option<String>,
    #[serde(alias = "timeout_ms")]
    wait_ms: Option<u64>,
    cwd: Option<String>,
    kind: Option<String>,
    target: Option<String>,
    runtime_ms: Option<u32>,
}
#[cfg(feature = "local-mcp-oauth")]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GitSmartDiffInput {
    organization_id: Option<String>,
    project: Option<String>,
    #[serde(alias = "device_id", alias = "deviceId")]
    machine: Option<String>,
    workspace: Option<String>,
    request_id: Option<String>,
    #[serde(alias = "timeout_ms")]
    wait_ms: Option<u64>,
    cwd: Option<String>,
    base: Option<String>,
    #[serde(alias = "file_path", alias = "filePath")]
    path: Option<String>,
    stat_only: Option<bool>,
    max_lines: Option<u32>,
    runtime_ms: Option<u32>,
}
#[cfg(feature = "local-mcp-oauth")]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GitCheckpointInput {
    organization_id: Option<String>,
    project: Option<String>,
    #[serde(alias = "device_id", alias = "deviceId")]
    machine: Option<String>,
    workspace: Option<String>,
    request_id: Option<String>,
    #[serde(alias = "timeout_ms")]
    wait_ms: Option<u64>,
    cwd: Option<String>,
    action: String,
    label: Option<String>,
    checkpoint: Option<String>,
    runtime_ms: Option<u32>,
}
#[cfg(feature = "local-mcp-oauth")]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PatchVerifyInput {
    organization_id: Option<String>,
    project: Option<String>,
    #[serde(alias = "device_id", alias = "deviceId")]
    machine: Option<String>,
    workspace: Option<String>,
    request_id: Option<String>,
    #[serde(alias = "timeout_ms")]
    wait_ms: Option<u64>,
    cwd: Option<String>,
    edits: Vec<crate::domains::jobs::dto::intent::BatchEditSpec>,
    kind: Option<String>,
    target: Option<String>,
    rollback_on_fail: Option<bool>,
    runtime_ms: Option<u32>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListInput {
    organization_id: Option<String>,
    project_id: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OutputInput {
    organization_id: Option<String>,
    project_id: String,
    job_id: String,
    stream: Stream,
    #[serde(default)]
    cursor: usize,
    max_bytes: Option<usize>,
}
pub fn register() {
    if !read_pilot::allowed() {
        return;
    }
    read_pilot::register();
    register_tools();
    ::mcp::endpoint(::mcp::Endpoint::new("process-admission")
        .only(["start_process","list_processes","read_process_output","get_job_status","get_job_result","cancel_job"])
        .requires("process.request")
        .instructions("Isolated pending-only process contract. No remote process dispatch, host PID or arbitrary shell. Local Runner consent and operation-specific worker acceptance are future gates."));
}

#[cfg(feature = "local-mcp-oauth")]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InteractionInput {
    organization_id: Option<String>,
    project_id: String,
    job_id: String,
    interaction: crate::domains::jobs::dto::process::Interaction,
}

#[cfg(feature = "local-mcp-oauth")]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KillInput {
    organization_id: Option<String>,
    project_id: String,
    job_id: String,
}

pub(super) fn register_tools() {
    register_tools_with_local(read_pilot::local_process_interaction_enabled());
}

pub(super) fn register_tools_with_local(local_enabled: bool) {
    #[cfg(feature = "local-mcp-oauth")]
    if local_enabled {
        ::mcp::register(::mcp::Tool::new("kill_process","Request stop of your own approved hold, manifest-check or executable job after GO. Uses the job UUID, never a host PID. Request acceptance does not prove termination.")
            .optional_text("organization_id","Optional organization UUID; defaults to authenticated organization").text("project_id","Resolved project UUID").text("job_id","Process job UUID")
            .requires("process.request").meta(crate::mcp::oauth_http::tool_metadata("process.request")).writes().idempotent().closed_world()
            .handle_with(|i:KillInput|async move{
                scoped("process.request",async |scope|{
                    let org_id = scope.resolve_org_for_project(i.organization_id.as_deref(), &i.project_id).await?;
                    crate::domains::jobs::actions::interact_process::execute(scope.actor,&org_id,&i.project_id,&i.job_id,crate::domains::jobs::dto::process::Interaction::Stop).await
                }).await
            }));
        for name in ["interact_process", "interact_with_process"] {
            ::mcp::register(::mcp::Tool::new(name,"Request continue of your own approved hold probe, or stop of a hold, manifest check or executable after GO. A request is not proof of exit or stop. No free-form input or host PID.")
            .optional_text("organization_id","Optional organization UUID; defaults to authenticated organization").text("project_id","Resolved project UUID").text("job_id","Process job UUID")
            .argument("interaction",json!({"type":"string","enum":["continue","stop"]}),true)
            .requires("process.request").meta(crate::mcp::oauth_http::tool_metadata("process.request")).writes().idempotent().closed_world()
            .handle_with(|i:InteractionInput|async move{
                scoped("process.request",async |scope|{
                    let org_id = scope.resolve_org_for_project(i.organization_id.as_deref(), &i.project_id).await?;
                    crate::domains::jobs::actions::interact_process::execute(scope.actor,&org_id,&i.project_id,&i.job_id,i.interaction).await
                }).await
            }));
        }
    }

    let recipes = if cfg!(feature = "local-mcp-oauth") && local_enabled {
        json!([
            "workspace_probe_v1",
            "workspace_probe_hold_v1",
            "workspace_probe_dual_v1",
            "workspace_manifest_check_v1",
            "workspace_executable_v1",
            "owner_shell_v1",
            "verify_v1",
            "git_ops_v1",
            "patch_verify_v1",
            "service_inspect_v1"
        ])
    } else {
        json!(["workspace_probe_v1"])
    };
    #[cfg(feature = "local-mcp-oauth")]
    if local_enabled {
        ::mcp::register(
            ::mcp::Tool::new(
                "run_command",
                "Run a shell command inside a granted project workspace (requires explicit local allow_owner_shell policy). Defaults: cwd='.', timeout_ms=60000 (up to 600000ms / 10 min), output_limit_bytes=262144 (up to 1048576 / 1 MiB). Waits briefly for inline completion; for longer commands poll get_job_result, query_output, read_process_output, or stop with kill_process.",
            )
            .optional_text("organization_id", "Optional organization UUID; defaults to authenticated organization")
            .optional_text("project", "Project UUID or exact unique name; optional when organization has one project")
            .optional_text("machine", "Machine alias, display name, device UUID, id:<UUID>, or role:<role>; optional when project has one machine")
            .optional_text("workspace", "Granted workspace UUID or exact name")
            .optional_text("request_id", "Optional idempotency key (UUID or short string; auto-generated if omitted)")
            .optional_text("command", "Required shell command to execute (up to 16 KiB; aliases: cmd, shell_command, shellCommand)")
            .optional_text("cwd", "Workspace-relative directory (default: '.'; aliases: working_dir, workdir)")
            .argument(
                "timeout_ms",
                json!({"type":"integer","minimum":100,"maximum":600000,"description":"Command timeout in milliseconds (default: 60000; max: 600000 / 10 minutes; alias: runtime_ms)"}),
                false,
            )
            .argument(
                "output_limit_bytes",
                json!({"type":"integer","minimum":1,"maximum":1048576,"description":"Combined stdout/stderr capture limit in bytes (default: 262144 / 256 KiB; max: 1048576 / 1 MiB; alias: max_output_bytes)"}),
                false,
            )
            .argument("wait_ms", wait_ms_schema(), false)
            .requires("process.request")
            .meta(crate::mcp::oauth_http::tool_metadata("process.request"))
            .only_adds()
            .idempotent()
            .closed_world()
            .handle_with(|i: RunCommandInput| async move {
                scoped_submit("process.request", i.wait_ms, async |scope| {
                    let project = i.project.unwrap_or_default();
                    let org_id = scope
                        .resolve_org_for_project(i.organization_id.as_deref(), &project)
                        .await?;
                    let origin =
                        crate::domains::identity::actions::local_mcp::process_origin(scope.actor, &org_id).await?;
                    create_project_intent::execute_with_origin(
                        scope.actor,
                        &org_id,
                        &project,
                        TargetSelector {
                            machine: i.machine.unwrap_or_default(),
                            workspace: i.workspace,
                        },
                        resolve_request_id(i.request_id)?,
                        Operation::StartProcess {
                            recipe: ProcessRecipe::OwnerShellV1,
                            cwd: i.cwd.unwrap_or_else(|| ".".into()),
                            runtime_ms: i.timeout_ms.unwrap_or(60_000),
                            output_limit_bytes: i.output_limit_bytes.unwrap_or(262_144),
                            executable: None,
                            shell_command: Some(i.command),
                            verify: None,
                            git_ops: None,
                            patch_verify: None,
                            service_inspect: None,
                        },
                        Some(&origin),
                    )
                    .await
                })
                .await
            }),
        );
        ::mcp::register(
            ::mcp::Tool::new(
                "run_verify",
                "Run a structured cross-platform project verifier (auto, cargo_check, cargo_test, tsc, npm_test, pytest, go_test) and return a compact JSON summary with parsed errors/diagnostics instead of raw build logs. Waits briefly for inline completion; otherwise poll get_job_result or read_process_output.",
            )
            .optional_text("organization_id", "Optional organization UUID; defaults to authenticated organization")
            .optional_text("project", "Project UUID or exact unique name; optional when organization has one project")
            .optional_text("machine", "Machine alias, display name, device UUID, id:<UUID>, or role:<role>; optional when project has one machine")
            .optional_text("workspace", "Granted workspace UUID or exact name")
            .optional_text("request_id", "Optional idempotency key (UUID or short string; auto-generated if omitted)")
            .argument("wait_ms", wait_ms_schema(), false)
            .optional_text("cwd", "Workspace-relative directory (default: '.')")
            .argument(
                "kind",
                json!({"type":"string","enum":["auto","cargo_check","cargo_test","tsc","npm_test","pytest","go_test"],"description":"Verifier kind (default: 'auto' detects stack from workspace manifests)"}),
                false,
            )
            .optional_text("target", "Optional test filter or target name (no shell metacharacters)")
            .argument(
                "runtime_ms",
                json!({"type":"integer","minimum":100,"maximum":60000,"description":"Timeout in milliseconds (default: 45000)"}),
                false,
            )
            .requires("process.request")
            .meta(crate::mcp::oauth_http::tool_metadata("process.request"))
            .only_adds()
            .idempotent()
            .closed_world()
            .handle_with(|i: VerifyInput| async move {
                scoped_submit("process.request", i.wait_ms, async |scope| {
                    let project = i.project.unwrap_or_default();
                    let org_id = scope
                        .resolve_org_for_project(i.organization_id.as_deref(), &project)
                        .await?;
                    let origin =
                        crate::domains::identity::actions::local_mcp::process_origin(scope.actor, &org_id).await?;
                    create_project_intent::execute_with_origin(
                        scope.actor,
                        &org_id,
                        &project,
                        TargetSelector {
                            machine: i.machine.unwrap_or_default(),
                            workspace: i.workspace,
                        },
                        resolve_request_id(i.request_id)?,
                        Operation::StartProcess {
                            recipe: ProcessRecipe::VerifyV1,
                            cwd: i.cwd.unwrap_or_else(|| ".".into()),
                            runtime_ms: i.runtime_ms.unwrap_or(45_000),
                            output_limit_bytes: crate::domains::jobs::dto::process::MAX_OUTPUT_BYTES,
                            executable: None,
                            shell_command: None,
                            verify: Some(crate::domains::jobs::dto::process::VerifySpec {
                                kind: i.kind.unwrap_or_else(|| "auto".into()),
                                target: i.target,
                            }),
                            git_ops: None,
                            patch_verify: None,
                            service_inspect: None,
                        },
                        Some(&origin),
                    )
                    .await
                })
                .await
            }),
        );
        ::mcp::register(
            ::mcp::Tool::new(
                "git_smart_diff",
                "Return a compact structured git diff summary (branch, status, per-file +/- stats, and filtered diff patch automatically excluding noisy lockfiles and minified bundles). Waits briefly for inline completion; otherwise poll get_job_result.",
            )
            .optional_text("organization_id", "Optional organization UUID; defaults to authenticated organization")
            .optional_text("project", "Project UUID or exact unique name; optional when organization has one project")
            .optional_text("machine", "Machine alias, display name, device UUID, id:<UUID>, or role:<role>; optional when project has one machine")
            .optional_text("workspace", "Granted workspace UUID or exact name")
            .optional_text("request_id", "Optional idempotency key (UUID or short string; auto-generated if omitted)")
            .argument("wait_ms", wait_ms_schema(), false)
            .optional_text("cwd", "Workspace-relative directory (default: '.')")
            .optional_text("base", "Optional git ref to diff against (e.g. 'HEAD', 'main', 'HEAD~1')")
            .optional_text("path", "Optional relative file or directory path filter")
            .argument(
                "stat_only",
                json!({"type":"boolean","description":"Return only file stats and status without patch hunks (default: false)"}),
                false,
            )
            .argument(
                "max_lines",
                json!({"type":"integer","minimum":1,"maximum":1000,"description":"Maximum diff lines included (default: 300)"}),
                false,
            )
            .argument(
                "runtime_ms",
                json!({"type":"integer","minimum":100,"maximum":60000,"description":"Timeout in milliseconds (default: 15000)"}),
                false,
            )
            .requires("process.request")
            .meta(crate::mcp::oauth_http::tool_metadata("process.request"))
            .only_adds()
            .idempotent()
            .closed_world()
            .handle_with(|i: GitSmartDiffInput| async move {
                scoped_submit("process.request", i.wait_ms, async |scope| {
                    let project = i.project.unwrap_or_default();
                    let org_id = scope
                        .resolve_org_for_project(i.organization_id.as_deref(), &project)
                        .await?;
                    let origin =
                        crate::domains::identity::actions::local_mcp::process_origin(scope.actor, &org_id).await?;
                    create_project_intent::execute_with_origin(
                        scope.actor,
                        &org_id,
                        &project,
                        TargetSelector {
                            machine: i.machine.unwrap_or_default(),
                            workspace: i.workspace,
                        },
                        resolve_request_id(i.request_id)?,
                        Operation::StartProcess {
                            recipe: ProcessRecipe::GitOpsV1,
                            cwd: i.cwd.unwrap_or_else(|| ".".into()),
                            runtime_ms: i.runtime_ms.unwrap_or(15_000),
                            output_limit_bytes: crate::domains::jobs::dto::process::MAX_OUTPUT_BYTES,
                            executable: None,
                            shell_command: None,
                            verify: None,
                            git_ops: Some(crate::domains::jobs::dto::process::GitOpsSpec {
                                action: "smart_diff".into(),
                                base: i.base,
                                path: i.path,
                                stat_only: i.stat_only,
                                max_lines: i.max_lines,
                                label: None,
                                checkpoint: None,
                            }),
                            patch_verify: None,
                            service_inspect: None,
                        },
                        Some(&origin),
                    )
                    .await
                })
                .await
            }),
        );
        ::mcp::register(
            ::mcp::Tool::new(
                "git_checkpoint",
                "Create, list, or restore safe git workspace snapshots stored under refs/roxi-checkpoints/* without mutating git history or stash. Waits briefly for inline completion; otherwise poll get_job_result.",
            )
            .optional_text("organization_id", "Optional organization UUID; defaults to authenticated organization")
            .optional_text("project", "Project UUID or exact unique name; optional when organization has one project")
            .optional_text("machine", "Machine alias, display name, device UUID, id:<UUID>, or role:<role>; optional when project has one machine")
            .optional_text("workspace", "Granted workspace UUID or exact name")
            .optional_text("request_id", "Optional idempotency key (UUID or short string; auto-generated if omitted)")
            .argument("wait_ms", wait_ms_schema(), false)
            .optional_text("cwd", "Workspace-relative directory (default: '.')")
            .argument(
                "action",
                json!({"type":"string","enum":["create","list","restore"],"description":"'create' saves current working tree snapshot; 'list' lists saved checkpoints; 'restore' restores a checkpoint into working tree"}),
                true,
            )
            .optional_text("label", "Optional alphanumeric/dash/underscore label for action='create'")
            .optional_text("checkpoint", "Checkpoint name to restore when action='restore'")
            .argument(
                "runtime_ms",
                json!({"type":"integer","minimum":100,"maximum":60000,"description":"Timeout in milliseconds (default: 15000)"}),
                false,
            )
            .requires("process.request")
            .meta(crate::mcp::oauth_http::tool_metadata("process.request"))
            .only_adds()
            .idempotent()
            .closed_world()
            .handle_with(|i: GitCheckpointInput| async move {
                scoped_submit("process.request", i.wait_ms, async |scope| {
                    let mapped_action = match i.action.as_str() {
                        "create" => "checkpoint_create",
                        "list" => "checkpoint_list",
                        "restore" => "checkpoint_restore",
                        _ => return Err(laravel::abort_with(422, "invalid_process_parameters")),
                    };
                    let project = i.project.unwrap_or_default();
                    let org_id = scope
                        .resolve_org_for_project(i.organization_id.as_deref(), &project)
                        .await?;
                    let origin =
                        crate::domains::identity::actions::local_mcp::process_origin(scope.actor, &org_id).await?;
                    create_project_intent::execute_with_origin(
                        scope.actor,
                        &org_id,
                        &project,
                        TargetSelector {
                            machine: i.machine.unwrap_or_default(),
                            workspace: i.workspace,
                        },
                        resolve_request_id(i.request_id)?,
                        Operation::StartProcess {
                            recipe: ProcessRecipe::GitOpsV1,
                            cwd: i.cwd.unwrap_or_else(|| ".".into()),
                            runtime_ms: i.runtime_ms.unwrap_or(15_000),
                            output_limit_bytes: crate::domains::jobs::dto::process::MAX_OUTPUT_BYTES,
                            executable: None,
                            shell_command: None,
                            verify: None,
                            git_ops: Some(crate::domains::jobs::dto::process::GitOpsSpec {
                                action: mapped_action.into(),
                                base: None,
                                path: None,
                                stat_only: None,
                                max_lines: None,
                                label: i.label,
                                checkpoint: i.checkpoint,
                            }),
                            patch_verify: None,
                            service_inspect: None,
                        },
                        Some(&origin),
                    )
                    .await
                })
                .await
            }),
        );
        ::mcp::register(
            ::mcp::Tool::new(
                "patch_and_verify",
                "Apply up to 16 exact literal edits (expected_revision optional per edit, up to 64 KiB payload) and immediately run a structured verifier in one round-trip, optionally rolling back all edited files if verification fails. Waits briefly for inline completion; otherwise poll get_job_result.",
            )
            .optional_text("organization_id", "Optional organization UUID; defaults to authenticated organization")
            .optional_text("project", "Project UUID or exact unique name; optional when organization has one project")
            .optional_text("machine", "Machine alias, display name, device UUID, id:<UUID>, or role:<role>; optional when project has one machine")
            .optional_text("workspace", "Granted workspace UUID or exact name")
            .optional_text("request_id", "Optional idempotency key (UUID or short string; auto-generated if omitted)")
            .argument("wait_ms", wait_ms_schema(), false)
            .optional_text("cwd", "Workspace-relative directory for verification (default: '.')")
            .argument(
                "edits",
                json!({
                    "type": "array",
                    "minItems": 1,
                    "maxItems": 16,
                    "items": {
                        "type": "object",
                        "additionalProperties": false,
                        "required": ["path", "old_text", "new_text"],
                        "properties": {
                            "path": {"type": "string"},
                            "expected_revision": {"type": "string"},
                            "old_text": {"type": "string"},
                            "new_text": {"type": "string"},
                            "expected_replacements": {"type": "integer", "minimum": 1, "maximum": 100}
                        }
                    }
                }),
                true,
            )
            .argument(
                "kind",
                json!({"type":"string","enum":["auto","cargo_check","cargo_test","tsc","npm_test","pytest","go_test"],"description":"Verifier kind (default: 'auto')"}),
                false,
            )
            .optional_text("target", "Optional verifier target/filter")
            .argument(
                "rollback_on_fail",
                json!({"type":"boolean","description":"Restore edited files to pre-patch content if verification fails (default: false)"}),
                false,
            )
            .argument(
                "runtime_ms",
                json!({"type":"integer","minimum":100,"maximum":60000,"description":"Timeout in milliseconds (default: 45000)"}),
                false,
            )
            .requires("process.request")
            .meta(crate::mcp::oauth_http::tool_metadata("process.request"))
            .destructive()
            .idempotent()
            .closed_world()
            .handle_with(|i: PatchVerifyInput| async move {
                scoped_submit("process.request", i.wait_ms, async |scope| {
                    let project = i.project.unwrap_or_default();
                    let org_id = scope
                        .resolve_org_for_project(i.organization_id.as_deref(), &project)
                        .await?;
                    let origin =
                        crate::domains::identity::actions::local_mcp::process_origin(scope.actor, &org_id).await?;
                    create_project_intent::execute_with_origin(
                        scope.actor,
                        &org_id,
                        &project,
                        TargetSelector {
                            machine: i.machine.unwrap_or_default(),
                            workspace: i.workspace,
                        },
                        resolve_request_id(i.request_id)?,
                        Operation::StartProcess {
                            recipe: ProcessRecipe::PatchVerifyV1,
                            cwd: i.cwd.unwrap_or_else(|| ".".into()),
                            runtime_ms: i.runtime_ms.unwrap_or(45_000),
                            output_limit_bytes: crate::domains::jobs::dto::process::MAX_OUTPUT_BYTES,
                            executable: None,
                            shell_command: None,
                            verify: None,
                            git_ops: None,
                            patch_verify: Some(crate::domains::jobs::dto::process::PatchVerifySpec {
                                edits: i.edits,
                                verify: crate::domains::jobs::dto::process::VerifySpec {
                                    kind: i.kind.unwrap_or_else(|| "auto".into()),
                                    target: i.target,
                                },
                                rollback_on_fail: i.rollback_on_fail,
                            }),
                            service_inspect: None,
                        },
                        Some(&origin),
                    )
                    .await
                })
                .await
            }),
        );
        ::mcp::register(
            ::mcp::Tool::new(
                "inspect_service",
                "Inspect a host service's health, PID, memory usage, restart count, and recent error/journal logs (systemd on Linux, Service Control Manager + Event Log on Windows). Read-only. Waits briefly for inline completion; otherwise poll get_job_result.",
            )
            .optional_text("organization_id", "Optional organization UUID; defaults to authenticated organization")
            .optional_text("project", "Project UUID or exact unique name; optional when organization has one project")
            .optional_text("machine", "Machine alias, display name, device UUID, id:<UUID>, or role:<role>; optional when project has one machine")
            .optional_text("workspace", "Granted workspace UUID or exact name")
            .optional_text("request_id", "Optional idempotency key (UUID or short string; auto-generated if omitted)")
            .argument("wait_ms", wait_ms_schema(), false)
            .text("service", "Service name (e.g. 'roxi-alpha-web.service' on Linux or 'Spooler' on Windows)")
            .argument(
                "scope",
                json!({"type":"string","enum":["system","user"],"description":"systemd scope on Linux (default: 'system')"}),
                false,
            )
            .argument(
                "log_lines",
                json!({"type":"integer","minimum":0,"maximum":100,"description":"Number of recent log lines to include (default: 20)"}),
                false,
            )
            .argument(
                "runtime_ms",
                json!({"type":"integer","minimum":100,"maximum":60000,"description":"Timeout in milliseconds (default: 15000)"}),
                false,
            )
            .requires("process.request")
            .meta(crate::mcp::oauth_http::tool_metadata("process.request"))
            .only_adds()
            .idempotent()
            .closed_world()
            .handle_with(|i: ServiceInspectInput| async move {
                scoped_submit("process.request", i.wait_ms, async |scope| {
                    let project = i.project.unwrap_or_default();
                    let org_id = scope
                        .resolve_org_for_project(i.organization_id.as_deref(), &project)
                        .await?;
                    let origin =
                        crate::domains::identity::actions::local_mcp::process_origin(scope.actor, &org_id).await?;
                    create_project_intent::execute_with_origin(
                        scope.actor,
                        &org_id,
                        &project,
                        TargetSelector {
                            machine: i.machine.unwrap_or_default(),
                            workspace: i.workspace,
                        },
                        resolve_request_id(i.request_id)?,
                        Operation::StartProcess {
                            recipe: ProcessRecipe::ServiceInspectV1,
                            cwd: ".".into(),
                            runtime_ms: i.runtime_ms.unwrap_or(15_000),
                            output_limit_bytes: crate::domains::jobs::dto::process::MAX_OUTPUT_BYTES,
                            executable: None,
                            shell_command: None,
                            verify: None,
                            git_ops: None,
                            patch_verify: None,
                            service_inspect: Some(crate::domains::jobs::dto::process::ServiceInspectSpec {
                                service: i.service,
                                scope: i.scope,
                                log_lines: i.log_lines,
                            }),
                        },
                        Some(&origin),
                    )
                    .await
                })
                .await
            }),
        );
    }
    ::mcp::register(::mcp::Tool::new("start_process","Submit a request for a reviewed workspace recipe (probe, JSON manifest validation, owner_shell_v1, or isolated executable/argv). Waits briefly for inline completion when runner is online; otherwise poll get_job_result or read_process_output.")
        .optional_text("organization_id","Optional organization UUID; defaults to authenticated organization")
        .optional_text("project","Project UUID or exact unique name; optional when organization has one project")
        .optional_text("machine","Machine alias, display name, device UUID, id:<UUID>, or role:<role>; optional when project has one machine")
        .optional_text("workspace","Granted workspace UUID or exact name")
        .optional_text("request_id","Optional idempotency key (UUID or short string; auto-generated if omitted)")
        .argument("wait_ms", wait_ms_schema(), false)
        .argument("recipe",json!({"type":"string","enum":recipes}),true)
        .text("cwd","Workspace-relative directory or '.'")
        .argument("runtime_ms",json!({"type":"integer","minimum":100,"maximum":600000,"description":"Timeout in milliseconds (up to 600000 for owner_shell_v1, 60000 for structured recipes)"}),true)
        .argument("output_limit_bytes",json!({"type":"integer","minimum":1,"maximum":1048576,"description":"Combined stdout/stderr byte budget (up to 1048576 / 1 MiB for owner_shell_v1, 32768 for other recipes). Manifest check requires at least 128 bytes."}),true)
        .argument("executable",json!({"type":"object","additionalProperties":false,"required":["image","entry","argv"],"properties":{"image":{"type":"string","description":"Pinned local sha256 image ID"},"entry":{"type":"string","description":"Absolute executable path in approved image"},"argv":{"type":"array","maxItems":64,"items":{"type":"string"}}}}),false)
        .optional_text("shell_command","Shell command for owner_shell_v1 (up to 16 KiB; requires explicit local allow_owner_shell policy)")
        .argument("verify",json!({"type":"object","additionalProperties":false,"required":["kind"],"properties":{"kind":{"type":"string","enum":["auto","cargo_check","cargo_test","tsc","npm_test","pytest","go_test"]},"target":{"type":"string"}}}),false)
        .requires("process.request").meta(crate::mcp::oauth_http::tool_metadata("process.request")).only_adds().idempotent().closed_world()
        .handle_with(|i:StartInput|async move{
            scoped_submit("process.request",i.wait_ms,async |scope|{
                let project=i.project.unwrap_or_default();
                let org_id=scope.resolve_org_for_project(i.organization_id.as_deref(),&project).await?;
                let req_id=resolve_request_id(i.request_id)?;
                let target=TargetSelector{machine:i.machine.unwrap_or_default(),workspace:i.workspace};
                #[cfg(feature="local-mcp-oauth")]
                if crate::mcp::local_oauth::enabled(){
                    let origin=crate::domains::identity::actions::local_mcp::process_origin(scope.actor,&org_id).await?;
                    return create_project_intent::execute_with_origin(scope.actor,&org_id,&project,
                        target,req_id,
                        Operation::StartProcess{recipe:i.recipe,cwd:i.cwd,runtime_ms:i.runtime_ms,output_limit_bytes:i.output_limit_bytes,executable:i.executable,shell_command:i.shell_command,verify:i.verify,git_ops:i.git_ops,patch_verify:i.patch_verify,service_inspect:i.service_inspect},
                        Some(&origin)).await;
                }
                laravel::abort_unless(i.recipe==ProcessRecipe::WorkspaceProbeV1,403)?;
                create_project_intent::execute(scope.actor,&org_id,&project,
                    target,req_id,
                    Operation::StartProcess{recipe:i.recipe,cwd:i.cwd,runtime_ms:i.runtime_ms,output_limit_bytes:i.output_limit_bytes,executable:i.executable,shell_command:i.shell_command,verify:i.verify,git_ops:i.git_ops,patch_verify:i.patch_verify,service_inspect:i.service_inspect}).await
            }).await
        }));
    ::mcp::register(::mcp::Tool::new("read_process_output", "Read a bounded UTF-8 page from your own observed process output or final receipt. Follow next_cursor on the same stream. A live or partial observed prefix does not prove process completion. No arbitrary terminal access.")
        .optional_text("organization_id", "Optional organization UUID; defaults to authenticated organization")
        .text("project_id", "Resolved project UUID")
        .text("job_id", "Process request UUID")
        .argument("stream", json!({"type":"string","enum":["stdout","stderr"]}), true)
        .argument("cursor", json!({"type":"integer","minimum":0,"maximum":1048576}), false)
        .argument("max_bytes", json!({"type":"integer","minimum":4,"maximum":16384}), false)
        .requires("process.request").meta(crate::mcp::oauth_http::tool_metadata("process.request")).idempotent().closed_world()
        .handle_with(|i: OutputInput| async move {
            scoped("process.request", async |scope| {
                let org_id = scope.resolve_org_for_project(i.organization_id.as_deref(), &i.project_id).await?;
                read_process_output::execute(scope.actor, &org_id, &i.project_id,
                    &i.job_id, i.stream, i.cursor, i.max_bytes.unwrap_or(4096)).await
            }).await
        }));
    ::mcp::register(::mcp::Tool::new("list_processes","List at most 100 own process requests in a granted project. This is not a host process list.")
        .optional_text("organization_id","Optional organization UUID; defaults to authenticated organization").text("project_id","Resolved project UUID")
        .requires("process.request").meta(crate::mcp::oauth_http::tool_metadata("process.request")).idempotent().closed_world()
        .handle_with(|i:ListInput|async move{
            scoped("process.request",async |scope|{
                let org_id = scope.resolve_org_for_project(i.organization_id.as_deref(), &i.project_id).await?;
                Ok(json!({"requests":list_process_intents::execute(scope.actor,&org_id,&i.project_id).await?,
                    "execution_enabled":false,"production_execution_enabled":false,"isolated_managed_pilot":read_pilot::local_process_interaction_enabled(),"isolated_executable_pilot":read_pilot::local_process_interaction_enabled(),"requires_local_approval":true}))
            }).await
        }));
}
