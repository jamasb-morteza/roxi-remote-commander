use laravel::db;

/// Deletes expired telemetry observations strictly separate from audit tables.
pub async fn execute() -> laravel::Result<u64> {
    db::query!("DELETE FROM device_resource_samples WHERE received_at < clock_timestamp() - interval '7 days'")
        .delete()
        .await
}
