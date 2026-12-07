use super::identifiers::CorrelationId;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    InvalidArgument,
    Unauthenticated,
    PermissionDenied,
    ApprovalRequired,
    DeviceOffline,
    DeviceRevoked,
    NotFound,
    Conflict,
    StaleRevision,
    RateLimited,
    ResourceLimit,
    Timeout,
    Cancelled,
    OutcomeUnknown,
    Unsupported,
    Internal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RetryDisposition {
    Never,
    AfterBackoff,
    AfterReconciliation,
    AfterUserAction,
}

impl ErrorCode {
    /// A retry hint never authorizes or guarantees safe repetition of a side effect.
    pub fn default_retry(self) -> RetryDisposition {
        use ErrorCode::*;
        match self {
            OutcomeUnknown | Timeout | Internal => RetryDisposition::AfterReconciliation,
            RateLimited => RetryDisposition::AfterBackoff,
            ApprovalRequired | Unauthenticated | StaleRevision | DeviceOffline => RetryDisposition::AfterUserAction,
            _ => RetryDisposition::Never,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContractError {
    pub code: ErrorCode,
    pub message: String,
    pub retry: RetryDisposition,
    pub correlation_id: CorrelationId,
}

impl ContractError {
    pub fn new(code: ErrorCode, message: String, correlation_id: CorrelationId) -> Result<Self, &'static str> {
        if message.trim().is_empty() || message.chars().count() > 1000 {
            return Err("invalid public error message");
        }
        Ok(Self {
            code,
            message,
            retry: code.default_retry(),
            correlation_id,
        })
    }
}
