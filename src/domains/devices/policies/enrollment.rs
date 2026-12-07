use crate::domains::organizations::policies::membership::Role;
use laravel::{db, prelude::*};
use uuid::Uuid;

pub async fn require_manager(actor_id: u64, organization_id: &str) -> laravel::Result<()> {
    laravel::abort_if(Uuid::parse_str(organization_id).is_err(), 404)?;
    let role=db::query!("SELECT m.role FROM organization_memberships m JOIN users u ON u.id=m.user_id WHERE m.user_id={actor_id} AND m.organization_id=CAST({organization_id} AS uuid) AND u.email_verified_at IS NOT NULL").scalar::<String>().await?.or_abort(404)?;
    laravel::abort_unless(Role::from_db(&role).is_some_and(Role::manages_devices), 403)?;
    Ok(())
}
