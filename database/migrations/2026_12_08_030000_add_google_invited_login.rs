use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    db::query!(tx, "ALTER TABLE users ADD COLUMN google_invited boolean NOT NULL DEFAULT false,
        ADD COLUMN google_subject varchar(255) UNIQUE,
        ADD CONSTRAINT google_subject_requires_invite CHECK (google_subject IS NULL OR google_invited);
        CREATE TABLE google_login_replays (
            nonce varchar(64) PRIMARY KEY,
            expires_at timestamptz NOT NULL
        );
        CREATE INDEX google_login_replays_expiry ON google_login_replays(expires_at);").unprepared().await?;
    Ok(())
}
