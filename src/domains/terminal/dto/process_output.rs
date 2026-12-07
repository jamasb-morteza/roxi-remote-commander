use crate::domains::{
    jobs::dto::job_status::JobStatus,
    shared::dto::{identifiers::ProcessHandle, output_page::OutputPage},
};
use serde::{Deserialize, Serialize};
use std::num::NonZeroU32;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcessSnapshot {
    pub process_handle: ProcessHandle,
    pub pid: Option<NonZeroU32>,
    pub job: JobStatus,
    pub output: OutputPage,
}

impl ProcessSnapshot {
    pub fn validate_shape(&self) -> Result<(), &'static str> {
        self.job.validate_shape()?;
        self.output.validate_shape()
    }
}
