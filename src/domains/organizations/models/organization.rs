use laravel::db;
use serde::Serialize;

#[derive(Debug, db::FromRow, Serialize)]
pub struct OrganizationMembership {
    pub id: String,
    pub name: String,
    pub role: String,
}

#[derive(Debug, db::FromRow, Serialize)]
pub struct MemberSummary {
    pub user_id: String,
    pub name: String,
    pub role: String,
}
#[derive(Debug, db::FromRow, Serialize)]
pub struct InvitationSummary {
    pub id: String,
    pub organization_name: String,
    pub role: String,
}
