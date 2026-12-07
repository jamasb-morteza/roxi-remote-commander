use crate::domains::{connections::dto::session::SessionIdentity, devices::services::enrollment_crypto as crypto};
use laravel::{db, prelude::*};
pub async fn execute(token: &str) -> laravel::Result<SessionIdentity> {
    let token = crypto::normalize_hex(token, 32).map_err(|_| laravel::abort(401))?;
    let digest = crypto::digest_hex(&token);
    db::transaction(async |tx|{
  let device=db::query!(tx,"SELECT d.id::text FROM device_credentials c JOIN devices d ON d.id=c.device_id AND d.organization_id=c.organization_id JOIN agent_profiles p ON p.id=d.profile_id AND p.organization_id=d.organization_id JOIN organization_memberships m ON m.organization_id=p.organization_id AND m.user_id=p.user_id JOIN users u ON u.id=p.user_id WHERE c.token_digest={digest} AND c.revoked_at IS NULL AND c.expires_at>clock_timestamp() AND d.revoked_at IS NULL AND p.revoked_at IS NULL AND u.email_verified_at IS NOT NULL FOR UPDATE OF d FOR SHARE OF m,u").scalar::<String>().await?.or_abort(401)?;
  // Recheck the credential after locking the device, since rotation may have won the lock.
  let credential=db::query!(tx,"SELECT id::text FROM device_credentials WHERE device_id=CAST({device} AS uuid) AND token_digest={digest} AND revoked_at IS NULL AND expires_at>clock_timestamp()").scalar::<String>().await?.or_abort(401)?;
  db::query!(tx,"UPDATE device_sessions SET closed_at=clock_timestamp(),close_reason='replaced' WHERE device_id=CAST({device} AS uuid) AND closed_at IS NULL").update().await?;
  db::query!(tx,"UPDATE devices SET connection_generation=connection_generation+1 WHERE id=CAST({device} AS uuid)").update().await?;
  db::query!(tx,"INSERT INTO device_sessions(organization_id,device_id,credential_id,generation) SELECT organization_id,id,CAST({credential} AS uuid),connection_generation FROM devices WHERE id=CAST({device} AS uuid) RETURNING id::text AS session_id,organization_id::text AS organization_id,device_id::text AS device_id,(SELECT profile_id::text FROM devices WHERE id=CAST({device} AS uuid)) AS profile_id,generation").select_one_as().await?.or_abort(500)
 }).await
}
