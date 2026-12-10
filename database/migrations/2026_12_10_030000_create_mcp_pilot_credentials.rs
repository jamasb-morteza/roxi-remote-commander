use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    db::query!(tx, "CREATE TABLE mcp_pilot_credentials (
        id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
        organization_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
        actor_id bigint NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
        token_digest char(64) NOT NULL UNIQUE,
        can_submit boolean NOT NULL DEFAULT false,
        created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
        expires_at timestamptz NOT NULL,
        revoked_at timestamptz,
        CHECK(expires_at>created_at AND expires_at<=created_at+interval '1 hour'),
        FOREIGN KEY(organization_id,actor_id) REFERENCES organization_memberships(organization_id,user_id) ON DELETE CASCADE
    );
    CREATE INDEX mcp_pilot_actor_idx ON mcp_pilot_credentials(organization_id,actor_id);").unprepared().await?;
    Ok(())
}
