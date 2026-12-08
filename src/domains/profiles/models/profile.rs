use laravel::db;
use serde::Serialize;
#[derive(db::FromRow)]
pub struct ApprovedProfileEnrollment {
    pub organization_id: String,
    pub user_id: i64,
    pub reported_installation_id: String,
    pub display_name: String,
    pub public_key: String,
    pub claimed_device_id: Option<String>,
    pub certificate_request_id: Option<String>,
    pub certificate_csr_digest: Option<String>,
}
#[derive(db::FromRow, Serialize)]
pub struct ProfileSummary {
    pub id: String,
    pub installation_id: String,
    pub display_name: String,
    pub account_name: String,
    pub own_profile: bool,
    pub device_id: String,
    pub revoked: bool,
}
