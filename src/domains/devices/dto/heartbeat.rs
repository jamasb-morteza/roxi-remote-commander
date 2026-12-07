//! In-memory protocol contract only; identity must come from an authenticated transport.
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const PROTOCOL_VERSION: u16 = 1;
pub const MAX_FRAME_BYTES: usize = 256 * 1024;
pub const HEARTBEAT_INTERVAL_SECS: u64 = 20;
pub const OFFLINE_THRESHOLD_SECS: u64 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Heartbeat {
    pub version: u16,
    pub session_id: Uuid,
    pub generation: u64,
    pub sequence: u64,
    pub message_id: Uuid,
    pub body: HeartbeatBody,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum HeartbeatBody {
    Heartbeat,
    HeartbeatAck,
}
