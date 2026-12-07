use crate::domains::{devices::models::enrollment::DeviceSummary, organizations::actions::get_organization};
use laravel::db;

pub async fn execute(actor_id: u64, organization_id: &str) -> laravel::Result<Vec<DeviceSummary>> {
    get_organization::execute(actor_id, organization_id).await?;
    Ok(db::query!("SELECT d.id::text AS id,d.display_name,d.public_key_fingerprint AS fingerprint,d.revoked_at IS NOT NULL AS revoked FROM devices d JOIN organization_memberships m ON m.organization_id=d.organization_id LEFT JOIN agent_profiles p ON p.organization_id=d.organization_id AND p.id=d.profile_id JOIN users a ON a.id=m.user_id WHERE (d.profile_id IS NULL OR p.user_id={actor_id} OR (m.role IN ('owner','admin') AND a.email_verified_at IS NOT NULL)) AND m.user_id={actor_id} AND d.organization_id=CAST({organization_id} AS uuid) ORDER BY d.display_name,d.id").select_as().await?)
}
