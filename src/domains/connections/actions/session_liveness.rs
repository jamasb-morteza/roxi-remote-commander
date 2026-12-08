use crate::domains::connections::dto::session::SessionIdentity;
use laravel::{db, prelude::*};
pub async fn is_current(s: &SessionIdentity) -> laravel::Result<bool> {
    let id = &s.session_id;
    let device = &s.device_id;
    let org = &s.organization_id;
    let generation = s.generation;
    Ok(db::query!("SELECT EXISTS(SELECT 1 FROM device_sessions s JOIN devices d ON d.id=s.device_id AND d.organization_id=s.organization_id JOIN device_credentials c ON c.id=s.credential_id AND c.device_id=d.id JOIN agent_profiles p ON p.id=d.profile_id AND p.organization_id=d.organization_id JOIN organization_memberships m ON m.organization_id=p.organization_id AND m.user_id=p.user_id JOIN users u ON u.id=p.user_id WHERE s.id=CAST({id} AS uuid) AND s.device_id=CAST({device} AS uuid) AND s.organization_id=CAST({org} AS uuid) AND s.generation={generation} AND d.connection_generation=s.generation AND s.closed_at IS NULL AND s.last_seen_at>clock_timestamp()-interval '60 seconds' AND c.revoked_at IS NULL AND c.expires_at>clock_timestamp() AND d.revoked_at IS NULL AND p.revoked_at IS NULL AND u.email_verified_at IS NOT NULL AND (s.certificate_fingerprint IS NULL OR EXISTS(SELECT 1 FROM device_certificate_pins pin WHERE pin.fingerprint=s.certificate_fingerprint AND pin.organization_id=s.organization_id AND pin.device_id=s.device_id AND pin.revoked_at IS NULL AND (pin.not_after IS NULL OR pin.not_after>extract(epoch from clock_timestamp())))))").scalar::<bool>().await?.unwrap_or(false))
}
pub async fn heartbeat(s: &SessionIdentity, sequence: i64) -> laravel::Result<()> {
    let id = &s.session_id;
    let device = &s.device_id;
    let org = &s.organization_id;
    let generation = s.generation;
    laravel::abort_if(sequence <= 0, 422)?;
    // Serialize against rotation/revocation/open, then independently verify current credential.
    db::transaction(async |tx|{
  db::query!(tx,"SELECT id::text FROM devices WHERE id=CAST({device} AS uuid) AND organization_id=CAST({org} AS uuid) AND connection_generation={generation} AND revoked_at IS NULL FOR UPDATE").scalar::<String>().await?.or_abort(401)?;
  let n=db::query!(tx,"UPDATE device_sessions s SET last_sequence={sequence},last_seen_at=clock_timestamp() WHERE s.id=CAST({id} AS uuid) AND s.device_id=CAST({device} AS uuid) AND s.organization_id=CAST({org} AS uuid) AND s.generation={generation} AND s.closed_at IS NULL AND s.last_sequence={sequence}-1 AND s.last_seen_at>clock_timestamp()-interval '60 seconds' AND EXISTS(SELECT 1 FROM device_credentials c JOIN devices d ON d.id=c.device_id JOIN agent_profiles p ON p.id=d.profile_id AND p.organization_id=d.organization_id JOIN organization_memberships m ON m.organization_id=p.organization_id AND m.user_id=p.user_id JOIN users u ON u.id=p.user_id WHERE c.id=s.credential_id AND c.device_id=s.device_id AND c.revoked_at IS NULL AND c.expires_at>clock_timestamp() AND p.revoked_at IS NULL AND u.email_verified_at IS NOT NULL) AND (s.certificate_fingerprint IS NULL OR EXISTS(SELECT 1 FROM device_certificate_pins pin WHERE pin.fingerprint=s.certificate_fingerprint AND pin.organization_id=s.organization_id AND pin.device_id=s.device_id AND pin.revoked_at IS NULL AND (pin.not_after IS NULL OR pin.not_after>extract(epoch from clock_timestamp()))))").update().await?;
  laravel::abort_unless(n==1,401)?;Ok(())
 }).await
}
pub async fn close(s: &SessionIdentity, reason: &str) -> laravel::Result<()> {
    let id = &s.session_id;
    let device = &s.device_id;
    let generation = s.generation;
    laravel::abort_unless(
        matches!(
            reason,
            "disconnected" | "timeout" | "protocol_error" | "authorization_lost" | "transport_error"
        ),
        422,
    )?;
    db::query!("UPDATE device_sessions SET closed_at=clock_timestamp(),close_reason={reason} WHERE id=CAST({id} AS uuid) AND device_id=CAST({device} AS uuid) AND generation={generation} AND closed_at IS NULL").update().await?;
    Ok(())
}
