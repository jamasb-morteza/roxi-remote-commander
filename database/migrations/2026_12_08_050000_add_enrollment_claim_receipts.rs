use laravel::db::{self, AnyTransaction};
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    db::query!(tx,"ALTER TABLE device_enrollments ADD COLUMN claimed_device_id uuid REFERENCES devices(id) ON DELETE RESTRICT, ADD COLUMN cancelled_at timestamptz, ADD CONSTRAINT enrollment_terminal_state CHECK ((claimed_device_id IS NULL OR (consumed_at IS NOT NULL AND certificate_request_id IS NOT NULL AND cancelled_at IS NULL)) AND (cancelled_at IS NULL OR (consumed_at IS NOT NULL AND claimed_device_id IS NULL)));").unprepared().await?;
    Ok(())
}
