use laravel::db;
use serde::Serialize;
#[derive(db::FromRow, Serialize)]
pub struct ProjectSummary {
    pub id: String,
    pub name: String,
    pub role: String,
}
#[derive(db::FromRow, Serialize)]
pub struct WorkspaceSummary {
    pub id: String,
    pub name: String,
}
#[derive(db::FromRow, Serialize)]
pub struct ProjectMember {
    pub user_id: String,
    pub name: String,
    pub role: String,
}
#[derive(db::FromRow, Serialize)]
pub struct BindingSummary {
    pub id: String,
    pub workspace_id: String,
    pub device_name: String,
    pub requested_root: String,
    pub state: String,
}
#[derive(db::FromRow, Serialize)]
pub struct GrantSummary {
    pub binding_id: String,
    pub user_id: String,
    pub capability: String,
    #[db(json)]
    pub capabilities: Vec<String>,
}
#[derive(Serialize)]
pub struct ProjectDetail {
    pub project: ProjectSummary,
    pub workspaces: Vec<WorkspaceSummary>,
    pub members: Vec<ProjectMember>,
    pub bindings: Vec<BindingSummary>,
    pub grants: Vec<GrantSummary>,
}
