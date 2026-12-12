use laravel::db;

/// Deletes expired telemetry observations strictly separate from audit tables.
pub async fn execute() -> laravel::Result<u64> {
    #[cfg(feature = "qa-restricted-runtime")]
    {
        use crate::domains::shared::actions::maintenance_authority::{self, Task};
        if let Some(count) = maintenance_authority::execute(Task::Observations).await? {
            return Ok(count);
        }
    }
    db::query!("DELETE FROM device_resource_samples WHERE received_at < clock_timestamp() - interval '7 days'")
        .delete()
        .await
}
