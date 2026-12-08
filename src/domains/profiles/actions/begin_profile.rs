use crate::domains::{
    devices::{dto::enrollment::EnrollmentGrant, services::enrollment_crypto as crypto},
    profiles::{dto::profile::BeginProfile, policies::profile::validate_installation_id},
};
use laravel::db;
/// Transport-free pairing request. Neither account identity nor host ownership is inferred from this input.
pub async fn execute(input: BeginProfile) -> laravel::Result<EnrollmentGrant> {
    let install = validate_installation_id(&input.installation_id)?;
    let name = input.display_name.trim();
    laravel::abort_if(
        name.is_empty() || name.chars().count() > 120 || name.chars().any(char::is_control),
        422,
    )?;
    let key = crypto::normalize_hex(&input.public_key, 32)?;
    let fingerprint = crypto::fingerprint(&key)?;
    let code = crypto::random_hex::<12>()?;
    let claim_secret = crypto::random_hex::<32>()?;
    let cd = crypto::digest_hex(&code);
    let sd = crypto::digest_hex(&claim_secret);
    let enrollment_id = db::transaction(async |tx| {
        // A small admission lock bounds anonymous production enrollment rows, not worker execution.
        if laravel::config().app.env.as_str() == "production" {
            let acquired = db::query!(tx, "SELECT pg_try_advisory_xact_lock(682016224::bigint)").scalar::<bool>().await?.unwrap_or(false);
            laravel::abort_unless(acquired,429)?;
            let pending = db::query!(tx, "SELECT count(*) FROM device_enrollments WHERE reported_installation_id IS NOT NULL AND consumed_at IS NULL AND expires_at>clock_timestamp()").scalar::<i64>().await?.unwrap_or(1024);
            laravel::abort_if(pending>=1024,429)?;
        }
        db::query!(tx,"INSERT INTO device_enrollments(display_name,public_key,public_key_fingerprint,code_digest,claim_digest,expires_at,reported_installation_id) VALUES({name},{key},{fingerprint},{cd},{sd},clock_timestamp()+interval '10 minutes',CAST({install} AS uuid)) RETURNING id::text").scalar::<String>().await?.ok_or_else(||laravel::abort(500).into())
    }).await?;
    Ok(EnrollmentGrant {
        enrollment_id,
        code,
        claim_secret,
        fingerprint,
    })
}
