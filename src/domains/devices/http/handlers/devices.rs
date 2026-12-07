use crate::{
    domains::devices::{
        actions::{approve_enrollment, revoke_device},
        dto::enrollment::{ApproveEnrollment, PairingConfirmation},
    },
    models::User,
};
use laravel::{auth::Authenticated, prelude::*};

pub async fn approve(
    user: Authenticated<User>,
    Params(organization_id): Params<String>,
    Valid(input): Valid<PairingConfirmation>,
) -> laravel::Result<Redirect> {
    approve_enrollment::execute(
        user.id,
        ApproveEnrollment {
            organization_id: organization_id.clone(),
            code: input.code,
            fingerprint: input.fingerprint,
        },
    )
    .await?;
    Ok(Redirect::to(format!("/organizations/{organization_id}"))
        .with("status", "Pairing approved; waiting for proof of device key."))
}

pub async fn revoke(
    user: Authenticated<User>,
    Params((organization_id, device_id)): Params<(String, String)>,
) -> laravel::Result<Redirect> {
    revoke_device::execute(user.id, &organization_id, &device_id).await?;
    Ok(Redirect::to(format!("/organizations/{organization_id}")))
}
