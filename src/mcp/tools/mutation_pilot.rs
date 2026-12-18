//! Explicit testing-only mutation admission adapter.
use super::read_pilot::{self, resolve_request_id, scope_opt, scoped_submit, wait_ms_schema};
use crate::domains::{
    jobs::{actions::create_project_intent, dto::intent::Operation},
    projects::dto::context::TargetSelector,
};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WriteInput {
    organization_id: Option<String>,
    project: String,
    machine: Option<String>,
    workspace: Option<String>,
    request_id: Option<String>,
    wait_ms: Option<u64>,
    path: String,
    expected_revision: Option<String>,
    content: String,
    mode: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EditInput {
    organization_id: Option<String>,
    project: String,
    machine: Option<String>,
    workspace: Option<String>,
    request_id: Option<String>,
    wait_ms: Option<u64>,
    path: String,
    expected_revision: String,
    old_text: String,
    new_text: String,
    expected_replacements: Option<u32>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DirectoryInput {
    organization_id: Option<String>,
    project: String,
    machine: Option<String>,
    workspace: Option<String>,
    request_id: Option<String>,
    wait_ms: Option<u64>,
    path: String,
    recursive: Option<bool>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MoveInput {
    organization_id: Option<String>,
    project: String,
    machine: Option<String>,
    workspace: Option<String>,
    request_id: Option<String>,
    wait_ms: Option<u64>,
    path: String,
    destination: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BatchEditInput {
    organization_id: Option<String>,
    project: String,
    machine: Option<String>,
    workspace: Option<String>,
    request_id: Option<String>,
    wait_ms: Option<u64>,
    edits: Vec<crate::domains::jobs::dto::intent::BatchEditSpec>,
}
fn base(name: &str, description: &str) -> ::mcp::Tool {
    ::mcp::Tool::new(name, description)
        .optional_text(
            "organization_id",
            "Optional organization UUID; defaults to the authenticated organization",
        )
        .text("project", "Project UUID or exact unique name")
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
        .text("path", "Relative path in the granted workspace")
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
            scoped_submit("files.write",i.wait_ms,async |p|{
                create_project_intent::execute(scope_opt(&p,i.organization_id.as_deref())?,&p.organization_id,&i.project,
                TargetSelector{machine:i.machine.unwrap_or_default(),workspace:i.workspace},resolve_request_id(i.request_id)?,Operation::CreateDirectory{path:i.path,recursive:i.recursive}).await
            }).await
        }));
    ::mcp::register(base("move","Submit a same-workspace no-overwrite move of an owned regular single-link file or bounded safe directory tree. Existing source and destination parents required. No cross-workspace, cross-filesystem or deletion.")
        .text("destination","New workspace-relative path; destination must not exist")
        .handle_with(|i:MoveInput|async move{
            scoped_submit("files.write",i.wait_ms,async |p|{
                create_project_intent::execute(scope_opt(&p,i.organization_id.as_deref())?,&p.organization_id,&i.project,
                TargetSelector{machine:i.machine.unwrap_or_default(),workspace:i.workspace},resolve_request_id(i.request_id)?,Operation::Move{path:i.path,destination:i.destination}).await
            }).await
        }));

    ::mcp::register(base("write_file","Submit a UTF-8 create, revision-guarded replacement, or revision-guarded append (mode='append'). Waits briefly for inline completion when runner is online; otherwise poll get_job_result.")
        .optional_text("expected_revision","Omit for create-only; lowercase SHA-256 from read_file for replace or append")
        .text("content","UTF-8 contents; full operation payload at most 16 KiB")
        .argument("mode",serde_json::json!({"type":"string","enum":["rewrite","append"],"description":"'rewrite' (default) creates/replaces file; 'append' appends to an existing revision-guarded file"}),false)
        .handle_with(|i:WriteInput|async move{
            scoped_submit("files.write",i.wait_ms,async |p|{
                create_project_intent::execute(scope_opt(&p,i.organization_id.as_deref())?,&p.organization_id,&i.project,
                    TargetSelector{machine:i.machine.unwrap_or_default(),workspace:i.workspace},resolve_request_id(i.request_id)?,
                    Operation::WriteFile{path:i.path,expected_revision:i.expected_revision,content:i.content,mode:i.mode}).await
            }).await
        }));
    ::mcp::register(base("edit_file","Submit a revision-guarded exact literal edit. By default expects exactly one occurrence; set expected_replacements (1-100) for multiple exact replacements. Waits briefly for inline completion when runner is online; otherwise poll get_job_result.")
        .text("expected_revision","Expected lowercase SHA-256 of existing file")
        .text("old_text","Exact literal text to replace")
        .text("new_text","Replacement UTF-8 text")
        .argument("expected_replacements",serde_json::json!({"type":"integer","minimum":1,"maximum":100,"description":"Optional exact number of occurrences to replace (default: 1)"}),false)
        .handle_with(|i:EditInput|async move{
            scoped_submit("files.write",i.wait_ms,async |p|{
                create_project_intent::execute(scope_opt(&p,i.organization_id.as_deref())?,&p.organization_id,&i.project,
                    TargetSelector{machine:i.machine.unwrap_or_default(),workspace:i.workspace},resolve_request_id(i.request_id)?,
                    Operation::EditFile{path:i.path,expected_revision:i.expected_revision,old_text:i.old_text,new_text:i.new_text,expected_replacements:i.expected_replacements}).await
            }).await
        }));
    ::mcp::register(
        ::mcp::Tool::new(
            "apply_batch_edits",
            "Submit up to 16 revision-guarded exact literal edits across one or more files in a single job. All edits and file revisions are pre-validated before any file is written. Waits briefly for inline completion when runner is online; otherwise poll get_job_result.",
        )
        .optional_text("organization_id", "Optional organization UUID; defaults to the authenticated organization")
        .text("project", "Project UUID or exact unique name")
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
                "description": "Ordered list of revision-guarded edits (multiple edits to the same file share its initial expected_revision and apply sequentially)",
                "items": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["path", "expected_revision", "old_text", "new_text"],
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
            scoped_submit("files.write", i.wait_ms, async |p| {
                create_project_intent::execute(
                    scope_opt(&p, i.organization_id.as_deref())?,
                    &p.organization_id,
                    &i.project,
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
