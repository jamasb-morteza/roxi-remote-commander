use super::job_status::JobStatus;
use crate::domains::shared::dto::output_page::OutputPage;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobResult {
    pub job: JobStatus,
    pub result: Option<Map<String, Value>>,
    pub output: Option<OutputPage>,
}

impl JobResult {
    pub fn validate_shape(&self) -> Result<(), &'static str> {
        self.job.validate_shape()?;
        if self.result.as_ref().is_some_and(|result| result.len() > 100) {
            return Err("job result exceeds property limit");
        }
        if let Some(output) = &self.output {
            output.validate_shape()?;
        }
        Ok(())
    }
}
