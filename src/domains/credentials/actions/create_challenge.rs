use crate::domains::{
    credentials::dto::credential::Challenge, devices::services::enrollment_crypto as crypto,
    projects::policies::project::validate_id,
};
use laravel::{db, prelude::*};
pub async fn execute(device: &str) -> laravel::Result<Challenge> {
    validate_id(device)?;
    let nonce = crypto::random_hex::<32>()?;
    let id=db::query!("INSERT INTO device_auth_challenges(device_id,nonce,expires_at) SELECT d.id,{nonce},clock_timestamp()+interval '60 seconds' FROM devices d JOIN agent_profiles p ON p.id=d.profile_id AND p.organization_id=d.organization_id JOIN organization_memberships m ON m.organization_id=p.organization_id AND m.user_id=p.user_id JOIN users u ON u.id=p.user_id WHERE d.id=CAST({device} AS uuid) AND d.revoked_at IS NULL AND p.revoked_at IS NULL AND u.email_verified_at IS NOT NULL AND NOT EXISTS(SELECT 1 FROM device_certificate_pins pin WHERE pin.device_id=d.id AND pin.not_after IS NOT NULL) RETURNING id::text").scalar::<String>().await?.or_abort(404)?;
    Ok(Challenge {
        challenge_id: id,
        device_id: device.into(),
        nonce,
        expires_in: 60,
    })
}
