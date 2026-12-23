use laravel::db;
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, db::FromRow)]
pub struct DiscoveredProject {
    pub id: String,
    pub name: String,
    pub role: String,
    pub organization_id: String,
    pub organization_name: String,
}
#[derive(Debug, Serialize, db::FromRow)]
pub struct MachineMetadata {
    pub device_id: String,
    pub display_name: String,
    pub alias: Option<String>,
    pub machine_role: Option<String>,
    pub environment: Option<String>,
    pub description: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceTarget {
    pub binding_id: String,
    pub workspace_id: String,
    pub workspace_name: String,
    pub requested_root: String,
    pub requested_capability: String,
    #[serde(default)]
    pub requested_capabilities: Vec<String>,
}
#[derive(Debug, Serialize)]
pub struct ProjectMachine {
    pub device_id: String,
    pub display_name: String,
    pub alias: Option<String>,
    pub machine_role: Option<String>,
    pub environment: Option<String>,
    pub description: Option<String>,
    pub online: bool,
    pub workspaces: Vec<WorkspaceTarget>,
}
#[derive(Debug, Serialize)]
pub struct ProjectContext {
    pub project: DiscoveredProject,
    pub machines: Vec<ProjectMachine>,
    pub local_approval_required: bool,
    pub remote_execution_enabled: bool,
    pub supported_intent_operations: Vec<&'static str>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TargetSelector {
    pub machine: String,
    pub workspace: Option<String>,
}
/// Snapshot of the resolved target, not a local execution approval.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResolvedTarget {
    pub organization_id: String,
    pub project_id: String,
    pub device_id: String,
    pub display_name: String,
    pub alias: Option<String>,
    pub machine_role: Option<String>,
    pub environment: Option<String>,
    pub workspace: WorkspaceTarget,
    pub local_approval_required: bool,
}
#[laravel::input]
#[validate(authenticated)]
pub struct MachineContextInput {
    #[validate(required, max_length(36))]
    pub device_id: String,
    #[validate(required, max_length(63))]
    pub alias: String,
    #[validate(required, max_length(63))]
    pub machine_role: String,
    #[validate(required, one_of(["development", "testing", "staging", "production", "other"]))]
    pub environment: String,
    #[validate(max_length(500))]
    pub description: Option<String>,
}
