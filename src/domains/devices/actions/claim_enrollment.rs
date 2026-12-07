use crate::domains::devices::{
    dto::enrollment::ClaimEnrollment, models::enrollment::ApprovedEnrollment, services::enrollment_crypto as crypto,
};
use laravel::{db, prelude::*};
use uuid::Uuid;

/// Returns a device identity, not a network credential or execution authority.
pub async fn execute(input: ClaimEnrollment) -> laravel::Result<String> {
    laravel::abort_if(Uuid::parse_str(&input.enrollment_id).is_err(), 404)?;
    let secret = crypto::normalize_hex(&input.claim_secret, 32)?;
    let digest = crypto::digest_hex(&secret);
    let enrollment_id = input.enrollment_id;
    db::transaction(async |tx| {
        let row:ApprovedEnrollment=db::query!(tx,"SELECT e.organization_id::text AS organization_id,e.display_name,e.public_key,e.public_key_fingerprint FROM device_enrollments e JOIN organization_memberships m ON m.organization_id=e.organization_id AND m.user_id=e.approved_by JOIN users u ON u.id=m.user_id WHERE e.id=CAST({enrollment_id} AS uuid) AND e.reported_installation_id IS NULL AND e.claim_digest={digest} AND e.expires_at>now() AND e.approved_at IS NOT NULL AND e.consumed_at IS NULL AND m.role IN ('owner','admin') AND u.email_verified_at IS NOT NULL FOR UPDATE OF e FOR SHARE OF m,u").select_one_as().await?.or_abort(404)?;
        crypto::verify(&row.public_key,&input.signature,&crypto::proof_message(&enrollment_id,&secret))?;
        let id=db::query!(tx,"INSERT INTO devices(organization_id,display_name,public_key,public_key_fingerprint) VALUES (CAST({row.organization_id} AS uuid),{row.display_name},{row.public_key},{row.public_key_fingerprint}) ON CONFLICT(public_key) DO NOTHING RETURNING id::text").scalar::<String>().await?.or_abort(409)?;
        let updated=db::query!(tx,"UPDATE device_enrollments SET consumed_at=now() WHERE id=CAST({enrollment_id} AS uuid) AND consumed_at IS NULL AND expires_at>now()").update().await?;
        laravel::abort_unless(updated==1,409)?;
        Ok(id)
    }).await
}
