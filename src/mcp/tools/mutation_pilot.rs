//! Explicit testing-only admission adapter. No OAuth or Runner write dispatch.
use super::read_pilot::{self, scope, scoped};
use crate::domains::{
    jobs::{actions::create_project_intent, dto::intent::Operation},
    projects::dto::context::TargetSelector,
};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WriteInput {
    organization_id: String,
    project: String,
    machine: String,
    workspace: Option<String>,
    request_id: String,
    path: String,
    expected_revision: Option<String>,
    content: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EditInput {
    organization_id: String,
    project: String,
    machine: String,
    workspace: Option<String>,
    request_id: String,
    path: String,
    expected_revision: String,
    old_text: String,
    new_text: String,
}
fn base(name: &str, description: &str) -> ::mcp::Tool {
    ::mcp::Tool::new(name, description)
        .text("organization_id", "Organization UUID from list_projects")
        .text("project", "Project UUID or exact unique name")
        .text("machine", "Alias, role:<role>, or id:<UUID>")
        .optional_text("workspace", "Granted workspace UUID or exact unique name")
        .text(
            "request_id",
            "Client-generated UUID; reuse only for identical operation",
        )
        .text("path", "Relative file path in the granted workspace")
        .requires("files.write")
        .destructive()
        .idempotent()
        .closed_world()
}
pub fn register() {
    if !read_pilot::allowed() {
        return;
    }
    read_pilot::register();
    ::mcp::register(base("write_file","Submit a pending UTF-8 create or revision-guarded replacement. This pilot does not dispatch or change remote files. Local consent and isolated mutation worker are required for future execution.")
        .optional_text("expected_revision","Omit for create-only; lowercase SHA-256 from read_file for replace-only")
        .text("content","New UTF-8 contents; full operation payload at most 16 KiB")
        .handle_with(|i:WriteInput|async move{
            scoped("files.write",async |p|{
                create_project_intent::execute(scope(&p,&i.organization_id)?,&p.organization_id,&i.project,
                    TargetSelector{machine:i.machine,workspace:i.workspace},i.request_id,
                    Operation::WriteFile{path:i.path,expected_revision:i.expected_revision,content:i.content}).await
            }).await
        }));
    ::mcp::register(base("edit_file","Submit a pending revision-guarded exact literal edit. Repeated or missing matches are conflicts in the local mutation implementation; remote execution is disabled.")
        .text("expected_revision","Expected lowercase SHA-256 of existing file")
        .text("old_text","Exactly one literal occurrence")
        .text("new_text","Replacement UTF-8 text")
        .handle_with(|i:EditInput|async move{
            scoped("files.write",async |p|{
                create_project_intent::execute(scope(&p,&i.organization_id)?,&p.organization_id,&i.project,
                    TargetSelector{machine:i.machine,workspace:i.workspace},i.request_id,
                    Operation::EditFile{path:i.path,expected_revision:i.expected_revision,old_text:i.old_text,new_text:i.new_text}).await
            }).await
        }));
    ::mcp::endpoint(::mcp::Endpoint::new("filesystem-mutations")
        .only(["write_file","edit_file","get_job_status","cancel_job"])
        .requires("files.write")
        .instructions("Isolated pending mutation admission only. No remote file change or execution. Requires dedicated test credential and explicit workspace write grant."));
}
