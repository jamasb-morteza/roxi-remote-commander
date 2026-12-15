//! Testing-only process admission; MCP never executes a process directly.
use super::read_pilot::{self, scope, scoped};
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
    organization_id: String,
    project: String,
    machine: String,
    workspace: Option<String>,
    request_id: String,
    recipe: ProcessRecipe,
    cwd: String,
    runtime_ms: u32,
    output_limit_bytes: u32,
    executable: Option<crate::domains::jobs::dto::process::ExecutableSpec>,
    shell_command: Option<String>,
    verify: Option<crate::domains::jobs::dto::process::VerifySpec>,
}
#[cfg(feature = "local-mcp-oauth")]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VerifyInput {
    organization_id: String,
    project: String,
    machine: String,
    workspace: Option<String>,
    request_id: String,
    cwd: Option<String>,
    kind: Option<String>,
    target: Option<String>,
    runtime_ms: Option<u32>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListInput {
    organization_id: String,
    project_id: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OutputInput {
    organization_id: String,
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
    organization_id: String,
    project_id: String,
    job_id: String,
    interaction: crate::domains::jobs::dto::process::Interaction,
}

#[cfg(feature = "local-mcp-oauth")]
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KillInput {
    organization_id: String,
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
            .text("organization_id","Organization UUID").text("project_id","Resolved project UUID").text("job_id","Process job UUID")
            .requires("process.request").meta(crate::mcp::oauth_http::tool_metadata("process.request")).writes().idempotent().closed_world()
            .handle_with(|i:KillInput|async move{
                scoped("process.request",async |p|{
                    crate::domains::jobs::actions::interact_process::execute(scope(&p,&i.organization_id)?,&p.organization_id,&i.project_id,&i.job_id,crate::domains::jobs::dto::process::Interaction::Stop).await
                }).await
            }));
        for name in ["interact_process", "interact_with_process"] {
            ::mcp::register(::mcp::Tool::new(name,"Request continue of your own approved hold probe, or stop of a hold, manifest check or executable after GO. A request is not proof of exit or stop. No free-form input or host PID.")
            .text("organization_id","Organization UUID").text("project_id","Resolved project UUID").text("job_id","Process job UUID")
            .argument("interaction",json!({"type":"string","enum":["continue","stop"]}),true)
            .requires("process.request").meta(crate::mcp::oauth_http::tool_metadata("process.request")).writes().idempotent().closed_world()
            .handle_with(|i:InteractionInput|async move{
                scoped("process.request",async |p|{
                    crate::domains::jobs::actions::interact_process::execute(scope(&p,&i.organization_id)?,&p.organization_id,&i.project_id,&i.job_id,i.interaction).await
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
            "verify_v1"
        ])
    } else {
        json!(["workspace_probe_v1"])
    };
    #[cfg(feature = "local-mcp-oauth")]
    if local_enabled {
        ::mcp::register(
            ::mcp::Tool::new(
                "run_verify",
                "Run a structured cross-platform project verifier (auto, cargo_check, cargo_test, tsc, npm_test, pytest, go_test) and return a compact JSON summary with parsed errors/diagnostics instead of raw build logs. Poll get_job_result or read_process_output.",
            )
            .text("organization_id", "Organization UUID")
            .text("project", "Project UUID or exact unique name")
            .text("machine", "Alias, role:<role>, or id:<UUID>")
            .optional_text("workspace", "Granted workspace UUID or exact name")
            .text("request_id", "Client-generated UUID; reuse only for identical request")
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
                scoped("process.request", async |p| {
                    let actor = scope(&p, &i.organization_id)?;
                    let origin =
                        crate::domains::identity::actions::local_mcp::process_origin(actor, &p.organization_id).await?;
                    create_project_intent::execute_with_origin(
                        actor,
                        &p.organization_id,
                        &i.project,
                        TargetSelector {
                            machine: i.machine,
                            workspace: i.workspace,
                        },
                        i.request_id,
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
                        },
                        Some(&origin),
                    )
                    .await
                })
                .await
            }),
        );
    }
    ::mcp::register(::mcp::Tool::new("start_process","Submit a pending request for a reviewed workspace recipe (probe, JSON manifest validation or isolated executable/argv). Returns a pending job; only an explicitly enabled native test Runner with local consent can execute it. The executable recipe requires exact local image and argv approval; no host shell or stdin.")
        .text("organization_id","Organization UUID")
        .text("project","Project UUID or exact unique name")
        .text("machine","Alias, role:<role>, or id:<UUID>")
        .optional_text("workspace","Granted workspace UUID or exact name")
        .text("request_id","Client-generated UUID; reuse only for identical request")
        .argument("recipe",json!({"type":"string","enum":recipes}),true)
        .text("cwd","Workspace-relative directory or '.'")
        .argument("runtime_ms",json!({"type":"integer","minimum":100,"maximum":60000}),true)
        .argument("output_limit_bytes",json!({"type":"integer","minimum":1,"maximum":32768,"description":"Combined stdout/stderr byte budget. Manifest check requires at least 128 bytes."}),true)
        .argument("executable",json!({"type":"object","additionalProperties":false,"required":["image","entry","argv"],"properties":{"image":{"type":"string","description":"Pinned local sha256 image ID"},"entry":{"type":"string","description":"Absolute executable path in approved image"},"argv":{"type":"array","maxItems":64,"items":{"type":"string"}}}}),false)
        .optional_text("shell_command","Shell command for owner_shell_v1 (requires explicit local allow_owner_shell policy)")
        .argument("verify",json!({"type":"object","additionalProperties":false,"required":["kind"],"properties":{"kind":{"type":"string","enum":["auto","cargo_check","cargo_test","tsc","npm_test","pytest","go_test"]},"target":{"type":"string"}}}),false)
        .requires("process.request").meta(crate::mcp::oauth_http::tool_metadata("process.request")).only_adds().idempotent().closed_world()
        .handle_with(|i:StartInput|async move{
            scoped("process.request",async |p|{
                let actor=scope(&p,&i.organization_id)?;
                #[cfg(feature="local-mcp-oauth")]
                if crate::mcp::local_oauth::enabled(){
                    let origin=crate::domains::identity::actions::local_mcp::process_origin(actor,&p.organization_id).await?;
                    return create_project_intent::execute_with_origin(actor,&p.organization_id,&i.project,
                        TargetSelector{machine:i.machine,workspace:i.workspace},i.request_id,
                        Operation::StartProcess{recipe:i.recipe,cwd:i.cwd,runtime_ms:i.runtime_ms,output_limit_bytes:i.output_limit_bytes,executable:i.executable,shell_command:i.shell_command,verify:i.verify},
                        Some(&origin)).await;
                }
                laravel::abort_unless(i.recipe==ProcessRecipe::WorkspaceProbeV1,403)?;
                create_project_intent::execute(actor,&p.organization_id,&i.project,
                    TargetSelector{machine:i.machine,workspace:i.workspace},i.request_id,
                    Operation::StartProcess{recipe:i.recipe,cwd:i.cwd,runtime_ms:i.runtime_ms,output_limit_bytes:i.output_limit_bytes,executable:i.executable,shell_command:i.shell_command,verify:i.verify}).await
            }).await
        }));
    ::mcp::register(::mcp::Tool::new("read_process_output", "Read a bounded UTF-8 page from your own observed process output or final receipt. Follow next_cursor on the same stream. A live or partial observed prefix does not prove process completion. No arbitrary terminal access.")
        .text("organization_id", "Organization UUID")
        .text("project_id", "Resolved project UUID")
        .text("job_id", "Process request UUID")
        .argument("stream", json!({"type":"string","enum":["stdout","stderr"]}), true)
        .argument("cursor", json!({"type":"integer","minimum":0,"maximum":32768}), false)
        .argument("max_bytes", json!({"type":"integer","minimum":4,"maximum":4096}), false)
        .requires("process.request").meta(crate::mcp::oauth_http::tool_metadata("process.request")).idempotent().closed_world()
        .handle_with(|i: OutputInput| async move {
            scoped("process.request", async |p| {
                read_process_output::execute(scope(&p, &i.organization_id)?, &p.organization_id, &i.project_id,
                    &i.job_id, i.stream, i.cursor, i.max_bytes.unwrap_or(4096)).await
            }).await
        }));
    ::mcp::register(::mcp::Tool::new("list_processes","List at most 100 own process requests in a granted project. This is not a host process list.")
        .text("organization_id","Organization UUID").text("project_id","Resolved project UUID")
        .requires("process.request").meta(crate::mcp::oauth_http::tool_metadata("process.request")).idempotent().closed_world()
        .handle_with(|i:ListInput|async move{
            scoped("process.request",async |p|{
                Ok(json!({"requests":list_process_intents::execute(scope(&p,&i.organization_id)?,&p.organization_id,&i.project_id).await?,
                    "execution_enabled":false,"production_execution_enabled":false,"isolated_managed_pilot":read_pilot::local_process_interaction_enabled(),"isolated_executable_pilot":read_pilot::local_process_interaction_enabled(),"requires_local_approval":true}))
            }).await
        }));
}
