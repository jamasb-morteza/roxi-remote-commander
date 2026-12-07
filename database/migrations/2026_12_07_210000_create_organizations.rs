use laravel::db::{self, AnyTransaction};
pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    db::query!(tx, "CREATE TABLE organizations (id uuid PRIMARY KEY DEFAULT gen_random_uuid(), name varchar(120) NOT NULL CHECK (length(trim(name)) > 0), created_at timestamptz NOT NULL DEFAULT now()); CREATE TABLE organization_memberships (organization_id uuid NOT NULL REFERENCES organizations(id) ON DELETE CASCADE, user_id bigint NOT NULL REFERENCES users(id) ON DELETE RESTRICT, role varchar(20) NOT NULL CHECK (role IN ('owner','admin','member')), created_at timestamptz NOT NULL DEFAULT now(), PRIMARY KEY (organization_id,user_id)); CREATE INDEX organization_memberships_user_idx ON organization_memberships(user_id,organization_id);").unprepared().await?;
    Ok(())
}
