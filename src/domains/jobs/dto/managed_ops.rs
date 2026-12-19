//! Unified opt-in operational wire contract (`roxi.device.ops.v1`) multiplexing
//! pending job discovery and read/mutation/process commands on a single mTLS session.
use super::{managed_mutation, managed_process, managed_read};
use laravel::db;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const OPS_SUBPROTOCOL: &str = "roxi.device.ops.v1";
pub const OPS_MAX_FRAME_BYTES: usize = 2_621_440;

#[derive(Clone, Debug, Serialize, Deserialize, db::FromRow)]
#[serde(deny_unknown_fields)]
pub struct PendingJob {
    pub job_id: String,
    pub lane: String,
    pub project_id: String,
    pub workspace_id: String,
    pub binding_id: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, db::FromRow)]
#[serde(deny_unknown_fields)]
pub struct DeviceBinding {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organization_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organization_name: Option<String>,
    pub project_id: String,
    pub project_name: String,
    pub workspace_id: String,
    pub workspace_name: String,
    pub binding_id: String,
    pub requested_root: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub session_id: Uuid,
    pub generation: u64,
    pub sequence: u64,
    pub request_id: Uuid,
    pub ops: Command,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "lane", content = "command", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    ListPending,
    ListBindings,
    Read(managed_read::Command),
    Mutation(managed_mutation::Command),
    Process(managed_process::Command),
}

#[derive(Debug, Serialize)]
pub struct Reply {
    pub session_id: Uuid,
    pub generation: u64,
    pub sequence: u64,
    pub request_id: Uuid,
    pub ops_result: Outcome,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "lane", content = "result", rename_all = "snake_case")]
pub enum Outcome {
    Pending(Vec<PendingJob>),
    Bindings(Vec<DeviceBinding>),
    Read(managed_read::Outcome),
    Mutation(managed_mutation::Outcome),
    Process(managed_process::Outcome),
    Rejected,
}
