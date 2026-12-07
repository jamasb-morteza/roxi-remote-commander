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
    pub sample: Option<String>,
    pub sample_received_at: Option<String>,
}
