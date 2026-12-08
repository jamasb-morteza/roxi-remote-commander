use laravel::db;
use serde::Serialize;
#[derive(db::FromRow, Serialize)]
pub struct DeviceObservationRow {
    pub device_id: String,
    pub display_name: String,
    pub account_name: String,
    pub online: bool,
    pub revoked: bool,
    pub last_seen: Option<String>,
    pub certificate_not_after: Option<i64>,
    pub certificate_fingerprint: Option<String>,
    pub certificate_state: String,
    pub own_profile: bool,
    pub sample: Option<String>,
    pub sample_received_at: Option<String>,
}
