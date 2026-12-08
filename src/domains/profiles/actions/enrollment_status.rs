use crate::domains::devices::{dto::enrollment::ClaimEnrollment, services::enrollment_crypto as crypto};
use laravel::{db, prelude::*};

#[derive(db::FromRow)]
struct Pending {
    public_key: String,
    installation_id: String,
    approved: bool,
}

pub async fn execute(input: ClaimEnrollment) -> laravel::Result<&'static str> {
    let id = uuid::Uuid::parse_str(&input.enrollment_id)
        .map_err(|_| laravel::abort(404))?
        .to_string();
    let secret = crypto::normalize_hex(&input.claim_secret, 32)?;
    let digest = crypto::digest_hex(&secret);
    let row: Pending = db::query!("SELECT e.public_key,e.reported_installation_id::text AS installation_id,(e.approved_at IS NOT NULL AND EXISTS(SELECT 1 FROM organization_memberships m JOIN users u ON u.id=m.user_id WHERE m.organization_id=e.organization_id AND m.user_id=e.approved_by AND u.email_verified_at IS NOT NULL)) AS approved FROM device_enrollments e WHERE e.id=CAST({id} AS uuid) AND e.reported_installation_id IS NOT NULL AND e.claim_digest={digest} AND e.consumed_at IS NULL AND e.expires_at>clock_timestamp()").select_one_as().await?.or_abort(404)?;
    crypto::verify(
        &row.public_key,
        &input.signature,
        &format!("roxi-profile-status-v1\n{id}\n{}\n{secret}", row.installation_id),
    )?;
    Ok(if row.approved { "approved" } else { "pending" })
}
