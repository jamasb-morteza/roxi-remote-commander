use crate::domains::{
    devices::{dto::enrollment::EnrollmentGrant, services::enrollment_crypto as crypto},
    profiles::{dto::profile::BeginProfile, policies::profile::validate_installation_id},
};
use laravel::db;
/// Transport-free pairing request. Neither account identity nor host ownership is inferred from this input.
pub async fn execute(input: BeginProfile) -> laravel::Result<EnrollmentGrant> {
    let install = validate_installation_id(&input.installation_id)?;
    let name = input.display_name.trim();
    laravel::abort_if(name.is_empty() || name.chars().count() > 120, 422)?;
    let key = crypto::normalize_hex(&input.public_key, 32)?;
    let fingerprint = crypto::fingerprint(&key)?;
    let code = crypto::random_hex::<12>()?;
    let claim_secret = crypto::random_hex::<32>()?;
    let cd = crypto::digest_hex(&code);
    let sd = crypto::digest_hex(&claim_secret);
    let enrollment_id=db::query!("INSERT INTO device_enrollments(display_name,public_key,public_key_fingerprint,code_digest,claim_digest,expires_at,reported_installation_id) VALUES({name},{key},{fingerprint},{cd},{sd},clock_timestamp()+interval '10 minutes',CAST({install} AS uuid)) RETURNING id::text").scalar::<String>().await?.ok_or_else(||laravel::abort(500))?;
    Ok(EnrollmentGrant {
        enrollment_id,
        code,
        claim_secret,
        fingerprint,
    })
}
