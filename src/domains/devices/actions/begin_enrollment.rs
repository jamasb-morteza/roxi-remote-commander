use crate::domains::devices::{
    dto::enrollment::{BeginEnrollment, EnrollmentGrant},
    services::enrollment_crypto as crypto,
};
use laravel::db;

pub async fn execute(input: BeginEnrollment) -> laravel::Result<EnrollmentGrant> {
    let name = input.display_name.trim();
    laravel::abort_if(name.is_empty() || name.chars().count() > 120, 422)?;
    let key = crypto::normalize_hex(&input.public_key, 32)?;
    let fingerprint = crypto::fingerprint(&key)?;
    let code = crypto::random_hex::<12>()?;
    let claim_secret = crypto::random_hex::<32>()?;
    let code_digest = crypto::digest_hex(&code);
    let claim_digest = crypto::digest_hex(&claim_secret);
    let enrollment_id=db::query!("INSERT INTO device_enrollments(display_name,public_key,public_key_fingerprint,code_digest,claim_digest,expires_at) VALUES ({name},{key},{fingerprint},{code_digest},{claim_digest},now()+interval '10 minutes') RETURNING id::text").scalar::<String>().await?.ok_or_else(||laravel::abort(500))?;
    Ok(EnrollmentGrant {
        enrollment_id,
        code,
        claim_secret,
        fingerprint,
    })
}
