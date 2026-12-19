//! Explicit testing-only mutation admission adapter.
use super::read_pilot::{self, resolve_request_id, scoped_submit, wait_ms_schema};
use crate::domains::{
    jobs::{actions::create_project_intent, dto::intent::Operation},
    projects::dto::context::TargetSelector,
};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WriteInput {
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
    expected_revision: Option<String>,
    content: String,
    mode: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EditInput {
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
    expected_revision: Option<String>,
    #[serde(alias = "old_string", alias = "oldString")]
    old_text: String,
    #[serde(alias = "new_string", alias = "newString")]
    new_text: String,
    #[serde(alias = "expectedReplacements")]
    expected_replacements: Option<u32>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DirectoryInput {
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
    recursive: Option<bool>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MoveInput {
    organization_id: Option<String>,
    project: Option<String>,
    #[serde(alias = "device_id", alias = "deviceId")]
    machine: Option<String>,
    workspace: Option<String>,
    request_id: Option<String>,
    #[serde(alias = "timeout_ms")]
    wait_ms: Option<u64>,
    #[serde(alias = "source", alias = "file_path", alias = "filePath")]
    path: String,
    destination: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BatchEditInput {
    organization_id: Option<String>,
    project: Option<String>,
    #[serde(alias = "device_id", alias = "deviceId")]
    machine: Option<String>,
    workspace: Option<String>,
    request_id: Option<String>,
    #[serde(alias = "timeout_ms")]
    wait_ms: Option<u64>,
    edits: Vec<crate::domains::jobs::dto::intent::BatchEditSpec>,
}
fn base(name: &str, description: &str) -> ::mcp::Tool {
    ::mcp::Tool::new(name, description)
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
        .optional_text("workspace", "Granted workspace UUID or exact unique name")
        .optional_text(
            "request_id",
            "Optional idempotency key (UUID or short string; auto-generated if omitted; reuse only for identical operation)",
        )
        .argument("wait_ms", wait_ms_schema(), false)
        .optional_text(
            "path",
            "Required relative path in the granted workspace (aliases: file_path, filePath)",
        )
        .requires("files.write")
        .meta(crate::mcp::oauth_http::tool_metadata("files.write"))
        .destructive()
        .idempotent()
        .closed_world()
}
pub fn register() {
    if !read_pilot::allowed() {
        return;
    }
    read_pilot::register();
    register_tools();
    ::mcp::endpoint(::mcp::Endpoint::new("filesystem-mutations")
        .only(["write_file","edit_file","create_directory","move","get_job_status","get_job_result","cancel_job"])
        .requires("files.write")
        .instructions("Isolated mutation intent pilot. Production execution disabled. Requires dedicated test credential, explicit workspace write grant and independent local consent."));
}
pub(super) fn register_tools() {
    ::mcp::register(base("create_directory","Submit creation of a directory. Set recursive=true to create missing parent directories idempotently. Waits briefly for inline completion when runner is online; otherwise poll get_job_result.")
        .argument("recursive",serde_json::json!({"type":"boolean","description":"Optional: create missing intermediate parent directories (default: false)"}),false)
        .handle_with(|i:DirectoryInput|async move{
            scoped_submit("files.write",i.wait_ms,async |scope|{
                let project = i.project.unwrap_or_default();
                let org_id = scope.resolve_org_for_project(i.organization_id.as_deref(), &project).await?;
                create_project_intent::execute(scope.actor,&org_id,&project,
                TargetSelector{machine:i.machine.unwrap_or_default(),workspace:i.workspace},resolve_request_id(i.request_id)?,Operation::CreateDirectory{path:i.path,recursive:i.recursive}).await
            }).await
        }));
    ::mcp::register(base("move","Submit a same-workspace no-overwrite move of an owned regular single-link file or bounded safe directory tree. Existing source and destination parents required. No cross-workspace, cross-filesystem or deletion.")
        .text("destination","New workspace-relative path; destination must not exist")
        .handle_with(|i:MoveInput|async move{
            scoped_submit("files.write",i.wait_ms,async |scope|{
                let project = i.project.unwrap_or_default();
                let org_id = scope.resolve_org_for_project(i.organization_id.as_deref(), &project).await?;
                create_project_intent::execute(scope.actor,&org_id,&project,
                TargetSelector{machine:i.machine.unwrap_or_default(),workspace:i.workspace},resolve_request_id(i.request_id)?,Operation::Move{path:i.path,destination:i.destination}).await
            }).await
        }));

    ::mcp::register(base("write_file","Submit a UTF-8 create, revision-guarded replacement, or atomic append (mode='append'). Supports up to 64 KiB payload. Waits briefly for inline completion when runner is online; otherwise poll get_job_result.")
        .optional_text("expected_revision","Omit for create-only (or latest-revision append); lowercase SHA-256 from read_file for revision-guarded replace or append")
        .text("content","UTF-8 contents; full operation payload at most 64 KiB")
        .argument("mode",serde_json::json!({"type":"string","enum":["rewrite","append"],"description":"'rewrite' (default) creates/replaces file; 'append' appends atomically to an existing file"}),false)
        .handle_with(|i:WriteInput|async move{
            scoped_submit("files.write",i.wait_ms,async |scope|{
                let project = i.project.unwrap_or_default();
                let org_id = scope.resolve_org_for_project(i.organization_id.as_deref(), &project).await?;
                create_project_intent::execute(scope.actor,&org_id,&project,
                    TargetSelector{machine:i.machine.unwrap_or_default(),workspace:i.workspace},resolve_request_id(i.request_id)?,
                    Operation::WriteFile{path:i.path,expected_revision:i.expected_revision,content:i.content,mode:i.mode}).await
            }).await
        }));
    ::mcp::register(base("edit_file","Apply a surgical exact literal edit to a file (similar to edit_block). expected_revision is optional (defaults to CAS on current file revision). Returns surrounding context snippet on success and character-level diff on mismatch. Waits briefly for inline completion when runner is online.")
        .optional_text("expected_revision","Optional lowercase SHA-256 of existing file for strict optimistic locking")
        .optional_text("old_text","Required exact literal text to replace (aliases: old_string, oldString)")
        .optional_text("new_text","Required replacement UTF-8 text (aliases: new_string, newString)")
        .argument("expected_replacements",serde_json::json!({"type":"integer","minimum":1,"maximum":100,"description":"Optional exact number of occurrences to replace (default: 1)"}),false)
        .handle_with(|i:EditInput|async move{
            scoped_submit("files.write",i.wait_ms,async |scope|{
                let project = i.project.unwrap_or_default();
                let org_id = scope.resolve_org_for_project(i.organization_id.as_deref(), &project).await?;
                create_project_intent::execute(scope.actor,&org_id,&project,
                    TargetSelector{machine:i.machine.unwrap_or_default(),workspace:i.workspace},resolve_request_id(i.request_id)?,
                    Operation::EditFile{path:i.path,expected_revision:i.expected_revision,old_text:i.old_text,new_text:i.new_text,expected_replacements:i.expected_replacements}).await
            }).await
        }));
    ::mcp::register(
        ::mcp::Tool::new(
            "apply_batch_edits",
            "Apply up to 16 exact literal edits across one or more files atomically in a single job (up to 64 KiB total payload). expected_revision is optional per edit. Returns context snippets on success and character-level diff on mismatch. Waits briefly for inline completion when runner is online.",
        )
        .optional_text("organization_id", "Optional organization UUID; defaults to the authenticated organization")
        .optional_text(
            "project",
            "Project UUID or exact unique name; optional when organization has one project",
        )
        .optional_text(
            "machine",
            "Machine alias, display name, device UUID, id:<UUID>, or role:<role>; optional when project has one machine",
        )
        .optional_text("workspace", "Granted workspace UUID or exact unique name")
        .optional_text(
            "request_id",
            "Optional idempotency key (UUID or short string; auto-generated if omitted; reuse only for identical operation)",
        )
        .argument("wait_ms", wait_ms_schema(), false)
        .argument(
            "edits",
            serde_json::json!({
                "type": "array",
                "minItems": 1,
                "maxItems": 16,
                "description": "Ordered list of edits (multiple edits to the same file apply sequentially; expected_revision is optional)",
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
        .requires("files.write")
        .meta(crate::mcp::oauth_http::tool_metadata("files.write"))
        .destructive()
        .idempotent()
        .closed_world()
        .handle_with(|i: BatchEditInput| async move {
            scoped_submit("files.write", i.wait_ms, async |scope| {
                let project = i.project.unwrap_or_default();
                let org_id = scope.resolve_org_for_project(i.organization_id.as_deref(), &project).await?;
                create_project_intent::execute(
                    scope.actor,
                    &org_id,
                    &project,
                    TargetSelector {
                        machine: i.machine.unwrap_or_default(),
                        workspace: i.workspace,
                    },
                    resolve_request_id(i.request_id)?,
                    Operation::ApplyBatchEdits { edits: i.edits },
                )
                .await
            })
            .await
        }),
    );
}
