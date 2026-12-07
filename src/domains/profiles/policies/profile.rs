use laravel::{db, prelude::*};
use uuid::Uuid;
pub fn validate_installation_id(value: &str) -> laravel::Result<String> {
    let id = Uuid::parse_str(value).map_err(|_| laravel::abort(422))?;
    laravel::abort_if(id.is_nil(), 422)?;
    Ok(id.to_string())
}
pub async fn require_verified_member(actor: u64, org: &str) -> laravel::Result<()> {
    crate::domains::projects::policies::project::validate_id(org)?;
    db::query!("SELECT m.user_id FROM organization_memberships m JOIN users u ON u.id=m.user_id WHERE m.organization_id=CAST({org} AS uuid) AND m.user_id={actor} AND u.email_verified_at IS NOT NULL").scalar::<i64>().await?.or_abort(404)?;
    Ok(())
}
