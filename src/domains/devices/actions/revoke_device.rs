use crate::domains::devices::policies::enrollment::require_manager;
use laravel::db;
use uuid::Uuid;

pub async fn execute(actor_id: u64, organization_id: &str, device_id: &str) -> laravel::Result<()> {
    require_manager(actor_id, organization_id).await?;
    laravel::abort_if(Uuid::parse_str(device_id).is_err(), 404)?;
    let profile=db::query!("SELECT profile_id::text FROM devices WHERE id=CAST({device_id} AS uuid) AND organization_id=CAST({organization_id} AS uuid) AND profile_id IS NOT NULL").scalar::<String>().await?;
    if let Some(profile) = profile {
        return crate::domains::profiles::actions::revoke_profile::execute(actor_id, organization_id, &profile).await;
    }
    let updated=db::query!("UPDATE devices SET revoked_at=now(),connection_generation=connection_generation+1 WHERE id=CAST({device_id} AS uuid) AND organization_id=CAST({organization_id} AS uuid) AND profile_id IS NULL AND revoked_at IS NULL AND EXISTS (SELECT 1 FROM organization_memberships m JOIN users u ON u.id=m.user_id WHERE m.organization_id=CAST({organization_id} AS uuid) AND m.user_id={actor_id} AND m.role IN ('owner','admin') AND u.email_verified_at IS NOT NULL)").update().await?;
    laravel::abort_unless(updated == 1, 404)?;
    Ok(())
}
