use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceStatusRequest {
    pub format: String,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct ServiceStatus {
    pub service: &'static str,
    pub version: &'static str,
    pub mode: &'static str,
    pub remote_execution_enabled: bool,
}
