use crate::domains::{
    devices::{dto::enrollment::ApproveEnrollment, services::enrollment_crypto as crypto},
    profiles::policies::profile::require_verified_member,
};
use laravel::{db, prelude::*};

#[derive(db::FromRow)]
struct InitialRequest {
    request_id: String,
    device_id: String,
}

/// Only the original verified owner can renew an expired, never-issued initial CSR approval.
/// A receipt replay never extends certificate authority.
pub async fn execute(actor: u64, input: ApproveEnrollment, csr_digest: &str) -> laravel::Result<()> {
    let org = input.organization_id;
    require_verified_member(actor, &org).await?;
    let code = crypto::digest_hex(&crypto::normalize_hex(&input.code, 12)?);
    let fp = crypto::normalize_hex(&input.fingerprint, 32)?;
    let digest = crypto::normalize_hex(csr_digest, 32)?;
    db::transaction(async |tx|{
        let row:InitialRequest=db::query!(tx,"SELECT e.certificate_request_id::text AS request_id,d.id::text AS device_id FROM device_enrollments e JOIN devices d ON d.id=e.claimed_device_id AND d.organization_id=e.organization_id AND d.public_key=e.public_key JOIN agent_profiles p ON p.id=d.profile_id AND p.organization_id=d.organization_id AND p.user_id=e.approved_by JOIN organization_memberships m ON m.organization_id=p.organization_id AND m.user_id=p.user_id JOIN users u ON u.id=p.user_id WHERE e.organization_id=CAST({org} AS uuid) AND e.approved_by={actor} AND e.code_digest={code} AND e.public_key_fingerprint={fp} AND e.certificate_csr_digest={digest} AND e.cancelled_at IS NULL AND e.consumed_at>clock_timestamp()-interval '24 hours' AND d.revoked_at IS NULL AND p.revoked_at IS NULL AND u.email_verified_at IS NOT NULL FOR UPDATE OF d FOR SHARE OF e,p,m,u").select_one_as().await?.or_abort(404)?;
        let n=db::query!(tx,"UPDATE device_certificate_approvals SET expires_at=clock_timestamp()+interval '15 minutes' WHERE request_id=CAST({row.request_id} AS uuid) AND organization_id=CAST({org} AS uuid) AND device_id=CAST({row.device_id} AS uuid) AND approved_by={actor} AND csr_digest={digest} AND previous_fingerprint IS NULL AND consumed_at IS NULL AND expires_at<=clock_timestamp() AND NOT EXISTS(SELECT 1 FROM device_certificate_issuances WHERE device_id=CAST({row.device_id} AS uuid)) AND NOT EXISTS(SELECT 1 FROM device_certificate_pins WHERE device_id=CAST({row.device_id} AS uuid))").update().await?;
        laravel::abort_unless(n==1,409)?;
        Ok(())
    }).await
}
