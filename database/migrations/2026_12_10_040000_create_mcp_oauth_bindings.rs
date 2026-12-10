use laravel::db::{self, AnyTransaction};

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    db::query!(tx, "CREATE TABLE mcp_oauth_bindings (
        id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
        issuer varchar(512) NOT NULL,
        subject varchar(255) NOT NULL,
        organization_id uuid NOT NULL,
        actor_id bigint NOT NULL,
        can_submit boolean NOT NULL DEFAULT false,
        created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
        revoked_at timestamptz,
        FOREIGN KEY(organization_id,actor_id) REFERENCES organization_memberships(organization_id,user_id) ON DELETE CASCADE
    );
    CREATE UNIQUE INDEX mcp_oauth_one_active_subject ON mcp_oauth_bindings(issuer,subject) WHERE revoked_at IS NULL;
    CREATE INDEX mcp_oauth_membership_idx ON mcp_oauth_bindings(organization_id,actor_id);").unprepared().await?;
    Ok(())
}
