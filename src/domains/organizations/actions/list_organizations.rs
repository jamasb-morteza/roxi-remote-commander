use crate::domains::organizations::models::organization::OrganizationMembership;
use laravel::db;

pub async fn execute(actor_id: u64) -> laravel::Result<Vec<OrganizationMembership>> {
    Ok(db::query!("SELECT o.id::text AS id,o.name,m.role FROM organizations o JOIN organization_memberships m ON m.organization_id=o.id WHERE m.user_id={actor_id} ORDER BY o.name,o.id").select_as().await?)
}
