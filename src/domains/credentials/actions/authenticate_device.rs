use crate::domains::{credentials::dto::credential::DevicePrincipal, devices::services::enrollment_crypto as crypto};
use laravel::{db, prelude::*};
/// Authentication only, not project authorization. Revalidate at every use.
pub async fn execute(token: &str) -> laravel::Result<DevicePrincipal> {
    let token = crypto::normalize_hex(token, 32).map_err(|_| laravel::abort(401))?;
    let digest = crypto::digest_hex(&token);
    db::query!("SELECT d.organization_id::text AS organization_id,p.id::text AS profile_id,d.id::text AS device_id,p.user_id,d.connection_generation AS generation FROM device_credentials c JOIN devices d ON d.id=c.device_id AND d.organization_id=c.organization_id JOIN agent_profiles p ON p.id=d.profile_id AND p.organization_id=d.organization_id JOIN organization_memberships m ON m.organization_id=p.organization_id AND m.user_id=p.user_id JOIN users u ON u.id=p.user_id WHERE c.token_digest={digest} AND c.certificate_fingerprint IS NULL AND NOT EXISTS(SELECT 1 FROM device_certificate_pins pin WHERE pin.device_id=d.id AND pin.not_after IS NOT NULL) AND c.revoked_at IS NULL AND c.expires_at>clock_timestamp() AND d.revoked_at IS NULL AND p.revoked_at IS NULL AND u.email_verified_at IS NOT NULL").select_one_as().await?.or_abort(401)
}
