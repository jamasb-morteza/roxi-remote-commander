use laravel::db;

/// Closes stale open device sessions whose heartbeat exceeded the 60s offline threshold.
pub async fn execute() -> laravel::Result<u64> {
    db::query!(
        "UPDATE device_sessions SET closed_at = clock_timestamp(), close_reason = 'timeout' WHERE closed_at IS NULL AND last_seen_at < clock_timestamp() - interval '60 seconds'"
    )
    .update()
    .await
}
