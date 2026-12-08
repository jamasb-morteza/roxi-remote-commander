use crate::domains::{
    credentials::{
        actions::{authenticate_device, create_challenge, exchange_credential},
        dto::credential::*,
    },
    devices::dto::enrollment::ClaimEnrollment,
    profiles::{
        actions::{begin_profile, claim_profile, enrollment_status},
        dto::profile::{BeginProfile, CertificateCommitment},
    },
};
use laravel::prelude::*;
use serde_json::json;
fn guard() -> laravel::Result<()> {
    // Test-only transport; do not expose credentials over the development HTTP listener.
    laravel::abort_unless(laravel::config().app.env.as_str() == "testing", 404)
}
fn parse<T: serde::de::DeserializeOwned>(request: &Request) -> laravel::Result<T> {
    laravel::abort_if(
        request.header("content-type").and_then(|s| s.split(';').next()) != Some("application/json"),
        415,
    )?;
    let body = request.content().or_abort(400)?;
    laravel::abort_if(body.len() > 4096, 413)?;
    serde_json::from_slice(body.as_ref()).map_err(|_| laravel::abort(422))
}
fn reply(value: impl serde::Serialize) -> Response {
    Json(value).with_header("cache-control", "no-store")
}
pub async fn begin(request: Request) -> laravel::Result<Response> {
    laravel::abort_unless(crate::config::alpha_web::enrollment_allowed(&request), 404)?;
    let input: BeginRequest = parse(&request)?;
    let g = begin_profile::execute(BeginProfile {
        installation_id: input.installation_id,
        display_name: input.display_name,
        public_key: input.public_key,
    })
    .await?;
    Ok(reply(
        json!({"enrollment_id":g.enrollment_id,"code":g.code,"claim_secret":g.claim_secret,"fingerprint":g.fingerprint}),
    ))
}
pub async fn claim(request: Request) -> laravel::Result<Response> {
    laravel::abort_unless(crate::config::alpha_web::enrollment_allowed(&request), 404)?;
    let input: ClaimRequest = parse(&request)?;
    Ok(reply(
        claim_profile::execute(ClaimEnrollment {
            enrollment_id: input.enrollment_id,
            claim_secret: input.claim_secret,
            signature: input.signature,
        })
        .await?,
    ))
}
pub async fn challenge(request: Request) -> laravel::Result<Response> {
    guard()?;
    let input: ChallengeRequest = parse(&request)?;
    Ok(reply(create_challenge::execute(&input.device_id).await?))
}
pub async fn exchange(request: Request) -> laravel::Result<Response> {
    guard()?;
    let input: ExchangeRequest = parse(&request)?;
    Ok(reply(
        exchange_credential::execute(&input.challenge_id, &input.signature).await?,
    ))
}
pub async fn whoami(request: Request) -> laravel::Result<Response> {
    guard()?;
    let token = request.bearer_token().or_abort(401)?;
    Ok(reply(authenticate_device::execute(token).await?))
}

pub async fn status(request: Request) -> laravel::Result<Response> {
    laravel::abort_unless(crate::config::alpha_web::enrollment_allowed(&request), 404)?;
    let input: ClaimRequest = parse(&request)?;
    let state = enrollment_status::execute(ClaimEnrollment {
        enrollment_id: input.enrollment_id,
        claim_secret: input.claim_secret,
        signature: input.signature,
    })
    .await?;
    Ok(reply(json!({"state":state})))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ManagedBegin {
    installation_id: String,
    display_name: String,
    public_key: String,
    certificate: CertificateCommitment,
}

pub async fn bootstrap(request: Request) -> laravel::Result<Response> {
    laravel::abort_unless(crate::config::alpha_web::enrollment_allowed(&request), 404)?;
    Ok(reply(crate::domains::profiles::services::bootstrap::configuration()?))
}

pub async fn begin_managed(request: Request) -> laravel::Result<Response> {
    laravel::abort_unless(crate::config::alpha_web::enrollment_allowed(&request), 404)?;
    // Do not accept managed enrollment if the operator has not published trust metadata.
    crate::domains::profiles::services::bootstrap::configuration()?;
    let input: ManagedBegin = parse(&request)?;
    let g = begin_profile::execute_managed(
        BeginProfile {
            installation_id: input.installation_id,
            display_name: input.display_name,
            public_key: input.public_key,
        },
        input.certificate,
    )
    .await?;
    Ok(reply(
        json!({"enrollment_id":g.enrollment_id,"code":g.code,"claim_secret":g.claim_secret,"fingerprint":g.fingerprint}),
    ))
}

pub async fn claim_managed(request: Request) -> laravel::Result<Response> {
    laravel::abort_unless(crate::config::alpha_web::enrollment_allowed(&request), 404)?;
    crate::domains::profiles::services::bootstrap::configuration()?;
    let input: ClaimRequest = parse(&request)?;
    Ok(reply(
        claim_profile::execute_managed(ClaimEnrollment {
            enrollment_id: input.enrollment_id,
            claim_secret: input.claim_secret,
            signature: input.signature,
        })
        .await?,
    ))
}

pub async fn cancel_managed(request: Request) -> laravel::Result<Response> {
    laravel::abort_unless(crate::config::alpha_web::enrollment_allowed(&request), 404)?;
    let input: ClaimRequest = parse(&request)?;
    crate::domains::profiles::actions::cancel_enrollment::execute(ClaimEnrollment {
        enrollment_id: input.enrollment_id,
        claim_secret: input.claim_secret,
        signature: input.signature,
    })
    .await?;
    Ok(reply(json!({"state":"cancelled"})))
}
