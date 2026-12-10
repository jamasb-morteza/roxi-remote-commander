use crate::domains::projects::actions::project_context;
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListInput {
    organization_id: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ContextInput {
    organization_id: String,
    project: String,
}

// No live OAuth mapping exists yet. Only isolated testing may use the
// verified fixture principal convention; never accept an actor in arguments.
fn actor() -> Result<u64, String> {
    let caller = ::mcp::caller().ok_or("Project identity unavailable")?;
    let actor = caller
        .name()
        .strip_prefix("roxi-user:")
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|v| *v > 0)
        .ok_or("Project identity unavailable")?;
    if !caller.can("projects.read") || laravel::config().app.env.as_str() != "testing" {
        return Err("Project discovery requires verified client identity; production gate closed".into());
    }
    Ok(actor)
}
fn safe_error(e: laravel::Error) -> String {
    match e.status().as_u16() {
        404 => "Project or target not found".into(),
        409 => "Ambiguous project; use its stable ID".into(),
        422 => "Invalid selector or discovery limit exceeded".into(),
        _ => "Project context unavailable".into(),
    }
}
pub fn list() -> ::mcp::Tool {
    ::mcp::Tool::new(
        "list_projects",
        "List projects visible to the authenticated account. Optionally select an organization UUID.",
    )
    .optional_text("organization_id", "Organization UUID")
    .requires("projects.read")
    .idempotent()
    .closed_world()
    .handle_with(|input: ListInput| async move {
        let projects = project_context::list(actor()?, input.organization_id.as_deref())
            .await
            .map_err(safe_error)?;
        Ok(json!({"projects":projects}))
    })
}
fn context_tool(name: &str, description: &str) -> ::mcp::Tool {
    ::mcp::Tool::new(name, description)
        .text("organization_id", "Organization UUID from list_projects")
        .text("project", "Project UUID or exact unique name")
        .requires("projects.read")
        .idempotent()
        .closed_world()
}
pub fn context() -> ::mcp::Tool {
    context_tool(
        "get_project_context",
        "Get authorized project machine/workspace context and current connectivity; no execution permission implied.",
    )
    .handle_with(|input: ContextInput| async move {
        let result = project_context::get(actor()?, &input.organization_id, &input.project)
            .await
            .map_err(safe_error)?;
        serde_json::to_value(result).map_err(|_| "Project context unavailable".into())
    })
}
pub fn machines() -> ::mcp::Tool {
    context_tool("list_project_machines","List authorized project machines, aliases, roles, environments and workspace bindings.")
        .handle_with(|input:ContextInput|async move{
            let result=project_context::get(actor()?,&input.organization_id,&input.project).await.map_err(safe_error)?;
            let response:Value=json!({"project":result.project,"machines":result.machines,"local_approval_required":true,"remote_execution_enabled":false});
            Ok(response)
        })
}
