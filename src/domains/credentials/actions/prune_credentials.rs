use laravel::db;

/// Deletes expired or consumed auth challenges (>1d) and expired/revoked device credentials (>7d).
pub async fn execute() -> laravel::Result<u64> {
    #[cfg(feature = "qa-restricted-runtime")]
    {
        use crate::domains::shared::actions::maintenance_authority::{self, Task};
        if let Some(count) = maintenance_authority::execute(Task::Credentials).await? {
            return Ok(count);
        }
    }
    db::transaction(async |tx| {
        let challenges = db::query!(
            tx,
            "DELETE FROM device_auth_challenges WHERE expires_at < clock_timestamp() - interval '1 day'"
        )
        .delete()
        .await?;
        let credentials = db::query!(
            tx,
            "DELETE FROM device_credentials WHERE (revoked_at IS NOT NULL AND revoked_at < clock_timestamp() - interval '7 days') OR expires_at < clock_timestamp() - interval '7 days'"
        )
        .delete()
        .await?;
        // Retain approved/consumed enrollment evidence; only remove abandoned offers.
        let abandoned = db::query!(tx, "DELETE FROM device_enrollments WHERE approved_at IS NULL AND consumed_at IS NULL AND expires_at < clock_timestamp() - interval '1 day'").delete().await?;
        Ok(challenges.saturating_add(credentials).saturating_add(abandoned))
    })
    .await
}
