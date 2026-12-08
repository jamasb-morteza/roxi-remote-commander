//! Trusted, explicit provisioning in Testing only. No public registration or issuance endpoint.
use crate::domains::{devices::services::enrollment_crypto as crypto, projects::policies::project::validate_id};
use laravel::{db, prelude::*};

pub fn fingerprint(der: &[u8]) -> laravel::Result<String> {
    laravel::abort_if(der.is_empty() || der.len() > 32768, 422)?;
    Ok(hex::encode(ring::digest::digest(&ring::digest::SHA256, der)))
}

pub fn proof_message(org: &str, device: &str, fingerprint: &str) -> String {
    format!("roxi-device-certificate-pin-v1\n{org}\n{device}\n{fingerprint}")
}

async fn lock_owner(tx: &mut db::AnyTransaction<'_>, actor: u64, org: &str, device: &str) -> laravel::Result<String> {
    db::query!(tx, "SELECT d.public_key FROM devices d JOIN agent_profiles p ON p.id=d.profile_id AND p.organization_id=d.organization_id JOIN organization_memberships m ON m.organization_id=p.organization_id AND m.user_id=p.user_id JOIN users u ON u.id=p.user_id WHERE d.id=CAST({device} AS uuid) AND d.organization_id=CAST({org} AS uuid) AND p.user_id={actor} AND d.revoked_at IS NULL AND p.revoked_at IS NULL AND u.email_verified_at IS NOT NULL FOR UPDATE OF d FOR SHARE OF p,m,u").scalar::<String>().await?.or_abort(404)
}

fn guard(org: &str, device: &str) -> laravel::Result<()> {
    laravel::abort_unless(laravel::config().app.env.as_str() == "testing", 404)?;
    validate_id(org)?;
    validate_id(device)?;
    Ok(())
}

/// The trusted issuer/operator supplies the certificate bytes; the enrolled device
/// signs the exact fingerprint and scope. The TLS gateway independently validates the chain.
pub async fn bind(actor: u64, org: &str, device: &str, der: &[u8], signature: &str) -> laravel::Result<String> {
    guard(org, device)?;
    let fp = fingerprint(der)?;
    db::transaction(async |tx| {
        let key=lock_owner(tx,actor,org,device).await?;
        crypto::verify(&key,signature,&proof_message(org,device,&fp))?;
        let managed=db::query!(tx,"SELECT EXISTS(SELECT 1 FROM device_certificate_pins WHERE device_id=CAST({device} AS uuid) AND not_after IS NOT NULL)").scalar::<bool>().await?.unwrap_or(true);
        laravel::abort_if(managed,409)?;
        let n=db::query!(tx,"INSERT INTO device_certificate_pins(fingerprint,organization_id,device_id) VALUES({fp},CAST({org} AS uuid),CAST({device} AS uuid)) ON CONFLICT DO NOTHING").update().await?;
        laravel::abort_unless(n==1,409)?;
        db::query!(tx,"UPDATE device_sessions SET closed_at=clock_timestamp(),close_reason='authorization_lost' WHERE device_id=CAST({device} AS uuid) AND closed_at IS NULL AND certificate_fingerprint IS NULL").update().await?;
        Ok(fp)
    }).await
}

/// Never reactivate a revoked fingerprint. Rotation requires a newly approved pin.
pub async fn revoke(actor: u64, org: &str, device: &str, fingerprint: &str) -> laravel::Result<()> {
    laravel::abort_unless(crate::config::managed_transport::enabled(), 404)?;
    validate_id(org)?;
    validate_id(device)?;
    let fp = crypto::normalize_hex(fingerprint, 32)?;
    db::transaction(async |tx| {
        lock_owner(tx,actor,org,device).await?;
        let n=db::query!(tx,"UPDATE device_certificate_pins SET revoked_at=clock_timestamp() WHERE organization_id=CAST({org} AS uuid) AND device_id=CAST({device} AS uuid) AND fingerprint={fp} AND revoked_at IS NULL").update().await?;
        laravel::abort_unless(n==1,404)?;
        // Revoke is one transaction: no stale approval, challenge, credential or session
        // can survive the pin transition. The migration trigger closes sessions as a
        // second, database-enforced safety net.
        db::query!(tx,"UPDATE device_certificate_approvals SET consumed_at=clock_timestamp() WHERE organization_id=CAST({org} AS uuid) AND device_id=CAST({device} AS uuid) AND consumed_at IS NULL").update().await?;
        db::query!(tx,"UPDATE device_auth_challenges SET consumed_at=clock_timestamp() WHERE device_id=CAST({device} AS uuid) AND consumed_at IS NULL").update().await?;
        db::query!(tx,"UPDATE device_credentials SET revoked_at=clock_timestamp() WHERE organization_id=CAST({org} AS uuid) AND device_id=CAST({device} AS uuid) AND revoked_at IS NULL").update().await?;
        db::query!(tx,"INSERT INTO device_certificate_revocations(organization_id,device_id,fingerprint,revoked_by) VALUES(CAST({org} AS uuid),CAST({device} AS uuid),{fp},{actor})").insert().await?;
        Ok(())
    }).await
}

pub fn rotation_message(org: &str, device: &str, old: &str, new: &str) -> String {
    format!("roxi-device-certificate-rotation-v1\n{org}\n{device}\n{old}\n{new}")
}

/// Atomic compare-and-swap rotation. A bad candidate must not revoke the current pin.
/// Issuer/operator approval and the enrollment-key signature are both required.
pub async fn rotate(
    actor: u64,
    org: &str,
    device: &str,
    expected: &str,
    der: &[u8],
    signature: &str,
) -> laravel::Result<String> {
    guard(org, device)?;
    let old = crypto::normalize_hex(expected, 32)?;
    let new = fingerprint(der)?;
    laravel::abort_if(old == new, 409)?;
    db::transaction(async |tx|{
        let key=lock_owner(tx,actor,org,device).await?;
        crypto::verify(&key,signature,&rotation_message(org,device,&old,&new))?;
        let managed=db::query!(tx,"SELECT EXISTS(SELECT 1 FROM device_certificate_pins WHERE device_id=CAST({device} AS uuid) AND not_after IS NOT NULL)").scalar::<bool>().await?.unwrap_or(true);
        laravel::abort_if(managed,409)?;
        let n=db::query!(tx,"UPDATE device_certificate_pins SET revoked_at=clock_timestamp() WHERE organization_id=CAST({org} AS uuid) AND device_id=CAST({device} AS uuid) AND fingerprint={old} AND revoked_at IS NULL").update().await?;
        laravel::abort_unless(n==1,409)?;
        let n=db::query!(tx,"INSERT INTO device_certificate_pins(fingerprint,organization_id,device_id) VALUES({new},CAST({org} AS uuid),CAST({device} AS uuid)) ON CONFLICT DO NOTHING").update().await?;
        laravel::abort_unless(n==1,409)?;
        Ok(new)
    }).await
}
