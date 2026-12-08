use crate::domains::devices::{dto::enrollment::ClaimEnrollment, services::enrollment_crypto as crypto};
use laravel::{db, prelude::*};
#[derive(db::FromRow)]
struct Offer {
    public_key: String,
    installation_id: String,
    cancelled: bool,
}
pub async fn execute(input: ClaimEnrollment) -> laravel::Result<()> {
    let id = uuid::Uuid::parse_str(&input.enrollment_id)
        .map_err(|_| laravel::abort(404))?
        .to_string();
    let secret = crypto::normalize_hex(&input.claim_secret, 32)?;
    let digest = crypto::digest_hex(&secret);
    db::transaction(async |tx|{
        let row:Offer=db::query!(tx,"SELECT public_key,reported_installation_id::text AS installation_id,cancelled_at IS NOT NULL AS cancelled FROM device_enrollments WHERE id=CAST({id} AS uuid) AND claim_digest={digest} AND certificate_request_id IS NOT NULL AND claimed_device_id IS NULL AND (consumed_at IS NULL OR cancelled_at IS NOT NULL) FOR UPDATE").select_one_as().await?.or_abort(404)?;
        crypto::verify(&row.public_key,&input.signature,&format!("roxi-profile-cancel-v1\n{id}\n{}\n{secret}",row.installation_id))?;
        if !row.cancelled {
            db::query!(tx,"UPDATE device_enrollments SET cancelled_at=clock_timestamp(),consumed_at=clock_timestamp() WHERE id=CAST({id} AS uuid)").update().await?;
        }
        Ok(())
    }).await
}
