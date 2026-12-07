use crate::{
    domains::{
        devices::dto::enrollment::{ApproveEnrollment, PairingConfirmation},
        profiles::actions::{approve_profile, revoke_profile},
    },
    models::User,
};
use laravel::{auth::Authenticated, prelude::*};
pub async fn approve(
    user: Authenticated<User>,
    Params(org): Params<String>,
    Valid(input): Valid<PairingConfirmation>,
) -> laravel::Result<Redirect> {
    approve_profile::execute(
        user.id,
        ApproveEnrollment {
            organization_id: org.clone(),
            code: input.code,
            fingerprint: input.fingerprint,
        },
    )
    .await?;
    Ok(Redirect::to(format!("/organizations/{org}"))
        .with("status", "Account profile approved; waiting for proof of device key."))
}
pub async fn revoke(
    user: Authenticated<User>,
    Params((org, profile)): Params<(String, String)>,
) -> laravel::Result<Redirect> {
    revoke_profile::execute(user.id, &org, &profile).await?;
    Ok(Redirect::to(format!("/organizations/{org}")))
}
