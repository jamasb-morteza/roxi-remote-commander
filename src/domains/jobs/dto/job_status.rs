use crate::domains::shared::dto::{
    contract_error::ContractError,
    identifiers::{DeviceId, JobId},
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Queued,
    Dispatched,
    Running,
    WaitingForInput,
    Succeeded,
    Failed,
    Cancelled,
    Unknown,
}

impl JobState {
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Succeeded | Self::Failed | Self::Cancelled)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobStatus {
    pub job_id: JobId,
    pub device_id: DeviceId,
    pub state: JobState,
    pub exit_code: Option<i32>,
    pub error: Option<ContractError>,
}

impl JobStatus {
    pub fn validate_shape(&self) -> Result<(), &'static str> {
        if !self.state.is_terminal() && self.exit_code.is_some() {
            return Err("nonterminal job cannot have exit code");
        }
        if self.state == JobState::Failed && self.error.is_none() {
            return Err("failed job requires structured error");
        }
        if self.state == JobState::Succeeded && (self.error.is_some() || self.exit_code.is_some_and(|code| code != 0)) {
            return Err("succeeded job cannot carry failure");
        }
        if self.state == JobState::Unknown
            && !self.error.as_ref().is_some_and(|error| {
                error.code == crate::domains::shared::dto::contract_error::ErrorCode::OutcomeUnknown
                    && error.retry == crate::domains::shared::dto::contract_error::RetryDisposition::AfterReconciliation
            })
        {
            return Err("unknown outcome requires reconciliation");
        }
        Ok(())
    }
}
