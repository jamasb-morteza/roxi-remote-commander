use laravel::db;
#[derive(db::FromRow)]
pub struct ApprovedEnrollment {
    pub organization_id: String,
    pub display_name: String,
    pub public_key: String,
    pub public_key_fingerprint: String,
}

#[derive(db::FromRow, serde::Serialize)]
pub struct DeviceSummary {
    pub id: String,
    pub display_name: String,
    pub fingerprint: String,
    pub revoked: bool,
}
