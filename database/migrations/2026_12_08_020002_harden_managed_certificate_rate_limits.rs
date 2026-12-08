use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    db::query!(tx, "ALTER TABLE device_auth_challenges
        ADD COLUMN attempts smallint NOT NULL DEFAULT 0 CHECK (attempts BETWEEN 0 AND 5);
        CREATE INDEX device_auth_challenges_device_created ON device_auth_challenges(device_id, created_at DESC);
        CREATE INDEX device_certificate_approvals_device_created ON device_certificate_approvals(device_id, created_at DESC);
        CREATE TABLE device_certificate_revocations(
            id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
            organization_id uuid NOT NULL,
            device_id uuid NOT NULL,
            fingerprint char(64) NOT NULL,
            revoked_by bigint NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
            reason text NOT NULL DEFAULT 'operator_revoked' CHECK(reason IN ('operator_revoked','security_response')),
            revoked_at timestamptz NOT NULL DEFAULT clock_timestamp(),
            FOREIGN KEY(organization_id,device_id,fingerprint)
                REFERENCES device_certificate_pins(organization_id,device_id,fingerprint) ON DELETE RESTRICT,
            UNIQUE(fingerprint)
        );
        CREATE INDEX device_certificate_revocations_device_time
            ON device_certificate_revocations(device_id,revoked_at DESC);").unprepared().await?;
    Ok(())
}
