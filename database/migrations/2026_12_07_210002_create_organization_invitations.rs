use laravel::db::{self, AnyTransaction};
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    db::query!(tx,"CREATE TABLE organization_invitations (id uuid PRIMARY KEY DEFAULT gen_random_uuid(), organization_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE, invitee_id bigint NOT NULL REFERENCES users(id) ON DELETE CASCADE, invited_by bigint NOT NULL REFERENCES users(id) ON DELETE RESTRICT, role varchar(20) NOT NULL CHECK(role IN ('admin','member')), expires_at timestamptz NOT NULL, accepted_at timestamptz, created_at timestamptz NOT NULL DEFAULT now(), UNIQUE(organization_id,invitee_id), CHECK(invitee_id<>invited_by)); CREATE INDEX organization_invitations_invitee_idx ON organization_invitations(invitee_id,expires_at);").unprepared().await?;
    Ok(())
}
