use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    db::query!(tx, "CREATE TABLE device_certificate_pins(fingerprint char(64) PRIMARY KEY CHECK(fingerprint ~ '^[0-9a-f]{{64}}$'),organization_id uuid NOT NULL,device_id uuid NOT NULL,created_at timestamptz NOT NULL DEFAULT clock_timestamp(),revoked_at timestamptz,UNIQUE(organization_id,device_id,fingerprint),FOREIGN KEY(organization_id,device_id) REFERENCES devices(organization_id,id) ON DELETE CASCADE);
        CREATE UNIQUE INDEX device_certificate_pins_active ON device_certificate_pins(device_id) WHERE revoked_at IS NULL;
        ALTER TABLE device_sessions ADD COLUMN certificate_fingerprint char(64), ADD CONSTRAINT device_sessions_certificate_scope FOREIGN KEY(organization_id,device_id,certificate_fingerprint) REFERENCES device_certificate_pins(organization_id,device_id,fingerprint) ON DELETE RESTRICT;
        CREATE FUNCTION roxi_close_revoked_certificate_sessions() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN UPDATE device_sessions SET closed_at=clock_timestamp(),close_reason='authorization_lost' WHERE certificate_fingerprint=NEW.fingerprint AND device_id=NEW.device_id AND organization_id=NEW.organization_id AND closed_at IS NULL; RETURN NEW; END; $$;
        CREATE TRIGGER roxi_close_revoked_certificate_sessions AFTER UPDATE OF revoked_at ON device_certificate_pins FOR EACH ROW WHEN(OLD.revoked_at IS NULL AND NEW.revoked_at IS NOT NULL) EXECUTE FUNCTION roxi_close_revoked_certificate_sessions();").unprepared().await?;
    Ok(())
}
