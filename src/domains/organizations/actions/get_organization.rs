use crate::domains::organizations::models::organization::OrganizationMembership;
use laravel::{db, prelude::*};
use uuid::Uuid;

pub async fn execute(actor_id: u64, organization_id: &str) -> laravel::Result<OrganizationMembership> {
    laravel::abort_if(Uuid::parse_str(organization_id).is_err(), 404)?;
    db::query!("SELECT o.id::text AS id,o.name,m.role FROM organizations o JOIN organization_memberships m ON m.organization_id=o.id WHERE m.user_id={actor_id} AND o.id=CAST({organization_id} AS uuid)").select_one_as().await?.or_abort(404)
}
