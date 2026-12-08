use crate::domains::{
    devices::{dto::enrollment::ApproveEnrollment, services::enrollment_crypto as crypto},
    profiles::policies::profile::require_verified_member,
};
use laravel::{db, prelude::*};
/// The approving account is taken from the authenticated session.
pub async fn execute(actor: u64, input: ApproveEnrollment) -> laravel::Result<()> {
    approve(actor, input, None).await
}

pub async fn execute_managed(actor: u64, input: ApproveEnrollment, csr_digest: &str) -> laravel::Result<()> {
    let digest = crypto::normalize_hex(csr_digest, 32)?;
    approve(actor, input, Some(digest)).await
}

async fn approve(actor: u64, input: ApproveEnrollment, certificate_digest: Option<String>) -> laravel::Result<()> {
    let org = input.organization_id;
    require_verified_member(actor, &org).await?;
    let code = crypto::normalize_hex(&input.code, 12)?;
    let digest = crypto::digest_hex(&code);
    let fp = crypto::normalize_hex(&input.fingerprint, 32)?;
    db::transaction(async |tx| {
        db::query!(tx,"SELECT m.user_id FROM organization_memberships m JOIN users u ON u.id=m.user_id WHERE m.organization_id=CAST({org} AS uuid) AND m.user_id={actor} AND u.email_verified_at IS NOT NULL FOR SHARE OF m,u").scalar::<i64>().await?.or_abort(404)?;
    let n=db::query!(tx,"UPDATE device_enrollments SET organization_id=CAST({org} AS uuid),approved_by={actor},approved_at=clock_timestamp() WHERE reported_installation_id IS NOT NULL AND code_digest={digest} AND public_key_fingerprint={fp} AND certificate_csr_digest IS NOT DISTINCT FROM {certificate_digest} AND approved_at IS NULL AND consumed_at IS NULL AND expires_at>clock_timestamp() AND EXISTS(SELECT 1 FROM organization_memberships m JOIN users u ON u.id=m.user_id WHERE m.organization_id=CAST({org} AS uuid) AND m.user_id={actor} AND u.email_verified_at IS NOT NULL)").update().await?;
    laravel::abort_unless(n == 1, 404)?;
    Ok(())
    }).await
}
