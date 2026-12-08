use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    db::query!(tx, "ALTER TABLE device_enrollments ADD COLUMN certificate_request_id uuid UNIQUE, ADD COLUMN certificate_csr_digest char(64), ADD CONSTRAINT enrollment_certificate_commitment CHECK ((certificate_request_id IS NULL AND certificate_csr_digest IS NULL) OR (certificate_request_id IS NOT NULL AND certificate_csr_digest IS NOT NULL AND reported_installation_id IS NOT NULL AND length(certificate_csr_digest)=64 AND certificate_csr_digest ~ '^[0-9a-f]+$'));").unprepared().await?;
    Ok(())
}
