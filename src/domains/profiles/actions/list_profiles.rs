use crate::domains::{profiles::models::profile::ProfileSummary, projects::policies::project::validate_id};
use laravel::db;
pub async fn execute(actor: u64, org: &str) -> laravel::Result<Vec<ProfileSummary>> {
    validate_id(org)?;
    Ok(db::query!("SELECT p.id::text AS id,p.installation_id::text AS installation_id,p.display_name,u.name AS account_name,p.user_id={actor} AS own_profile,d.id::text AS device_id,(p.revoked_at IS NOT NULL OR d.revoked_at IS NOT NULL) AS revoked FROM agent_profiles p JOIN users u ON u.id=p.user_id JOIN devices d ON d.profile_id=p.id AND d.organization_id=p.organization_id JOIN organization_memberships m ON m.organization_id=p.organization_id AND m.user_id={actor} JOIN users a ON a.id=m.user_id WHERE p.organization_id=CAST({org} AS uuid) AND (p.user_id={actor} OR (m.role IN ('owner','admin') AND a.email_verified_at IS NOT NULL)) ORDER BY p.created_at,p.id").select_as().await?)
}
