use crate::domains::projects::policies::project::validate_id;
use laravel::{db, prelude::*};
pub async fn execute(actor: u64, org: &str, profile: &str) -> laravel::Result<()> {
    validate_id(org)?;
    validate_id(profile)?;
    db::transaction(async |tx| {
  db::query!(tx,"SELECT m.user_id FROM organization_memberships m JOIN users u ON u.id=m.user_id JOIN agent_profiles p ON p.organization_id=m.organization_id JOIN agent_installations i ON i.id=p.installation_id AND i.organization_id=p.organization_id WHERE p.id=CAST({profile} AS uuid) AND p.organization_id=CAST({org} AS uuid) AND m.user_id={actor} AND u.email_verified_at IS NOT NULL AND (p.user_id={actor} OR m.role IN ('owner','admin')) FOR UPDATE OF i FOR SHARE OF m,u").scalar::<i64>().await?.or_abort(404)?;
  let n=db::query!(tx,"UPDATE agent_profiles SET revoked_at=clock_timestamp() WHERE id=CAST({profile} AS uuid) AND organization_id=CAST({org} AS uuid) AND revoked_at IS NULL").update().await?;laravel::abort_unless(n==1,404)?;
  db::query!(tx,"UPDATE devices SET revoked_at=clock_timestamp(),connection_generation=connection_generation+1 WHERE organization_id=CAST({org} AS uuid) AND profile_id=CAST({profile} AS uuid) AND revoked_at IS NULL").update().await?;
  Ok(())
 }).await
}
