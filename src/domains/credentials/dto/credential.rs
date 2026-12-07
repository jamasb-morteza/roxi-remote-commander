use serde::{Deserialize, Serialize};
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BeginRequest {
    pub installation_id: String,
    pub display_name: String,
    pub public_key: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClaimRequest {
    pub enrollment_id: String,
    pub claim_secret: String,
    pub signature: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChallengeRequest {
    pub device_id: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExchangeRequest {
    pub challenge_id: String,
    pub signature: String,
}
#[derive(Serialize)]
pub struct Challenge {
    pub challenge_id: String,
    pub device_id: String,
    pub nonce: String,
    pub expires_in: u32,
}
/// Intentionally no Debug; serialize only to an authorized no-store response.
#[derive(Serialize)]
pub struct Credential {
    pub access_token: String,
    pub token_type: &'static str,
    pub expires_in: u32,
}
#[derive(Debug, PartialEq, Eq, Serialize, db::FromRow)]
pub struct DevicePrincipal {
    pub organization_id: String,
    pub profile_id: String,
    pub device_id: String,
    pub user_id: i64,
    pub generation: i64,
}
use laravel::db;
