use crate::domains::devices::{
    dto::enrollment::ApproveEnrollment, policies::enrollment::require_manager, services::enrollment_crypto as crypto,
};
use laravel::db;

pub async fn execute(actor_id: u64, input: ApproveEnrollment) -> laravel::Result<()> {
    require_manager(actor_id, &input.organization_id).await?;
    let code = crypto::normalize_hex(&input.code, 12)?;
    let code_digest = crypto::digest_hex(&code);
    let fingerprint = crypto::normalize_hex(&input.fingerprint, 32)?;
    let org = input.organization_id;
    // Repeat membership authorization in the atomic mutation, not just the preceding query.
    let updated=db::query!("UPDATE device_enrollments SET organization_id=CAST({org} AS uuid),approved_by={actor_id},approved_at=now() WHERE reported_installation_id IS NULL AND code_digest={code_digest} AND public_key_fingerprint={fingerprint} AND expires_at>now() AND approved_at IS NULL AND consumed_at IS NULL AND EXISTS (SELECT 1 FROM organization_memberships m JOIN users u ON u.id=m.user_id WHERE m.organization_id=CAST({org} AS uuid) AND m.user_id={actor_id} AND m.role IN ('owner','admin') AND u.email_verified_at IS NOT NULL)").update().await?;
    laravel::abort_unless(updated == 1, 404)?;
    Ok(())
}
