use laravel::db;

/// Closes stale open device sessions whose heartbeat exceeded the 60s offline threshold.
pub async fn execute() -> laravel::Result<u64> {
    #[cfg(feature = "qa-restricted-runtime")]
    {
        use crate::domains::shared::actions::maintenance_authority::{self, Task};
        if let Some(count) = maintenance_authority::execute(Task::Sessions).await? {
            return Ok(count);
        }
    }
    db::query!(
        "UPDATE device_sessions SET closed_at = clock_timestamp(), close_reason = 'timeout' WHERE closed_at IS NULL AND last_seen_at < clock_timestamp() - interval '60 seconds'"
    )
    .update()
    .await
}
