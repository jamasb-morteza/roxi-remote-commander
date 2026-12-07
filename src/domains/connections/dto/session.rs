use laravel::db;
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, db::FromRow, Serialize, Deserialize)]
pub struct SessionIdentity {
    pub session_id: String,
    pub organization_id: String,
    pub device_id: String,
    pub profile_id: String,
    pub generation: i64,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Welcome {
    pub version: u16,
    pub session_id: String,
    pub generation: i64,
    pub heartbeat_interval_secs: u64,
    pub offline_threshold_secs: u64,
    pub remote_execution_enabled: bool,
}
