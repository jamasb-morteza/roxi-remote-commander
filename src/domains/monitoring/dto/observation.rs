use serde::{Deserialize, Serialize};
use uuid::Uuid;
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Observation {
    pub sample_id: Uuid,
    pub observed_at_ms: i64,
    pub cpu_usage_usec: Option<i64>,
    pub memory_current_bytes: Option<i64>,
    pub memory_peak_bytes: Option<i64>,
    pub swap_current_bytes: Option<i64>,
    pub pids_current: Option<i64>,
    pub io_read_bytes: Option<i64>,
    pub io_write_bytes: Option<i64>,
    pub oom_kills: Option<i64>,
    pub disk_available_bytes: Option<i64>,
    pub disk_total_bytes: Option<i64>,
}
impl Observation {
    pub fn validate(&self) -> laravel::Result<()> {
        laravel::abort_if(self.sample_id.is_nil() || self.observed_at_ms <= 0, 422)?;
        laravel::abort_if(
            [
                self.cpu_usage_usec,
                self.memory_current_bytes,
                self.memory_peak_bytes,
                self.swap_current_bytes,
                self.pids_current,
                self.io_read_bytes,
                self.io_write_bytes,
                self.oom_kills,
                self.disk_available_bytes,
                self.disk_total_bytes,
            ]
            .into_iter()
            .flatten()
            .any(|v| v < 0),
            422,
        )?;
        laravel::abort_if(
            self.disk_available_bytes
                .zip(self.disk_total_bytes)
                .is_some_and(|(free, total)| free > total),
            422,
        )?;
        Ok(())
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Batch {
    pub samples: Vec<Observation>,
}
#[derive(Serialize)]
pub struct Accepted {
    pub inserted: usize,
    pub duplicates: usize,
}
#[derive(Clone, Debug, Serialize, Deserialize, laravel::db::FromRow, PartialEq)]
pub struct DeviceMetricRollup {
    pub sample_count: i64,
    pub max_memory_bytes: Option<i64>,
    pub avg_memory_bytes: Option<f64>,
    pub total_oom_kills: Option<i64>,
    pub latest_observed_at_ms: Option<i64>,
}
