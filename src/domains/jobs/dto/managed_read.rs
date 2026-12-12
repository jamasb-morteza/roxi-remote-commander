//! The opt-in read pilot has its own request sequence, independent of heartbeats.
use super::read_lease::{Completion, Lease, ReadOffer};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub session_id: Uuid,
    pub generation: u64,
    pub sequence: u64,
    pub request_id: Uuid,
    pub command: Command,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    Offer {
        job_id: Uuid,
    },
    Claim {
        job_id: Uuid,
        signature: String,
    },
    Check {
        job_id: Uuid,
        dispatch_id: Uuid,
    },
    CancelAck {
        job_id: Uuid,
        dispatch_id: Uuid,
    },
    Complete {
        job_id: Uuid,
        dispatch_id: String,
        receipt: super::read_lease::ReadReceipt,
    },
}
impl Command {
    pub fn job(&self) -> Uuid {
        match self {
            Self::Offer { job_id }
            | Self::Claim { job_id, .. }
            | Self::Check { job_id, .. }
            | Self::CancelAck { job_id, .. }
            | Self::Complete { job_id, .. } => *job_id,
        }
    }
}
#[derive(Debug, Serialize)]
pub struct Reply {
    pub session_id: Uuid,
    pub generation: u64,
    pub sequence: u64,
    pub request_id: Uuid,
    pub result: Outcome,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case")]
pub enum Outcome {
    Offer(ReadOffer),
    Lease(Lease),
    Current,
    CancelRequested,
    Completion(Completion),
    Rejected,
}
