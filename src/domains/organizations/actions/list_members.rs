use crate::domains::organizations::{actions::get_organization, models::organization::MemberSummary};
use laravel::db;
pub async fn execute(actor_id: u64, org: &str) -> laravel::Result<Vec<MemberSummary>> {
    get_organization::execute(actor_id, org).await?;
    Ok(db::query!("SELECT u.id::text AS user_id,u.name,m.role FROM organization_memberships m JOIN users u ON u.id=m.user_id WHERE m.organization_id=CAST({org} AS uuid) AND EXISTS(SELECT 1 FROM organization_memberships a WHERE a.organization_id=m.organization_id AND a.user_id={actor_id}) ORDER BY m.role,u.name,u.id").select_as().await?)
}
